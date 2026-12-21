#[path = "encode_slot.rs"]
mod encode_slot;

use self::encode_slot::{EncodeSlot, PendingFrame, WorkItem};
use super::{
    check_qos, handle_one_frame,
    static_refresh::{FrameEncodeResult, StaticRefresh},
    GenericService, VideoFrameController, VideoSource, DISPLAY_CONN_IDS,
    MAX_FRAMES_WITHOUT_KEY_FRAME, OPTION_REFRESH,
};
use crate::server::service::Service;
use hbb_common::{bail, ResultType};
#[cfg(target_os = "macos")]
use scrap::frame_pool::RetainedIosurface;
use scrap::{
    codec::{Encoder, EncoderCfg},
    frame_pool::CapturedFrame,
    record::Recorder,
    CodecFormat, EncodeInput, EncodeYuvFormat,
};
use std::{
    collections::HashSet,
    mem,
    sync::{atomic::Ordering, Arc, Mutex},
    time::{Duration, Instant},
};

const REPEAT_ENCODE_MAX: usize = 10;
const FRAME_WAIT_TIMEOUT: Duration = Duration::from_millis(3_000);
const FRAME_WAIT_SLICE_MS: u64 = 50;

// Real `Encoder` instances produced by `Encoder::new` have no thread-local affinity and are
// owned exclusively by the scoped worker thread until joined before `Capturer` drops.
struct SendEncoder(Encoder);
unsafe impl Send for SendEncoder {}
impl SendEncoder {
    fn into_inner(self) -> Encoder {
        self.0
    }
}

pub(super) struct PipelineHandle<'a> {
    pub(super) slot: &'a EncodeSlot,
    yuvfmt: EncodeYuvFormat,
    #[cfg(target_os = "macos")]
    use_iosurface: bool,
    #[cfg(all(windows, feature = "vram"))]
    pub(super) input_texture: bool,
    #[cfg(all(windows, feature = "vram"))]
    width: usize,
    #[cfg(all(windows, feature = "vram"))]
    height: usize,
    pub(super) latency_free: bool,
}

impl<'a> PipelineHandle<'a> {
    pub(super) fn notify_idle(&self, now: Instant, ms: i64, force_key: bool) -> ResultType<()> {
        self.slot.take_error()?;
        self.slot.push_idle(now, ms, force_key);
        Ok(())
    }

    pub(super) fn submit_captured_frame(
        &self,
        frame: scrap::Frame<'_>,
        now: Instant,
        ms: i64,
        force_key: bool,
        mid_data: &mut Vec<u8>,
    ) -> ResultType<()> {
        self.slot.take_error()?;
        let captured = self.stage_frame(frame, mid_data)?;
        self.slot.push_frame(PendingFrame {
            frame: captured,
            now,
            ms,
            force_key,
        });
        Ok(())
    }

    fn stage_frame(
        &self,
        frame: scrap::Frame<'_>,
        mid_data: &mut Vec<u8>,
    ) -> ResultType<CapturedFrame> {
        #[cfg(target_os = "macos")]
        if self.use_iosurface {
            if let scrap::Frame::PixelBuffer(pb) = &frame {
                if let Some(retained) = pb.iosurface().and_then(RetainedIosurface::retain) {
                    return Ok(CapturedFrame::Iosurface(retained));
                }
            }
        }
        #[cfg(all(windows, feature = "vram"))]
        if self.input_texture {
            if let scrap::Frame::Texture((tex, rotation)) = frame {
                return self
                    .slot
                    .pool
                    .stage_d3d11(tex, rotation, self.width, self.height);
            }
        }
        if matches!(frame, scrap::Frame::Texture(_)) {
            bail!("unexpected texture frame for RAM encoder");
        }
        let mut yuv_buf = self.slot.pool.take_yuv();
        if let Err(e) = frame.to(self.yuvfmt.clone(), &mut yuv_buf, mid_data) {
            self.slot.pool.recycle_yuv(yuv_buf);
            return Err(e);
        }
        Ok(CapturedFrame::Yuv(yuv_buf))
    }
}

pub(super) struct WorkerParams<'a> {
    pub(super) source: VideoSource,
    pub(super) display_idx: usize,
    pub(super) sp: &'a GenericService,
    pub(super) encoder: Encoder,
    pub(super) encoder_cfg: &'a EncoderCfg,
    pub(super) codec_format: CodecFormat,
    pub(super) recorder: Arc<Mutex<Option<Recorder>>>,
    pub(super) quality: f32,
    pub(super) spf: Duration,
    pub(super) client_record: bool,
    pub(super) width: usize,
    pub(super) height: usize,
    #[cfg(all(windows, feature = "vram"))]
    pub(super) d3d_device: scrap::AdapterDevice,
}

struct WorkerState<'a> {
    sp: &'a GenericService,
    slot: &'a EncodeSlot,
    encoder: Encoder,
    frame_controller: VideoFrameController,
    static_refresh: StaticRefresh<'a>,
    recorder: &'a Arc<Mutex<Option<Recorder>>>,
    last_yuv: Vec<u8>,
    quality: f32,
    spf: Duration,
    client_record: bool,
    display_idx: usize,
    width: usize,
    height: usize,
    repeat_encode_counter: usize,
    encode_fail_counter: usize,
    first_frame: bool,
    encoder_warmed_up: bool,
    frames_since_key_frame: u32,
    second_instant: Instant,
    send_counter: usize,
}

impl<'a> WorkerState<'a> {
    fn encode_one(&mut self, input: EncodeInput<'_>, ms: i64) -> ResultType<FrameEncodeResult> {
        self.slot.unfed.store(false, Ordering::Release);
        let res = handle_one_frame(
            self.display_idx,
            self.sp,
            input,
            ms,
            &mut self.encoder,
            self.recorder.clone(),
            &mut self.encode_fail_counter,
            &mut self.first_frame,
            &mut self.encoder_warmed_up,
            self.width,
            self.height,
        );
        self.slot
            .warmed_up
            .store(self.encoder_warmed_up, Ordering::Release);
        res
    }

    fn run(&mut self) -> ResultType<()> {
        while let Some(work) = self.slot.pop_work() {
            check_qos(
                &mut self.encoder,
                &mut self.quality,
                &mut self.spf,
                self.client_record,
                &mut self.send_counter,
                &mut self.second_instant,
                &self.sp.name(),
            )?;
            self.frame_controller.reset();
            match work {
                WorkItem::Frame(item) => self.process_frame(item)?,
                WorkItem::Idle { now, ms, force_key } => self.process_idle(now, ms, force_key)?,
            }
            self.wait_frame_fetched();
        }
        Ok(())
    }

    fn process_frame(&mut self, item: PendingFrame) -> ResultType<()> {
        self.repeat_encode_counter = 0;
        if item.force_key || self.frames_since_key_frame >= MAX_FRAMES_WITHOUT_KEY_FRAME {
            self.frames_since_key_frame = 0;
            if !self.encoder.request_key_frame() {
                self.sp.set_option_bool(OPTION_REFRESH, true);
            }
        } else {
            self.frames_since_key_frame += 1;
        }
        let encode_input = match &item.frame {
            CapturedFrame::Yuv(buf) => EncodeInput::YUV(buf),
            #[cfg(target_os = "macos")]
            CapturedFrame::Iosurface(surface) => EncodeInput::Iosurface(surface.as_ptr()),
            #[cfg(all(windows, feature = "vram"))]
            CapturedFrame::D3d11(tex) => EncodeInput::Texture((tex.as_ptr(), 0)),
            #[cfg(all(windows, feature = "vram"))]
            CapturedFrame::UnsupportedRotation(rot) => {
                EncodeInput::Texture((std::ptr::null_mut(), *rot))
            }
        };
        self.static_refresh.on_frame(&encode_input);
        let result = self.encode_one(encode_input, item.ms);
        match item.frame {
            CapturedFrame::Yuv(mut yuv_buf) => {
                mem::swap(&mut self.last_yuv, &mut yuv_buf);
                self.slot.pool.recycle_yuv(yuv_buf);
            }
            other => self.slot.pool.recycle_frame(other),
        }
        let result = result?;
        self.static_refresh.on_frame_encoded(&result);
        self.frame_controller
            .set_send(item.now, result.send_conn_ids);
        self.send_counter += 1;
        Ok(())
    }

    fn process_idle(&mut self, now: Instant, ms: i64, force_key: bool) -> ResultType<()> {
        if force_key {
            self.frames_since_key_frame = 0;
            if !self.encoder.request_key_frame() {
                self.sp.set_option_bool(OPTION_REFRESH, true);
            } else {
                #[cfg(target_os = "macos")]
                let repeat_iosurface = self.encoder.use_iosurface() && !self.first_frame;
                #[cfg(not(target_os = "macos"))]
                let repeat_iosurface = false;
                if self.last_yuv.is_empty() && !repeat_iosurface {
                    self.sp.set_option_bool(OPTION_REFRESH, true);
                } else {
                    self.encode_cached_repeat(now, ms, true)?;
                }
            }
        }
        if !self.encoder.latency_free()
            && !self.last_yuv.is_empty()
            && self.repeat_encode_counter < REPEAT_ENCODE_MAX
        {
            self.repeat_encode_counter += 1;
            self.encode_cached_repeat(now, ms, false)?;
        }
        self.static_refresh.try_encode(
            &self.last_yuv,
            self.spf,
            self.quality,
            now,
            ms,
            &mut self.encoder,
            &mut self.frame_controller,
        )
    }

    fn encode_cached_repeat(&mut self, now: Instant, ms: i64, key_repeat: bool) -> ResultType<()> {
        let yuv = mem::take(&mut self.last_yuv);
        #[cfg(target_os = "macos")]
        let input = if key_repeat && yuv.is_empty() {
            EncodeInput::Repeat
        } else {
            EncodeInput::YUV(&yuv)
        };
        #[cfg(not(target_os = "macos"))]
        let input = EncodeInput::YUV(&yuv);
        let res = self.encode_one(input, ms);
        self.last_yuv = yuv;
        let result = res?;
        if key_repeat {
            self.static_refresh.on_frame_encoded(&result);
        } else {
            self.static_refresh
                .on_encoded(!result.send_conn_ids.is_empty());
        }
        self.frame_controller.set_send(now, result.send_conn_ids);
        self.send_counter += 1;
        Ok(())
    }

    fn wait_frame_fetched(&mut self) {
        if self.frame_controller.send_conn_ids.is_empty() {
            return;
        }
        let mut fetched_conn_ids = HashSet::new();
        let wait_begin = Instant::now();
        while wait_begin.elapsed() < FRAME_WAIT_TIMEOUT {
            if self.slot.is_closed() || !self.sp.ok() {
                break;
            }
            self.frame_controller
                .try_wait_next(&mut fetched_conn_ids, FRAME_WAIT_SLICE_MS);
            if fetched_conn_ids.len() >= self.frame_controller.send_conn_ids.len() {
                break;
            }
        }
        DISPLAY_CONN_IDS.lock().unwrap().remove(&self.display_idx);
    }
}

pub(super) fn with_encoder_worker<F>(params: WorkerParams<'_>, capture_loop: F) -> ResultType<()>
where
    F: FnOnce(&PipelineHandle<'_>) -> ResultType<()>,
{
    let slot = EncodeSlot::new();
    let handle = PipelineHandle {
        slot: &slot,
        yuvfmt: params.encoder.yuvfmt(),
        #[cfg(target_os = "macos")]
        use_iosurface: params.encoder.use_iosurface(),
        #[cfg(all(windows, feature = "vram"))]
        input_texture: params.encoder.input_texture(),
        #[cfg(all(windows, feature = "vram"))]
        width: params.width,
        #[cfg(all(windows, feature = "vram"))]
        height: params.height,
        latency_free: params.encoder.latency_free(),
    };
    #[cfg(all(windows, feature = "vram"))]
    if handle.input_texture {
        slot.pool.init_d3d11(params.d3d_device)?;
    }

    let (sp, display_idx, width, height) =
        (params.sp, params.display_idx, params.width, params.height);
    let (quality, spf, client_record) = (params.quality, params.spf, params.client_record);
    let (send_encoder, recorder) = (SendEncoder(params.encoder), params.recorder);
    let static_refresh = StaticRefresh::new(
        params.source,
        params.codec_format,
        params.encoder_cfg,
        sp,
        &recorder,
        display_idx,
        width,
        height,
    );

    std::thread::scope(|scope| {
        let (slot_ref, recorder_ref) = (&slot, &recorder);
        let _worker = std::thread::Builder::new()
            .name(format!("encode_pipeline_{}", display_idx))
            .spawn_scoped(scope, move || {
                let mut state = WorkerState {
                    sp,
                    slot: slot_ref,
                    encoder: send_encoder.into_inner(),
                    frame_controller: VideoFrameController::new(display_idx),
                    static_refresh,
                    recorder: recorder_ref,
                    last_yuv: Vec::new(),
                    quality,
                    spf,
                    client_record,
                    display_idx,
                    width,
                    height,
                    repeat_encode_counter: 0,
                    encode_fail_counter: 0,
                    first_frame: true,
                    encoder_warmed_up: false,
                    frames_since_key_frame: 0,
                    second_instant: Instant::now(),
                    send_counter: 0,
                };
                if let Err(err) = state.run() {
                    slot_ref.close_with_error(Some(err));
                }
            })?;
        let capture_res = capture_loop(&handle);
        slot.close_with_error(None);
        capture_res
    })?;
    slot.take_error()
}
