#[cfg(any(target_os = "macos", all(windows, feature = "vram")))]
use std::ffi::c_void;
#[cfg(all(windows, feature = "vram"))]
use std::ptr;
use std::sync::Mutex;

#[cfg(all(windows, feature = "vram"))]
use hbb_common::{bail, ResultType};
#[cfg(all(windows, feature = "vram"))]
use winapi::{
    shared::{
        dxgiformat::DXGI_FORMAT_B8G8R8A8_UNORM, dxgitype::DXGI_SAMPLE_DESC, winerror::SUCCEEDED,
    },
    um::d3d11::{
        ID3D11Device, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
        D3D11_RESOURCE_MISC_SHARED, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    },
};

#[cfg(all(windows, feature = "vram"))]
use super::hevc_i444_d3d_util::{release_com, D3d11Context};
#[cfg(all(windows, feature = "vram"))]
use crate::AdapterDevice;

const POOL_CAPACITY: usize = 3;

#[cfg(target_os = "macos")]
pub struct RetainedIosurface(*mut c_void);

#[cfg(target_os = "macos")]
unsafe impl Send for RetainedIosurface {}

#[cfg(target_os = "macos")]
impl RetainedIosurface {
    pub fn retain(surface: *mut c_void) -> Option<Self> {
        if surface.is_null() {
            return None;
        }
        unsafe {
            crate::quartz::ffi::CFRetain(surface);
            crate::quartz::ffi::IOSurfaceIncrementUseCount(surface);
        }
        Some(Self(surface))
    }

    #[inline]
    pub fn as_ptr(&self) -> *mut c_void {
        self.0
    }
}

#[cfg(target_os = "macos")]
impl Drop for RetainedIosurface {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                crate::quartz::ffi::IOSurfaceDecrementUseCount(self.0);
                crate::quartz::ffi::CFRelease(self.0);
            }
        }
    }
}

#[cfg(all(windows, feature = "vram"))]
pub struct StagedD3d11Texture {
    texture: *mut ID3D11Texture2D,
    width: u32,
    height: u32,
}

#[cfg(all(windows, feature = "vram"))]
unsafe impl Send for StagedD3d11Texture {}

#[cfg(all(windows, feature = "vram"))]
impl StagedD3d11Texture {
    #[inline]
    pub fn as_ptr(&self) -> *mut c_void {
        self.texture as *mut c_void
    }
}

#[cfg(all(windows, feature = "vram"))]
impl Drop for StagedD3d11Texture {
    fn drop(&mut self) {
        unsafe {
            release_com(&mut self.texture);
        }
    }
}

#[cfg(all(windows, feature = "vram"))]
#[derive(Default)]
struct D3d11PoolState {
    // Field order matters: drop pooled textures before `ctx` releases the device.
    textures: Vec<StagedD3d11Texture>,
    ctx: Option<D3d11Context>,
}

#[cfg(all(windows, feature = "vram"))]
fn take_or_alloc_texture(
    textures: &mut Vec<StagedD3d11Texture>,
    device: *mut ID3D11Device,
    width: u32,
    height: u32,
) -> ResultType<StagedD3d11Texture> {
    while let Some(tex) = textures.pop() {
        if tex.width == width && tex.height == height {
            return Ok(tex);
        }
    }
    let desc = D3D11_TEXTURE2D_DESC {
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
    let mut tex: *mut ID3D11Texture2D = ptr::null_mut();
    let hr = unsafe { (*device).CreateTexture2D(&desc, ptr::null(), &mut tex) };
    if !SUCCEEDED(hr) || tex.is_null() {
        bail!("CreateTexture2D staging pool failed: 0x{:08X}", hr as u32);
    }
    Ok(StagedD3d11Texture {
        texture: tex,
        width,
        height,
    })
}

pub enum CapturedFrame {
    Yuv(Vec<u8>),
    #[cfg(target_os = "macos")]
    Iosurface(RetainedIosurface),
    #[cfg(all(windows, feature = "vram"))]
    D3d11(StagedD3d11Texture),
    #[cfg(all(windows, feature = "vram"))]
    UnsupportedRotation(usize),
}

#[derive(Default)]
pub struct FramePool {
    yuv_pool: Mutex<Vec<Vec<u8>>>,
    #[cfg(all(windows, feature = "vram"))]
    d3d11_pool: Mutex<D3d11PoolState>,
}

impl FramePool {
    #[cfg(all(windows, feature = "vram"))]
    pub fn init_d3d11(&self, device: AdapterDevice) -> ResultType<()> {
        let mut pool = self.d3d11_pool.lock().unwrap();
        pool.textures.clear();
        pool.ctx = Some(D3d11Context::retain(device.device as *mut ID3D11Device)?);
        Ok(())
    }

    pub fn take_yuv(&self) -> Vec<u8> {
        self.yuv_pool.lock().unwrap().pop().unwrap_or_default()
    }

    pub fn recycle_yuv(&self, buf: Vec<u8>) {
        if buf.is_empty() {
            return;
        }
        let mut pool = self.yuv_pool.lock().unwrap();
        if pool.len() < POOL_CAPACITY {
            pool.push(buf);
        }
    }

    #[cfg(all(windows, feature = "vram"))]
    pub fn stage_d3d11(
        &self,
        texture: *mut c_void,
        rotation: usize,
        width: usize,
        height: usize,
    ) -> ResultType<CapturedFrame> {
        if rotation != 0 {
            return Ok(CapturedFrame::UnsupportedRotation(rotation));
        }
        let mut pool = self.d3d11_pool.lock().unwrap();
        let D3d11PoolState { textures, ctx } = &mut *pool;
        let Some(ctx) = ctx.as_ref() else {
            bail!("D3D11 frame pool not initialized");
        };
        let dst = take_or_alloc_texture(textures, ctx.device, width as u32, height as u32)?;
        unsafe {
            ctx.copy_bgra_region(texture, dst.texture, 0, width, height)?;
            (*ctx.context).Flush();
        }
        Ok(CapturedFrame::D3d11(dst))
    }

    pub fn recycle_frame(&self, frame: CapturedFrame) {
        match frame {
            CapturedFrame::Yuv(buf) => self.recycle_yuv(buf),
            #[cfg(all(windows, feature = "vram"))]
            CapturedFrame::D3d11(tex) => {
                let mut pool = self.d3d11_pool.lock().unwrap();
                if pool.textures.len() < POOL_CAPACITY {
                    pool.textures.push(tex);
                }
            }
            #[cfg(target_os = "macos")]
            CapturedFrame::Iosurface(_) => {}
            #[cfg(all(windows, feature = "vram"))]
            CapturedFrame::UnsupportedRotation(_) => {}
        }
    }
}
