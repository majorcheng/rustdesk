use std::{ptr, sync::OnceLock};

use hbb_common::{bail, libc::c_void, log, ResultType};

use crate::{
    quartz::{
        ffi::{
            cfbool, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks,
            CFDictionaryCreate, CFNumberCreate, CFNumberType, CFRelease,
        },
        vt_encoder::VtEncoderConfig,
        vt_ffi::*,
    },
    CodecFormat,
};

const DEFAULT_GOP: i32 = 7200;
const MIN_DATA_RATE_LIMIT_BYTES: i64 = 512 * 1024;
const MAIN444_PROFILE_SYMBOL: &[u8] = b"kVTProfileLevel_HEVC_Main444_AutoLevel\0";

static HEVC_I444_HW: OnceLock<bool> = OnceLock::new();

pub fn is_hevc_i444_supported() -> bool {
    *HEVC_I444_HW.get_or_init(probe_hevc_i444_hardware)
}

fn probe_hevc_i444_hardware() -> bool {
    unsafe {
        let Some(profile) = optional_cfstring_symbol(MAIN444_PROFILE_SYMBOL) else {
            return false;
        };
        let keys = [
            kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder as *mut c_void,
            kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder as *mut c_void,
        ];
        let vals = [cfbool(true), cfbool(true)];
        let spec = CFDictionaryCreate(
            ptr::null_mut(),
            keys.as_ptr(),
            vals.as_ptr(),
            keys.len() as isize as i64,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        let _spec_guard = CfGuard(spec);

        let mut session: VTCompressionSessionRef = ptr::null_mut();
        let st = VTCompressionSessionCreate(
            ptr::null_mut(),
            256,
            256,
            K_CM_VIDEO_CODEC_TYPE_HEVC,
            spec,
            ptr::null_mut(),
            ptr::null_mut(),
            None,
            ptr::null_mut(),
            &mut session,
        );
        if st != 0 || session.is_null() {
            log::info!("VT HEVC Main444 hardware probe create status={}", st);
            return false;
        }
        let ok = check_session_hevc_i444(session, profile);
        VTCompressionSessionInvalidate(session);
        CFRelease(session);
        log::info!("VT HEVC Main444 hardware probe supported={}", ok);
        ok
    }
}

unsafe fn check_session_hevc_i444(
    session: VTCompressionSessionRef,
    profile: *const c_void,
) -> bool {
    if VTSessionSetProperty(session, kVTCompressionPropertyKey_ProfileLevel, profile) != 0 {
        return false;
    }
    if VTCompressionSessionPrepareToEncodeFrames(session) != 0 {
        return false;
    }
    let mut using_hw: *mut c_void = ptr::null_mut();
    let st = VTSessionCopyProperty(
        session,
        kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder,
        ptr::null_mut(),
        &mut using_hw,
    );
    if st != 0 || using_hw.is_null() {
        return false;
    }
    let _hw_guard = CfGuard(using_hw);
    CFBooleanGetValue(using_hw as *const c_void) != 0
}

pub fn create_vt_session(
    config: &VtEncoderConfig,
    codec_type: CMVideoCodecType,
    i444: bool,
    callback: VTCompressionOutputCallback,
    callback_ref_con: *mut c_void,
) -> ResultType<(VTCompressionSessionRef, bool)> {
    unsafe {
        let mut keys: Vec<*mut c_void> =
            vec![kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder as *mut c_void];
        let mut vals: Vec<*mut c_void> = vec![cfbool(true)];
        if i444 {
            // Require hardware so macOS never silently falls back to slow software 4:4:4 HEVC.
            keys.push(
                kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder as *mut c_void,
            );
            vals.push(cfbool(true));
        }
        let mut has_low_latency_rc = false;
        // Apple VideoToolbox silently downgrades HEVC_Main444_AutoLevel to Main (4:2:0)
        // when EnableLowLatencyRateControl is set; keep RealTime + MaxFrameDelayCount=0 instead.
        if !i444 {
            if let Some(low_lat) = optional_cfstring_symbol(
                b"kVTVideoEncoderSpecification_EnableLowLatencyRateControl\0",
            ) {
                keys.push(low_lat as *mut c_void);
                vals.push(cfbool(true));
                has_low_latency_rc = true;
            }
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
            Some(callback),
            callback_ref_con,
            &mut session,
        );
        if st != 0 || session.is_null() {
            bail!("VTCompressionSessionCreate failed: {}", st);
        }
        Ok((session, has_low_latency_rc))
    }
}

pub fn configure_vt_session(
    session: VTCompressionSessionRef,
    config: &VtEncoderConfig,
    i444: bool,
) -> ResultType<()> {
    let gop = config
        .keyframe_interval
        .map(|g| g as i32)
        .unwrap_or(DEFAULT_GOP);
    unsafe {
        if i444 {
            if config.codec != CodecFormat::H265 {
                bail!("VtEncoder i444 is only supported for H265");
            }
            let Some(profile) = optional_cfstring_symbol(MAIN444_PROFILE_SYMBOL) else {
                bail!("kVTProfileLevel_HEVC_Main444_AutoLevel unavailable");
            };
            let st = VTSessionSetProperty(
                session,
                kVTCompressionPropertyKey_ProfileLevel,
                profile as *const c_void,
            );
            if st != 0 {
                bail!("VT set HEVC_Main444_AutoLevel failed: {}", st);
            }
        }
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

pub fn apply_session_bitrate(
    session: VTCompressionSessionRef,
    has_low_latency_rc: bool,
    bitrate_kbps: u32,
) -> ResultType<()> {
    let bps = (bitrate_kbps as i64) * 1000;
    unsafe {
        set_cf_i64_prop(session, kVTCompressionPropertyKey_AverageBitRate, bps)?;
        if has_low_latency_rc {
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
            session,
            kVTCompressionPropertyKey_DataRateLimits,
            arr as *const c_void,
        );
        if st != 0 {
            log::debug!("VT DataRateLimits status={}", st);
        }
    }
    Ok(())
}

#[cfg(all(test, feature = "hwcodec"))]
mod tests {
    use super::*;
    use crate::{
        codec::{EncoderApi, EncoderCfg},
        common::{hevc_i444::HevcI444Decoder, hevc_sps::detect_hevc_frames_i444},
        quartz::{
            ffi::{IOSurfaceGetBaseAddress, IOSurfaceLock, IOSurfaceRef, IOSurfaceUnlock},
            vt_encoder::{VtEncoder, VtEncoderConfig},
        },
        EncodeInput, ImageFormat, ImageRgb, ImageTexture,
    };
    use base::message_proto::video_frame;

    unsafe fn create_red_blue_stripe_surface(w: i32, h: i32) -> IOSurfaceRef {
        let bpe: i32 = 4;
        let bpr: i32 = w * 4;
        let alloc: i32 = bpr * h;
        let fmt: i32 = K_CV_PIXEL_FORMAT_TYPE_32BGRA as i32;
        let mk = |v: &i32| {
            CFNumberCreate(
                ptr::null_mut(),
                CFNumberType::SInt32,
                v as *const i32 as *const c_void,
            )
        };
        let n_w = CfGuard(mk(&w));
        let n_h = CfGuard(mk(&h));
        let n_bpe = CfGuard(mk(&bpe));
        let n_bpr = CfGuard(mk(&bpr));
        let n_alloc = CfGuard(mk(&alloc));
        let n_fmt = CfGuard(mk(&fmt));
        let keys = [
            kIOSurfaceWidth as *mut c_void,
            kIOSurfaceHeight as *mut c_void,
            kIOSurfaceBytesPerElement as *mut c_void,
            kIOSurfaceBytesPerRow as *mut c_void,
            kIOSurfaceAllocSize as *mut c_void,
            kIOSurfacePixelFormat as *mut c_void,
        ];
        let vals = [n_w.0, n_h.0, n_bpe.0, n_bpr.0, n_alloc.0, n_fmt.0];
        let dict = CfGuard(CFDictionaryCreate(
            ptr::null_mut(),
            keys.as_ptr(),
            vals.as_ptr(),
            keys.len() as i64,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        ));
        let surf = IOSurfaceCreate(dict.0);
        assert!(!surf.is_null(), "IOSurfaceCreate returned null");
        assert_eq!(IOSurfaceLock(surf, 0, ptr::null_mut()), 0);
        let base = IOSurfaceGetBaseAddress(surf) as *mut u8;
        for y in 0..h as usize {
            for x in 0..w as usize {
                let p = base.add(y * (bpr as usize) + x * 4);
                if x % 2 == 0 {
                    // Pure Red in BGRA: B=0, G=0, R=255, A=255
                    *p.add(0) = 0;
                    *p.add(1) = 0;
                    *p.add(2) = 255;
                    *p.add(3) = 255;
                } else {
                    // Pure Blue in BGRA: B=255, G=0, R=0, A=255
                    *p.add(0) = 255;
                    *p.add(1) = 0;
                    *p.add(2) = 0;
                    *p.add(3) = 255;
                }
            }
        }
        IOSurfaceUnlock(surf, 0, ptr::null_mut());
        surf
    }

    #[test]
    fn apple_silicon_vt_hevc_444_roundtrip_preserves_1px_chroma() {
        if !VtEncoder::is_i444_available() {
            return;
        }
        let (w, h) = (256, 256);
        let surf = unsafe { create_red_blue_stripe_surface(w, h) };
        let _surf_guard = CfGuard(surf);

        let cfg = EncoderCfg::VT(VtEncoderConfig {
            width: w as usize,
            height: h as usize,
            quality: 2.0,
            codec: CodecFormat::H265,
            keyframe_interval: None,
        });
        let mut enc = VtEncoder::new(cfg, true).expect("VtEncoder i444 new");
        let vf = enc
            .encode_to_message(EncodeInput::Iosurface(surf), 0)
            .expect("VtEncoder encode");
        let Some(video_frame::Union::H265s(h265s)) = vf.union else {
            panic!("expected H265s video frame");
        };
        assert_eq!(detect_hevc_frames_i444(&h265s), Some(true));

        let mut dec = HevcI444Decoder::new(None).expect("HevcI444Decoder new");
        let mut rgb = ImageRgb::new(ImageFormat::ABGR, 1);
        let mut tex = ImageTexture::default();
        let mut pixelbuffer = true;
        let ok = dec
            .decode_frames(&h265s, &mut rgb, &mut tex, &mut pixelbuffer, true)
            .expect("HevcI444Decoder decode");
        assert!(ok, "decoder should output a frame");
        assert_eq!((rgb.w, rgb.h), (w as usize, h as usize));

        // In ABGR memory order (libyuv): byte0=R, byte1=G, byte2=B, byte3=A.
        let y = 128usize;
        let even_off = (y * rgb.w + 128) * 4;
        let odd_off = (y * rgb.w + 129) * 4;
        let (r_even, g_even, b_even) = (
            rgb.raw[even_off],
            rgb.raw[even_off + 1],
            rgb.raw[even_off + 2],
        );
        let (r_odd, g_odd, b_odd) = (rgb.raw[odd_off], rgb.raw[odd_off + 1], rgb.raw[odd_off + 2]);
        assert!(
            r_even > 180 && g_even < 70 && b_even < 70,
            "even 1px stripe should stay Red, got ({}, {}, {})",
            r_even,
            g_even,
            b_even
        );
        assert!(
            b_odd > 180 && g_odd < 70 && r_odd < 70,
            "odd 1px stripe should stay Blue, got ({}, {}, {})",
            r_odd,
            g_odd,
            b_odd
        );
    }
}
