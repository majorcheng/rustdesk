use std::{
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

use base::message_proto::{EncodedVideoFrame, EncodedVideoFrames, VideoFrame};
use hbb_common::{anyhow::anyhow, bail, bytes::Bytes, libc::c_void, log, ResultType};

use crate::{
    codec::{base_bitrate, EncoderApi, EncoderCfg},
    quartz::{
        ffi::{
            cfbool, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks,
            CFDictionaryCreate, CFNumberCreate, CFNumberType, CFRelease, CFRetain,
            IOSurfaceDecrementUseCount, IOSurfaceIncrementUseCount, IOSurfaceRef,
        },
        vt_annexb::{append_parameter_sets, copy_avcc_to_annex_b, is_sync_sample},
        vt_ffi::*,
    },
    CodecFormat, EncodeInput, EncodeYuvFormat, Pixfmt,
};

const DEFAULT_GOP: i32 = 7200;
const MIN_BITRATE_KBPS: u32 = 200;
const MAX_BITRATE_KBPS: u32 = 80_000;
const MIN_DATA_RATE_LIMIT_BYTES: i64 = 512 * 1024;
const K_VT_ENCODE_INFO_FRAME_DROPPED: VTEncodeInfoFlags = 1 << 1;

static DISABLE_VT_H264: AtomicBool = AtomicBool::new(false);
static DISABLE_VT_H265: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone)]
pub struct VtEncoderConfig {
    pub width: usize,
    pub height: usize,
    pub quality: f32,
    pub codec: CodecFormat,
    pub keyframe_interval: Option<usize>,
}

struct RetainedSurface(IOSurfaceRef);

unsafe impl Send for RetainedSurface {}

impl RetainedSurface {
    unsafe fn retain(surface: IOSurfaceRef) -> Self {
        CFRetain(surface);
        IOSurfaceIncrementUseCount(surface);
        Self(surface)
    }

    fn as_ptr(&self) -> IOSurfaceRef {
        self.0
    }
}

impl Drop for RetainedSurface {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                IOSurfaceDecrementUseCount(self.0);
                CFRelease(self.0);
            }
        }
    }
}

struct EncodedPacket {
    data: Vec<u8>,
    key: bool,
    pts: i64,
}

struct CallbackState {
    codec: CodecFormat,
    slot: Mutex<Option<EncodedPacket>>,
    frame_dropped: AtomicBool,
}

/// Zero-copy macOS `IOSurface` -> real-time `VTCompressionSession` hardware encoder.
pub struct VtEncoder {
    session: VTCompressionSessionRef,
    config: VtEncoderConfig,
    bitrate_kbps: u32,
    expected_fps: u32,
    has_low_latency_rc: bool,
    force_key_frame: bool,
    last_surface: Option<RetainedSurface>,
    // Heap-boxed so its address remains pinned for the session callback lifetime.
    callback_state: Box<CallbackState>,
}

unsafe impl Send for VtEncoder {}

impl Drop for VtEncoder {
    fn drop(&mut self) {
        if !self.session.is_null() {
            unsafe {
                VTCompressionSessionInvalidate(self.session);
                CFRelease(self.session);
            }
            self.session = ptr::null_mut();
        }
    }
}

impl VtEncoder {
    pub fn is_available(codec: CodecFormat) -> bool {
        match codec {
            CodecFormat::H264 => !DISABLE_VT_H264.load(Ordering::Relaxed),
            CodecFormat::H265 => !DISABLE_VT_H265.load(Ordering::Relaxed),
            _ => false,
        }
    }

    pub fn disable_codec(codec: CodecFormat) {
        match codec {
            CodecFormat::H264 => DISABLE_VT_H264.store(true, Ordering::Relaxed),
            CodecFormat::H265 => DISABLE_VT_H265.store(true, Ordering::Relaxed),
            _ => {}
        }
    }

    pub fn calc_bitrate(width: usize, height: usize, ratio: f32, h264: bool) -> u32 {
        let base = base_bitrate(width as u32, height as u32) as f32 * ratio;
        let threshold = 2000.0;
        let decay_rate = 0.001;
        let factor = if h264 {
            if base > threshold {
                1.0 + 1.0 / (1.0 + (base - threshold) * decay_rate)
            } else {
                2.0
            }
        } else if base > threshold {
            1.0 + 0.5 / (1.0 + (base - threshold) * decay_rate)
        } else {
            1.5
        };
        ((base * factor) as u32).clamp(MIN_BITRATE_KBPS, MAX_BITRATE_KBPS)
    }

    fn apply_bitrate(&self, bitrate_kbps: u32) -> ResultType<()> {
        let bps = (bitrate_kbps as i64) * 1000;
        unsafe {
            set_cf_i64_prop(self.session, kVTCompressionPropertyKey_AverageBitRate, bps)?;
            if self.has_low_latency_rc {
                return Ok(());
            }
            // Legacy macOS (< 11.3) without EnableLowLatencyRateControl uses DataRateLimits.
            let peak_bytes = ((bps / 8) * 5 / 2).max(MIN_DATA_RATE_LIMIT_BYTES);
            let window_secs = 1.0_f64;
            let bytes_num = CFNumberCreate(
                ptr::null_mut(),
                CFNumberType::SInt64,
                &peak_bytes as *const i64 as *const c_void,
            );
            let secs_num = CFNumberCreate(
                ptr::null_mut(),
                CFNumberType::Float64,
                &window_secs as *const f64 as *const c_void,
            );
            let _g1 = CfGuard(bytes_num);
            let _g2 = CfGuard(secs_num);
            let elems: [*const c_void; 2] = [bytes_num as *const c_void, secs_num as *const c_void];
            let arr = CFArrayCreate(ptr::null_mut(), elems.as_ptr(), 2, &kCFTypeArrayCallBacks);
            let _g3 = CfGuard(arr);
            let st = VTSessionSetProperty(
                self.session,
                kVTCompressionPropertyKey_DataRateLimits,
                arr as *const c_void,
            );
            if st != 0 {
                log::debug!("VT DataRateLimits status={}", st);
            }
        }
        Ok(())
    }
}

impl EncoderApi for VtEncoder {
    fn new(cfg: EncoderCfg, _i444: bool) -> ResultType<Self>
    where
        Self: Sized,
    {
        let EncoderCfg::VT(config) = cfg else {
            bail!("encoder config mismatch for VtEncoder");
        };
        let codec_type = match config.codec {
            CodecFormat::H264 => K_CM_VIDEO_CODEC_TYPE_H264,
            CodecFormat::H265 => K_CM_VIDEO_CODEC_TYPE_HEVC,
            other => bail!("VtEncoder does not support {:?}", other),
        };
        let callback_state = Box::new(CallbackState {
            codec: config.codec,
            slot: Mutex::new(None),
            frame_dropped: AtomicBool::new(false),
        });
        let (session, has_low_latency_rc) =
            create_vt_session(&config, codec_type, &callback_state)?;
        let bitrate_kbps = Self::calc_bitrate(
            config.width,
            config.height,
            config.quality,
            config.codec == CodecFormat::H264,
        );
        let encoder = Self {
            session,
            config,
            bitrate_kbps,
            expected_fps: 30,
            has_low_latency_rc,
            force_key_frame: false,
            last_surface: None,
            callback_state,
        };
        configure_vt_session(encoder.session, &encoder.config)?;
        encoder.apply_bitrate(bitrate_kbps)?;
        let st = unsafe { VTCompressionSessionPrepareToEncodeFrames(encoder.session) };
        if st != 0 {
            bail!("VTCompressionSessionPrepareToEncodeFrames failed: {}", st);
        }
        Ok(encoder)
    }

    fn encode_to_message(&mut self, frame: EncodeInput, ms: i64) -> ResultType<VideoFrame> {
        let surface = match frame {
            EncodeInput::Iosurface(surface) => {
                if surface.is_null() {
                    bail!("null IOSurface passed to VtEncoder");
                }
                self.last_surface = Some(unsafe { RetainedSurface::retain(surface) });
                surface
            }
            EncodeInput::Repeat => self
                .last_surface
                .as_ref()
                .map(RetainedSurface::as_ptr)
                .ok_or_else(|| anyhow!("no cached IOSurface for Repeat encode"))?,
            _ => bail!("VtEncoder requires IOSurface or Repeat input"),
        };

        let mut pixbuf: CVPixelBufferRef = ptr::null_mut();
        let cv_rc = unsafe {
            CVPixelBufferCreateWithIOSurface(ptr::null_mut(), surface, ptr::null_mut(), &mut pixbuf)
        };
        if cv_rc != 0 || pixbuf.is_null() {
            bail!("CVPixelBufferCreateWithIOSurface failed: {}", cv_rc);
        }
        let _pixbuf_guard = CfGuard(pixbuf);

        let frame_props_guard = if std::mem::take(&mut self.force_key_frame) {
            Some(CfGuard(unsafe { build_force_keyframe_dict() }))
        } else {
            None
        };
        let frame_props = frame_props_guard.as_ref().map_or(ptr::null_mut(), |g| g.0);

        if let Ok(mut slot) = self.callback_state.slot.lock() {
            *slot = None;
        }
        self.callback_state
            .frame_dropped
            .store(false, Ordering::Relaxed);
        let pts = CMTime::from_millis(ms);
        let duration = CMTime::from_millis((1000 / self.expected_fps.max(1)) as i64);
        let mut info_flags: VTEncodeInfoFlags = 0;
        let st = unsafe {
            VTCompressionSessionEncodeFrame(
                self.session,
                pixbuf,
                pts,
                duration,
                frame_props,
                ms as usize as *mut c_void,
                &mut info_flags,
            )
        };
        if st != 0 {
            bail!("VTCompressionSessionEncodeFrame failed: {}", st);
        }
        let complete_st =
            unsafe { VTCompressionSessionCompleteFrames(self.session, CMTime::invalid()) };
        if complete_st != 0 {
            bail!("VTCompressionSessionCompleteFrames failed: {}", complete_st);
        }
        let Some(packet) = self
            .callback_state
            .slot
            .lock()
            .ok()
            .and_then(|mut s| s.take())
        else {
            if (info_flags & K_VT_ENCODE_INFO_FRAME_DROPPED) != 0
                || self.callback_state.frame_dropped.load(Ordering::Relaxed)
            {
                return Ok(VideoFrame::new());
            }
            bail!("VtEncoder produced no sample buffer");
        };

        let mut vf = VideoFrame::new();
        let frames = EncodedVideoFrames {
            frames: vec![EncodedVideoFrame {
                data: Bytes::from(packet.data),
                key: packet.key,
                pts: packet.pts,
                ..Default::default()
            }]
            .into(),
            ..Default::default()
        };
        match self.config.codec {
            CodecFormat::H264 => vf.set_h264s(frames),
            CodecFormat::H265 => vf.set_h265s(frames),
            _ => bail!("unsupported codec {:?}", self.config.codec),
        }
        Ok(vf)
    }

    fn yuvfmt(&self) -> EncodeYuvFormat {
        EncodeYuvFormat {
            pixfmt: Pixfmt::BGRA,
            w: self.config.width,
            h: self.config.height,
            stride: vec![self.config.width * 4],
            u: 0,
            v: 0,
        }
    }

    #[cfg(feature = "vram")]
    fn input_texture(&self) -> bool {
        false
    }

    fn use_iosurface(&self) -> bool {
        true
    }

    fn set_quality(&mut self, ratio: f32) -> ResultType<()> {
        let bitrate = Self::calc_bitrate(
            self.config.width,
            self.config.height,
            ratio,
            self.config.codec == CodecFormat::H264,
        );
        self.apply_bitrate(bitrate)?;
        self.bitrate_kbps = bitrate;
        self.config.quality = ratio;
        Ok(())
    }

    fn set_fps(&mut self, fps: u32) {
        let fps = fps.clamp(5, 120);
        if fps != self.expected_fps {
            self.expected_fps = fps;
            unsafe {
                let _ = set_cf_i32_prop(
                    self.session,
                    kVTCompressionPropertyKey_ExpectedFrameRate,
                    fps as i32,
                );
            }
        }
    }

    fn bitrate(&self) -> u32 {
        self.bitrate_kbps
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
        Self::disable_codec(self.config.codec);
    }

    fn request_key_frame(&mut self) -> bool {
        self.force_key_frame = true;
        true
    }
}

fn create_vt_session(
    config: &VtEncoderConfig,
    codec_type: CMVideoCodecType,
    callback_state: &CallbackState,
) -> ResultType<(VTCompressionSessionRef, bool)> {
    unsafe {
        let mut keys: Vec<*mut c_void> =
            vec![kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder as *mut c_void];
        let mut vals: Vec<*mut c_void> = vec![cfbool(true)];
        let mut has_low_latency_rc = false;
        if let Some(low_lat) =
            optional_cfstring_symbol(b"kVTVideoEncoderSpecification_EnableLowLatencyRateControl\0")
        {
            keys.push(low_lat as *mut c_void);
            vals.push(cfbool(true));
            has_low_latency_rc = true;
        }
        let spec = CFDictionaryCreate(
            ptr::null_mut(),
            keys.as_ptr(),
            vals.as_ptr(),
            keys.len() as i64,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        let _spec_guard = CfGuard(spec);

        let mut session: VTCompressionSessionRef = ptr::null_mut();
        let st = VTCompressionSessionCreate(
            ptr::null_mut(),
            config.width as i32,
            config.height as i32,
            codec_type,
            spec,
            ptr::null_mut(),
            ptr::null_mut(),
            Some(vt_output_callback),
            callback_state as *const CallbackState as *mut c_void,
            &mut session,
        );
        if st != 0 || session.is_null() {
            bail!("VTCompressionSessionCreate failed: {}", st);
        }
        Ok((session, has_low_latency_rc))
    }
}

fn configure_vt_session(
    session: VTCompressionSessionRef,
    config: &VtEncoderConfig,
) -> ResultType<()> {
    let gop = config
        .keyframe_interval
        .map(|g| g as i32)
        .unwrap_or(DEFAULT_GOP);
    unsafe {
        set_cf_bool_prop(session, kVTCompressionPropertyKey_RealTime, true)?;
        set_cf_bool_prop(
            session,
            kVTCompressionPropertyKey_AllowFrameReordering,
            false,
        )?;
        let _ = set_cf_i32_prop(session, kVTCompressionPropertyKey_MaxFrameDelayCount, 0);
        let _ = set_cf_i32_prop(session, kVTCompressionPropertyKey_ExpectedFrameRate, 30);
        let _ = set_cf_i32_prop(session, kVTCompressionPropertyKey_MaxKeyFrameInterval, gop);
        if let Some(prio) = optional_cfstring_symbol(
            b"kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality\0",
        ) {
            let _ = set_cf_bool_prop(session, prio, true);
        }
    }
    Ok(())
}

extern "C" fn vt_output_callback(
    output_callback_ref_con: *mut c_void,
    source_frame_ref_con: *mut c_void,
    status: OSStatus,
    info_flags: VTEncodeInfoFlags,
    sample_buffer: CMSampleBufferRef,
) {
    if output_callback_ref_con.is_null() || status != 0 {
        return;
    }
    let state = unsafe { &*(output_callback_ref_con as *const CallbackState) };
    if (info_flags & K_VT_ENCODE_INFO_FRAME_DROPPED) != 0 {
        state.frame_dropped.store(true, Ordering::Relaxed);
        return;
    }
    if sample_buffer.is_null() {
        return;
    }
    unsafe {
        if CMSampleBufferDataIsReady(sample_buffer) == 0 {
            return;
        }
        let key = is_sync_sample(sample_buffer);
        let fmt_desc = CMSampleBufferGetFormatDescription(sample_buffer);
        let block_buf = CMSampleBufferGetDataBuffer(sample_buffer);
        if fmt_desc.is_null() || block_buf.is_null() {
            return;
        }
        let mut data = Vec::with_capacity(CMBlockBufferGetDataLength(block_buf) + 128);
        let nal_header_len = append_parameter_sets(fmt_desc, state.codec, key, &mut data);
        if !copy_avcc_to_annex_b(block_buf, nal_header_len, &mut data) {
            return;
        }
        if let Ok(mut slot) = state.slot.lock() {
            *slot = Some(EncodedPacket {
                data,
                key,
                pts: source_frame_ref_con as usize as i64,
            });
        }
    }
}
