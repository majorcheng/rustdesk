use std::{ptr, slice};

use hbb_common::libc::c_void;

use crate::{
    quartz::{
        ffi::{kCFBooleanFalse, CFArrayGetCount, CFArrayGetValueAtIndex},
        vt_ffi::*,
    },
    CodecFormat,
};

pub const ANNEX_B_START_CODE: [u8; 4] = [0, 0, 0, 1];

pub unsafe fn is_sync_sample(sample_buffer: CMSampleBufferRef) -> bool {
    let attachments = CMSampleBufferGetSampleAttachmentsArray(sample_buffer, 0);
    if attachments.is_null() || CFArrayGetCount(attachments) == 0 {
        return true;
    }
    let dict = CFArrayGetValueAtIndex(attachments, 0) as *mut c_void;
    if dict.is_null() {
        return true;
    }
    let not_sync = CFDictionaryGetValue(dict, kCMSampleAttachmentKey_NotSync as *const c_void);
    not_sync.is_null() || not_sync == (kCFBooleanFalse as *const c_void)
}

pub unsafe fn append_parameter_sets(
    fmt_desc: CMFormatDescriptionRef,
    codec: CodecFormat,
    include_sets: bool,
    out: &mut Vec<u8>,
) -> usize {
    let mut param_count: usize = 0;
    let mut nal_header_len: i32 = 4;
    let query_st = match codec {
        CodecFormat::H264 => CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            fmt_desc,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut param_count,
            &mut nal_header_len,
        ),
        CodecFormat::H265 => CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
            fmt_desc,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut param_count,
            &mut nal_header_len,
        ),
        _ => return 4,
    };
    let header_len = if query_st == 0 && matches!(nal_header_len, 1 | 2 | 4) {
        nal_header_len as usize
    } else {
        4
    };
    if !include_sets || query_st != 0 {
        return header_len;
    }
    for idx in 0..param_count {
        let mut ptr_out: *const u8 = ptr::null();
        let mut size_out: usize = 0;
        let st = match codec {
            CodecFormat::H264 => CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                fmt_desc,
                idx,
                &mut ptr_out,
                &mut size_out,
                ptr::null_mut(),
                ptr::null_mut(),
            ),
            CodecFormat::H265 => CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
                fmt_desc,
                idx,
                &mut ptr_out,
                &mut size_out,
                ptr::null_mut(),
                ptr::null_mut(),
            ),
            _ => -1,
        };
        if st == 0 && !ptr_out.is_null() && size_out > 0 {
            out.extend_from_slice(&ANNEX_B_START_CODE);
            out.extend_from_slice(slice::from_raw_parts(ptr_out, size_out));
        }
    }
    header_len
}

pub unsafe fn copy_avcc_to_annex_b(
    block_buf: CMBlockBufferRef,
    nal_header_len: usize,
    out: &mut Vec<u8>,
) -> bool {
    let total_len = CMBlockBufferGetDataLength(block_buf);
    if total_len == 0 {
        return false;
    }
    let mut offset = 0usize;
    let mut len_buf = [0u8; 4];
    while offset + nal_header_len <= total_len {
        let st = CMBlockBufferCopyDataBytes(
            block_buf,
            offset,
            nal_header_len,
            len_buf.as_mut_ptr() as *mut c_void,
        );
        if st != 0 {
            return false;
        }
        offset += nal_header_len;
        let nal_len = match nal_header_len {
            4 => u32::from_be_bytes(len_buf) as usize,
            2 => u16::from_be_bytes([len_buf[0], len_buf[1]]) as usize,
            1 => len_buf[0] as usize,
            _ => return false,
        };
        if nal_len == 0 || offset + nal_len > total_len {
            return false;
        }
        out.extend_from_slice(&ANNEX_B_START_CODE);
        let start = out.len();
        out.resize(start + nal_len, 0);
        let st = CMBlockBufferCopyDataBytes(
            block_buf,
            offset,
            nal_len,
            out[start..].as_mut_ptr() as *mut c_void,
        );
        if st != 0 {
            return false;
        }
        offset += nal_len;
    }
    !out.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        codec::{EncoderApi, EncoderCfg},
        quartz::{
            ffi::{
                kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks, CFDictionaryCreate,
                CFNumberCreate, CFNumberType, CFRelease, IOSurfaceGetBaseAddress, IOSurfaceLock,
                IOSurfaceUnlock,
            },
            vt_encoder::{VtEncoder, VtEncoderConfig},
        },
        EncodeInput,
    };
    use base::message_proto::{video_frame, EncodedVideoFrame, VideoFrame};

    struct SurfaceGuard(*mut c_void);

    impl Drop for SurfaceGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn make_bgra_iosurface(width: i32, height: i32, shift: usize) -> SurfaceGuard {
        let bpe: i32 = 4;
        let bpr: i32 = width * bpe;
        let alloc_size: i32 = bpr * height;
        let pixfmt: i32 = K_CV_PIXEL_FORMAT_TYPE_32BGRA as i32;
        unsafe {
            let nums: Vec<SurfaceGuard> = [width, height, bpe, bpr, alloc_size, pixfmt]
                .iter()
                .map(|v| {
                    SurfaceGuard(CFNumberCreate(
                        ptr::null_mut(),
                        CFNumberType::SInt32,
                        v as *const i32 as *const c_void,
                    ))
                })
                .collect();
            let keys = [
                kIOSurfaceWidth as *mut c_void,
                kIOSurfaceHeight as *mut c_void,
                kIOSurfaceBytesPerElement as *mut c_void,
                kIOSurfaceBytesPerRow as *mut c_void,
                kIOSurfaceAllocSize as *mut c_void,
                kIOSurfacePixelFormat as *mut c_void,
            ];
            let vals: Vec<*mut c_void> = nums.iter().map(|g| g.0).collect();
            let dict = CFDictionaryCreate(
                ptr::null_mut(),
                keys.as_ptr(),
                vals.as_ptr(),
                keys.len() as i64,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            );
            let _dict_guard = SurfaceGuard(dict);
            let surface = IOSurfaceCreate(dict);
            assert!(!surface.is_null(), "IOSurfaceCreate failed");
            IOSurfaceLock(surface, 0, ptr::null_mut());
            let base = IOSurfaceGetBaseAddress(surface) as *mut u8;
            let buf = slice::from_raw_parts_mut(base, alloc_size as usize);
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let i = (y * width as usize + x) * 4;
                    buf[i] = ((x + shift) & 0xFF) as u8;
                    buf[i + 1] = ((y + shift) & 0xFF) as u8;
                    buf[i + 2] = ((x + y + shift) & 0xFF) as u8;
                    buf[i + 3] = 255;
                }
            }
            IOSurfaceUnlock(surface, 0, ptr::null_mut());
            SurfaceGuard(surface)
        }
    }

    fn extract_frames(vf: &VideoFrame, codec: CodecFormat) -> &[EncodedVideoFrame] {
        match (codec, vf.union.as_ref()) {
            (CodecFormat::H264, Some(video_frame::Union::H264s(f))) => &f.frames,
            (CodecFormat::H265, Some(video_frame::Union::H265s(f))) => &f.frames,
            _ => panic!("unexpected video frame variant for {:?}", codec),
        }
    }

    fn has_nal_type(data: &[u8], codec: CodecFormat, expected: u8) -> bool {
        data.windows(5).any(|w| {
            w[0..4] == ANNEX_B_START_CODE
                && match codec {
                    CodecFormat::H264 => (w[4] & 0x1F) == expected,
                    CodecFormat::H265 => ((w[4] >> 1) & 0x3F) == expected,
                    _ => false,
                }
        })
    }

    #[test]
    fn iosurface_zero_copy_h264_and_hevc_realtime_encode() {
        let surface1 = make_bgra_iosurface(1280, 720, 0);
        let surface2 = make_bgra_iosurface(1280, 720, 17);
        for codec in [CodecFormat::H264, CodecFormat::H265] {
            let mut enc = VtEncoder::new(
                EncoderCfg::VT(VtEncoderConfig {
                    width: 1280,
                    height: 720,
                    quality: 1.0,
                    codec,
                    keyframe_interval: None,
                }),
                false,
            )
            .expect("VtEncoder::new should succeed on macOS");
            assert!(enc.latency_free());
            assert!(enc.use_iosurface());
            assert!(enc.support_changing_quality());

            let vf1 = enc
                .encode_to_message(EncodeInput::Iosurface(surface1.0), 0)
                .expect("frame 1 encode");
            let f1 = extract_frames(&vf1, codec);
            assert_eq!(f1.len(), 1);
            assert!(f1[0].key, "{:?} frame 1 must be a keyframe", codec);
            assert!(f1[0].data.starts_with(&ANNEX_B_START_CODE));
            if codec == CodecFormat::H264 {
                assert!(has_nal_type(&f1[0].data, codec, 7), "missing H.264 SPS");
                assert!(has_nal_type(&f1[0].data, codec, 8), "missing H.264 PPS");
            } else {
                assert!(has_nal_type(&f1[0].data, codec, 32), "missing HEVC VPS");
                assert!(has_nal_type(&f1[0].data, codec, 33), "missing HEVC SPS");
                assert!(has_nal_type(&f1[0].data, codec, 34), "missing HEVC PPS");
            }

            let vf2 = enc
                .encode_to_message(EncodeInput::Iosurface(surface2.0), 33)
                .expect("frame 2 encode");
            let f2 = extract_frames(&vf2, codec);
            assert_eq!(f2.len(), 1);
            assert!(!f2[0].key, "{:?} frame 2 should be a delta frame", codec);

            assert!(enc.request_key_frame());
            let vf3 = enc
                .encode_to_message(EncodeInput::Repeat, 66)
                .expect("forced keyframe repeat encode");
            let f3 = extract_frames(&vf3, codec);
            assert_eq!(f3.len(), 1);
            assert!(f3[0].key, "{:?} forced keyframe must be a keyframe", codec);

            let br_before = enc.bitrate();
            enc.set_quality(1.5).expect("live set_quality");
            assert!(enc.bitrate() > br_before);
            let vf4 = enc
                .encode_to_message(EncodeInput::Iosurface(surface1.0), 100)
                .expect("post-bitrate-change encode");
            assert_eq!(extract_frames(&vf4, codec).len(), 1);
        }
    }
}
