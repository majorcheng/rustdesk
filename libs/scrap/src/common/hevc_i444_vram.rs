use std::{
    ffi::{c_void, CString},
    mem, ptr,
    time::{Duration, Instant},
};

use hbb_common::{anyhow::anyhow, bail, log, ResultType};
use winapi::{
    shared::{
        dxgi::IDXGIAdapter,
        dxgiformat::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM},
        dxgitype::DXGI_SAMPLE_DESC,
        minwindef::{BOOL, FALSE, TRUE, UINT},
        winerror::{SUCCEEDED, S_OK},
    },
    um::{
        d3d11::*,
        d3dcommon::{
            D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0,
        },
    },
};

use crate::common::{
    hevc_i444::{AVColorRange, AVColorSpace, AVFrame},
    hevc_i444_d3d_util::{
        color_params, compile_shaders, enable_multithread_protection, find_cuda_adapter,
        release_com, ColorParams, CudaApi, CudaMemcpy2d, MiniAvCudaDeviceContext,
        CU_MEMORYTYPE_ARRAY, CU_MEMORYTYPE_DEVICE,
    },
};

const OUTPUT_RING_SIZE: usize = 4;
const GPU_QUERY_TIMEOUT_MS: u64 = 100;

pub struct HevcI444VramRenderer {
    cuda: CudaApi,
    cuda_ctx: *mut c_void,
    device: *mut ID3D11Device,
    context: *mut ID3D11DeviceContext,
    query: *mut ID3D11Query,
    vs: *mut ID3D11VertexShader,
    ps: *mut ID3D11PixelShader,
    sampler: *mut ID3D11SamplerState,
    cbuffer: *mut ID3D11Buffer,
    plane_tex: [*mut ID3D11Texture2D; 3],
    plane_srv: [*mut ID3D11ShaderResourceView; 3],
    plane_cuda_res: [*mut c_void; 3],
    out_tex: [*mut ID3D11Texture2D; OUTPUT_RING_SIZE],
    out_rtv: [*mut ID3D11RenderTargetView; OUTPUT_RING_SIZE],
    out_index: usize,
    width: u32,
    height: u32,
    last_color: Option<(bool, bool)>,
}

unsafe impl Send for HevcI444VramRenderer {}

impl HevcI444VramRenderer {
    pub fn try_new(luid: i64) -> Option<(Self, CString)> {
        unsafe {
            let cuda = CudaApi::load()?;
            let (adapter, cuda_device_index) = find_cuda_adapter(&cuda, luid)?;
            let mut device = ptr::null_mut();
            let mut context = ptr::null_mut();
            let levels = [D3D_FEATURE_LEVEL_11_0];
            let mut fl = 0;
            let hr = D3D11CreateDevice(
                adapter as *mut IDXGIAdapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                ptr::null_mut(),
                0,
                levels.as_ptr(),
                levels.len() as UINT,
                D3D11_SDK_VERSION,
                &mut device,
                &mut fl,
                &mut context,
            );
            (*adapter).Release();
            if !SUCCEEDED(hr) || device.is_null() || context.is_null() {
                return None;
            }
            enable_multithread_protection(device);
            let mut renderer = Self {
                cuda,
                cuda_ctx: ptr::null_mut(),
                device,
                context,
                query: ptr::null_mut(),
                vs: ptr::null_mut(),
                ps: ptr::null_mut(),
                sampler: ptr::null_mut(),
                cbuffer: ptr::null_mut(),
                plane_tex: [ptr::null_mut(); 3],
                plane_srv: [ptr::null_mut(); 3],
                plane_cuda_res: [ptr::null_mut(); 3],
                out_tex: [ptr::null_mut(); OUTPUT_RING_SIZE],
                out_rtv: [ptr::null_mut(); OUTPUT_RING_SIZE],
                out_index: 0,
                width: 0,
                height: 0,
                last_color: None,
            };
            if let Err(e) = renderer.init_pipeline() {
                log::warn!("HevcI444VramRenderer pipeline init failed: {}", e);
                return None;
            }
            let dev = CString::new(cuda_device_index.to_string()).ok()?;
            log::info!(
                "HevcI444VramRenderer ready: luid={}, cuda_dev={}",
                luid,
                cuda_device_index
            );
            Some((renderer, dev))
        }
    }

    pub fn render_cuda_frame(
        &mut self,
        frame: &AVFrame,
        hwctx: *const c_void,
    ) -> ResultType<(*mut c_void, usize, usize)> {
        if hwctx.is_null() || frame.width <= 0 || frame.height <= 0 {
            bail!("invalid CUDA frame or device context");
        }
        let width = frame.width as u32;
        let height = frame.height as u32;
        unsafe {
            let cuctx = &*(hwctx as *const MiniAvCudaDeviceContext);
            if cuctx.cuda_ctx.is_null() {
                bail!("null CUDA context in AVHWDeviceContext");
            }
            self.cuda_ctx = cuctx.cuda_ctx;
            self.ensure_surfaces(cuctx.cuda_ctx, width, height)?;
            self.copy_cuda_planes(frame, cuctx, width, height)?;
            let out_tex = self.draw_to_shared_bgra(frame, width, height)?;
            Ok((out_tex as *mut c_void, width as usize, height as usize))
        }
    }

    unsafe fn init_pipeline(&mut self) -> ResultType<()> {
        let mut qdesc: D3D11_QUERY_DESC = mem::zeroed();
        qdesc.Query = D3D11_QUERY_EVENT;
        if !SUCCEEDED((*self.device).CreateQuery(&qdesc, &mut self.query)) {
            bail!("CreateQuery failed");
        }

        let (vs_blob, ps_blob) = compile_shaders()?;
        let hr_vs = (*self.device).CreateVertexShader(
            (*vs_blob).GetBufferPointer(),
            (*vs_blob).GetBufferSize(),
            ptr::null_mut(),
            &mut self.vs,
        );
        let hr_ps = (*self.device).CreatePixelShader(
            (*ps_blob).GetBufferPointer(),
            (*ps_blob).GetBufferSize(),
            ptr::null_mut(),
            &mut self.ps,
        );
        (*vs_blob).Release();
        (*ps_blob).Release();
        if !SUCCEEDED(hr_vs) || !SUCCEEDED(hr_ps) {
            bail!("CreateVertexShader/CreatePixelShader failed");
        }

        let mut sdesc: D3D11_SAMPLER_DESC = mem::zeroed();
        sdesc.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT;
        sdesc.AddressU = D3D11_TEXTURE_ADDRESS_CLAMP;
        sdesc.AddressV = D3D11_TEXTURE_ADDRESS_CLAMP;
        sdesc.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
        sdesc.ComparisonFunc = D3D11_COMPARISON_NEVER;
        sdesc.MaxLOD = f32::MAX;
        if !SUCCEEDED((*self.device).CreateSamplerState(&sdesc, &mut self.sampler)) {
            bail!("CreateSamplerState failed");
        }

        let mut cbdesc: D3D11_BUFFER_DESC = mem::zeroed();
        cbdesc.ByteWidth = mem::size_of::<ColorParams>() as UINT;
        cbdesc.Usage = D3D11_USAGE_DEFAULT;
        cbdesc.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
        if !SUCCEEDED((*self.device).CreateBuffer(&cbdesc, ptr::null(), &mut self.cbuffer)) {
            bail!("CreateBuffer(ColorParams) failed");
        }
        Ok(())
    }

    unsafe fn ensure_surfaces(
        &mut self,
        cuda_ctx: *mut c_void,
        width: u32,
        height: u32,
    ) -> ResultType<()> {
        if self.width == width && self.height == height && !self.plane_cuda_res[0].is_null() {
            return Ok(());
        }
        self.unregister_cuda_planes();
        self.release_d3d_surfaces();

        if (self.cuda.cu_ctx_push)(cuda_ctx) != 0 {
            bail!("cuCtxPushCurrent failed");
        }
        let res = self.allocate_surfaces(width, height);
        let mut popped = ptr::null_mut();
        let _ = (self.cuda.cu_ctx_pop)(&mut popped);
        if res.is_err() {
            self.unregister_cuda_planes();
            self.release_d3d_surfaces();
            return res;
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    unsafe fn allocate_surfaces(&mut self, width: u32, height: u32) -> ResultType<()> {
        let plane_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        for i in 0..3 {
            if !SUCCEEDED((*self.device).CreateTexture2D(
                &plane_desc,
                ptr::null(),
                &mut self.plane_tex[i],
            )) {
                bail!("CreateTexture2D(R8_UNORM plane {}) failed", i);
            }
            if !SUCCEEDED((*self.device).CreateShaderResourceView(
                self.plane_tex[i] as *mut ID3D11Resource,
                ptr::null(),
                &mut self.plane_srv[i],
            )) {
                bail!("CreateShaderResourceView(plane {}) failed", i);
            }
            let rc = (self.cuda.cu_reg)(
                &mut self.plane_cuda_res[i],
                self.plane_tex[i] as *mut ID3D11Resource,
                0,
            );
            if rc != 0 {
                bail!("cuGraphicsD3D11RegisterResource(plane {}) rc={}", i, rc);
            }
        }

        let out_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_SHARED,
        };
        for i in 0..OUTPUT_RING_SIZE {
            if !SUCCEEDED((*self.device).CreateTexture2D(
                &out_desc,
                ptr::null(),
                &mut self.out_tex[i],
            )) {
                bail!("CreateTexture2D(BGRA shared {}) failed", i);
            }
            if !SUCCEEDED((*self.device).CreateRenderTargetView(
                self.out_tex[i] as *mut ID3D11Resource,
                ptr::null(),
                &mut self.out_rtv[i],
            )) {
                bail!("CreateRenderTargetView(shared {}) failed", i);
            }
        }
        Ok(())
    }

    unsafe fn copy_cuda_planes(
        &mut self,
        frame: &AVFrame,
        cuctx: &MiniAvCudaDeviceContext,
        width: u32,
        height: u32,
    ) -> ResultType<()> {
        if (self.cuda.cu_ctx_push)(cuctx.cuda_ctx) != 0 {
            bail!("cuCtxPushCurrent failed");
        }
        let copy_res = (|| -> ResultType<()> {
            let map_rc = (self.cuda.cu_map)(3, self.plane_cuda_res.as_mut_ptr(), cuctx.stream);
            if map_rc != 0 {
                bail!("cuGraphicsMapResources rc={}", map_rc);
            }
            let mut inner_err = None;
            for p in 0..3 {
                let mut arr = ptr::null_mut();
                let rc = (self.cuda.cu_get_array)(&mut arr, self.plane_cuda_res[p], 0, 0);
                if rc != 0 {
                    inner_err = Some(anyhow!("cuGraphicsSubResourceGetMappedArray rc={}", rc));
                    break;
                }
                let mut cp: CudaMemcpy2d = mem::zeroed();
                cp.src_memory_type = CU_MEMORYTYPE_DEVICE;
                cp.src_device = frame.data[p] as usize;
                cp.src_pitch = frame.linesize[p] as usize;
                cp.dst_memory_type = CU_MEMORYTYPE_ARRAY;
                cp.dst_array = arr;
                cp.width_in_bytes = width as usize;
                cp.height = height as usize;
                let crc = (self.cuda.cu_memcpy2d_async)(&cp, cuctx.stream);
                if crc != 0 {
                    inner_err = Some(anyhow!("cuMemcpy2DAsync(plane {}) rc={}", p, crc));
                    break;
                }
            }
            let _ = (self.cuda.cu_unmap)(3, self.plane_cuda_res.as_mut_ptr(), cuctx.stream);
            if let Some(err) = inner_err {
                return Err(err);
            }
            let sync_rc = (self.cuda.cu_stream_sync)(cuctx.stream);
            if sync_rc != 0 {
                bail!("cuStreamSynchronize rc={}", sync_rc);
            }
            Ok(())
        })();
        let mut popped = ptr::null_mut();
        let _ = (self.cuda.cu_ctx_pop)(&mut popped);
        copy_res
    }

    unsafe fn draw_to_shared_bgra(
        &mut self,
        frame: &AVFrame,
        width: u32,
        height: u32,
    ) -> ResultType<*mut ID3D11Texture2D> {
        let bt709 = !matches!(
            frame.colorspace,
            AVColorSpace::AVCOL_SPC_BT470BG | AVColorSpace::AVCOL_SPC_SMPTE170M
        );
        let full_range = frame.color_range == AVColorRange::AVCOL_RANGE_JPEG;
        if self.last_color != Some((bt709, full_range)) {
            let params = color_params(bt709, full_range);
            (*self.context).UpdateSubresource(
                self.cbuffer as *mut ID3D11Resource,
                0,
                ptr::null(),
                &params as *const ColorParams as *const winapi::ctypes::c_void,
                0,
                0,
            );
            self.last_color = Some((bt709, full_range));
        }

        self.out_index = (self.out_index + 1) % OUTPUT_RING_SIZE;
        let rtv = self.out_rtv[self.out_index];
        let out_tex = self.out_tex[self.out_index];
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: width as f32,
            Height: height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        (*self.context).RSSetViewports(1, &vp);
        (*self.context).OMSetRenderTargets(1, &rtv, ptr::null_mut());
        (*self.context).OMSetBlendState(ptr::null_mut(), &[0.0; 4], 0xFFFF_FFFF);
        (*self.context).IASetInputLayout(ptr::null_mut());
        (*self.context).IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        (*self.context).VSSetShader(self.vs, ptr::null(), 0);
        (*self.context).PSSetShader(self.ps, ptr::null(), 0);
        (*self.context).PSSetConstantBuffers(0, 1, &self.cbuffer);
        (*self.context).PSSetSamplers(0, 1, &self.sampler);
        (*self.context).PSSetShaderResources(0, 3, self.plane_srv.as_ptr());
        (*self.context).Draw(3, 0);
        let null_srvs: [*mut ID3D11ShaderResourceView; 3] = [ptr::null_mut(); 3];
        (*self.context).PSSetShaderResources(0, 3, null_srvs.as_ptr());
        (*self.context).Flush();
        (*self.context).End(self.query as *mut ID3D11Asynchronous);
        self.wait_gpu_query()?;
        Ok(out_tex)
    }

    unsafe fn wait_gpu_query(&self) -> ResultType<()> {
        let start = Instant::now();
        let mut attempts = 0u32;
        loop {
            let mut done: BOOL = FALSE;
            let hr = (*self.context).GetData(
                self.query as *mut ID3D11Asynchronous,
                &mut done as *mut BOOL as *mut winapi::ctypes::c_void,
                mem::size_of::<BOOL>() as UINT,
                0,
            );
            if !SUCCEEDED(hr) {
                bail!("D3D11 query GetData failed: 0x{:08X}", hr as u32);
            }
            if hr == S_OK && done == TRUE {
                return Ok(());
            }
            if start.elapsed() >= Duration::from_millis(GPU_QUERY_TIMEOUT_MS) {
                bail!("D3D11 HEVC 4:4:4 render query timed out");
            }
            attempts += 1;
            if attempts > 100 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    pub(super) unsafe fn unregister_cuda_planes(&mut self) {
        if self.plane_cuda_res.iter().all(|p| p.is_null()) {
            return;
        }
        let pushed = !self.cuda_ctx.is_null() && (self.cuda.cu_ctx_push)(self.cuda_ctx) == 0;
        for slot in &mut self.plane_cuda_res {
            if !slot.is_null() {
                let _ = (self.cuda.cu_unreg)(*slot);
                *slot = ptr::null_mut();
            }
        }
        if pushed {
            let mut popped = ptr::null_mut();
            let _ = (self.cuda.cu_ctx_pop)(&mut popped);
        }
    }

    unsafe fn release_d3d_surfaces(&mut self) {
        for p in &mut self.plane_srv {
            release_com(p);
        }
        for p in &mut self.plane_tex {
            release_com(p);
        }
        for p in &mut self.out_rtv {
            release_com(p);
        }
        for p in &mut self.out_tex {
            release_com(p);
        }
        self.width = 0;
        self.height = 0;
    }
}

impl Drop for HevcI444VramRenderer {
    fn drop(&mut self) {
        unsafe {
            self.unregister_cuda_planes();
            self.release_d3d_surfaces();
            release_com(&mut self.cbuffer);
            release_com(&mut self.sampler);
            release_com(&mut self.ps);
            release_com(&mut self.vs);
            release_com(&mut self.query);
            release_com(&mut self.context);
            release_com(&mut self.device);
        }
    }
}
