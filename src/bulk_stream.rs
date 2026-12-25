//! Bulk transfer traffic on a relay connection of its own.
//!
//! A clipboard file paste moves hundreds of megabytes while the peer may be slow to read it, so
//! a write here waits on flow control for as long as that takes, and a saturated sender fills the
//! connection's congestion window with bulk bytes. Sharing that window with the session would
//! make video late and lossy for as long as the transfer runs, so bulk traffic gets a second QUIC
//! connection: separate congestion window, separate pacing, separate loss detection.
//!
//! That connection is owned by the pump task in this module and never written from a session
//! loop: a loop blocked in a bulk write stops delivering video and input, and when the peer is
//! blocked in its own write the two stalls hold each other up. File transfer uses the same
//! connection for the same reason, its blocks being just as large and just as slow to drain.
//!
//! Both peers open their connection right after the identity handshake, presenting the session
//! request with a fixed uuid suffix: the relay sees a pair of its own and its existing pairing
//! puts the two legs together, with no notion of a session's second connection. The encrypted
//! hello below proves the peer opened its leg for the same session.
//!
//! Everything here is best effort. Without a QUIC relay or without the peer's capability bit, the
//! session runs exactly as before.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use base::message_proto::{message, Message};
use hbb_common::{
    anyhow::bail, bytes::BytesMut, log, sodiumoxide::crypto::secretbox::Key, tcp::KxTranscript,
    tokio::time::timeout, ResultType, Stream,
};

use crate::relay_media::MediaPath;

/// The bulk connection keys both directions itself, so it runs the version-1 split path over a
/// fixed transcript. Both ends hash the same bytes here, and because the session connection
/// hashes the real one, the two connections never share a key and nonce space.
const CHILD_TRANSCRIPT: KxTranscript = KxTranscript {
    initiator_pk: &[0u8; 32],
    responder_pk: &[0u8; 32],
    advertised: 0,
    picked: 1,
};

/// What each end sends once its key is installed. An unpaired leg has no peer to answer it,
/// and a leg paired across sessions cannot decrypt this at all.
const HELLO: &[u8] = b"rdcs-clip/1";
const HELLO_TIMEOUT: Duration = Duration::from_secs(3);
/// Overall bound on opening the connection, so a relay that does not pair the legs costs the
/// session start this much at most.
const OPEN_TIMEOUT: Duration = Duration::from_secs(3);

/// Deepest queue of messages waiting for the bulk stream to drain. The peer asks for one
/// file chunk at a time, so a queue this deep only appears if something stops draining it.
const OUT_QUEUE: usize = 64;
const DROP_LOG_INTERVAL: Duration = Duration::from_secs(10);

/// What the pump hands back to the session loop.
pub(crate) enum Event {
    /// Bytes that arrived on the bulk connection, framed the way the session connection is.
    Data(BytesMut),
    /// The connection is gone; the session carries bulk traffic itself from here on.
    Closed,
}

/// The session loop's end of the bulk connection. Writing is the pump's job, so nothing here
/// waits for flow control.
#[derive(Clone)]
pub(crate) struct Sink {
    tx: hbb_common::tokio::sync::mpsc::Sender<Message>,
    /// Held only to end the pump when the session goes away: the pump can be blocked in a write
    /// for as long as the peer or the transport takes, and until it returns, the connection keeps
    /// the relay's pairing alive.
    _alive: hbb_common::tokio::sync::watch::Sender<bool>,
}

impl Sink {
    /// Queue a message for the bulk connection. Never waits, so a bulk transfer cannot stall
    /// the caller. A full queue means the pump has stopped draining for far longer than the
    /// peer's one-chunk-at-a-time requests allow; the message is dropped rather than silently
    /// growing memory.
    pub(crate) fn send(&self, msg: &Message) {
        if let Err(err) = self.tx.try_send(msg.clone()) {
            hbb_common::throttled_log!(DROP_LOG_INTERVAL, warn, "Bulk message dropped: {}", err);
        }
    }

    /// Whether one more message fits without waiting.
    ///
    /// File transfer reads a block from disk before it can hand it over, and a dropped block
    /// leaves a hole the peer cannot fill; the caller checks this before reading the next one.
    pub(crate) fn has_room(&self) -> bool {
        self.tx.capacity() > 0
    }

    /// Queue a message, waiting for room rather than losing it.
    ///
    /// Only file transfer reaches the wait: it asks first with `has_room`, so this blocks only
    /// when clipboard traffic took the last slots in between.
    pub(crate) async fn enqueue(&self, msg: &Message) -> ResultType<()> {
        let msg = match self.tx.try_send(msg.clone()) {
            Ok(()) => return Ok(()),
            Err(hbb_common::tokio::sync::mpsc::error::TrySendError::Full(msg)) => msg,
            Err(_) => bail!("bulk stream is gone"),
        };
        self.tx
            .send(msg)
            .await
            .map_err(|_| hbb_common::anyhow::anyhow!("bulk stream is gone"))
    }
}

/// Both handles a session keeps for its bulk stream.
pub(crate) struct Pump {
    pub sink: Sink,
    pub events: hbb_common::tokio::sync::mpsc::UnboundedReceiver<Event>,
}

/// Take the bulk connection's stream and run it in its own task.
pub(crate) fn spawn(stream: Stream) -> Pump {
    let (tx, rx) = hbb_common::tokio::sync::mpsc::channel(OUT_QUEUE);
    let (back, events) = hbb_common::tokio::sync::mpsc::unbounded_channel();
    let (alive, gone) = hbb_common::tokio::sync::watch::channel(false);
    hbb_common::tokio::spawn(run(stream, rx, back, gone));
    Pump {
        sink: Sink { tx, _alive: alive },
        events,
    }
}

/// Write what the session loop hands over and post what arrives back to it.
///
/// A write waits for flow control for as long as the peer takes to read. That wait is why this
/// is a task of its own: the session loop blocking here stops delivering video and input, and
/// with the peer blocked in its own write the two stalls feed each other.
async fn run(
    mut stream: Stream,
    mut out: hbb_common::tokio::sync::mpsc::Receiver<Message>,
    back: hbb_common::tokio::sync::mpsc::UnboundedSender<Event>,
    mut gone: hbb_common::tokio::sync::watch::Receiver<bool>,
) {
    loop {
        hbb_common::tokio::select! {
            // Every handle the session holds is gone: nobody will read what this stream brings,
            // and the write below may never return on its own.
            _ = gone.changed() => break,
            res = stream.next() => match res {
                Some(Ok(bytes)) => {
                    if back.send(Event::Data(bytes)).is_err() {
                        return;
                    }
                }
                Some(Err(err)) => {
                    log::debug!("Bulk connection read failed: {}", err);
                    break;
                }
                None => break,
            },
            msg = out.recv() => match msg {
                Some(msg) => {
                    if let Err(err) = stream.send(&msg).await {
                        log::debug!("Bulk connection write failed: {}", err);
                        break;
                    }
                }
                None => break,
            },
        }
    }
    let _ = back.send(Event::Closed);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Session,
    LossyBulk,
    LosslessBulk,
}

/// How a session message should be queued on the bulk connection, if one is open.
pub(crate) fn classify(msg: &Message) -> Route {
    match &msg.union {
        Some(message::Union::Clipboard(_)) | Some(message::Union::MultiClipboards(_)) => {
            Route::LossyBulk
        }
        Some(message::Union::Cliprdr(_)) | Some(message::Union::FileResponse(_)) => {
            Route::LosslessBulk
        }
        _ => Route::Session,
    }
}

async fn exchange_hello(stream: &mut Stream) -> ResultType<()> {
    stream.send_raw(HELLO.to_vec()).await?;
    match timeout(HELLO_TIMEOUT, stream.next()).await {
        Ok(Some(Ok(bytes))) if bytes.as_ref() == HELLO => Ok(()),
        Ok(Some(Ok(bytes))) => bail!("peer answered with {} unexpected bytes", bytes.len()),
        Ok(Some(Err(err))) => Err(err.into()),
        Ok(None) => bail!("stream closed before the peer answered"),
        Err(_) => bail!("no answer in {}s", HELLO_TIMEOUT.as_secs()),
    }
}

/// Open the bulk connection beside the media path's one, key it from the session secret,
/// and wait for the peer's half.
async fn open_on(path: &MediaPath, key: Key, is_initiator: bool) -> ResultType<Stream> {
    timeout(OPEN_TIMEOUT, async {
        let mut stream = path.transport().open_connection().await?;
        let local_addr = stream.local_addr();
        stream.set_negotiated_key(key, is_initiator, &CHILD_TRANSCRIPT)?;
        exchange_hello(&mut stream).await?;
        log::info!("Bulk connection opened at {}", local_addr);
        Ok(stream)
    })
    .await
    .map_err(|_| hbb_common::anyhow::anyhow!("no bulk connection in {}s", OPEN_TIMEOUT.as_secs()))?
}

/// Whether this side can open a bulk connection beside `path`, for the handshake to advertise.
///
/// Both sides gate on their own answer and on the peer's, so a side that cannot open one
/// never makes the peer wait for a connection that will not come.
pub(crate) fn supported(path: Option<&Arc<MediaPath>>) -> bool {
    path.is_some_and(|path| path.transport().supports_bulk())
}

/// Registry handing the controller's bulk stream to the session loop, the way `relay_media`
/// hands over the datagram channel. Keyed by the session stream's local address because that is
/// the only handle the loop has on its connection.
fn pending() -> &'static Mutex<HashMap<SocketAddr, Stream>> {
    static PENDING: OnceLock<Mutex<HashMap<SocketAddr, Stream>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

fn offer(addr: SocketAddr, stream: Stream) {
    let mut pending = pending().lock().unwrap_or_else(|err| err.into_inner());
    pending.insert(addr, stream);
}

/// Take the bulk stream the handshake opened, if any.
pub(crate) fn take(addr: SocketAddr) -> Option<Stream> {
    let mut pending = pending().lock().unwrap_or_else(|err| err.into_inner());
    pending.remove(&addr)
}

/// Controller side: open the bulk connection once the peer identity is verified.
///
/// Called from the handshake, before any session message, so a failure here falls back to the
/// session connection instead of losing clipboard content that is already in flight.
pub(crate) async fn open_controller(conn: &Stream, key: &Key, peer_supports: bool) {
    if !peer_supports {
        log::debug!("Peer keeps clipboard on the session connection");
        return;
    }
    let Some(path) = crate::relay_media::peek(conn.local_addr()) else {
        log::debug!("No relay path for the bulk connection");
        return;
    };
    match open_on(&path, key.clone(), true).await {
        Ok(stream) => offer(conn.local_addr(), stream),
        Err(err) => log::warn!("Bulk traffic stays on the session connection: {}", err),
    }
}

/// Controlled side: open the bulk connection once the peer identity is verified.
pub(crate) async fn open_controlled(
    path: Option<&Arc<MediaPath>>,
    key: &Key,
    peer_supports: bool,
) -> Option<Stream> {
    let Some(path) = path else {
        log::debug!("No QUIC relay path for the bulk connection");
        return None;
    };
    if !peer_supports {
        log::debug!("Controller keeps clipboard on the session connection");
        return None;
    }
    match open_on(path, key.clone(), false).await {
        Ok(stream) => Some(stream),
        Err(err) => {
            log::warn!("Bulk traffic stays on the session connection: {}", err);
            None
        }
    }
}

/// Where a file transfer hands its messages: the bulk connection when the session has one, the
/// session connection otherwise.
pub(crate) struct Out<'a> {
    pub sink: Option<&'a Sink>,
    pub stream: &'a mut Stream,
}

impl base::fs::MsgSender for Out<'_> {
    async fn send_msg(&mut self, msg: &Message) -> ResultType<()> {
        match self.sink {
            Some(sink) => sink.enqueue(msg).await,
            None => self.stream.send(msg).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base::message_proto::{Clipboard, Cliprdr, FileAction, FileResponse, MouseEvent};

    #[test]
    fn classify_routes_messages_by_loss_tolerance() {
        let mut msg = Message::new();
        msg.set_clipboard(Clipboard::new());
        assert_eq!(classify(&msg), Route::LossyBulk);

        let mut msg = Message::new();
        msg.set_cliprdr(Cliprdr::new());
        assert_eq!(classify(&msg), Route::LosslessBulk);

        let mut msg = Message::new();
        msg.set_file_response(FileResponse::new());
        assert_eq!(classify(&msg), Route::LosslessBulk);

        let mut msg = Message::new();
        msg.set_mouse_event(MouseEvent::new());
        assert_eq!(classify(&msg), Route::Session);

        let mut msg = Message::new();
        msg.set_file_action(FileAction::new());
        assert_eq!(classify(&msg), Route::Session);
    }

    #[hbb_common::tokio::test]
    async fn enqueue_delivers_losslessly_and_errors_when_closed() {
        let (tx, mut rx) = hbb_common::tokio::sync::mpsc::channel(1);
        let (alive, _gone) = hbb_common::tokio::sync::watch::channel(false);
        let sink = Sink { tx, _alive: alive };

        let mut first = Message::new();
        first.set_file_response(FileResponse::new());
        let mut second = Message::new();
        second.set_cliprdr(Cliprdr::new());

        sink.enqueue(&first).await.unwrap();
        let recv_task = hbb_common::tokio::spawn(async move {
            let a = rx.recv().await.unwrap();
            let b = rx.recv().await.unwrap();
            (a, b)
        });
        sink.enqueue(&second).await.unwrap();
        let (a, b) = recv_task.await.unwrap();
        assert!(matches!(a.union, Some(message::Union::FileResponse(_))));
        assert!(matches!(b.union, Some(message::Union::Cliprdr(_))));

        assert!(sink.enqueue(&first).await.is_err());
    }
}
