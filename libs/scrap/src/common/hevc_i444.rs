#[cfg(all(windows, feature = "vram"))]
use std::ffi::c_void;
use std::{
    ffi::CString,
    os::raw::{c_char, c_int},
    ptr,
    sync::OnceLock,
};

use base::message_proto::EncodedVideoFrames;
use hbb_common::{bail, libc::EAGAIN, log, ResultType};

use crate::{
    codec::{codec_thread_num, enable_hwcodec_option},
    convert::*,
    ImageFormat, ImageRgb, ImageTexture,
};

#[allow(
    dead_code,
    non_upper_case_globals,
    non_camel_case_types,
    non_snake_case
)]
pub(super) mod avcodec_ffi {
    include!(concat!(env!("OUT_DIR"), "/avcodec_i444_ffi.rs"));
}

use avcodec_ffi::*;
#[cfg(all(windows, feature = "vram"))]
pub(super) use avcodec_ffi::{AVColorRange, AVColorSpace, AVFrame};

static HEVC_DECODER_AVAILABLE: OnceLock<bool> = OnceLock::new();

pub struct HevcI444Decoder {
    codec_ctx: *mut AVCodecContext,
    hw_device_ctx: *mut AVBufferRef,
    pkt: *mut AVPacket,
    frame: *mut AVFrame,
    recv_frame: *mut AVFrame,
    sw_frame: *mut AVFrame,
    using_hw: bool,
    u_buf: Vec<u8>,
    v_buf: Vec<u8>,
    #[cfg(all(windows, feature = "vram"))]
    vram: Option<super::hevc_i444_vram::HevcI444VramRenderer>,
}

unsafe impl Send for HevcI444Decoder {}

impl HevcI444Decoder {
    pub fn is_supported() -> bool {
        *HEVC_DECODER_AVAILABLE.get_or_init(|| unsafe {
            !avcodec_find_decoder_by_name(b"hevc\0".as_ptr() as *const c_char).is_null()
        })
    }

    pub fn new(luid: Option<i64>) -> ResultType<Self> {
        #[cfg(all(windows, feature = "vram"))]
        if crate::codec::enable_vram_option(false) {
            if let Some(valid_luid) = luid.filter(|&v| v != 0) {
                if let Some((vram, dev)) =
                    super::hevc_i444_vram::HevcI444VramRenderer::try_new(valid_luid)
                {
                    if let Ok(mut dec) =
                        Self::open(AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA, Some(&dev))
                    {
                        dec.vram = Some(vram);
                        log::info!(
                            "HevcI444Decoder active: CUDA NVDEC -> D3D11 VRAM shared texture"
                        );
                        return Ok(dec);
                    }
                }
            }
        }
        let _ = luid;

        if enable_hwcodec_option() {
            for &hw_type in preferred_hw_devices() {
                if let Ok(dec) = Self::open(hw_type, None) {
                    log::info!("HevcI444Decoder active: hw={:?} -> RAM", hw_type);
                    return Ok(dec);
                }
            }
        }

        let dec = Self::open(AVHWDeviceType::AV_HWDEVICE_TYPE_NONE, None)?;
        log::info!("HevcI444Decoder active: software multi-thread");
        Ok(dec)
    }

    fn open(hw_type: AVHWDeviceType, device_name: Option<&CString>) -> ResultType<Self> {
        let mut dec = Self {
            codec_ctx: ptr::null_mut(),
            hw_device_ctx: ptr::null_mut(),
            pkt: ptr::null_mut(),
            frame: ptr::null_mut(),
            recv_frame: ptr::null_mut(),
            sw_frame: ptr::null_mut(),
            using_hw: hw_type != AVHWDeviceType::AV_HWDEVICE_TYPE_NONE,
            u_buf: Vec::new(),
            v_buf: Vec::new(),
            #[cfg(all(windows, feature = "vram"))]
            vram: None,
        };
        unsafe {
            let codec = avcodec_find_decoder_by_name(b"hevc\0".as_ptr() as *const c_char);
            if codec.is_null() {
                bail!("FFmpeg hevc decoder not found");
            }
            dec.codec_ctx = avcodec_alloc_context3(codec);
            if dec.codec_ctx.is_null() {
                bail!("avcodec_alloc_context3 failed");
            }
            (*dec.codec_ctx).flags |= AV_CODEC_FLAG_LOW_DELAY as c_int;
            (*dec.codec_ctx).thread_type = FF_THREAD_SLICE as c_int;

            if dec.using_hw {
                (*dec.codec_ctx).thread_count = 1;
                let dev_ptr = device_name.map_or(ptr::null(), |s| s.as_ptr());
                let rc = av_hwdevice_ctx_create(
                    &mut dec.hw_device_ctx,
                    hw_type,
                    dev_ptr,
                    ptr::null_mut(),
                    0,
                );
                if rc < 0 || dec.hw_device_ctx.is_null() {
                    bail!("av_hwdevice_ctx_create({:?}) failed: {}", hw_type, rc);
                }
                (*dec.codec_ctx).hw_device_ctx = av_buffer_ref(dec.hw_device_ctx);
            } else {
                (*dec.codec_ctx).thread_count = codec_thread_num(16) as c_int;
            }

            let rc = avcodec_open2(dec.codec_ctx, codec, ptr::null_mut());
            if rc < 0 {
                bail!("avcodec_open2(hevc) failed: {}", rc);
            }

            dec.pkt = av_packet_alloc();
            dec.frame = av_frame_alloc();
            dec.recv_frame = av_frame_alloc();
            dec.sw_frame = av_frame_alloc();
            if dec.pkt.is_null()
                || dec.frame.is_null()
                || dec.recv_frame.is_null()
                || dec.sw_frame.is_null()
            {
                bail!("failed to allocate FFmpeg packet/frame");
            }
            Ok(dec)
        }
    }

    pub fn decode_frames(
        &mut self,
        frames: &EncodedVideoFrames,
        rgb: &mut ImageRgb,
        texture: &mut ImageTexture,
        pixelbuffer: &mut bool,
        convert_rgb: bool,
    ) -> ResultType<bool> {
        let mut got_frame = false;
        for f in &frames.frames {
            if f.data.is_empty() {
                continue;
            }
            match self.decode_packet(&f.data) {
                Ok(true) => got_frame = true,
                Ok(false) => {}
                Err(e) if self.using_hw => {
                    log::warn!(
                        "HevcI444 hardware decode failed ({}), falling back to software",
                        e
                    );
                    self.fallback_to_software()?;
                    if self.decode_packet(&f.data)? {
                        got_frame = true;
                    }
                }
                Err(e) => return Err(e),
            }
        }
        if !got_frame {
            return Ok(false);
        }
        self.export_latest_frame(rgb, texture, pixelbuffer, convert_rgb)
    }

    fn decode_packet(&mut self, data: &[u8]) -> ResultType<bool> {
        unsafe {
            (*self.pkt).data = data.as_ptr() as *mut u8;
            (*self.pkt).size = data.len() as c_int;
            let send_rc = avcodec_send_packet(self.codec_ctx, self.pkt);
            av_packet_unref(self.pkt);
            if send_rc < 0 {
                bail!("avcodec_send_packet failed: {}", send_rc);
            }
            let mut decoded = false;
            loop {
                // avcodec_receive_frame unrefs its target frame before returning EAGAIN,
                // so receive into recv_frame and swap only on success.
                let rc = avcodec_receive_frame(self.codec_ctx, self.recv_frame);
                if rc == 0 {
                    av_frame_unref(self.frame);
                    std::mem::swap(&mut self.frame, &mut self.recv_frame);
                    decoded = true;
                } else if rc == -EAGAIN {
                    break;
                } else {
                    bail!("avcodec_receive_frame failed: {}", rc);
                }
            }
            Ok(decoded)
        }
    }

    fn export_latest_frame(
        &mut self,
        rgb: &mut ImageRgb,
        texture: &mut ImageTexture,
        pixelbuffer: &mut bool,
        convert_rgb: bool,
    ) -> ResultType<bool> {
        unsafe {
            let f = &*self.frame;
            #[cfg(all(windows, feature = "vram"))]
            if f.format == AVPixelFormat::AV_PIX_FMT_CUDA as c_int {
                if let Some(vram) = self.vram.as_mut() {
                    if !self.hw_device_ctx.is_null() {
                        let hwdev = &*((*self.hw_device_ctx).data as *const AVHWDeviceContext);
                        if !convert_rgb {
                            return Ok(true);
                        }
                        let (tex_ptr, w, h) =
                            vram.render_cuda_frame(f, hwdev.hwctx as *const c_void)?;
                        *pixelbuffer = false;
                        *texture = ImageTexture {
                            texture: tex_ptr,
                            w,
                            h,
                        };
                        return Ok(true);
                    }
                }
            }
            let _ = texture;
            *pixelbuffer = true;
            if !convert_rgb {
                return Ok(true);
            }
            let src_frame = if !f.hw_frames_ctx.is_null() {
                av_frame_unref(self.sw_frame);
                let rc = av_hwframe_transfer_data(self.sw_frame, self.frame, 0);
                if rc < 0 {
                    bail!("av_hwframe_transfer_data failed: {}", rc);
                }
                (*self.sw_frame).colorspace = f.colorspace;
                (*self.sw_frame).color_range = f.color_range;
                &*self.sw_frame
            } else {
                f
            };
            self.convert_sw_frame_to_rgb(src_frame, rgb)?;
            Ok(true)
        }
    }

    fn convert_sw_frame_to_rgb(&mut self, frame: &AVFrame, rgb: &mut ImageRgb) -> ResultType<()> {
        if frame.width <= 0 || frame.height <= 0 {
            bail!(
                "invalid decoded frame dimensions {}x{}",
                frame.width,
                frame.height
            );
        }
        let width = frame.width as usize;
        let height = frame.height as usize;
        rgb.w = width;
        rgb.h = height;
        let dst_align = rgb.align();
        let bytes_per_row = (width * 4 + dst_align - 1) & !(dst_align - 1);
        rgb.raw.resize(height * bytes_per_row, 0);

        let (u_ptr, u_stride, v_ptr, v_stride) =
            if frame.format == AVPixelFormat::AV_PIX_FMT_YUV444P as c_int {
                (
                    frame.data[1] as *const u8,
                    frame.linesize[1],
                    frame.data[2] as *const u8,
                    frame.linesize[2],
                )
            } else if frame.format == AVPixelFormat::AV_PIX_FMT_NV24 as c_int {
                self.u_buf.resize(width * height, 0);
                self.v_buf.resize(width * height, 0);
                unsafe {
                    SplitUVPlane(
                        frame.data[1],
                        frame.linesize[1],
                        self.u_buf.as_mut_ptr(),
                        frame.width,
                        self.v_buf.as_mut_ptr(),
                        frame.width,
                        frame.width,
                        frame.height,
                    );
                }
                (
                    self.u_buf.as_ptr(),
                    frame.width,
                    self.v_buf.as_ptr(),
                    frame.width,
                )
            } else {
                bail!("unsupported HEVC 4:4:4 sw pixfmt: {}", frame.format);
            };

        let bt709 = !matches!(
            frame.colorspace,
            AVColorSpace::AVCOL_SPC_BT470BG | AVColorSpace::AVCOL_SPC_SMPTE170M
        );
        let full_range = frame.color_range == AVColorRange::AVCOL_RANGE_JPEG;
        unsafe {
            let (c1, s1, c2, s2, matrix): (_, _, _, _, *const YuvConstants) = match rgb.fmt() {
                ImageFormat::ARGB => (
                    u_ptr,
                    u_stride,
                    v_ptr,
                    v_stride,
                    match (bt709, full_range) {
                        (true, false) => &kYuvH709Constants,
                        (true, true) => &kYuvF709Constants,
                        (false, false) => &kYuvI601Constants,
                        (false, true) => &kYuvJPEGConstants,
                    },
                ),
                ImageFormat::ABGR => (
                    // libyuv converts I444 -> ABGR by swapping U/V with the mirrored YVU matrix.
                    v_ptr,
                    v_stride,
                    u_ptr,
                    u_stride,
                    match (bt709, full_range) {
                        (true, false) => &kYvuH709Constants,
                        (true, true) => &kYvuF709Constants,
                        (false, false) => &kYvuI601Constants,
                        (false, true) => &kYvuJPEGConstants,
                    },
                ),
                fmt => bail!("unsupported target rgb format: {:?}", fmt),
            };
            I444ToARGBMatrix(
                frame.data[0],
                frame.linesize[0],
                c1,
                s1,
                c2,
                s2,
                rgb.raw.as_mut_ptr(),
                bytes_per_row as c_int,
                matrix,
                frame.width,
                frame.height,
            );
        }
        Ok(())
    }

    fn fallback_to_software(&mut self) -> ResultType<()> {
        let sw = Self::open(AVHWDeviceType::AV_HWDEVICE_TYPE_NONE, None)?;
        *self = sw;
        Ok(())
    }
}

impl Drop for HevcI444Decoder {
    fn drop(&mut self) {
        unsafe {
            if !self.frame.is_null() {
                av_frame_free(&mut self.frame);
            }
            if !self.recv_frame.is_null() {
                av_frame_free(&mut self.recv_frame);
            }
            if !self.sw_frame.is_null() {
                av_frame_free(&mut self.sw_frame);
            }
            if !self.pkt.is_null() {
                av_packet_free(&mut self.pkt);
            }
            if !self.codec_ctx.is_null() {
                avcodec_free_context(&mut self.codec_ctx);
            }
            // Release CUDA-D3D11 graphics registrations before destroying CUDA hw_device_ctx.
            #[cfg(all(windows, feature = "vram"))]
            if let Some(vram) = self.vram.as_mut() {
                vram.unregister_cuda_planes();
            }
            if !self.hw_device_ctx.is_null() {
                av_buffer_unref(&mut self.hw_device_ctx);
            }
        }
    }
}

fn preferred_hw_devices() -> &'static [AVHWDeviceType] {
    #[cfg(target_os = "windows")]
    {
        &[AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA]
    }
    #[cfg(target_os = "macos")]
    {
        &[AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX]
    }
    #[cfg(target_os = "linux")]
    {
        &[
            AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA,
            AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
        ]
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        &[]
    }
}
