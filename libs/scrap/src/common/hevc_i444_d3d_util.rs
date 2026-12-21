use std::{
    ffi::c_void,
    mem,
    os::raw::{c_char, c_int, c_uint},
    ptr,
};

use hbb_common::{bail, ResultType};
use winapi::{
    shared::{
        dxgi::{
            CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIFactory1, DXGI_ADAPTER_DESC1,
        },
        dxgiformat::DXGI_FORMAT_B8G8R8A8_UNORM,
        guiddef::GUID,
        minwindef::{BOOL, HMODULE, TRUE},
        winerror::{DXGI_ERROR_NOT_FOUND, SUCCEEDED},
    },
    um::{
        d3d11::{
            ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D, D3D11_BOX,
            D3D11_TEXTURE2D_DESC,
        },
        d3dcommon::ID3DBlob,
        libloaderapi::{FreeLibrary, GetProcAddress, LoadLibraryA},
        unknwnbase::IUnknown,
    },
    Interface,
};

pub const CU_MEMORYTYPE_DEVICE: c_int = 2;
pub const CU_MEMORYTYPE_ARRAY: c_int = 3;

const IID_ID3D10_MULTITHREAD: GUID = GUID {
    Data1: 0x9B7E4E00,
    Data2: 0x342C,
    Data3: 0x4106,
    Data4: [0xA1, 0x9F, 0x4F, 0x27, 0x04, 0xF6, 0x89, 0xF0],
};

const HLSL_SRC: &str = r#"
struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    o.uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(o.uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}
Texture2D<float> texY : register(t0);
Texture2D<float> texU : register(t1);
Texture2D<float> texV : register(t2);
SamplerState samp : register(s0);
cbuffer ColorParams : register(b0) {
    float4 y_scale_off;
    float4 r_coeff;
    float4 g_coeff;
    float4 b_coeff;
};
float4 PSMain(VSOut i) : SV_TARGET {
    float y = (texY.Sample(samp, i.uv) - y_scale_off.y) * y_scale_off.x;
    float cb = texU.Sample(samp, i.uv) - y_scale_off.z;
    float cr = texV.Sample(samp, i.uv) - y_scale_off.w;
    float r = saturate(y + r_coeff.x * cb + r_coeff.y * cr);
    float g = saturate(y + g_coeff.x * cb + g_coeff.y * cr);
    float b = saturate(y + b_coeff.x * cb + b_coeff.y * cr);
    return float4(r, g, b, 1.0);
}
"#;

#[repr(C)]
pub struct MiniAvCudaDeviceContext {
    pub cuda_ctx: *mut c_void,
    pub stream: *mut c_void,
    pub internal: *mut c_void,
}

#[repr(C)]
pub struct MiniAvD3D11VADeviceContext {
    pub device: *mut ID3D11Device,
    pub device_context: *mut ID3D11DeviceContext,
    pub video_device: *mut c_void,
    pub video_context: *mut c_void,
    pub lock: Option<unsafe extern "C" fn(*mut c_void)>,
    pub unlock: Option<unsafe extern "C" fn(*mut c_void)>,
    pub lock_ctx: *mut c_void,
}

#[repr(C)]
pub struct MiniAvD3D11VAFramesContext {
    pub texture: *mut ID3D11Texture2D,
    pub bind_flags: u32,
    pub misc_flags: u32,
    pub texture_infos: *mut c_void,
}

#[repr(C)]
pub struct CudaMemcpy2d {
    pub src_x_in_bytes: usize,
    pub src_y: usize,
    pub src_memory_type: c_int,
    pub src_host: *const c_void,
    pub src_device: usize,
    pub src_array: *mut c_void,
    pub src_pitch: usize,
    pub dst_x_in_bytes: usize,
    pub dst_y: usize,
    pub dst_memory_type: c_int,
    pub dst_host: *mut c_void,
    pub dst_device: usize,
    pub dst_array: *mut c_void,
    pub dst_pitch: usize,
    pub width_in_bytes: usize,
    pub height: usize,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct ColorParams {
    pub y_scale_off: [f32; 4],
    pub r_coeff: [f32; 4],
    pub g_coeff: [f32; 4],
    pub b_coeff: [f32; 4],
}

type FnD3DCompile = unsafe extern "system" fn(
    *const c_void,
    usize,
    *const c_char,
    *const c_void,
    *mut c_void,
    *const c_char,
    *const c_char,
    c_uint,
    c_uint,
    *mut *mut ID3DBlob,
    *mut *mut ID3DBlob,
) -> i32;

pub struct CudaApi {
    module: HMODULE,
    pub cu_init: unsafe extern "system" fn(c_uint) -> c_int,
    pub cu_d3d11_get_device: unsafe extern "system" fn(*mut c_int, *mut IDXGIAdapter) -> c_int,
    pub cu_ctx_push: unsafe extern "system" fn(*mut c_void) -> c_int,
    pub cu_ctx_pop: unsafe extern "system" fn(*mut *mut c_void) -> c_int,
    pub cu_reg: unsafe extern "system" fn(*mut *mut c_void, *mut ID3D11Resource, c_uint) -> c_int,
    pub cu_unreg: unsafe extern "system" fn(*mut c_void) -> c_int,
    pub cu_map: unsafe extern "system" fn(c_uint, *mut *mut c_void, *mut c_void) -> c_int,
    pub cu_get_array:
        unsafe extern "system" fn(*mut *mut c_void, *mut c_void, c_uint, c_uint) -> c_int,
    pub cu_unmap: unsafe extern "system" fn(c_uint, *mut *mut c_void, *mut c_void) -> c_int,
    pub cu_memcpy2d_async: unsafe extern "system" fn(*const CudaMemcpy2d, *mut c_void) -> c_int,
    pub cu_stream_sync: unsafe extern "system" fn(*mut c_void) -> c_int,
}

impl CudaApi {
    pub unsafe fn load() -> Option<Self> {
        let module = LoadLibraryA(b"nvcuda.dll\0".as_ptr() as *const c_char);
        if module.is_null() {
            return None;
        }
        macro_rules! sym {
            ($name:literal) => {{
                let p = GetProcAddress(module, concat!($name, "\0").as_ptr() as *const c_char);
                if p.is_null() {
                    FreeLibrary(module);
                    return None;
                }
                mem::transmute(p)
            }};
        }
        let api = Self {
            module,
            cu_init: sym!("cuInit"),
            cu_d3d11_get_device: sym!("cuD3D11GetDevice"),
            cu_ctx_push: sym!("cuCtxPushCurrent_v2"),
            cu_ctx_pop: sym!("cuCtxPopCurrent_v2"),
            cu_reg: sym!("cuGraphicsD3D11RegisterResource"),
            cu_unreg: sym!("cuGraphicsUnregisterResource"),
            cu_map: sym!("cuGraphicsMapResources"),
            cu_get_array: sym!("cuGraphicsSubResourceGetMappedArray"),
            cu_unmap: sym!("cuGraphicsUnmapResources"),
            cu_memcpy2d_async: sym!("cuMemcpy2DAsync_v2"),
            cu_stream_sync: sym!("cuStreamSynchronize"),
        };
        if (api.cu_init)(0) != 0 {
            FreeLibrary(api.module);
            return None;
        }
        Some(api)
    }
}

impl Drop for CudaApi {
    fn drop(&mut self) {
        if !self.module.is_null() {
            unsafe { FreeLibrary(self.module) };
        }
    }
}

pub unsafe fn find_cuda_adapter(
    cuda: &CudaApi,
    target_luid: i64,
) -> Option<(*mut IDXGIAdapter1, i32)> {
    let mut factory: *mut IDXGIFactory1 = ptr::null_mut();
    let hr = CreateDXGIFactory1(
        &IDXGIFactory1::uuidof(),
        &mut factory as *mut _ as *mut *mut winapi::ctypes::c_void,
    );
    if !SUCCEEDED(hr) || factory.is_null() {
        return None;
    }
    let mut matched = None;
    let mut idx = 0;
    loop {
        let mut adapter: *mut IDXGIAdapter1 = ptr::null_mut();
        let hr = (*factory).EnumAdapters1(idx, &mut adapter);
        if hr == DXGI_ERROR_NOT_FOUND || !SUCCEEDED(hr) || adapter.is_null() {
            break;
        }
        let mut desc: DXGI_ADAPTER_DESC1 = mem::zeroed();
        if SUCCEEDED((*adapter).GetDesc1(&mut desc)) {
            let luid =
                ((desc.AdapterLuid.HighPart as i64) << 32) | (desc.AdapterLuid.LowPart as i64);
            if luid == target_luid {
                let mut cu_dev: c_int = -1;
                if (cuda.cu_d3d11_get_device)(&mut cu_dev, adapter as *mut IDXGIAdapter) == 0
                    && cu_dev >= 0
                {
                    matched = Some((adapter, cu_dev));
                    break;
                }
            }
        }
        (*adapter).Release();
        idx += 1;
    }
    (*factory).Release();
    matched
}

pub unsafe fn enable_multithread_protection(device: *mut ID3D11Device) {
    let mut mt: *mut winapi::ctypes::c_void = ptr::null_mut();
    if SUCCEEDED((*device).QueryInterface(&IID_ID3D10_MULTITHREAD, &mut mt)) && !mt.is_null() {
        let vtbl = *(mt as *const *const *const c_void);
        let set_mt: unsafe extern "system" fn(*mut winapi::ctypes::c_void, BOOL) -> BOOL =
            mem::transmute(*vtbl.add(5));
        let release: unsafe extern "system" fn(*mut winapi::ctypes::c_void) -> c_uint =
            mem::transmute(*vtbl.add(2));
        set_mt(mt, TRUE);
        release(mt);
    }
}

pub unsafe fn compile_shaders() -> ResultType<(*mut ID3DBlob, *mut ID3DBlob)> {
    let dll = LoadLibraryA(b"d3dcompiler_47.dll\0".as_ptr() as *const c_char);
    if dll.is_null() {
        bail!("d3dcompiler_47.dll not found");
    }
    let sym = GetProcAddress(dll, b"D3DCompile\0".as_ptr() as *const c_char);
    if sym.is_null() {
        FreeLibrary(dll);
        bail!("D3DCompile symbol missing");
    }
    let d3d_compile: FnD3DCompile = mem::transmute(sym);
    let res = compile_one(d3d_compile, b"VSMain\0", b"vs_4_0\0").and_then(|vs| {
        compile_one(d3d_compile, b"PSMain\0", b"ps_4_0\0")
            .map(|ps| (vs, ps))
            .map_err(|e| {
                (*vs).Release();
                e
            })
    });
    FreeLibrary(dll);
    res
}

unsafe fn compile_one(
    d3d_compile: FnD3DCompile,
    entry: &[u8],
    target: &[u8],
) -> ResultType<*mut ID3DBlob> {
    let mut code: *mut ID3DBlob = ptr::null_mut();
    let mut err: *mut ID3DBlob = ptr::null_mut();
    let hr = d3d_compile(
        HLSL_SRC.as_ptr() as *const c_void,
        HLSL_SRC.len(),
        ptr::null(),
        ptr::null(),
        ptr::null_mut(),
        entry.as_ptr() as *const c_char,
        target.as_ptr() as *const c_char,
        0,
        0,
        &mut code,
        &mut err,
    );
    if !err.is_null() {
        (*err).Release();
    }
    if !SUCCEEDED(hr) || code.is_null() {
        bail!("D3DCompile failed: 0x{:08X}", hr as u32);
    }
    Ok(code)
}

pub fn color_params(bt709: bool, full_range: bool) -> ColorParams {
    let (y_scale, y_off, c_scale) = if full_range {
        (1.0_f32, 0.0_f32, 1.0_f32)
    } else {
        (255.0 / 219.0, 16.0 / 255.0, 255.0 / 224.0)
    };
    let (r_cr, g_cb, g_cr, b_cb) = if bt709 {
        (1.5748, -0.187324, -0.468124, 1.8556)
    } else {
        (1.402, -0.344136, -0.714136, 1.772)
    };
    ColorParams {
        y_scale_off: [y_scale, y_off, 128.0 / 255.0, 128.0 / 255.0],
        r_coeff: [0.0, r_cr * c_scale, 0.0, 0.0],
        g_coeff: [g_cb * c_scale, g_cr * c_scale, 0.0, 0.0],
        b_coeff: [b_cb * c_scale, 0.0, 0.0, 0.0],
    }
}

pub unsafe fn release_com<T: Interface>(ptr_slot: &mut *mut T) {
    if !ptr_slot.is_null() {
        let unk = (*ptr_slot) as *mut IUnknown;
        (*unk).Release();
        *ptr_slot = ptr::null_mut();
    }
}

pub struct D3d11Context {
    pub device: *mut ID3D11Device,
    pub context: *mut ID3D11DeviceContext,
}

unsafe impl Send for D3d11Context {}

impl Drop for D3d11Context {
    fn drop(&mut self) {
        unsafe {
            release_com(&mut self.context);
            release_com(&mut self.device);
        }
    }
}

impl D3d11Context {
    pub fn retain(raw_dev: *mut ID3D11Device) -> ResultType<Self> {
        if raw_dev.is_null() {
            bail!("D3D11 context requires a valid ID3D11Device");
        }
        unsafe {
            (*raw_dev).AddRef();
            let mut raw_ctx: *mut ID3D11DeviceContext = ptr::null_mut();
            (*raw_dev).GetImmediateContext(&mut raw_ctx);
            if raw_ctx.is_null() {
                (*raw_dev).Release();
                bail!("ID3D11Device::GetImmediateContext returned null");
            }
            enable_multithread_protection(raw_dev);
            Ok(Self {
                device: raw_dev,
                context: raw_ctx,
            })
        }
    }

    pub unsafe fn copy_bgra_region(
        &self,
        src_ptr: *mut c_void,
        dst_tex: *mut ID3D11Texture2D,
        dst_sub: u32,
        width: usize,
        height: usize,
    ) -> ResultType<()> {
        if src_ptr.is_null() {
            bail!("null D3D11 capture texture");
        }
        if width == 0 || height == 0 {
            bail!("invalid D3D11 capture dimensions: {}x{}", width, height);
        }
        let src_tex = src_ptr as *mut ID3D11Texture2D;
        let mut src_desc: D3D11_TEXTURE2D_DESC = mem::zeroed();
        (*src_tex).GetDesc(&mut src_desc);
        if src_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            bail!("unsupported capture texture format: {}", src_desc.Format);
        }
        if (src_desc.Width as usize) < width || (src_desc.Height as usize) < height {
            bail!(
                "capture texture too small: {}x{} < {}x{}",
                src_desc.Width,
                src_desc.Height,
                width,
                height
            );
        }
        let src_box = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: width as u32,
            bottom: height as u32,
            back: 1,
        };
        (*self.context).CopySubresourceRegion(
            dst_tex as *mut ID3D11Resource,
            dst_sub,
            0,
            0,
            0,
            src_tex as *mut ID3D11Resource,
            0,
            &src_box,
        );
        Ok(())
    }
}
