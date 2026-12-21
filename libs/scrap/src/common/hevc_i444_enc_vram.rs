use std::{os::raw::c_int, ptr};

use base::message_proto::EncodedVideoFrame;
use hbb_common::{bail, ResultType};
use hwcodec::{
    common::{DataFormat, Driver},
    vram::FeatureContext,
};
use winapi::{
    shared::winerror::SUCCEEDED,
    um::d3d11::{ID3D11Device, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET},
};

use super::{
    super::{
        hevc_i444::avcodec_ffi::*,
        hevc_i444_d3d_util::{
            D3d11Context, MiniAvD3D11VADeviceContext, MiniAvD3D11VAFramesContext,
        },
    },
    check_rc, is_nvenc_i444_available, NvencCore,
};
use crate::{vram::VRamEncoderConfig, EncodeInput};

pub fn is_vram_feature_i444_available(feature: &FeatureContext) -> bool {
    feature.data_format == DataFormat::H265
        && feature.vendor == Driver::NV
        && is_nvenc_i444_available()
}

pub fn is_vram_i444_available(features: &[FeatureContext]) -> bool {
    features.iter().any(is_vram_feature_i444_available)
}

pub(super) struct VramBackend {
    d3d: D3d11Context,
    repeat_ready: bool,
}

impl VramBackend {
    pub(super) fn init(
        cfg: &VRamEncoderConfig,
        core: &mut NvencCore,
        codec: *const AVCodec,
    ) -> ResultType<Self> {
        if cfg.feature.data_format != DataFormat::H265 || cfg.feature.vendor != Driver::NV {
            bail!(
                "HevcI444Encoder VRAM requires NVENC H265, got {:?}/{:?}",
                cfg.feature.vendor,
                cfg.feature.data_format
            );
        }
        let d3d = D3d11Context::retain(cfg.device.device as *mut ID3D11Device)?;
        unsafe {
            Self::init_d3d11_hwframes(core, d3d.device)?;
            core.configure(
                cfg.keyframe_interval,
                AVPixelFormat::AV_PIX_FMT_D3D11,
                AVPixelFormat::AV_PIX_FMT_BGRA,
                true,
            )?;
            check_rc(
                avcodec_open2(core.codec_ctx, codec, ptr::null_mut()),
                "VRAM avcodec_open2",
            )?;
            (*core.frame).format = AVPixelFormat::AV_PIX_FMT_D3D11 as c_int;
            (*core.frame).width = cfg.width as c_int;
            (*core.frame).height = cfg.height as c_int;
            let rc = av_hwframe_get_buffer((*core.codec_ctx).hw_frames_ctx, core.frame, 0);
            if rc < 0 || (*core.frame).data[0].is_null() {
                bail!("hevc_nvenc VRAM 4:4:4 av_hwframe_get_buffer failed: {}", rc);
            }
        }
        Ok(Self {
            d3d,
            repeat_ready: false,
        })
    }

    unsafe fn init_d3d11_hwframes(
        core: &mut NvencCore,
        raw_dev: *mut ID3D11Device,
    ) -> ResultType<()> {
        let hw_dev = av_hwdevice_ctx_alloc(AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA);
        if hw_dev.is_null() {
            bail!("av_hwdevice_ctx_alloc(D3D11VA) failed");
        }
        core.hw_device_ctx = hw_dev;
        let dev_ctx = (*hw_dev).data as *mut AVHWDeviceContext;
        let d3d_hwctx = (*dev_ctx).hwctx as *mut MiniAvD3D11VADeviceContext;
        // FFmpeg's D3D11VA destructor always releases `device` on av_buffer_unref.
        (*raw_dev).AddRef();
        (*d3d_hwctx).device = raw_dev;
        check_rc(av_hwdevice_ctx_init(hw_dev), "av_hwdevice_ctx_init")?;

        let mut hw_frames = av_hwframe_ctx_alloc(hw_dev);
        if hw_frames.is_null() {
            bail!("av_hwframe_ctx_alloc failed");
        }
        let fc = (*hw_frames).data as *mut AVHWFramesContext;
        (*fc).format = AVPixelFormat::AV_PIX_FMT_D3D11;
        (*fc).sw_format = AVPixelFormat::AV_PIX_FMT_BGRA;
        (*fc).width = core.width as c_int;
        (*fc).height = core.height as c_int;
        (*fc).initial_pool_size = 1;
        let d3d_fc = (*fc).hwctx as *mut MiniAvD3D11VAFramesContext;
        (*d3d_fc).bind_flags = D3D11_BIND_RENDER_TARGET;
        let rc = av_hwframe_ctx_init(hw_frames);
        if rc < 0 {
            av_buffer_unref(&mut hw_frames);
            bail!("av_hwframe_ctx_init(D3D11 BGRA) failed: {}", rc);
        }
        (*core.codec_ctx).hw_frames_ctx = av_buffer_ref(hw_frames);
        av_buffer_unref(&mut hw_frames);
        if (*core.codec_ctx).hw_frames_ctx.is_null() {
            bail!("av_buffer_ref(hw_frames_ctx) failed");
        }
        Ok(())
    }

    pub(super) fn encode(
        &mut self,
        core: &mut NvencCore,
        frame: EncodeInput,
        ms: i64,
    ) -> ResultType<Option<Vec<EncodedVideoFrame>>> {
        let repeated = matches!(&frame, EncodeInput::Repeat);
        if repeated && !self.repeat_ready {
            bail!("repeat encode before valid frame");
        }
        let hr = unsafe { (*self.d3d.device).GetDeviceRemovedReason() };
        if !SUCCEEDED(hr) {
            self.repeat_ready = false;
            bail!("D3D11 device lost: 0x{:08X}", hr as u32);
        }
        if repeated {
            let out = unsafe { core.encode_current_frame(ms)? };
            return Ok(if out.is_empty() { None } else { Some(out) });
        }
        self.repeat_ready = false;
        let (texture, rotation) = frame.texture()?;
        if rotation != 0 {
            bail!("rotation not supported");
        }
        let out = unsafe {
            let dst_tex = (*core.frame).data[0] as *mut ID3D11Texture2D;
            let dst_sub = (*core.frame).data[1] as usize as u32;
            self.d3d
                .copy_bgra_region(texture, dst_tex, dst_sub, core.width, core.height)?;
            core.encode_current_frame(ms)?
        };
        if out.is_empty() {
            bail!("no valid frame");
        }
        self.repeat_ready = true;
        Ok(Some(out))
    }
}
