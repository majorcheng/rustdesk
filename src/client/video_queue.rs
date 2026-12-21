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
        if media_gap == 0 && state.last_seq > 0 && seq > state.last_seq + 1 && !is_key {
            state.pending_reliable.insert(seq, (vf, now));
            state.expire_pending_locked(now, &mut outcome);
            return outcome;
        }
        let gap_before = media_gap > 0 || (state.last_seq > 0 && seq > state.last_seq + 1);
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
            let oldest_arrival = self.pending_reliable.values().map(|(_, t)| *t).min();
            let timed_out = oldest_arrival.map_or(false, |t| {
                now.saturating_duration_since(t) >= RELIABLE_GAP_WAIT
            });
            let too_many = self.pending_reliable.len() > MAX_PENDING_RELIABLE;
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
mod tests {
    use super::*;

    fn make_frame(seq: u64) -> VideoFrame {
        VideoFrame {
            display: 0,
            seq,
            ..Default::default()
        }
    }

    #[test]
    fn datagram_delta_arriving_before_reliable_keyframe_is_reordered_cleanly() {
        let fifo = VideoFifo::new();
        let t0 = Instant::now();

        assert_eq!(
            fifo.push_frame(make_frame(99), false, 0, t0).ready_pushed,
            1
        );
        let _ = fifo.pop_entry();

        // Delta 101 and 102 arrive over datagram while keyframe 100 is still on reliable stream.
        assert_eq!(
            fifo.push_frame(make_frame(101), false, 0, t0 + Duration::from_millis(2))
                .ready_pushed,
            0
        );
        assert_eq!(
            fifo.push_frame(make_frame(102), false, 0, t0 + Duration::from_millis(4))
                .ready_pushed,
            0
        );
        assert!(fifo.has_pending_reliable());

        // Reliable keyframe 100 arrives 15 ms later -> flushes [100, 101, 102] in exact order.
        let outcome = fifo.push_frame(make_frame(100), true, 0, t0 + Duration::from_millis(15));
        assert_eq!(outcome.ready_pushed, 3);
        assert!(!fifo.has_pending_reliable());

        let mut seqs = Vec::new();
        while let Some(FifoEntry::Frame {
            vf,
            is_key,
            gap_before,
        }) = fifo.pop_entry()
        {
            seqs.push((vf.seq, is_key, gap_before));
        }
        assert_eq!(
            seqs,
            vec![(100, true, false), (101, false, false), (102, false, false)]
        );
    }

    #[test]
    fn stale_old_gop_datagram_arriving_after_keyframe_is_dropped() {
        let fifo = VideoFifo::new();
        let t0 = Instant::now();

        assert_eq!(
            fifo.push_frame(make_frame(100), true, 0, t0).ready_pushed,
            1
        );
        let _ = fifo.pop_entry();

        // Stale frame 99 from previous GOP arrives late on datagram channel.
        assert_eq!(
            fifo.push_frame(make_frame(99), false, 0, t0 + Duration::from_millis(5))
                .ready_pushed,
            0
        );
        assert!(!fifo.has_entries());
    }

    #[test]
    fn fifo_discard_marker_does_not_drop_frames_after_next_keyframe() {
        let fifo = VideoFifo::new();
        let mut gate = KeyGate::default();
        let t0 = Instant::now();

        fifo.push_frame(make_frame(10), false, 0, t0);
        fifo.push_discard();
        fifo.push_frame(make_frame(11), false, 0, t0);
        fifo.push_frame(make_frame(12), true, 0, t0);
        fifo.push_frame(make_frame(13), false, 0, t0);

        let mut decoded = Vec::new();
        while let Some(entry) = fifo.pop_entry() {
            match entry {
                FifoEntry::DiscardPending => gate.on_discard(t0),
                FifoEntry::Frame {
                    vf,
                    is_key,
                    gap_before,
                } => {
                    if gate.on_frame(is_key, gap_before, t0) == GateAction::Decode {
                        decoded.push(vf.seq);
                    }
                }
            }
        }
        // Frame 10 ahead of discard decodes, frame 11 is discarded, key 12 and delta 13 decode.
        assert_eq!(decoded, vec![10, 12, 13]);
    }

    #[test]
    fn key_gate_1500ms_fallback_unblocks_stream() {
        let mut gate = KeyGate::default();
        let t0 = Instant::now();

        assert_eq!(
            gate.on_frame(false, true, t0),
            GateAction::Discard {
                request_key_frame: true
            }
        );
        assert_eq!(
            gate.on_frame(false, false, t0 + Duration::from_millis(500)),
            GateAction::Discard {
                request_key_frame: false
            }
        );
        assert_eq!(
            gate.on_frame(false, false, t0 + Duration::from_millis(1000)),
            GateAction::Discard {
                request_key_frame: true
            }
        );
        assert_eq!(
            gate.on_frame(false, false, t0 + KEY_GATE_FALLBACK),
            GateAction::Decode
        );
        assert!(!gate.is_waiting());
    }

    #[test]
    fn batch_drainer_respects_8_frame_cap_and_marks_only_final_frame_for_presentation() {
        let fifo = VideoFifo::new();
        let t0 = Instant::now();
        for seq in 1..=10 {
            fifo.push_frame(make_frame(seq), seq == 1, 0, t0);
        }
        let mut decoded = Vec::new();
        let mut presented = Vec::new();
        while decoded.len() < BATCH_MAX_FRAMES {
            let Some(FifoEntry::Frame { vf, .. }) = fifo.pop_entry() else {
                break;
            };
            let skip = should_skip_intermediate_present(
                decoded.len(),
                Duration::from_millis(1),
                false,
                fifo.peek_next_is_contiguous_frame(),
            );
            decoded.push(vf.seq);
            if !skip {
                presented.push(vf.seq);
                break;
            }
        }
        assert_eq!(decoded, vec![1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(presented, vec![8]);
        assert!(fifo.has_entries());
    }

    #[test]
    fn multiple_non_adjacent_gaps_expire_by_arrival_time() {
        let fifo = VideoFifo::new();
        let t0 = Instant::now();
        let ms = Duration::from_millis;

        assert_eq!(fifo.push_frame(make_frame(9), false, 0, t0).ready_pushed, 1);
        let _ = fifo.pop_entry();

        // Two simultaneous gaps (missing 10 and 13) expire in one RELIABLE_GAP_WAIT window.
        assert_eq!(fifo.push_frame(make_frame(11), false, 0, t0 + ms(2)).ready_pushed, 0);
        assert_eq!(fifo.push_frame(make_frame(12), false, 0, t0 + ms(4)).ready_pushed, 0);
        assert_eq!(fifo.push_frame(make_frame(14), false, 0, t0 + ms(6)).ready_pushed, 0);
        assert_eq!(fifo.expire_pending(t0 + ms(127)).ready_pushed, 3);
        assert!(!fifo.has_pending_reliable());

        let mut popped = Vec::new();
        while let Some(FifoEntry::Frame { vf, gap_before, .. }) = fifo.pop_entry() {
            popped.push((vf.seq, gap_before));
        }
        assert_eq!(popped, vec![(11, true), (12, false), (14, true)]);

        // A later second gap keeps its own arrival timestamp instead of resetting to now.
        assert_eq!(fifo.push_frame(make_frame(16), false, 0, t0 + ms(200)).ready_pushed, 0);
        assert_eq!(fifo.push_frame(make_frame(18), false, 0, t0 + ms(280)).ready_pushed, 0);
        assert_eq!(fifo.expire_pending(t0 + ms(325)).ready_pushed, 1);
        assert!(fifo.has_pending_reliable());
        assert!(matches!(
            fifo.pop_entry(),
            Some(FifoEntry::Frame { vf, gap_before: true, .. }) if vf.seq == 16
        ));
        assert_eq!(fifo.expire_pending(t0 + ms(400)).ready_pushed, 1);
        assert!(!fifo.has_pending_reliable());
        assert!(matches!(
            fifo.pop_entry(),
            Some(FifoEntry::Frame { vf, gap_before: true, .. }) if vf.seq == 18
        ));
    }
}
