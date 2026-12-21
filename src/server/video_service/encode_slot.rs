use hbb_common::{anyhow::Error, ResultType};
use scrap::frame_pool::{CapturedFrame, FramePool};
use std::{
    mem,
    sync::{atomic::AtomicBool, Condvar, Mutex},
    time::Instant,
};

pub(super) struct PendingFrame {
    pub(super) frame: CapturedFrame,
    pub(super) now: Instant,
    pub(super) ms: i64,
    pub(super) force_key: bool,
}

pub(super) enum WorkItem {
    Frame(PendingFrame),
    Idle {
        now: Instant,
        ms: i64,
        force_key: bool,
    },
}

#[derive(Default)]
struct SlotState {
    pending_frame: Option<PendingFrame>,
    idle_tick: Option<(Instant, i64)>,
    pending_key_frame: bool,
    closed: bool,
    worker_error: Option<Error>,
}

pub(in crate::server::video_service) struct EncodeSlot {
    state: Mutex<SlotState>,
    condvar: Condvar,
    pub(super) pool: FramePool,
    pub(in crate::server::video_service) unfed: AtomicBool,
    pub(in crate::server::video_service) warmed_up: AtomicBool,
}

impl EncodeSlot {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(SlotState::default()),
            condvar: Condvar::new(),
            pool: FramePool::default(),
            unfed: AtomicBool::new(true),
            warmed_up: AtomicBool::new(false),
        }
    }

    pub(super) fn push_frame(&self, item: PendingFrame) {
        let evicted = {
            let mut g = self.state.lock().unwrap();
            if g.closed {
                Some(item.frame)
            } else {
                g.idle_tick = None;
                let prev = g.pending_frame.replace(item).map(|old| {
                    g.pending_key_frame |= old.force_key;
                    old.frame
                });
                self.condvar.notify_one();
                prev
            }
        };
        if let Some(frame) = evicted {
            self.pool.recycle_frame(frame);
        }
    }

    pub(super) fn push_idle(&self, now: Instant, ms: i64, force_key: bool) {
        let mut g = self.state.lock().unwrap();
        if g.closed {
            return;
        }
        g.pending_key_frame |= force_key;
        if g.pending_frame.is_none() {
            g.idle_tick = Some((now, ms));
            self.condvar.notify_one();
        }
    }

    pub(in crate::server::video_service) fn record_key_frame(&self) {
        let mut g = self.state.lock().unwrap();
        if !g.closed {
            g.pending_key_frame = true;
        }
    }

    pub(super) fn pop_work(&self) -> Option<WorkItem> {
        let mut g = self.state.lock().unwrap();
        loop {
            if g.closed {
                return None;
            }
            if let Some(mut item) = g.pending_frame.take() {
                g.idle_tick = None;
                item.force_key |= mem::take(&mut g.pending_key_frame);
                return Some(WorkItem::Frame(item));
            }
            if let Some((now, ms)) = g.idle_tick.take() {
                let force_key = mem::take(&mut g.pending_key_frame);
                return Some(WorkItem::Idle { now, ms, force_key });
            }
            g = self.condvar.wait(g).unwrap();
        }
    }

    pub(super) fn close_with_error(&self, err: Option<Error>) {
        let dropped = {
            let mut g = self.state.lock().unwrap();
            g.closed = true;
            g.idle_tick = None;
            if let Some(err) = err {
                if g.worker_error.is_none() {
                    g.worker_error = Some(err);
                }
            }
            self.condvar.notify_all();
            g.pending_frame.take().map(|p| p.frame)
        };
        if let Some(frame) = dropped {
            self.pool.recycle_frame(frame);
        }
    }

    pub(super) fn is_closed(&self) -> bool {
        self.state.lock().unwrap().closed
    }

    pub(in crate::server::video_service) fn take_error(&self) -> ResultType<()> {
        if let Some(err) = self.state.lock().unwrap().worker_error.take() {
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn depth1_overwrite_recycles_buffer_and_preserves_key_frame() {
        let slot = EncodeSlot::new();
        let t0 = Instant::now();
        slot.push_frame(PendingFrame {
            frame: CapturedFrame::Yuv(vec![1; 64]),
            now: t0,
            ms: 10,
            force_key: true,
        });
        slot.push_frame(PendingFrame {
            frame: CapturedFrame::Yuv(vec![2; 64]),
            now: t0 + Duration::from_millis(16),
            ms: 26,
            force_key: false,
        });
        let recycled = slot.pool.take_yuv();
        assert_eq!(recycled.len(), 64);
        assert_eq!(recycled[0], 1);
        match slot.pop_work() {
            Some(WorkItem::Frame(item)) => {
                assert_eq!(item.ms, 26);
                assert!(item.force_key);
                assert!(matches!(item.frame, CapturedFrame::Yuv(ref b) if b[0] == 2));
            }
            _ => panic!("expected latest frame"),
        }
    }

    #[test]
    fn idle_key_frame_folds_into_subsequent_real_frame() {
        let slot = EncodeSlot::new();
        let t0 = Instant::now();
        slot.push_idle(t0, 10, true);
        slot.push_frame(PendingFrame {
            frame: CapturedFrame::Yuv(vec![9; 16]),
            now: t0 + Duration::from_millis(5),
            ms: 15,
            force_key: false,
        });
        match slot.pop_work() {
            Some(WorkItem::Frame(item)) => {
                assert_eq!(item.ms, 15);
                assert!(item.force_key);
            }
            _ => panic!("expected real frame superseding idle tick"),
        }
    }
}
