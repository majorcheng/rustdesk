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

    assert_eq!(fifo.push_frame(make_frame(99), true, 0, t0).ready_pushed, 1);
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

    fifo.push_frame(make_frame(10), true, 0, t0);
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

    assert_eq!(fifo.push_frame(make_frame(9), true, 0, t0).ready_pushed, 1);
    let _ = fifo.pop_entry();

    // Two simultaneous gaps (missing 10 and 13) expire in one RELIABLE_GAP_WAIT window.
    assert_eq!(
        fifo.push_frame(make_frame(11), false, 0, t0 + ms(2))
            .ready_pushed,
        0
    );
    assert_eq!(
        fifo.push_frame(make_frame(12), false, 0, t0 + ms(4))
            .ready_pushed,
        0
    );
    assert_eq!(
        fifo.push_frame(make_frame(14), false, 0, t0 + ms(6))
            .ready_pushed,
        0
    );
    assert_eq!(fifo.expire_pending(t0 + ms(127)).ready_pushed, 3);
    assert!(!fifo.has_pending_reliable());

    let mut popped = Vec::new();
    while let Some(FifoEntry::Frame { vf, gap_before, .. }) = fifo.pop_entry() {
        popped.push((vf.seq, gap_before));
    }
    assert_eq!(popped, vec![(11, true), (12, false), (14, true)]);

    // A later second gap keeps its own arrival timestamp instead of resetting to now.
    assert_eq!(
        fifo.push_frame(make_frame(16), false, 0, t0 + ms(200))
            .ready_pushed,
        0
    );
    assert_eq!(
        fifo.push_frame(make_frame(18), false, 0, t0 + ms(280))
            .ready_pushed,
        0
    );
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

#[test]
fn initial_datagram_deltas_arriving_before_seq1_keyframe_are_reordered() {
    let fifo = VideoFifo::new();
    let t0 = Instant::now();
    let ms = Duration::from_millis;

    assert_eq!(fifo.push_frame(make_frame(2), false, 0, t0).ready_pushed, 0);
    assert_eq!(
        fifo.push_frame(make_frame(3), false, 0, t0 + ms(16))
            .ready_pushed,
        0
    );
    assert!(fifo.has_pending_reliable());

    // Stay buffered past steady-state RELIABLE_GAP_WAIT while seq 1 finishes QUIC slow-start.
    assert_eq!(fifo.expire_pending(t0 + ms(200)).ready_pushed, 0);
    assert!(fifo.has_pending_reliable());

    let outcome = fifo.push_frame(make_frame(1), true, 0, t0 + ms(220));
    assert_eq!(outcome.ready_pushed, 3);
    assert!(!outcome.overflowed);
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
        vec![(1, true, false), (2, false, false), (3, false, false)]
    );
}
