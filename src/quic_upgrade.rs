//! In-band Relay -> Direct QUIC media hot-upgrade.
//!
//! Exchanges host UDP candidates, a pinned Direct QUIC TLS 1.3 certificate fingerprint, and a
//! 256-bit client auth secret over the already-authenticated encrypted session stream. Once
//! mutual authentication and bidirectional datagram MTU probing succeed, both sides swap only
//! their `MediaPath` and datagram receivers to Direct QUIC while keeping the reliable control
//! stream intact on the original relay connection.

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use base::message_proto::{DirectQuicAnswer, DirectQuicOffer, Message, Misc};
use hbb_common::{
    anyhow::anyhow,
    bail,
    bytes::Bytes,
    log,
    rand::RngCore,
    tokio::{
        self,
        net::UdpSocket,
        sync::{mpsc, oneshot},
        time::Instant,
    },
    ResultType, Stream,
};

use crate::{
    quic_direct::{accept_from_punched_udp, connect_from_punched_udp, local_cert_fingerprint},
    quic_relay::configure_udp_buffers,
    relay_datagram::Complete,
    relay_media::{self, MediaPath},
    udp_candidates::{
        decode_candidate_list_inner, encode_candidate_list_inner, gather_host_candidates,
        punch_udp_multi,
    },
};

const UPGRADE_TOTAL_TIMEOUT: Duration = Duration::from_millis(3200);
const UPGRADE_PUNCH_TIMEOUT: Duration = Duration::from_millis(1800);
const UPGRADE_QUIC_TIMEOUT: Duration = Duration::from_millis(1000);
const UPGRADE_AUTH_TIMEOUT: Duration = Duration::from_millis(800);
const UPGRADE_MTU_TIMEOUT: Duration = Duration::from_millis(800);
const AUTH_SECRET_LEN: usize = 32;
const AUTH_OK_ACK: &[u8] = b"OK";

pub struct UpgradedKeepAlive {
    pub media: Arc<MediaPath>,
    // Keeps `QuicIo` alive so `QuicIo::drop` does not close the upgraded QUIC connection.
    _stream_keepalive: Stream,
}

impl UpgradedKeepAlive {
    pub async fn close(self) {
        self.media.close().await;
    }
}

pub struct UpgradedMedia {
    pub media: Arc<MediaPath>,
    pub rx_media: mpsc::Receiver<Complete>,
    pub rx_message: mpsc::Receiver<Vec<u8>>,
    pub remote_addr: SocketAddr,
    _stream_keepalive: Stream,
}

impl UpgradedMedia {
    pub fn into_parts(
        self,
    ) -> (
        Arc<MediaPath>,
        mpsc::Receiver<Complete>,
        mpsc::Receiver<Vec<u8>>,
        SocketAddr,
        UpgradedKeepAlive,
    ) {
        let keepalive = UpgradedKeepAlive {
            media: self.media.clone(),
            _stream_keepalive: self._stream_keepalive,
        };
        (
            self.media,
            self.rx_media,
            self.rx_message,
            self.remote_addr,
            keepalive,
        )
    }
}

struct PendingClientOffer {
    token: u64,
    auth_secret: [u8; AUTH_SECRET_LEN],
    socket: Arc<UdpSocket>,
}

#[derive(Default)]
pub struct ClientUpgradeState {
    pending: Option<PendingClientOffer>,
    rx: Option<oneshot::Receiver<UpgradedMedia>>,
}

impl ClientUpgradeState {
    pub async fn poll(&mut self) -> Option<UpgradedMedia> {
        poll_oneshot(&mut self.rx).await
    }
}

pub async fn poll_oneshot(
    rx: &mut Option<oneshot::Receiver<UpgradedMedia>>,
) -> Option<UpgradedMedia> {
    let Some(receiver) = rx.as_mut() else {
        return std::future::pending().await;
    };
    let res = receiver.await.ok();
    *rx = None;
    res
}

pub async fn recv_opt_media(rx: &mut Option<mpsc::Receiver<Complete>>) -> Option<Complete> {
    let Some(receiver) = rx.as_mut() else {
        return std::future::pending().await;
    };
    match receiver.recv().await {
        Some(frame) => Some(frame),
        None => {
            *rx = None;
            std::future::pending().await
        }
    }
}

pub async fn recv_opt_msg(rx: &mut Option<mpsc::Receiver<Vec<u8>>>) -> Option<Vec<u8>> {
    let Some(receiver) = rx.as_mut() else {
        return std::future::pending().await;
    };
    match receiver.recv().await {
        Some(bytes) => Some(bytes),
        None => {
            *rx = None;
            std::future::pending().await
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn bind_upgrade_udp(bind_ip: Ipv4Addr) -> ResultType<Arc<UdpSocket>> {
    let std_sock = std::net::UdpSocket::bind(SocketAddr::from((bind_ip, 0)))?;
    configure_udp_buffers(&std_sock);
    std_sock.set_nonblocking(true)?;
    Ok(Arc::new(UdpSocket::from_std(std_sock)?))
}

async fn wait_for_mtu(media: &MediaPath) -> bool {
    let deadline = Instant::now() + UPGRADE_MTU_TIMEOUT;
    loop {
        if media.mtu().is_some() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub fn begin_client_offer(state: &mut ClientUpgradeState) -> Option<Message> {
    begin_client_offer_inner(state, false)
}

fn begin_client_offer_inner(
    state: &mut ClientUpgradeState,
    loopback_test: bool,
) -> Option<Message> {
    let bind_ip = if loopback_test {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    let socket = bind_upgrade_udp(bind_ip).ok()?;
    let port = socket.local_addr().ok()?.port();
    let candidates = if loopback_test {
        vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port))]
    } else {
        gather_host_candidates(port)
    };
    if candidates.is_empty() {
        return None;
    }
    let mut rng = hbb_common::rand::thread_rng();
    let mut token = 0u64;
    while token == 0 {
        token = rng.next_u64();
    }
    let mut auth_secret = [0u8; AUTH_SECRET_LEN];
    rng.fill_bytes(&mut auth_secret);

    state.pending = Some(PendingClientOffer {
        token,
        auth_secret,
        socket,
    });
    let mut misc = Misc::new();
    misc.set_direct_quic_offer(DirectQuicOffer {
        token,
        candidates: encode_candidate_list_inner(&candidates, loopback_test),
        auth_secret: auth_secret.to_vec().into(),
        ..Default::default()
    });
    let mut msg = Message::new();
    msg.set_misc(misc);
    Some(msg)
}

pub fn handle_server_offer(
    offer: DirectQuicOffer,
) -> Option<(Message, oneshot::Receiver<UpgradedMedia>)> {
    handle_server_offer_inner(offer, false)
}

fn handle_server_offer_inner(
    offer: DirectQuicOffer,
    loopback_test: bool,
) -> Option<(Message, oneshot::Receiver<UpgradedMedia>)> {
    if offer.token == 0 || offer.auth_secret.len() != AUTH_SECRET_LEN {
        return None;
    }
    let peer_candidates = decode_candidate_list_inner(&offer.candidates, loopback_test);
    let cert_fp = local_cert_fingerprint().ok()?;
    let bind_ip = if loopback_test {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    let socket = bind_upgrade_udp(bind_ip).ok()?;
    let port = socket.local_addr().ok()?.port();
    let local_candidates = if loopback_test {
        vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port))]
    } else {
        gather_host_candidates(port)
    };
    if local_candidates.is_empty() {
        return None;
    }

    let mut misc = Misc::new();
    misc.set_direct_quic_answer(DirectQuicAnswer {
        token: offer.token,
        candidates: encode_candidate_list_inner(&local_candidates, loopback_test),
        cert_fingerprint: cert_fp,
        ..Default::default()
    });
    let mut answer_msg = Message::new();
    answer_msg.set_misc(misc);

    let expected_secret = offer.auth_secret.to_vec();
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let res = tokio::time::timeout(
            UPGRADE_TOTAL_TIMEOUT,
            run_server_upgrade(socket, peer_candidates, expected_secret),
        )
        .await;
        match res {
            Ok(Ok(upgraded)) => {
                if tx.send(upgraded).is_err() {
                    log::debug!("Direct QUIC server upgrade completed after session closed");
                }
            }
            Ok(Err(err)) => log::debug!("Direct QUIC server upgrade skipped: {}", err),
            Err(_) => log::debug!("Direct QUIC server upgrade timed out"),
        }
    });
    Some((answer_msg, rx))
}

async fn run_server_upgrade(
    socket: Arc<UdpSocket>,
    peer_candidates: Vec<SocketAddr>,
    expected_secret: Vec<u8>,
) -> ResultType<UpgradedMedia> {
    let winner = punch_udp_multi(
        socket.clone(),
        &peer_candidates,
        true,
        UPGRADE_PUNCH_TIMEOUT,
    )
    .await?;
    if !winner.use_quic {
        bail!("in-band upgrade requires QUIC");
    }
    let (mut stream, media) = accept_from_punched_udp(
        socket,
        winner.peer_addr,
        winner.first_packet,
        UPGRADE_QUIC_TIMEOUT,
    )
    .await?;
    let auth_ok = match tokio::time::timeout(UPGRADE_AUTH_TIMEOUT, stream.next()).await {
        Ok(Some(Ok(bytes))) => constant_time_eq(&bytes, &expected_secret),
        _ => false,
    };
    if !auth_ok {
        media.close().await;
        bail!("direct QUIC upgrade client auth failed");
    }
    if let Err(err) = stream.send_bytes(Bytes::from_static(AUTH_OK_ACK)).await {
        media.close().await;
        return Err(err);
    }
    if !wait_for_mtu(&media).await {
        media.close().await;
        bail!("direct QUIC upgrade datagram MTU probe failed");
    }
    let Some((rx_media, rx_message)) = media.take_receivers() else {
        media.close().await;
        bail!("direct QUIC upgrade receivers already taken");
    };
    Ok(UpgradedMedia {
        media,
        rx_media,
        rx_message,
        remote_addr: winner.peer_addr,
        _stream_keepalive: stream,
    })
}

pub fn handle_client_answer(state: &mut ClientUpgradeState, answer: DirectQuicAnswer) {
    handle_client_answer_inner(state, answer, false);
}

fn handle_client_answer_inner(
    state: &mut ClientUpgradeState,
    answer: DirectQuicAnswer,
    loopback_test: bool,
) {
    let Some(pending) = state.pending.take() else {
        return;
    };
    if pending.token != answer.token || answer.cert_fingerprint.is_empty() {
        return;
    }
    let peer_candidates = decode_candidate_list_inner(&answer.candidates, loopback_test);
    if peer_candidates.is_empty() {
        return;
    }
    let (tx, rx) = oneshot::channel();
    state.rx = Some(rx);
    tokio::spawn(async move {
        let res = tokio::time::timeout(
            UPGRADE_TOTAL_TIMEOUT,
            run_client_upgrade(pending, peer_candidates, answer.cert_fingerprint),
        )
        .await;
        match res {
            Ok(Ok(upgraded)) => {
                if tx.send(upgraded).is_err() {
                    log::debug!("Direct QUIC client upgrade completed after session closed");
                }
            }
            Ok(Err(err)) => log::debug!("Direct QUIC client upgrade skipped: {}", err),
            Err(_) => log::debug!("Direct QUIC client upgrade timed out"),
        }
    });
}

async fn run_client_upgrade(
    pending: PendingClientOffer,
    peer_candidates: Vec<SocketAddr>,
    expected_cert_fp: String,
) -> ResultType<UpgradedMedia> {
    let winner = punch_udp_multi(
        pending.socket.clone(),
        &peer_candidates,
        false,
        UPGRADE_PUNCH_TIMEOUT,
    )
    .await?;
    if !winner.use_quic {
        bail!("in-band upgrade requires QUIC");
    }
    let (mut stream, transport) =
        connect_from_punched_udp(pending.socket, winner.peer_addr, UPGRADE_QUIC_TIMEOUT).await?;
    let actual_fp = transport
        .cert_fingerprint(false)
        .ok_or_else(|| anyhow!("direct QUIC peer fingerprint missing"))?;
    if !constant_time_eq(actual_fp.as_bytes(), expected_cert_fp.as_bytes()) {
        transport.close(b"cert fingerprint mismatch").await;
        bail!("direct QUIC upgrade cert fingerprint mismatch");
    }
    let media = relay_media::spawn_unregistered(transport, winner.peer_addr);
    if let Err(err) = stream
        .send_bytes(Bytes::copy_from_slice(&pending.auth_secret))
        .await
    {
        media.close().await;
        return Err(err);
    }
    let ack_ok = match tokio::time::timeout(UPGRADE_AUTH_TIMEOUT, stream.next()).await {
        Ok(Some(Ok(bytes))) => bytes.as_ref() == AUTH_OK_ACK,
        _ => false,
    };
    if !ack_ok {
        media.close().await;
        bail!("direct QUIC upgrade server auth ack failed");
    }
    if !wait_for_mtu(&media).await {
        media.close().await;
        bail!("direct QUIC upgrade datagram MTU probe failed");
    }
    let Some((rx_media, rx_message)) = media.take_receivers() else {
        media.close().await;
        bail!("direct QUIC upgrade receivers already taken");
    };
    Ok(UpgradedMedia {
        media,
        rx_media,
        rx_message,
        remote_addr: winner.peer_addr,
        _stream_keepalive: stream,
    })
}

#[cfg(test)]
#[path = "quic_upgrade_tests.rs"]
mod tests;
