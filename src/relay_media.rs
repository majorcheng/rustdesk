//! Media channel of a QUIC relay connection.
//!
//! Both peers run the same code, so each side answers a media probe and each side probes
//! the other. The probe proves the datagram exchange works end to end before any frame is
//! committed to it: a peer that does not know the protocol never answers, and the caller
//! keeps media on the reliable stream exactly as before.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use hbb_common::{
    anyhow::anyhow,
    bytes::Bytes,
    log,
    tokio::{self, sync::mpsc, time::MissedTickBehavior},
    ResultType,
};
use quinn::SendDatagramError;

use crate::{
    quic_relay::QuicRelayTransport,
    relay_datagram::{self, Complete, Frame, Reassembler, CAP_INPUT_DATAGRAM, MIN_USABLE_MTU},
};

/// Wait between probes. Short enough to settle before the first frame, long enough not to
/// crowd the reliable stream's handshake.
const PROBE_INTERVAL: Duration = Duration::from_millis(500);
/// Give up after this many unanswered probes; media stays on the reliable stream for the
/// rest of the session.
const PROBE_ATTEMPTS: usize = 3;
/// How often to look for a larger path MTU. Discovery only advances while data flows, so
/// the size agreed at startup is not the size the path ends up with.
const MTU_RECHECK: Duration = Duration::from_secs(2);
/// How often to report what the datagram path carried and what it lost.
const REPORT_INTERVAL: Duration = Duration::from_secs(60);
/// Shortest window a loss sample may cover, so a handful of packets cannot swing it.
const LOSS_WINDOW: Duration = Duration::from_secs(1);
/// How often to check whether a held out-of-order frame's missing predecessor timed out.
const REORDER_POLL: Duration = Duration::from_millis(5);
/// Capability bits advertised by this build in `KIND_PROBE` / `KIND_PROBE_ACK`.
const LOCAL_CAPS: u8 = CAP_INPUT_DATAGRAM;
/// Frames waiting for the message loop. A full queue drops the newest frame instead of
/// growing, which is what a live stream wants: buffering only adds latency.
const QUEUE_FRAMES: usize = 32;
/// Meant for state the peer refreshes continuously, so the queue only has to cover the gap
/// between two ticks of the io_loop.
const QUEUE_MESSAGES: usize = 8;

/// Reassembled media frames waiting for the connection's message loop.
///
/// Keyed by the stream's local address because that is the only handle the loop has on the
/// connection. The `Arc<MediaPath>` is kept here so the `quinn::Endpoint` inside it is not
/// dropped before the io_loop has a chance to call `take_incoming`. An entry is taken once
/// and dropped when the io_loop exits, closing the QUIC connection cleanly.
type Incoming = (
    mpsc::Receiver<Complete>,
    mpsc::Receiver<Vec<u8>>,
    Arc<MediaPath>,
);
static INCOMING: Mutex<Option<HashMap<SocketAddr, Incoming>>> = Mutex::new(None);

/// Hand a connection's reassembled media frames and its keep-alive handle to the message
/// loop. Returns `None` when the connection has no media channel.
pub fn take_incoming(
    key: SocketAddr,
) -> Option<(
    mpsc::Receiver<Complete>,
    mpsc::Receiver<Vec<u8>>,
    Arc<MediaPath>,
)> {
    let mut guard = INCOMING.lock().ok()?;
    guard.as_mut()?.remove(&key)
}

/// The media path of a connection, without taking it. The handshake reads it to open the
/// clipboard connection beside this one, before the message loop starts; the loop takes it
/// afterwards.
pub fn peek(key: SocketAddr) -> Option<Arc<MediaPath>> {
    let guard = INCOMING.lock().ok()?;
    guard.as_ref()?.get(&key).map(|(_, _, path)| path.clone())
}

fn register(
    key: SocketAddr,
    rx: mpsc::Receiver<Complete>,
    messages: mpsc::Receiver<Vec<u8>>,
    path: Arc<MediaPath>,
) {
    if let Ok(mut guard) = INCOMING.lock() {
        guard
            .get_or_insert_with(HashMap::new)
            .insert(key, (rx, messages, path));
    }
}

fn unregister(key: SocketAddr) {
    if let Ok(mut guard) = INCOMING.lock() {
        if let Some(map) = guard.as_mut() {
            map.remove(&key);
        }
    }
}

/// Shared state of one connection's media channel.
pub struct MediaPath {
    transport: Arc<QuicRelayTransport>,
    /// Negotiated shard size, or 0 while not negotiated.
    mtu: AtomicUsize,
    /// Optional capability bitmask reported by the peer in its probe/ack.
    peer_caps: AtomicU8,
    /// Last frame id handed out; 0 means none yet.
    next_frame: AtomicU64,
    /// Frames handed to the datagram path since the last report.
    frames: AtomicU64,
    /// Datagrams quinn accepted since the last report.
    datagrams: AtomicU64,
    /// Datagrams the path refused because it shrank under them.
    too_large: AtomicU64,
    /// Datagrams lost for another reason.
    failed: AtomicU64,
    /// Frames that never reached the message loop, carried to the next frame so its hole
    /// still reaches the receiver.
    pending_gap: AtomicU64,
    /// Post-FEC unrecovered frame count accumulated since the caller last reported it.
    unrecovered_frames: AtomicU64,
    /// Loss sampling state: when the last window started, and the counters it started at.
    loss: Mutex<Option<(Instant, u64, u64)>>,
    incoming: mpsc::Sender<Complete>,
    /// Whole messages waiting for the message loop, sent and received on this same channel.
    messages: mpsc::Sender<Vec<u8>>,
}

impl MediaPath {
    /// The QUIC connection this path belongs to.
    pub fn transport(&self) -> &Arc<QuicRelayTransport> {
        &self.transport
    }

    /// Negotiated datagram size, once the peer has answered a probe.
    pub fn mtu(&self) -> Option<usize> {
        match self.mtu.load(Ordering::Relaxed) {
            0 => None,
            mtu => Some(mtu),
        }
    }

    /// Capability bits advertised by the peer in `KIND_PROBE` / `KIND_PROBE_ACK`.
    pub fn peer_caps(&self) -> u8 {
        self.peer_caps.load(Ordering::Relaxed)
    }

    /// Whether the peer's server loop drains incoming `KIND_MESSAGE` datagrams.
    pub fn supports_input_datagram(&self) -> bool {
        self.mtu().is_some() && (self.peer_caps() & CAP_INPUT_DATAGRAM != 0)
    }

    /// Take post-FEC unrecovered frame count accumulated on receive since the last read.
    pub fn take_unrecovered_frames(&self) -> u64 {
        self.unrecovered_frames.swap(0, Ordering::Relaxed)
    }

    /// Send one media frame, chunked and parity-protected, without any retransmission.
    ///
    /// Returns an error once the path has failed; the caller then writes the frame to the
    /// reliable stream instead. The path is not retried within the session, because a
    /// failure here means the datagram route broke, not that this one frame was unlucky.
    pub fn send_frame(&self, payload: &[u8]) -> ResultType<()> {
        let mtu = self
            .mtu()
            .ok_or_else(|| anyhow!("media datagrams not negotiated"))?;
        let frame_id = self.next_frame.fetch_add(1, Ordering::Relaxed) + 1;
        self.frames.fetch_add(1, Ordering::Relaxed);
        if frame_id == 1 {
            log::info!(
                "Media frame published to datagrams, {} bytes",
                payload.len()
            );
        }
        for shard in relay_datagram::shard_payload(frame_id, payload, mtu) {
            if let Err(err) = self.transport.send_datagram(Bytes::from(shard)) {
                // A shard larger than the path allows means the MTU dropped under us, not
                // that the datagram route is gone: shrink with it instead of leaving media
                // on the reliable stream for the rest of the session.
                if matches!(err, SendDatagramError::TooLarge) {
                    self.too_large.fetch_add(1, Ordering::Relaxed);
                    let current = self.transport.max_datagram_size().unwrap_or(0);
                    if current < MIN_USABLE_MTU {
                        self.mtu.store(0, Ordering::Relaxed);
                        log::info!(
                            "Media path cannot carry {} bytes, falling back to the reliable stream",
                            MIN_USABLE_MTU
                        );
                    } else if current < mtu {
                        self.set_mtu(current);
                        log::info!("Media datagrams shrunk to {} bytes for this path", current);
                    }
                    return Err(err.into());
                }
                self.failed.fetch_add(1, Ordering::Relaxed);
                self.mtu.store(0, Ordering::Relaxed);
                log::info!(
                    "Media datagram send failed, falling back to the reliable stream: {}",
                    err
                );
                return Err(err.into());
            }
            self.datagrams.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Send one small message as a single datagram, bypassing the reliable stream.
    ///
    /// Returns false when the path cannot carry it, so the caller can fall back to the
    /// stream; a message lost here is superseded by the next one, so this never retries.
    pub fn send_message(&self, payload: &[u8]) -> bool {
        if self.mtu().is_none() {
            return false;
        }
        self.transport
            .send_datagram(Bytes::from(relay_datagram::encode_message(payload)))
            .is_ok()
    }

    /// Share of packets the path lost since the previous sample, at most once a second.
    ///
    /// `None` until a window has passed, so a caller never acts on a rate taken over a
    /// handful of packets.
    pub fn take_loss_sample(&self) -> Option<f32> {
        let (sent, lost, _, _) = self.transport.path_state();
        let mut window = self.loss.lock().unwrap();
        let Some((since, sent_at, lost_at)) = *window else {
            *window = Some((Instant::now(), sent, lost));
            return None;
        };
        if since.elapsed() < LOSS_WINDOW {
            return None;
        }
        *window = Some((Instant::now(), sent, lost));
        let sent = sent.saturating_sub(sent_at);
        if sent == 0 {
            return None;
        }
        Some(lost.saturating_sub(lost_at) as f32 / sent as f32)
    }

    fn set_mtu(&self, mtu: usize) {
        if mtu >= MIN_USABLE_MTU {
            self.mtu.store(mtu, Ordering::Relaxed);
        }
    }

    /// Close the session's QUIC connection.
    ///
    /// The session is over once its loop exits, but the connection can outlive it while a
    /// cleanup task still holds a stream open. The relay then only notices after its write
    /// timeout, and the peer keeps this connection's slots until it does, including privacy
    /// mode ownership.
    pub async fn close(&self) {
        self.transport.close(b"session ended").await;
    }

    /// Largest datagram this side can send, capped at what the peer reported.
    fn local_mtu(&self) -> Option<usize> {
        self.transport
            .max_datagram_size()
            .filter(|mtu| *mtu >= MIN_USABLE_MTU)
    }
}

/// Start the channel: answers probes from the peer, probes it in turn, and rebuilds the
/// media frames it receives.
pub fn spawn(transport: Arc<QuicRelayTransport>, key: SocketAddr) -> Arc<MediaPath> {
    let (tx, rx) = mpsc::channel(QUEUE_FRAMES);
    let (messages_tx, messages_rx) = mpsc::channel(QUEUE_MESSAGES);
    let path = Arc::new(MediaPath {
        transport,
        mtu: AtomicUsize::new(0),
        peer_caps: AtomicU8::new(0),
        next_frame: AtomicU64::new(0),
        frames: AtomicU64::new(0),
        datagrams: AtomicU64::new(0),
        too_large: AtomicU64::new(0),
        failed: AtomicU64::new(0),
        pending_gap: AtomicU64::new(0),
        unrecovered_frames: AtomicU64::new(0),
        loss: Mutex::new(None),
        incoming: tx,
        messages: messages_tx,
    });
    log::info!(
        "Media channel started for {}, local datagram size {:?}",
        key,
        path.transport.max_datagram_size()
    );
    register(key, rx, messages_rx, path.clone());
    let task = path.clone();
    tokio::spawn(async move {
        run(task).await;
        unregister(key);
    });
    path
}

fn deliver_frames(path: &MediaPath, first_frame: &mut bool, frames: Vec<Complete>) {
    for mut frame in frames {
        if std::mem::replace(first_frame, false) {
            log::info!(
                "Media datagram frame reassembled, {} bytes",
                frame.payload.len()
            );
        }
        if frame.gap > 0 {
            path.unrecovered_frames
                .fetch_add(frame.gap, Ordering::Relaxed);
        }
        // A frame dropped here never reaches the loop, so nobody would
        // learn of its hole; carry it to the next frame instead.
        frame.gap += path.pending_gap.swap(0, Ordering::Relaxed);
        // A full queue or a gone message loop both mean the same thing
        // for live media: drop the frame instead of waiting for it.
        if let Err(err) = path.incoming.try_send(frame) {
            let gap = err.into_inner().gap + 1;
            path.pending_gap.fetch_add(gap, Ordering::Relaxed);
        }
    }
}

async fn run(path: Arc<MediaPath>) {
    let mut local = match path.local_mtu() {
        Some(mtu) => mtu,
        None => {
            log::info!(
                "Media datagrams unavailable: path MTU below {} bytes",
                MIN_USABLE_MTU
            );
            return;
        }
    };
    let mut probe = Bytes::from(relay_datagram::encode_probe_with_caps(local, LOCAL_CAPS));
    let mut attempts = 0usize;
    let mut reassembler = Reassembler::default();
    let mut first_frame = true;
    let mut interval = tokio::time::interval(PROBE_INTERVAL);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut reorder_tick = tokio::time::interval(REORDER_POLL);
    reorder_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    reorder_tick.tick().await;
    let mut recheck = tokio::time::interval(MTU_RECHECK);
    recheck.set_missed_tick_behavior(MissedTickBehavior::Delay);
    recheck.tick().await;
    let mut report = tokio::time::interval(REPORT_INTERVAL);
    report.set_missed_tick_behavior(MissedTickBehavior::Delay);
    report.tick().await;
    let mut since = Instant::now();

    loop {
        tokio::select! {
            datagram = path.transport.recv_datagram() => {
                let Some(datagram) = datagram else {
                    log::debug!("Media datagram channel closed");
                    return;
                };
                match relay_datagram::parse(&datagram) {
                    Some(Frame::Probe { mtu }) => {
                        let caps = relay_datagram::parse_probe_caps(&datagram);
                        path.peer_caps.store(caps, Ordering::Relaxed);
                        let own = path.transport.max_datagram_size().unwrap_or(0);
                        let reply = if own >= MIN_USABLE_MTU {
                            let negotiated = mtu.min(own);
                            path.set_mtu(negotiated);
                            log::info!("Media datagrams opened by peer probe, {} bytes per shard", negotiated);
                            relay_datagram::encode_probe_ack_with_caps(own, LOCAL_CAPS)
                        } else {
                            relay_datagram::encode_probe_nack()
                        };
                        if let Err(err) = path.transport.send_datagram(Bytes::from(reply)) {
                            log::debug!("Media probe reply failed: {}", err);
                        }
                    }
                    Some(Frame::ProbeAck { mtu }) => {
                        let caps = relay_datagram::parse_probe_caps(&datagram);
                        path.peer_caps.store(caps, Ordering::Relaxed);
                        let negotiated = mtu.min(local);
                        if path.mtu().map_or(true, |mtu| negotiated > mtu) {
                            path.set_mtu(negotiated);
                            if negotiated >= MIN_USABLE_MTU {
                                log::info!(
                                    "Media datagrams enabled, {} bytes per shard",
                                    negotiated
                                );
                            } else {
                                log::info!(
                                    "Peer datagram size {} is too small for media",
                                    negotiated
                                );
                            }
                        }
                    }
                    Some(Frame::ProbeNack) => {
                        log::info!("Peer refused media datagrams, staying on the reliable stream");
                        return;
                    }
                    Some(Frame::Message(payload)) => {
                        // Dropped when the loop is behind: the peer sends this state again on
                        // its next tick, and the newest value is the only one that matters.
                        let _ = path.messages.try_send(payload.to_vec());
                    }
                    Some(Frame::Data(shard)) => {
                        let frames = reassembler.push_reordered(shard, Instant::now());
                        deliver_frames(&path, &mut first_frame, frames);
                    }
                    None => log::trace!("Unknown media datagram, ignoring"),
                }
            }
            _ = reorder_tick.tick(), if reassembler.has_pending_gap() => {
                let frames = reassembler.expire_reordered(Instant::now());
                deliver_frames(&path, &mut first_frame, frames);
            }
            _ = recheck.tick() => {
                let current = path.transport.max_datagram_size().unwrap_or(0);
                if current > local {
                    local = current;
                    probe = Bytes::from(relay_datagram::encode_probe_with_caps(local, LOCAL_CAPS));
                    attempts = 0;
                    log::debug!("Media path MTU grew to {}, probing again", local);
                    if let Err(err) = path.transport.send_datagram(probe.clone()) {
                        log::debug!("Media probe failed: {}", err);
                    }
                }
            }
            _ = report.tick() => {
                let elapsed = since.elapsed().as_secs_f64().max(0.001);
                since = Instant::now();
                let frames = path.frames.swap(0, Ordering::Relaxed);
                let datagrams = path.datagrams.swap(0, Ordering::Relaxed);
                let completed = std::mem::take(&mut reassembler.completed);
                let abandoned = std::mem::take(&mut reassembler.abandoned);
                let shards = std::mem::take(&mut reassembler.shards);
                let received = completed + abandoned;
                let (sent, lost, rtt, cwnd) = path.transport.path_state();
                log::info!(
                    "Media datagrams: {:.1} frames/s, {:.1} datagrams/frame, mtu {}, {} too large, {} failed, {:.1}% of {} frames unrecovered, {} shards, {} of {} packets lost, rtt {} ms, cwnd {}",
                    frames as f64 / elapsed,
                    datagrams as f64 / frames.max(1) as f64,
                    path.mtu().unwrap_or(0),
                    path.too_large.swap(0, Ordering::Relaxed),
                    path.failed.swap(0, Ordering::Relaxed),
                    if received == 0 {
                        0.0
                    } else {
                        abandoned as f64 * 100.0 / received as f64
                    },
                    received,
                    shards,
                    lost,
                    sent,
                    rtt.as_millis(),
                    cwnd
                );
            }
            _ = interval.tick(), if path.mtu().is_none() => {
                if attempts >= PROBE_ATTEMPTS {
                    log::info!("Media probe unanswered, staying on the reliable stream");
                    return;
                }
                attempts += 1;
                log::debug!("Media probe {} sent", attempts);
                if let Err(err) = path.transport.send_datagram(probe.clone()) {
                    log::debug!("Media probe failed: {}", err);
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MIN_USABLE_MTU;

    #[test]
    fn usable_mtu_floor_leaves_room_for_a_group() {
        // At the floor, 16 data shards still carry a meaningful payload each.
        assert!(crate::relay_datagram::shard_capacity(MIN_USABLE_MTU) > 800);
    }
}
