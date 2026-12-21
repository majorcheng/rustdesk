use std::{ffi::c_void, mem, ptr};

use base::message_proto::{video_frame, EncodedVideoFrames, VideoFrame};
use hwcodec::{
    common::{DataFormat, Driver},
    vram::FeatureContext,
};
use winapi::{
    shared::{
        dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, DXGI_ADAPTER_DESC1},
        dxgiformat::DXGI_FORMAT_B8G8R8A8_UNORM,
        dxgitype::DXGI_SAMPLE_DESC,
        winerror::{DXGI_ERROR_NOT_FOUND, SUCCEEDED},
    },
    um::{
        d3d11::{
            D3D11CreateDevice, ID3D11Device, ID3D11Texture2D, D3D11_BIND_SHADER_RESOURCE,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
            D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
        },
        d3dcommon::D3D_DRIVER_TYPE_UNKNOWN,
        unknwnbase::IUnknown,
    },
    Interface,
};

use super::{
    super::{hevc_i444::HevcI444Decoder, hevc_sps::detect_hevc_frames_i444},
    is_nvenc_i444_available, HevcI444Encoder,
};
use crate::{
    codec::EncoderApi, hwcodec::HwRamEncoderConfig, vram::VRamEncoderConfig, AdapterDevice,
    EncodeInput, ImageFormat, ImageRgb, ImageTexture,
};

struct ComPtr<T>(*mut T);

impl<T> Drop for ComPtr<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                (*(self.0 as *mut IUnknown)).Release();
            }
        }
    }
}

fn unwrap_h265(vf: VideoFrame) -> EncodedVideoFrames {
    match vf.union {
        Some(video_frame::Union::H265s(frames)) => frames,
        other => panic!("expected H265s, got {:?}", other),
    }
}

fn create_nvidia_d3d11_device() -> Option<(ComPtr<ID3D11Device>, i64)> {
    unsafe {
        let mut raw_factory: *mut winapi::ctypes::c_void = ptr::null_mut();
        if !SUCCEEDED(CreateDXGIFactory1(
            &IDXGIFactory1::uuidof(),
            &mut raw_factory,
        )) {
            return None;
        }
        let factory = ComPtr(raw_factory as *mut IDXGIFactory1);
        for idx in 0.. {
            let mut raw_adapter: *mut IDXGIAdapter1 = ptr::null_mut();
            let hr = (*factory.0).EnumAdapters1(idx, &mut raw_adapter);
            if hr == DXGI_ERROR_NOT_FOUND || !SUCCEEDED(hr) || raw_adapter.is_null() {
                break;
            }
            let adapter = ComPtr(raw_adapter);
            let mut desc: DXGI_ADAPTER_DESC1 = mem::zeroed();
            if !SUCCEEDED((*adapter.0).GetDesc1(&mut desc)) || desc.VendorId != 0x10de {
                continue;
            }
            let luid =
                ((desc.AdapterLuid.HighPart as i64) << 32) | (desc.AdapterLuid.LowPart as i64);
            let mut dev: *mut ID3D11Device = ptr::null_mut();
            let hr = D3D11CreateDevice(
                adapter.0 as _,
                D3D_DRIVER_TYPE_UNKNOWN,
                ptr::null_mut(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                ptr::null(),
                0,
                D3D11_SDK_VERSION,
                &mut dev,
                ptr::null_mut(),
                ptr::null_mut(),
            );
            if SUCCEEDED(hr) && !dev.is_null() {
                return Some((ComPtr(dev), luid));
            }
        }
        None
    }
}

fn create_stripe_bgra_texture(
    device: *mut ID3D11Device,
    w: usize,
    h: usize,
) -> ComPtr<ID3D11Texture2D> {
    let mut pixels = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let off = (y * w + x) * 4;
            if x % 2 == 0 {
                // BGRA pure red
                pixels[off] = 0;
                pixels[off + 1] = 0;
                pixels[off + 2] = 255;
                pixels[off + 3] = 255;
            } else {
                // BGRA pure blue
                pixels[off] = 255;
                pixels[off + 1] = 0;
                pixels[off + 2] = 0;
                pixels[off + 3] = 255;
            }
        }
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w as u32,
        Height: h as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr() as *const winapi::ctypes::c_void,
        SysMemPitch: (w * 4) as u32,
        SysMemSlicePitch: 0,
    };
    let mut tex: *mut ID3D11Texture2D = ptr::null_mut();
    let hr = unsafe { (*device).CreateTexture2D(&desc, &init, &mut tex) };
    assert!(
        SUCCEEDED(hr) && !tex.is_null(),
        "CreateTexture2D failed: 0x{:08X}",
        hr as u32
    );
    ComPtr(tex)
}

#[test]
fn nvenc_vram_bgra_444_roundtrip_stripes_repeat_and_forced_idr() {
    if !is_nvenc_i444_available() {
        return;
    }
    let Some((dev, luid)) = create_nvidia_d3d11_device() else {
        return;
    };
    let (w, h) = (256usize, 256usize);
    let cfg = VRamEncoderConfig {
        device: AdapterDevice {
            device: dev.0 as *mut c_void,
            vendor_id: 0x10de,
            luid,
        },
        width: w,
        height: h,
        quality: 1.0,
        feature: FeatureContext {
            driver: Driver::FFMPEG,
            vendor: Driver::NV,
            data_format: DataFormat::H265,
            luid,
        },
        keyframe_interval: None,
    };
    let mut enc = HevcI444Encoder::new_vram(&cfg).expect("create HevcI444Encoder VRAM");
    assert!(enc.encode_to_message(EncodeInput::Repeat, 0).is_err());

    let tex = create_stripe_bgra_texture(dev.0, w, h);
    let h265_0 = unwrap_h265(
        enc.encode_to_message(EncodeInput::Texture((tex.0 as *mut c_void, 0)), 0)
            .expect("encode frame 0"),
    );
    drop(tex);
    assert!(h265_0.frames[0].key, "frame 0 must be keyframe");
    assert_eq!(detect_hevc_frames_i444(&h265_0), Some(true));

    let h265_1 = unwrap_h265(
        enc.encode_to_message(EncodeInput::Repeat, 33)
            .expect("repeat frame 1"),
    );
    assert!(
        !h265_1.frames[0].key,
        "repeat frame 1 should be inter frame"
    );
    assert_eq!(h265_1.frames[0].pts, 33);

    enc.set_fps(60);
    enc.set_quality(0.67).expect("set_quality mid-stream");
    assert!(enc.request_key_frame());
    let h265_2 = unwrap_h265(
        enc.encode_to_message(EncodeInput::Repeat, 66)
            .expect("forced IDR repeat frame 2"),
    );
    assert!(h265_2.frames[0].key, "forced IDR frame 2 must be keyframe");
    assert_eq!(h265_2.frames[0].pts, 66);

    let mut dec = HevcI444Decoder::new(None).expect("create HevcI444Decoder");
    let mut rgb = ImageRgb::new(ImageFormat::ABGR, 1);
    let mut out_tex = ImageTexture::default();
    let mut pb = true;
    assert!(dec
        .decode_frames(&h265_0, &mut rgb, &mut out_tex, &mut pb, true)
        .expect("decode frame 0"));
    let row = 64 * w * 4;
    let even = &rgb.raw[row + 64 * 4..row + 64 * 4 + 4];
    let odd = &rgb.raw[row + 65 * 4..row + 65 * 4 + 4];
    assert!(
        even[0] > 220 && even[2] < 35,
        "even 1px stripe expected Red, got {:?}",
        even
    );
    assert!(
        odd[2] > 220 && odd[0] < 35,
        "odd 1px stripe expected Blue, got {:?}",
        odd
    );
}

#[test]
fn nvenc_ram_yuv444p_roundtrip() {
    if !is_nvenc_i444_available() {
        return;
    }
    let (w, h) = (256usize, 256usize);
    let cfg = HwRamEncoderConfig {
        name: "hevc_nvenc".to_owned(),
        mc_name: None,
        width: w,
        height: h,
        quality: 1.0,
        keyframe_interval: None,
    };
    let mut enc = HevcI444Encoder::new_ram(&cfg).expect("create HevcI444Encoder RAM");
    // BT.601 Studio pure Red (Y=82, U=90, V=240)
    let plane = w * h;
    let mut yuv = Vec::with_capacity(plane * 3);
    yuv.resize(plane, 82);
    yuv.resize(plane * 2, 90);
    yuv.resize(plane * 3, 240);

    let h265 = unwrap_h265(
        enc.encode_to_message(EncodeInput::YUV(&yuv), 0)
            .expect("encode RAM 4:4:4 frame"),
    );
    assert_eq!(detect_hevc_frames_i444(&h265), Some(true));

    let mut dec = HevcI444Decoder::new(None).expect("create HevcI444Decoder");
    let mut rgb = ImageRgb::new(ImageFormat::ABGR, 1);
    let mut out_tex = ImageTexture::default();
    let mut pb = true;
    assert!(dec
        .decode_frames(&h265, &mut rgb, &mut out_tex, &mut pb, true)
        .expect("decode RAM 4:4:4 frame"));
    let px = &rgb.raw[(64 * w + 64) * 4..(64 * w + 64) * 4 + 4];
    assert!(
        px[0] > 220 && px[1] < 35 && px[2] < 35,
        "RAM 4:4:4 expected Red, got {:?}",
        px
    );
}
