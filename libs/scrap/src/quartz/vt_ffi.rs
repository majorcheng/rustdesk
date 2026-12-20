#![allow(dead_code, non_upper_case_globals)]

use std::ptr;

use hbb_common::{
    bail,
    libc::{c_char, c_void, dlsym, RTLD_DEFAULT},
    ResultType,
};

use super::ffi::{
    cfbool, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks, CFAllocatorRef,
    CFArrayRef, CFDictionaryCreate, CFDictionaryRef, CFNumberCreate, CFNumberType, CFRelease,
    CFStringRef, IOSurfaceRef,
};

pub type OSStatus = i32;
pub type CVReturn = i32;
pub type CMVideoCodecType = u32;
pub type VTCompressionSessionRef = *mut c_void;
pub type CVPixelBufferRef = *mut c_void;
pub type CMSampleBufferRef = *mut c_void;
pub type CMFormatDescriptionRef = *mut c_void;
pub type CMBlockBufferRef = *mut c_void;
pub type VTEncodeInfoFlags = u32;

pub const K_CM_VIDEO_CODEC_TYPE_H264: CMVideoCodecType = 0x6176_6331; // 'avc1'
pub const K_CM_VIDEO_CODEC_TYPE_HEVC: CMVideoCodecType = 0x6876_6331; // 'hvc1'
pub const K_CV_PIXEL_FORMAT_TYPE_32BGRA: u32 = 0x4247_5241; // 'BGRA'
const K_CM_TIME_FLAGS_VALID: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CMTime {
    pub value: i64,
    pub timescale: i32,
    pub flags: u32,
    pub epoch: i64,
}

impl CMTime {
    pub fn from_millis(ms: i64) -> Self {
        Self {
            value: ms,
            timescale: 1000,
            flags: K_CM_TIME_FLAGS_VALID,
            epoch: 0,
        }
    }

    pub fn invalid() -> Self {
        Self {
            value: 0,
            timescale: 0,
            flags: 0,
            epoch: 0,
        }
    }
}

#[repr(C)]
pub struct CFArrayCallBacks {
    version: isize,
    retain: *const c_void,
    release: *const c_void,
    copy_description: *const c_void,
    equal: *const c_void,
}

pub type VTCompressionOutputCallback = extern "C" fn(
    output_callback_ref_con: *mut c_void,
    source_frame_ref_con: *mut c_void,
    status: OSStatus,
    info_flags: VTEncodeInfoFlags,
    sample_buffer: CMSampleBufferRef,
);

/// Look up an optional `CFStringRef` symbol introduced on newer macOS releases (e.g. 11.3+)
/// without adding a hard link-time dependency above `osx_minimum_system_version = "10.14"`.
pub unsafe fn optional_cfstring_symbol(nul_terminated_name: &[u8]) -> Option<CFStringRef> {
    let sym = dlsym(RTLD_DEFAULT, nul_terminated_name.as_ptr() as *const c_char);
    if sym.is_null() {
        return None;
    }
    let val = *(sym as *const CFStringRef);
    if val.is_null() {
        None
    } else {
        Some(val)
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub static kCFTypeArrayCallBacks: CFArrayCallBacks;

    pub fn CFArrayCreate(
        allocator: CFAllocatorRef,
        values: *const *const c_void,
        num_values: isize,
        callbacks: *const CFArrayCallBacks,
    ) -> CFArrayRef;

    pub fn CFDictionaryGetValue(dict: CFDictionaryRef, key: *const c_void) -> *const c_void;

    pub fn CFBooleanGetValue(boolean: *const c_void) -> u8;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    pub fn CVPixelBufferCreateWithIOSurface(
        allocator: CFAllocatorRef,
        surface: IOSurfaceRef,
        pixel_buffer_attributes: CFDictionaryRef,
        pixel_buffer_out: *mut CVPixelBufferRef,
    ) -> CVReturn;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    pub static kCMSampleAttachmentKey_NotSync: CFStringRef;

    pub fn CMSampleBufferDataIsReady(sbuf: CMSampleBufferRef) -> u8;

    pub fn CMSampleBufferGetSampleAttachmentsArray(
        sbuf: CMSampleBufferRef,
        create_if_necessary: u8,
    ) -> CFArrayRef;

    pub fn CMSampleBufferGetFormatDescription(sbuf: CMSampleBufferRef) -> CMFormatDescriptionRef;

    pub fn CMSampleBufferGetDataBuffer(sbuf: CMSampleBufferRef) -> CMBlockBufferRef;

    pub fn CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
        video_desc: CMFormatDescriptionRef,
        parameter_set_index: usize,
        parameter_set_pointer_out: *mut *const u8,
        parameter_set_size_out: *mut usize,
        parameter_set_count_out: *mut usize,
        nal_unit_header_length_out: *mut i32,
    ) -> OSStatus;

    pub fn CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
        video_desc: CMFormatDescriptionRef,
        parameter_set_index: usize,
        parameter_set_pointer_out: *mut *const u8,
        parameter_set_size_out: *mut usize,
        parameter_set_count_out: *mut usize,
        nal_unit_header_length_out: *mut i32,
    ) -> OSStatus;

    pub fn CMBlockBufferGetDataLength(the_buffer: CMBlockBufferRef) -> usize;

    pub fn CMBlockBufferCopyDataBytes(
        the_source_buffer: CMBlockBufferRef,
        offset_to_data: usize,
        data_length: usize,
        destination: *mut c_void,
    ) -> OSStatus;
}

#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {
    pub static kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder: CFStringRef;
    pub static kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder: CFStringRef;
    pub static kVTCompressionPropertyKey_RealTime: CFStringRef;
    pub static kVTCompressionPropertyKey_AllowFrameReordering: CFStringRef;
    pub static kVTCompressionPropertyKey_MaxFrameDelayCount: CFStringRef;
    pub static kVTCompressionPropertyKey_MaxKeyFrameInterval: CFStringRef;
    pub static kVTCompressionPropertyKey_ExpectedFrameRate: CFStringRef;
    pub static kVTCompressionPropertyKey_AverageBitRate: CFStringRef;
    pub static kVTCompressionPropertyKey_DataRateLimits: CFStringRef;
    pub static kVTCompressionPropertyKey_ProfileLevel: CFStringRef;
    pub static kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder: CFStringRef;
    pub static kVTEncodeFrameOptionKey_ForceKeyFrame: CFStringRef;

    pub fn VTCompressionSessionCreate(
        allocator: CFAllocatorRef,
        width: i32,
        height: i32,
        codec_type: CMVideoCodecType,
        encoder_specification: CFDictionaryRef,
        source_image_buffer_attributes: CFDictionaryRef,
        compressed_data_allocator: CFAllocatorRef,
        output_callback: Option<VTCompressionOutputCallback>,
        output_callback_ref_con: *mut c_void,
        compression_session_out: *mut VTCompressionSessionRef,
    ) -> OSStatus;

    pub fn VTSessionSetProperty(
        session: VTCompressionSessionRef,
        property_key: CFStringRef,
        property_value: *const c_void,
    ) -> OSStatus;

    pub fn VTSessionCopyProperty(
        session: VTCompressionSessionRef,
        property_key: CFStringRef,
        allocator: CFAllocatorRef,
        property_value_out: *mut *mut c_void,
    ) -> OSStatus;

    pub fn VTCompressionSessionPrepareToEncodeFrames(session: VTCompressionSessionRef) -> OSStatus;

    pub fn VTCompressionSessionEncodeFrame(
        session: VTCompressionSessionRef,
        image_buffer: CVPixelBufferRef,
        presentation_time_stamp: CMTime,
        duration: CMTime,
        frame_properties: CFDictionaryRef,
        source_frame_ref_con: *mut c_void,
        info_flags_out: *mut VTEncodeInfoFlags,
    ) -> OSStatus;

    pub fn VTCompressionSessionCompleteFrames(
        session: VTCompressionSessionRef,
        complete_until_presentation_time_stamp: CMTime,
    ) -> OSStatus;

    pub fn VTCompressionSessionInvalidate(session: VTCompressionSessionRef);
}

#[link(name = "IOSurface", kind = "framework")]
extern "C" {
    pub static kIOSurfaceWidth: CFStringRef;
    pub static kIOSurfaceHeight: CFStringRef;
    pub static kIOSurfaceBytesPerElement: CFStringRef;
    pub static kIOSurfaceBytesPerRow: CFStringRef;
    pub static kIOSurfaceAllocSize: CFStringRef;
    pub static kIOSurfacePixelFormat: CFStringRef;

    pub fn IOSurfaceCreate(properties: CFDictionaryRef) -> IOSurfaceRef;
}

pub struct CfGuard(pub *mut c_void);

impl Drop for CfGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

pub unsafe fn build_force_keyframe_dict() -> *mut c_void {
    let keys = [kVTEncodeFrameOptionKey_ForceKeyFrame as *mut c_void];
    let vals = [cfbool(true)];
    CFDictionaryCreate(
        ptr::null_mut(),
        keys.as_ptr(),
        vals.as_ptr(),
        1,
        &kCFTypeDictionaryKeyCallBacks,
        &kCFTypeDictionaryValueCallBacks,
    )
}

pub unsafe fn set_cf_bool_prop(
    session: VTCompressionSessionRef,
    key: CFStringRef,
    val: bool,
) -> ResultType<()> {
    let st = VTSessionSetProperty(session, key, cfbool(val) as *const c_void);
    if st != 0 {
        bail!("VTSessionSetProperty(bool) failed: {}", st);
    }
    Ok(())
}

pub unsafe fn set_cf_i32_prop(
    session: VTCompressionSessionRef,
    key: CFStringRef,
    val: i32,
) -> ResultType<()> {
    let num = CFNumberCreate(
        ptr::null_mut(),
        CFNumberType::SInt32,
        &val as *const i32 as *const c_void,
    );
    let _g = CfGuard(num);
    let st = VTSessionSetProperty(session, key, num as *const c_void);
    if st != 0 {
        bail!("VTSessionSetProperty(i32) failed: {}", st);
    }
    Ok(())
}

pub unsafe fn set_cf_i64_prop(
    session: VTCompressionSessionRef,
    key: CFStringRef,
    val: i64,
) -> ResultType<()> {
    let num = CFNumberCreate(
        ptr::null_mut(),
        CFNumberType::SInt64,
        &val as *const i64 as *const c_void,
    );
    let _g = CfGuard(num);
    let st = VTSessionSetProperty(session, key, num as *const c_void);
    if st != 0 {
        bail!("VTSessionSetProperty(i64) failed: {}", st);
    }
    Ok(())
}
