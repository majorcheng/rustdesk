use base::message_proto::VideoFrame;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
    time::{Duration, Instant},
};

/// Maximum frames decoded in a single catch-up burst before presenting the newest frame.
pub const BATCH_MAX_FRAMES: usize = 8;
/// Elapsed wall-clock budget for decoding intermediate catch-up frames in one burst.
pub const BATCH_BUDGET: Duration = Duration::from_millis(4);
/// Bounded capacity of the per-display FIFO queue between `io_loop` and the decoder thread.
const MAX_FIFO_FRAMES: usize = 32;
/// Bounded wait for an in-flight reliable-stream keyframe when datagram deltas arrive ahead of it.
pub const RELIABLE_GAP_WAIT: Duration = Duration::from_millis(120);
/// Maximum out-of-order datagram delta frames held while waiting for an in-flight reliable frame.
const MAX_PENDING_RELIABLE: usize = 16;
/// Minimum interval between consecutive key-frame requests while the decoder gate is closed.
pub const KEY_FRAME_RETRY: Duration = Duration::from_secs(1);
/// Maximum time the key-frame gate may blank playback before allowing decode to resume.
pub const KEY_GATE_FALLBACK: Duration = Duration::from_millis(1500);

#[derive(Debug)]
pub enum FifoEntry {
    Frame {
        vf: VideoFrame,
        is_key: bool,
        gap_before: bool,
    },
    DiscardPending,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PushOutcome {
    pub ready_pushed: usize,
    pub overflowed: bool,
}

#[derive(Default)]
struct VideoFifoState {
    fifo: VecDeque<FifoEntry>,
    last_seq: u64,
    pending_reliable: BTreeMap<u64, (VideoFrame, Instant)>,
}

/// Unified per-display FIFO queue aligning reliable-stream keyframes and QUIC datagram deltas.
#[derive(Default)]
pub struct VideoFifo {
    state: Mutex<VideoFifoState>,
}

impl VideoFifo {
    pub fn new() -> Self {
        Self::default()
    }

    /// Push a received video frame into the per-display FIFO, aligning cross-channel sequence
    /// numbers when `vf.seq > 0` (new sender) and passing through directly when `vf.seq == 0`.
    pub fn push_frame(
        &self,
        vf: VideoFrame,
        is_key: bool,
        media_gap: u64,
        now: Instant,
    ) -> PushOutcome {
        let Ok(mut state) = self.state.lock() else {
            return PushOutcome::default();
        };
        let mut outcome = PushOutcome::default();
        if vf.seq == 0 {
            state.push_ready(vf, is_key, media_gap > 0, &mut outcome);
            return outcome;
        }
        let seq = vf.seq;
        if state.last_seq > 0 && seq <= state.last_seq {
            // Stale datagram from a previous GOP arriving after a newer reliable keyframe.
            return outcome;
        }
        if !is_key && seq > state.last_seq + 1 && (media_gap == 0 || state.last_seq == 0) {
            state.pending_reliable.insert(seq, (vf, now));
            if state.last_seq == 0 && state.pending_reliable.len() >= MAX_FIFO_FRAMES {
                state.pending_reliable.pop_last();
            }
            state.expire_pending_locked(now, &mut outcome);
            return outcome;
        }
        let gap_before = media_gap > 0 || (!is_key && seq > state.last_seq + 1);
        state.last_seq = seq;
        state.pending_reliable.retain(|&s, _| s > seq);
        state.push_ready(vf, is_key, gap_before, &mut outcome);
        state.drain_pending_contiguous(&mut outcome);
        state.expire_pending_locked(now, &mut outcome);
        outcome
    }

    /// Expire any held delta frames whose preceding reliable frame did not arrive in time.
    pub fn expire_pending(&self, now: Instant) -> PushOutcome {
        let Ok(mut state) = self.state.lock() else {
            return PushOutcome::default();
        };
        let mut outcome = PushOutcome::default();
        state.expire_pending_locked(now, &mut outcome);
        outcome
    }

    /// Insert an in-order discard barrier (e.g. on UI `RefreshVideo` / `RequestKeyFrame`)
    /// so frames already queued ahead or arriving after the next keyframe never race.
    pub fn push_discard(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.fifo.push_back(FifoEntry::DiscardPending);
        }
    }

    pub fn pop_entry(&self) -> Option<FifoEntry> {
        self.state.lock().ok()?.fifo.pop_front()
    }

    pub fn has_entries(&self) -> bool {
        self.state.lock().map_or(false, |s| !s.fifo.is_empty())
    }

    pub fn len(&self) -> usize {
        self.state.lock().map_or(0, |s| s.fifo.len())
    }

    pub fn capacity(&self) -> usize {
        MAX_FIFO_FRAMES
    }

    pub fn has_pending_reliable(&self) -> bool {
        self.state
            .lock()
            .map_or(false, |s| !s.pending_reliable.is_empty())
    }

    /// Whether the next entry in the FIFO is a contiguous decodable frame, so the current
    /// frame can safely skip CPU RGB conversion and UI presentation during batch catch-up.
    pub fn peek_next_is_contiguous_frame(&self) -> bool {
        self.state.lock().map_or(false, |s| {
            matches!(
                s.fifo.front(),
                Some(FifoEntry::Frame {
                    gap_before: false,
                    ..
                })
            )
        })
    }
}

impl VideoFifoState {
    fn push_ready(
        &mut self,
        vf: VideoFrame,
        is_key: bool,
        gap_before: bool,
        outcome: &mut PushOutcome,
    ) {
        if self.fifo.len() >= MAX_FIFO_FRAMES {
            // Preserve the newest frames; drop the oldest entry and mark the next frame
            // discontinuous so the decoder requests a clean keyframe rather than corrupting.
            self.fifo.pop_front();
            if let Some(FifoEntry::Frame {
                gap_before: next_gap,
                is_key: next_key,
                ..
            }) = self.fifo.front_mut()
            {
                if !*next_key {
                    *next_gap = true;
                }
            }
            outcome.overflowed = true;
        }
        self.fifo.push_back(FifoEntry::Frame {
            vf,
            is_key,
            gap_before,
        });
        outcome.ready_pushed += 1;
    }

    fn drain_pending_contiguous(&mut self, outcome: &mut PushOutcome) {
        while let Some((vf, _)) = self.pending_reliable.remove(&(self.last_seq + 1)) {
            self.last_seq += 1;
            self.push_ready(vf, false, false, outcome);
        }
    }

    fn expire_pending_locked(&mut self, now: Instant, outcome: &mut PushOutcome) {
        while let Some(&first_seq) = self.pending_reliable.keys().next() {
            let wait_limit = if self.last_seq == 0 { KEY_GATE_FALLBACK } else { RELIABLE_GAP_WAIT };
            let oldest_arrival = self.pending_reliable.values().map(|(_, t)| *t).min();
            let timed_out = oldest_arrival.map_or(false, |t| {
                now.saturating_duration_since(t) >= wait_limit
            });
            let too_many =
                self.last_seq > 0 && self.pending_reliable.len() > MAX_PENDING_RELIABLE;
            if !timed_out && !too_many {
                break;
            }
            let Some((vf, _)) = self.pending_reliable.remove(&first_seq) else {
                break;
            };
            self.last_seq = first_seq;
            self.push_ready(vf, false, true, outcome);
            self.drain_pending_contiguous(outcome);
        }
    }
}

/// Decoder-thread key-frame gate with 1.5 s fallback timeout.
#[derive(Default)]
pub struct KeyGate {
    waiting_for_key: bool,
    waiting_since: Option<Instant>,
    last_request: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateAction {
    Decode,
    Discard { request_key_frame: bool },
}

impl KeyGate {
    pub fn on_discard(&mut self, now: Instant) {
        self.waiting_for_key = true;
        self.waiting_since.get_or_insert(now);
    }

    pub fn on_frame(&mut self, is_key: bool, gap_before: bool, now: Instant) -> GateAction {
        if is_key {
            self.waiting_for_key = false;
            self.waiting_since = None;
            self.last_request = None;
            return GateAction::Decode;
        }
        if gap_before {
            self.waiting_for_key = true;
            self.waiting_since.get_or_insert(now);
        }
        if !self.waiting_for_key {
            return GateAction::Decode;
        }
        if self.waiting_since.map_or(false, |since| {
            now.saturating_duration_since(since) >= KEY_GATE_FALLBACK
        }) {
            self.waiting_for_key = false;
            self.waiting_since = None;
            return GateAction::Decode;
        }
        let due = self.last_request.map_or(true, |t| {
            now.saturating_duration_since(t) >= KEY_FRAME_RETRY
        });
        if due {
            self.last_request = Some(now);
        }
        GateAction::Discard {
            request_key_frame: due,
        }
    }

    pub fn on_decode_error(&mut self, now: Instant) -> bool {
        let due = self.last_request.map_or(true, |t| {
            now.saturating_duration_since(t) >= KEY_FRAME_RETRY
        });
        if due {
            self.last_request = Some(now);
        }
        due
    }

    pub fn is_waiting(&self) -> bool {
        self.waiting_for_key
    }
}

/// Decide whether the current frame in a batch may skip RGB conversion and UI upload because
/// another contiguous frame will be decoded immediately after it in the same burst.
pub fn should_skip_intermediate_present(
    decoded_so_far: usize,
    elapsed: Duration,
    recording: bool,
    next_is_contiguous: bool,
) -> bool {
    !recording
        && next_is_contiguous
        && decoded_so_far + 1 < BATCH_MAX_FRAMES
        && elapsed < BATCH_BUDGET
}

#[cfg(test)]
#[path = "video_queue_tests.rs"]
mod tests;
