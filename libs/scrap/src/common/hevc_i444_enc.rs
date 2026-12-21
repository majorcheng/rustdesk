use std::{
    os::raw::{c_char, c_int},
    ptr, slice,
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
};

use base::message_proto::{EncodedVideoFrame, EncodedVideoFrames, VideoFrame};
use hbb_common::{anyhow::anyhow, bail, bytes::Bytes, libc::EAGAIN, log, ResultType};

use super::hevc_i444::avcodec_ffi::*;
#[cfg(all(windows, feature = "vram"))]
use crate::vram::VRamEncoderConfig;
use crate::{
    codec::{EncoderApi, EncoderCfg},
    hwcodec::{HwRamEncoder, HwRamEncoderConfig},
    EncodeInput, EncodeYuvFormat, Pixfmt,
};

#[cfg(all(windows, feature = "vram"))]
#[path = "hevc_i444_enc_vram.rs"]
mod vram;
#[cfg(all(windows, feature = "vram"))]
pub use self::vram::{is_vram_feature_i444_available, is_vram_i444_available};

const MIN_NVENC_WIDTH: usize = 146;
const MIN_NVENC_HEIGHT: usize = 50;
const MIN_BITRATE_KBPS: u32 = 200;
const MAX_BITRATE_KBPS: u32 = 80_000;
const I444_BITRATE_SCALE: f32 = 1.4;
const DEFAULT_FPS: u32 = 60;

static DISABLE_NVENC_I444: AtomicBool = AtomicBool::new(false);
static NVENC_I444_SUPPORTED: OnceLock<bool> = OnceLock::new();

pub fn disable_nvenc_i444() {
    DISABLE_NVENC_I444.store(true, Ordering::Relaxed);
}

pub fn is_nvenc_i444_available() -> bool {
    !DISABLE_NVENC_I444.load(Ordering::Relaxed)
        && *NVENC_I444_SUPPORTED.get_or_init(probe_nvenc_i444)
}

pub fn is_ram_i444_available(name: &str) -> bool {
    name == "hevc_nvenc" && is_nvenc_i444_available()
}

pub(super) fn check_rc(rc: c_int, op: &str) -> ResultType<()> {
    if rc < 0 {
        bail!("{} failed: {}", op, rc);
    }
    Ok(())
}

fn probe_nvenc_i444() -> bool {
    let ok = NvencCore::alloc(256, 256, 1.0)
        .and_then(|(core, codec)| unsafe {
            let fmt = AVPixelFormat::AV_PIX_FMT_YUV444P;
            core.configure(None, fmt, fmt, false)?;
            check_rc(
                avcodec_open2(core.codec_ctx, codec, ptr::null_mut()),
                "probe",
            )
        })
        .is_ok();
    log::info!("hevc_nvenc 4:4:4 probe: supported={}", ok);
    ok
}

fn calc_i444_bitrate(width: usize, height: usize, quality: f32) -> u32 {
    let base = HwRamEncoder::calc_bitrate(width, height, quality, false) as f32;
    (base * I444_BITRATE_SCALE)
        .round()
        .clamp(MIN_BITRATE_KBPS as f32, MAX_BITRATE_KBPS as f32) as u32
}

fn cq_from_quality(quality: f32) -> i64 {
    (28.0 - quality.clamp(0.2, 1.5) * 6.5)
        .round()
        .clamp(18.0, 30.0) as i64
}

pub(super) struct NvencCore {
    pub(super) codec_ctx: *mut AVCodecContext,
    #[cfg(all(windows, feature = "vram"))]
    pub(super) hw_device_ctx: *mut AVBufferRef,
    pub(super) frame: *mut AVFrame,
    pkt: *mut AVPacket,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) quality: f32,
    pub(super) fps: u32,
    pub(super) bitrate_kbps: u32,
    pub(super) force_key_frame: bool,
}

unsafe impl Send for NvencCore {}

impl Drop for NvencCore {
    fn drop(&mut self) {
        unsafe {
            av_packet_free(&mut self.pkt);
            av_frame_free(&mut self.frame);
            avcodec_free_context(&mut self.codec_ctx);
            #[cfg(all(windows, feature = "vram"))]
            av_buffer_unref(&mut self.hw_device_ctx);
        }
    }
}

impl NvencCore {
    fn alloc(width: usize, height: usize, quality: f32) -> ResultType<(Self, *const AVCodec)> {
        if width < MIN_NVENC_WIDTH || height < MIN_NVENC_HEIGHT || width % 2 != 0 || height % 2 != 0
        {
            bail!(
                "unsupported hevc_nvenc 4:4:4 dimensions: {}x{}",
                width,
                height
            );
        }
        unsafe {
            let codec = avcodec_find_encoder_by_name(b"hevc_nvenc\0".as_ptr() as *const c_char);
            if codec.is_null() {
                bail!("hevc_nvenc encoder not found");
            }
            let codec_ctx = avcodec_alloc_context3(codec);
            if codec_ctx.is_null() {
                bail!("avcodec_alloc_context3(hevc_nvenc) failed");
            }
            let core = Self {
                codec_ctx,
                #[cfg(all(windows, feature = "vram"))]
                hw_device_ctx: ptr::null_mut(),
                frame: av_frame_alloc(),
                pkt: av_packet_alloc(),
                width,
                height,
                quality,
                fps: DEFAULT_FPS,
                bitrate_kbps: calc_i444_bitrate(width, height, quality),
                force_key_frame: false,
            };
            if core.pkt.is_null() || core.frame.is_null() {
                bail!("failed to allocate AVPacket/AVFrame for hevc_nvenc");
            }
            Ok((core, codec))
        }
    }

    unsafe fn apply_rate_control(c: *mut AVCodecContext, bitrate_kbps: u32) {
        let target_bps = (bitrate_kbps as i64) * 1000;
        let max_bps = target_bps * 3 / 2;
        (*c).bit_rate = target_bps;
        (*c).rc_max_rate = max_bps;
        // 100ms tight VBV caps IDR and scene-cut bursts over QUIC.
        (*c).rc_buffer_size = (max_bps / 10).clamp(100_000, i32::MAX as i64) as c_int;
    }

    pub(super) unsafe fn configure(
        &self,
        keyframe_interval: Option<usize>,
        pix_fmt: AVPixelFormat,
        sw_pix_fmt: AVPixelFormat,
        d3d11_bgra: bool,
    ) -> ResultType<()> {
        let c = self.codec_ctx;
        (*c).width = self.width as c_int;
        (*c).height = self.height as c_int;
        (*c).pix_fmt = pix_fmt;
        (*c).sw_pix_fmt = sw_pix_fmt;
        (*c).time_base = AVRational { num: 1, den: 1000 };
        (*c).framerate = AVRational {
            num: self.fps as c_int,
            den: 1,
        };
        (*c).has_b_frames = 0;
        (*c).max_b_frames = 0;
        (*c).gop_size = keyframe_interval
            .filter(|&g| g > 0 && g < i32::MAX as usize)
            .map_or(i32::MAX, |g| g as c_int);
        (*c).keyint_min = i32::MAX;
        Self::apply_rate_control(c, self.bitrate_kbps);
        (*c).flags |= AV_CODEC_FLAG_LOW_DELAY as c_int;
        (*c).flags2 |= AV_CODEC_FLAG2_LOCAL_HEADER as c_int;
        (*c).slices = 1;
        (*c).thread_type = FF_THREAD_SLICE as c_int;
        (*c).thread_count = 1;
        (*c).color_range = AVColorRange::AVCOL_RANGE_MPEG;
        (*c).colorspace = AVColorSpace::AVCOL_SPC_SMPTE170M;
        (*c).color_primaries = AVColorPrimaries::AVCOL_PRI_SMPTE170M;
        (*c).color_trc = AVColorTransferCharacteristic::AVCOL_TRC_SMPTE170M;

        let priv_data = (*c).priv_data;
        let opts: [(&[u8], &[u8]); 5] = [
            (b"rgb_mode\0", b"yuv444\0"),
            (b"profile\0", b"rext\0"),
            (b"preset\0", b"p4\0"),
            (b"tune\0", b"ull\0"),
            (b"rc\0", b"vbr\0"),
        ];
        for &(k, v) in &opts[if d3d11_bgra { 0 } else { 1 }..] {
            check_rc(
                av_opt_set(priv_data, k.as_ptr() as _, v.as_ptr() as _, 0),
                "av_opt_set",
            )?;
        }
        for &(k, v) in &[
            (&b"cq\0"[..], cq_from_quality(self.quality)),
            (b"spatial-aq\0", 0),
            (b"temporal-aq\0", 0),
            (b"zerolatency\0", 1),
            (b"delay\0", 0),
            (b"forced-idr\0", 1),
        ] {
            check_rc(
                av_opt_set_int(priv_data, k.as_ptr() as _, v, 0),
                "av_opt_set_int",
            )?;
        }
        Ok(())
    }

    pub(super) unsafe fn encode_current_frame(
        &mut self,
        ms: i64,
    ) -> ResultType<Vec<EncodedVideoFrame>> {
        (*self.frame).pts = ms;
        if self.force_key_frame {
            (*self.frame).pict_type = AVPictureType::AV_PICTURE_TYPE_I;
            (*self.frame).flags |= AV_FRAME_FLAG_KEY as c_int;
        } else {
            (*self.frame).pict_type = AVPictureType::AV_PICTURE_TYPE_NONE;
            (*self.frame).flags &= !(AV_FRAME_FLAG_KEY as c_int);
        }
        check_rc(
            avcodec_send_frame(self.codec_ctx, self.frame),
            "avcodec_send_frame",
        )?;
        let mut out = Vec::new();
        loop {
            let rc = avcodec_receive_packet(self.codec_ctx, self.pkt);
            if rc == -(EAGAIN as c_int) {
                break;
            }
            if rc < 0 {
                av_packet_unref(self.pkt);
                bail!("hevc_nvenc avcodec_receive_packet failed: {}", rc);
            }
            let size = (*self.pkt).size;
            if size > 0 && !(*self.pkt).data.is_null() {
                let key = ((*self.pkt).flags & (AV_PKT_FLAG_KEY as c_int)) != 0;
                if key {
                    self.force_key_frame = false;
                }
                let data =
                    Bytes::copy_from_slice(slice::from_raw_parts((*self.pkt).data, size as usize));
                out.push(EncodedVideoFrame {
                    data,
                    pts: (*self.pkt).pts,
                    key,
                    ..Default::default()
                });
            }
            av_packet_unref(self.pkt);
        }
        Ok(out)
    }

    fn encode_ram_yuv(&mut self, yuv: &[u8], ms: i64) -> ResultType<Vec<EncodedVideoFrame>> {
        let (w, h, plane) = (self.width, self.height, self.width * self.height);
        if yuv.len() < plane * 3 {
            bail!("I444 input buffer too small: {} < {}", yuv.len(), plane * 3);
        }
        unsafe {
            check_rc(av_frame_make_writable(self.frame), "av_frame_make_writable")?;
            for p in 0..3 {
                let dst_stride = (*self.frame).linesize[p];
                if dst_stride < w as c_int || (*self.frame).data[p].is_null() {
                    bail!("invalid AVFrame plane {} stride {}", p, dst_stride);
                }
                let (src, dst) = (&yuv[p * plane..(p + 1) * plane], (*self.frame).data[p]);
                for row in 0..h {
                    ptr::copy_nonoverlapping(
                        src.as_ptr().add(row * w),
                        dst.add(row * dst_stride as usize),
                        w,
                    );
                }
            }
            self.encode_current_frame(ms)
        }
    }

    fn set_quality(&mut self, ratio: f32) {
        if (ratio - self.quality).abs() > f32::EPSILON {
            self.quality = ratio;
            let cq = cq_from_quality(ratio);
            unsafe {
                let _ = av_opt_set_int((*self.codec_ctx).priv_data, b"cq\0".as_ptr() as _, cq, 0);
            }
        }
        let kbps = calc_i444_bitrate(self.width, self.height, ratio);
        if kbps > 0 && kbps != self.bitrate_kbps {
            unsafe {
                Self::apply_rate_control(self.codec_ctx, kbps);
            }
            self.bitrate_kbps = kbps;
        }
    }

    fn set_fps(&mut self, fps: u32) {
        if fps > 0 && fps != self.fps {
            self.fps = fps;
            unsafe {
                (*self.codec_ctx).framerate = AVRational {
                    num: fps as c_int,
                    den: 1,
                };
            }
        }
    }
}

enum Backend {
    Ram,
    #[cfg(all(windows, feature = "vram"))]
    Vram(vram::VramBackend),
}

pub struct HevcI444Encoder {
    // Field order matters: `core` must drop FFmpeg contexts before `backend` releases D3D11 COM refs.
    core: NvencCore,
    backend: Backend,
    yuvfmt: EncodeYuvFormat,
}

impl HevcI444Encoder {
    pub fn new_ram(cfg: &HwRamEncoderConfig) -> ResultType<Self> {
        if cfg.name != "hevc_nvenc" {
            bail!("HevcI444Encoder RAM requires hevc_nvenc, got {}", cfg.name);
        }
        let (core, codec) = NvencCore::alloc(cfg.width, cfg.height, cfg.quality)?;
        unsafe {
            let fmt = AVPixelFormat::AV_PIX_FMT_YUV444P;
            core.configure(cfg.keyframe_interval, fmt, fmt, false)?;
            check_rc(
                avcodec_open2(core.codec_ctx, codec, ptr::null_mut()),
                "RAM open",
            )?;
            (*core.frame).format = fmt as c_int;
            (*core.frame).width = cfg.width as c_int;
            (*core.frame).height = cfg.height as c_int;
            check_rc(av_frame_get_buffer(core.frame, 32), "RAM get_buffer")?;
        }
        let plane = cfg.width * cfg.height;
        let yuvfmt = EncodeYuvFormat {
            pixfmt: Pixfmt::I444,
            w: cfg.width,
            h: cfg.height,
            stride: vec![cfg.width, cfg.width, cfg.width],
            u: plane,
            v: plane * 2,
        };
        log::info!(
            "HevcI444Encoder RAM ready: {}x{}, {}kbps, cq={}",
            cfg.width,
            cfg.height,
            core.bitrate_kbps,
            cq_from_quality(core.quality)
        );
        Ok(Self {
            core,
            backend: Backend::Ram,
            yuvfmt,
        })
    }

    #[cfg(all(windows, feature = "vram"))]
    pub fn new_vram(cfg: &VRamEncoderConfig) -> ResultType<Self> {
        let (mut core, codec) = NvencCore::alloc(cfg.width, cfg.height, cfg.quality)?;
        let backend = vram::VramBackend::init(cfg, &mut core, codec)?;
        let yuvfmt = EncodeYuvFormat {
            pixfmt: Pixfmt::BGRA,
            w: cfg.width,
            h: cfg.height,
            stride: Vec::new(),
            u: 0,
            v: 0,
        };
        log::info!(
            "HevcI444Encoder VRAM ready: {}x{}, luid={}, {}kbps, cq={}",
            cfg.width,
            cfg.height,
            cfg.feature.luid,
            core.bitrate_kbps,
            cq_from_quality(core.quality)
        );
        Ok(Self {
            core,
            backend: Backend::Vram(backend),
            yuvfmt,
        })
    }

    pub fn try_new(cfg: &EncoderCfg) -> Option<ResultType<Self>> {
        match cfg {
            EncoderCfg::HWRAM(hw) => Some(Self::new_ram(hw)),
            #[cfg(all(windows, feature = "vram"))]
            EncoderCfg::VRAM(vram) => Some(Self::new_vram(vram)),
            _ => None,
        }
    }
}

impl EncoderApi for HevcI444Encoder {
    fn new(cfg: EncoderCfg, _i444: bool) -> ResultType<Self>
    where
        Self: Sized,
    {
        Self::try_new(&cfg).unwrap_or_else(|| Err(anyhow!("encoder type mismatch")))
    }

    fn encode_to_message(&mut self, input: EncodeInput, ms: i64) -> ResultType<VideoFrame> {
        let frames = match &mut self.backend {
            Backend::Ram => {
                let out = self.core.encode_ram_yuv(input.yuv()?, ms)?;
                if out.is_empty() {
                    bail!("no valid frame");
                }
                Some(out)
            }
            #[cfg(all(windows, feature = "vram"))]
            Backend::Vram(vram) => vram.encode(&mut self.core, input, ms)?,
        };
        let mut vf = VideoFrame::new();
        if let Some(frames) = frames {
            vf.set_h265s(EncodedVideoFrames {
                frames: frames.into(),
                ..Default::default()
            });
        }
        Ok(vf)
    }

    fn yuvfmt(&self) -> EncodeYuvFormat {
        self.yuvfmt.clone()
    }

    #[cfg(feature = "vram")]
    fn input_texture(&self) -> bool {
        #[cfg(windows)]
        return matches!(self.backend, Backend::Vram(_));
        #[cfg(not(windows))]
        false
    }

    fn set_quality(&mut self, ratio: f32) -> ResultType<()> {
        self.core.set_quality(ratio);
        Ok(())
    }

    fn set_fps(&mut self, fps: u32) {
        self.core.set_fps(fps);
    }

    fn bitrate(&self) -> u32 {
        self.core.bitrate_kbps
    }

    fn support_changing_quality(&self) -> bool {
        true
    }

    fn latency_free(&self) -> bool {
        true
    }

    fn is_hardware(&self) -> bool {
        true
    }

    fn disable(&self) {
        disable_nvenc_i444();
    }

    fn request_key_frame(&mut self) -> bool {
        self.core.force_key_frame = true;
        true
    }
}

#[cfg(all(test, windows, feature = "vram"))]
#[path = "hevc_i444_enc_tests.rs"]
mod tests;
