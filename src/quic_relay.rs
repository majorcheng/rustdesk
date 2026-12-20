//! QUIC relay transport for the client.
//!
//! The relay already speaks QUIC (`rustdesk-server`, `src/quic_relay.rs`); this is the
//! client half. It is wired into `Client::create_relay` ahead of TCP and falls back to
//! TCP on any failure, so a relay without QUIC keeps working unchanged.
//!
//! The relay authenticates itself with a self-signed certificate identified by a SHA-256
//! pin, the same rule `rustbot-udp-relay-plan.md` sets for the server: pin only, no
//! fallback to an unauthenticated transport. Without a configured pin the transport is
//! disabled rather than downgraded.

use hbb_common::{
    bytes::Bytes,
    bytes_codec::BytesCodec,
    log,
    rendezvous_proto::RendezvousMessage,
    tcp::{DynTcpStream, FramedStream},
    tokio::{self, time::Duration},
    tokio_util, ResultType, Stream,
};
use quinn::{
    congestion::BbrConfig, crypto::rustls::QuicClientConfig, ClientConfig, Connection, RecvStream,
    SendDatagramError, SendStream, TransportConfig,
};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::WebPkiSupportedAlgorithms,
    pki_types::{CertificateDer, ServerName, UnixTime},
    DigitallySignedStruct, SignatureScheme,
};
use sha2::{Digest, Sha256};
use std::{
    io,
    net::SocketAddr,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

/// Must match the relay's ALPN; a mismatch fails the handshake instead of silently
/// speaking a different protocol.
const ALPN: &[u8] = b"rustdesk-relay/1";

/// Environment variable holding the relay pin, same format the server prints at startup.
pub const PIN_ENV: &str = "RUSTDESK_RELAY_QUIC_PIN";

/// Which transport reaches the relay.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RelayTransport {
    /// QUIC when a pin is configured, TCP otherwise; a failed QUIC attempt falls back.
    Auto,
    /// QUIC only. A missing pin or a failed attempt fails the session instead of
    /// silently downgrading to a transport the operator did not ask for.
    Quic,
    /// Never QUIC.
    Tcp,
}

/// Parse the `relay-transport` value. Unknown values fall back to `Auto` with a log
/// line rather than failing every relay session on a typo.
pub fn parse_transport(value: &str) -> RelayTransport {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => RelayTransport::Auto,
        "quic" => RelayTransport::Quic,
        "tcp" => RelayTransport::Tcp,
        other => {
            log::warn!("Unknown relay transport {:?}, using auto", other);
            RelayTransport::Auto
        }
    }
}

pub fn configured_transport() -> RelayTransport {
    parse_transport(&hbb_common::config::Config::get_option(
        base::config::keys::OPTION_RELAY_TRANSPORT,
    ))
}

pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// Cap on bytes the relay may hold after `send` returns.
///
/// quinn's default is 10 MB across the connection, which on a 3 Mbps uplink is ~27 s of
/// backlog; the video path relies on `send` blocking to keep only one frame in flight, and
/// that flow control does nothing when the socket swallows ten megabytes.
pub(crate) const SEND_WINDOW: u64 = 384 * 1024;
pub(crate) const STREAM_RECEIVE_WINDOW: u64 = 256 * 1024;
pub(crate) const CONNECTION_RECEIVE_WINDOW: u32 = 2 * 1024 * 1024;

/// Inbound datagram buffer for the media path (QUIC DATAGRAM is not retransmitted).
const DATAGRAM_RECV_BUFFER: usize = 1024 * 1024;

/// Kernel UDP socket buffer ladder. Windows Winsock defaults to 64 KB, which drops
/// 2K/4K frame bursts before quinn or FEC sees them; stepping down handles tighter OS caps.
const UDP_BUFFER_TARGETS: [i32; 3] = [4 * 1024 * 1024, 2 * 1024 * 1024, 1024 * 1024];

/// Grace period for stream data already written when the transport is dropped.
const CLOSE_GRACE: Duration = Duration::from_millis(500);

/// Pin assumed when `relay-quic-pin` is unset. A relay with another certificate needs its own
/// pin in that option.
pub const DEFAULT_RELAY_QUIC_PIN: &str = "sha256:hDRrqHDvcAFsTQwKOXWO0N7WQffNN25leMyz9dWLSHA=";

/// Parse a `sha256:<base64>` pin into the raw digest.
pub fn parse_pin(value: &str) -> ResultType<[u8; 32]> {
    use hbb_common::base64::{engine::general_purpose::STANDARD, Engine};
    let value = value.trim();
    let rest = value
        .strip_prefix("sha256:")
        .ok_or_else(|| hbb_common::anyhow::anyhow!("pin must start with sha256:"))?;
    let decoded = STANDARD
        .decode(rest)
        .map_err(|_| hbb_common::anyhow::anyhow!("pin is not valid base64"))?;
    let pin: [u8; 32] = decoded
        .try_into()
        .map_err(|_| hbb_common::anyhow::anyhow!("pin must be a 32-byte SHA-256 digest"))?;
    Ok(pin)
}

/// Pin configured for this client, if any. `None` disables the QUIC relay transport.
pub fn configured_pin() -> Option<[u8; 32]> {
    if let Ok(value) = std::env::var(PIN_ENV) {
        if !value.trim().is_empty() {
            match parse_pin(&value) {
                Ok(pin) => return Some(pin),
                Err(err) => {
                    log::error!("Ignoring {}: {}", PIN_ENV, err);
                    return None;
                }
            }
        }
    }
    let value = crate::get_local_option(base::config::keys::OPTION_RELAY_QUIC_PIN);
    if value.trim().is_empty() {
        return None;
    }
    match parse_pin(&value) {
        Ok(pin) => Some(pin),
        Err(err) => {
            log::error!(
                "Ignoring {}: {}",
                base::config::keys::OPTION_RELAY_QUIC_PIN,
                err
            );
            None
        }
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Accepts exactly one certificate: the pinned one, and only with the chain validated
/// against itself so the peer has to prove possession of the matching key.
struct PinVerifier {
    pin: [u8; 32],
    supported: WebPkiSupportedAlgorithms,
}

impl PinVerifier {
    fn new(pin: [u8; 32]) -> Self {
        Self {
            pin,
            supported: rustls::crypto::ring::default_provider().signature_verification_algorithms,
        }
    }
}

impl std::fmt::Debug for PinVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinVerifier").finish_non_exhaustive()
    }
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fail = || rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding);
        let actual: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        if !ct_eq(&actual, &self.pin) {
            return Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ));
        }
        let cert = webpki::EndEntityCert::try_from(end_entity).map_err(|_| fail())?;
        let anchor = webpki::anchor_from_trusted_cert(end_entity).map_err(|_| fail())?;
        cert.verify_for_usage(
            self.supported.all,
            &[anchor],
            intermediates,
            now,
            webpki::KeyUsage::server_auth(),
            None,
            None,
        )
        .map_err(|_| fail())?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.supported)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.supported)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported.supported_schemes()
    }
}

fn client_config(pin: [u8; 32]) -> ResultType<ClientConfig> {
    let mut crypto = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinVerifier::new(pin)))
        .with_no_client_auth();
    crypto.alpn_protocols = vec![ALPN.to_vec()];
    let mut transport = TransportConfig::default();
    transport.max_idle_timeout(Some(IDLE_TIMEOUT.try_into()?));
    transport.keep_alive_interval(Some(KEEP_ALIVE));
    transport.congestion_controller_factory(Arc::new(BbrConfig::default()));
    transport.send_window(SEND_WINDOW);
    transport.stream_receive_window(STREAM_RECEIVE_WINDOW.try_into()?);
    transport.receive_window(CONNECTION_RECEIVE_WINDOW.try_into()?);
    transport.datagram_receive_buffer_size(Some(DATAGRAM_RECV_BUFFER));
    let mut config = ClientConfig::new(Arc::new(QuicClientConfig::try_from(crypto)?));
    config.transport_config(Arc::new(transport));
    Ok(config)
}

pub(crate) enum QuicMode {
    Relay {
        relay_addr: SocketAddr,
        pin: [u8; 32],
        connect_timeout: Duration,
        request: Mutex<Option<RendezvousMessage>>,
    },
    DirectServer {
        local_cert_fp: String,
    },
    DirectClient {
        peer_cert_fp: String,
    },
}

/// One open QUIC connection: the session byte stream plus the datagram channel.
pub struct QuicRelayTransport {
    connection: Connection,
    _endpoint: Option<quinn::Endpoint>,
    mode: QuicMode,
}

/// Suffix the session uuid carries on the bulk connection. Both ends derive it the same way, so
/// the relay sees a pair of its own and needs no notion of a session's second connection.
const BULK_UUID_SUFFIX: &str = "_b";

impl QuicRelayTransport {
    pub(crate) fn wrap_direct(
        connection: Connection,
        endpoint: Option<quinn::Endpoint>,
        local_addr: SocketAddr,
        send: SendStream,
        recv: RecvStream,
        mode: QuicMode,
    ) -> (Stream, Arc<Self>) {
        let transport = Arc::new(Self {
            connection,
            _endpoint: endpoint,
            mode,
        });
        let io = QuicIo {
            transport: transport.clone(),
            send,
            recv,
            close_conn_on_drop: true,
        };
        let framed = FramedStream(
            tokio_util::codec::Framed::new(DynTcpStream(Box::new(io)), BytesCodec::new()),
            local_addr,
            None,
            0,
        );
        (Stream::Tcp(framed), transport)
    }

    fn wrap_secondary_stream(self: &Arc<Self>, send: SendStream, recv: RecvStream) -> Stream {
        let local_addr = self
            ._endpoint
            .as_ref()
            .and_then(|e| e.local_addr().ok())
            .unwrap_or_else(|| self.connection.remote_address());
        let io = QuicIo {
            transport: self.clone(),
            send,
            recv,
            close_conn_on_drop: false,
        };
        let framed = FramedStream(
            tokio_util::codec::Framed::new(DynTcpStream(Box::new(io)), BytesCodec::new()),
            local_addr,
            None,
            0,
        );
        Stream::Tcp(framed)
    }

    pub fn is_direct(&self) -> bool {
        matches!(
            self.mode,
            QuicMode::DirectServer { .. } | QuicMode::DirectClient { .. }
        )
    }

    pub fn cert_fingerprint(&self, local: bool) -> Option<&str> {
        match (&self.mode, local) {
            (QuicMode::DirectServer { local_cert_fp }, true) => Some(local_cert_fp.as_str()),
            (QuicMode::DirectClient { peer_cert_fp }, false) => Some(peer_cert_fp.as_str()),
            _ => None,
        }
    }

    /// Whether this session may move bulk traffic onto a connection or stream of its own.
    ///
    /// Bot relay sessions are excluded: their token signs the session uuid, so the relay rejects
    /// a connection carrying any other uuid -- and closes the whole connection with it.
    pub fn supports_bulk(&self) -> bool {
        match &self.mode {
            QuicMode::Relay { .. } => !self.is_bot_session(),
            QuicMode::DirectServer { .. } | QuicMode::DirectClient { .. } => true,
        }
    }

    fn is_bot_session(&self) -> bool {
        match &self.mode {
            QuicMode::Relay { request, .. } => request.lock().map_or(false, |request| {
                request
                    .as_ref()
                    .is_some_and(|request| !request.request_relay().token.is_empty())
            }),
            _ => false,
        }
    }

    /// Record the request the session stream is about to carry, so a further stream can send
    /// the same one.
    pub fn set_request(&self, req: RendezvousMessage) {
        if let QuicMode::Relay { request, .. } = &self.mode {
            if let Ok(mut slot) = request.lock() {
                *slot = Some(req);
            }
        }
    }

    /// Open the bulk channel: a second relay connection for `hbbr`, or a second bidirectional
    /// stream on the same QUIC connection for direct/P2P sessions.
    pub async fn open_connection(self: &Arc<Self>) -> ResultType<Stream> {
        match &self.mode {
            QuicMode::Relay {
                relay_addr,
                pin,
                connect_timeout,
                request,
            } => {
                let mut req = request
                    .lock()
                    .ok()
                    .and_then(|r| r.clone())
                    .ok_or_else(|| hbb_common::anyhow::anyhow!("relay request not recorded"))?;
                req.mut_request_relay().uuid.push_str(BULK_UUID_SUFFIX);
                let (mut stream, _) = connect(*relay_addr, *pin, *connect_timeout).await?;
                stream.send(&req).await?;
                Ok(stream)
            }
            QuicMode::DirectClient { .. } => {
                let (mut send, recv) = self.connection.open_bi().await?;
                tokio::io::AsyncWriteExt::write_all(
                    &mut send,
                    crate::quic_direct::BULK_STREAM_HELLO,
                )
                .await?;
                Ok(self.wrap_secondary_stream(send, recv))
            }
            QuicMode::DirectServer { .. } => {
                let (send, mut recv) = self.connection.accept_bi().await?;
                let mut hdr = [0u8; 4];
                tokio::io::AsyncReadExt::read_exact(&mut recv, &mut hdr).await?;
                if &hdr != crate::quic_direct::BULK_STREAM_HELLO {
                    hbb_common::bail!("unexpected direct QUIC bulk stream header");
                }
                Ok(self.wrap_secondary_stream(send, recv))
            }
        }
    }

    /// Send one datagram, e.g. a media shard. Errors are recoverable per call.
    pub fn send_datagram(&self, bytes: Bytes) -> Result<(), SendDatagramError> {
        self.connection.send_datagram(bytes)
    }

    /// Largest datagram this side can send, from the path MTU discovery result.
    pub fn max_datagram_size(&self) -> Option<usize> {
        self.connection.max_datagram_size()
    }

    /// Packets sent and lost on the current path so far.
    /// Packets sent and lost, plus the RTT and congestion window, of the current path.
    pub fn path_state(&self) -> (u64, u64, Duration, u64) {
        let path = self.connection.stats().path;
        (path.sent_packets, path.lost_packets, path.rtt, path.cwnd)
    }

    /// Read one datagram; `None` once the connection is gone.
    pub async fn recv_datagram(&self) -> Option<Bytes> {
        self.connection.read_datagram().await.ok()
    }

    /// Close the connection at once.
    ///
    /// Used when the session ends: the relay only notices a silent leg when its own write
    /// or idle timeout fires, and until then the peer keeps the connection's slots, such as
    /// ownership of privacy mode.
    pub async fn close(&self, reason: &[u8]) {
        self.connection.close(0u32.into(), reason);
        // The session ends here and the process usually exits right after, which would kill the
        // endpoint driver before it puts the CONNECTION_CLOSE on the wire. Without the frame the
        // relay keeps both legs -- and the peer's privacy mode -- until its write deadline.
        if let Some(ep) = &self._endpoint {
            let _ = tokio::time::timeout(Duration::from_millis(500), ep.wait_idle()).await;
        }
    }
}

struct QuicIo {
    transport: Arc<QuicRelayTransport>,
    send: SendStream,
    recv: RecvStream,
    close_conn_on_drop: bool,
}

impl Drop for QuicIo {
    fn drop(&mut self) {
        // Closing immediately discards stream data still queued; finish the send side
        // first so the peer can read the tail of the session.
        let _ = self.send.finish();
        if !self.close_conn_on_drop {
            return;
        }
        let connection = self.transport.connection.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                tokio::time::sleep(CLOSE_GRACE).await;
                connection.close(0u32.into(), b"relay closed");
            });
        }
    }
}

impl tokio::io::AsyncRead for QuicIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.recv).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for QuicIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.send).poll_write(cx, buf) {
            Poll::Ready(Ok(size)) => Poll::Ready(Ok(size)),
            Poll::Ready(Err(err)) => Poll::Ready(Err(io::Error::new(io::ErrorKind::Other, err))),
            Poll::Pending => Poll::Pending,
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.send).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.send).poll_shutdown(cx)
    }
}

/// The relay certificate is self-signed, so SNI only has to be a valid name; the pin is what
/// identifies the relay.
const SNI: &str = "rustdesk-relay";

#[cfg(unix)]
fn set_udp_buffer_opt_fd(
    fd: hbb_common::libc::c_int,
    optname: hbb_common::libc::c_int,
) -> Option<usize> {
    use hbb_common::libc::{c_int, c_void, getsockopt, setsockopt, socklen_t, SOL_SOCKET};

    for &target in &UDP_BUFFER_TARGETS {
        let val = target as c_int;
        let rc = unsafe {
            setsockopt(
                fd,
                SOL_SOCKET,
                optname,
                &val as *const c_int as *const c_void,
                std::mem::size_of::<c_int>() as socklen_t,
            )
        };
        if rc == 0 {
            break;
        }
    }
    let mut actual: c_int = 0;
    let mut len = std::mem::size_of::<c_int>() as socklen_t;
    let rc = unsafe {
        getsockopt(
            fd,
            SOL_SOCKET,
            optname,
            &mut actual as *mut c_int as *mut c_void,
            &mut len,
        )
    };
    (rc == 0 && actual > 0).then_some(actual as usize)
}

#[cfg(windows)]
fn set_udp_buffer_opt_raw(raw: usize, optname: i32) -> Option<usize> {
    const SOL_SOCKET: i32 = 0xffff;
    #[link(name = "ws2_32")]
    extern "system" {
        fn setsockopt(s: usize, level: i32, optname: i32, optval: *const u8, optlen: i32) -> i32;
        fn getsockopt(s: usize, level: i32, optname: i32, optval: *mut u8, optlen: *mut i32)
            -> i32;
    }

    for &target in &UDP_BUFFER_TARGETS {
        let rc = unsafe {
            setsockopt(
                raw,
                SOL_SOCKET,
                optname,
                &target as *const i32 as *const u8,
                std::mem::size_of::<i32>() as i32,
            )
        };
        if rc == 0 {
            break;
        }
    }
    let mut actual: i32 = 0;
    let mut len = std::mem::size_of::<i32>() as i32;
    let rc = unsafe {
        getsockopt(
            raw,
            SOL_SOCKET,
            optname,
            &mut actual as *mut i32 as *mut u8,
            &mut len,
        )
    };
    (rc == 0 && actual > 0).then_some(actual as usize)
}

pub(crate) fn configure_udp_buffers(
    socket: &std::net::UdpSocket,
) -> (Option<usize>, Option<usize>) {
    #[cfg(unix)]
    let (recv, send) = {
        use std::os::unix::io::AsRawFd;
        let fd = socket.as_raw_fd();
        (
            set_udp_buffer_opt_fd(fd, hbb_common::libc::SO_RCVBUF),
            set_udp_buffer_opt_fd(fd, hbb_common::libc::SO_SNDBUF),
        )
    };
    #[cfg(windows)]
    let (recv, send) = {
        use std::os::windows::io::AsRawSocket;
        let raw = socket.as_raw_socket() as usize;
        (
            set_udp_buffer_opt_raw(raw, 0x1002),
            set_udp_buffer_opt_raw(raw, 0x1001),
        )
    };
    #[cfg(not(any(unix, windows)))]
    let (recv, send) = (None, None);
    log::debug!(
        "QUIC relay UDP socket buffers: rcvbuf={:?}, sndbuf={:?}",
        recv,
        send
    );
    (recv, send)
}

pub(crate) fn configure_tokio_udp_buffers(
    socket: &tokio::net::UdpSocket,
) -> (Option<usize>, Option<usize>) {
    #[cfg(unix)]
    let (recv, send) = {
        use std::os::unix::io::AsRawFd;
        let fd = socket.as_raw_fd();
        (
            set_udp_buffer_opt_fd(fd, hbb_common::libc::SO_RCVBUF),
            set_udp_buffer_opt_fd(fd, hbb_common::libc::SO_SNDBUF),
        )
    };
    #[cfg(windows)]
    let (recv, send) = {
        use std::os::windows::io::AsRawSocket;
        let raw = socket.as_raw_socket() as usize;
        (
            set_udp_buffer_opt_raw(raw, 0x1002),
            set_udp_buffer_opt_raw(raw, 0x1001),
        )
    };
    #[cfg(not(any(unix, windows)))]
    let (recv, send) = (None, None);
    log::debug!(
        "Direct UDP socket buffers: rcvbuf={:?}, sndbuf={:?}",
        recv,
        send
    );
    (recv, send)
}

fn bind_quic_endpoint(bind: SocketAddr) -> io::Result<quinn::Endpoint> {
    let socket = std::net::UdpSocket::bind(bind)?;
    configure_udp_buffers(&socket);
    let runtime = quinn::default_runtime()
        .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "no async runtime found"))?;
    quinn::Endpoint::new(quinn::EndpointConfig::default(), None, socket, runtime)
}

/// Connect to the relay over QUIC and return the session stream plus its datagram channel.
pub async fn connect(
    addr: SocketAddr,
    pin: [u8; 32],
    timeout: Duration,
) -> ResultType<(Stream, Arc<QuicRelayTransport>)> {
    let bind: SocketAddr = if addr.is_ipv6() {
        SocketAddr::from(([0u16; 8], 0))
    } else {
        SocketAddr::from(([0u8; 4], 0))
    };
    let config = client_config(pin)?;
    let endpoint = bind_quic_endpoint(bind)?;
    let (connection, send, recv) = tokio::time::timeout(timeout, async {
        let connecting = endpoint.connect_with(config, addr, SNI)?;
        let connection = connecting.await?;
        let (send, recv) = connection.open_bi().await?;
        Ok::<_, hbb_common::anyhow::Error>((connection, send, recv))
    })
    .await
    .map_err(|_| hbb_common::anyhow::anyhow!("QUIC relay connect timed out"))??;
    let local_addr = endpoint.local_addr().ok().unwrap_or(addr);
    let transport = Arc::new(QuicRelayTransport {
        connection: connection.clone(),
        _endpoint: Some(endpoint),
        mode: QuicMode::Relay {
            relay_addr: addr,
            pin,
            connect_timeout: timeout,
            request: Mutex::new(None),
        },
    });
    let io = QuicIo {
        transport: transport.clone(),
        send,
        recv,
        close_conn_on_drop: true,
    };
    let framed = FramedStream(
        tokio_util::codec::Framed::new(DynTcpStream(Box::new(io)), BytesCodec::new()),
        local_addr,
        None,
        0,
    );
    Ok((Stream::Tcp(framed), transport))
}

/// Outcome of trying the QUIC relay transport.
pub enum RelayOutcome {
    /// Stream plus the media channel that shares its QUIC connection.
    Connected(Stream, Arc<crate::relay_media::MediaPath>),
    /// Not used this time; the caller should continue with TCP.
    Fallback(String),
    /// The operator asked for QUIC only; the caller must not fall back.
    Fatal(hbb_common::anyhow::Error),
}

/// Send the relay request over QUIC. `RelayOutcome::Fallback` covers both "disabled" and
/// "tried and failed"; the string says which, for the log.
pub async fn connect_relay(
    target: &str,
    ipv4: bool,
    timeout: Duration,
    request: &hbb_common::rendezvous_proto::RendezvousMessage,
) -> RelayOutcome {
    use hbb_common::anyhow::anyhow;

    let transport = configured_transport();
    if transport == RelayTransport::Tcp {
        return RelayOutcome::Fallback("relay-transport=tcp".to_owned());
    }
    let pin = match configured_pin() {
        Some(pin) => pin,
        None => {
            let err = anyhow!(
                "relay transport is quic but {} is not set",
                base::config::keys::OPTION_RELAY_QUIC_PIN
            );
            return match transport {
                RelayTransport::Quic => RelayOutcome::Fatal(err),
                _ => RelayOutcome::Fallback(err.to_string()),
            };
        }
    };

    let res = async {
        let mut addrs: Vec<SocketAddr> = tokio::net::lookup_host(target)
            .await
            .map_err(|err| anyhow!("cannot resolve {}: {}", target, err))?
            .collect();
        if ipv4 {
            addrs.retain(|addr| addr.is_ipv4());
        } else {
            addrs.sort_by_key(|addr| addr.is_ipv6());
        }
        let addr = addrs
            .first()
            .copied()
            .ok_or_else(|| anyhow!("no address for {}", target))?;
        let (mut stream, transport) = connect(addr, pin, timeout).await?;
        transport.set_request(request.clone());
        stream.send(request).await?;
        let media = crate::relay_media::spawn(transport, stream.local_addr());
        Ok::<_, hbb_common::anyhow::Error>((stream, media))
    }
    .await;

    match res {
        Ok((stream, transport)) => RelayOutcome::Connected(stream, transport),
        Err(err) => match transport {
            RelayTransport::Quic => RelayOutcome::Fatal(err),
            _ => RelayOutcome::Fallback(err.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_pin, parse_transport, RelayTransport, DEFAULT_RELAY_QUIC_PIN};
    use hbb_common::base64::{engine::general_purpose::STANDARD, Engine};

    #[test]
    fn shipped_pin_is_valid() {
        assert!(parse_pin(DEFAULT_RELAY_QUIC_PIN).is_ok());
    }

    #[test]
    fn pin_roundtrip() {
        let pin = [7u8; 32];
        let encoded = format!("sha256:{}", STANDARD.encode(pin));
        assert_eq!(parse_pin(&encoded).unwrap(), pin);
    }

    #[test]
    fn transport_parsing() {
        assert_eq!(parse_transport(""), RelayTransport::Auto);
        assert_eq!(parse_transport("auto"), RelayTransport::Auto);
        assert_eq!(parse_transport(" QUIC "), RelayTransport::Quic);
        assert_eq!(parse_transport("Tcp"), RelayTransport::Tcp);
        // A typo must not fail every relay session.
        assert_eq!(parse_transport("quicc"), RelayTransport::Auto);
    }

    #[test]
    fn pin_rejects_other_forms() {
        assert!(parse_pin("").is_err());
        assert!(parse_pin(&format!("{}", STANDARD.encode([7u8; 32]))).is_err());
        // 31 bytes is not a SHA-256 digest.
        assert!(parse_pin(&format!("sha256:{}", STANDARD.encode([7u8; 31]))).is_err());
    }

    #[test]
    fn udp_socket_buffers_are_enlarged() {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let (recv, send) = super::configure_udp_buffers(&socket);
        assert!(
            recv.unwrap_or(0) >= 1024 * 1024,
            "expected >= 1 MiB SO_RCVBUF, got {:?}",
            recv
        );
        assert!(
            send.unwrap_or(0) >= 1024 * 1024,
            "expected >= 1 MiB SO_SNDBUF, got {:?}",
            send
        );
    }
}
