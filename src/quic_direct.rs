//! Direct and NAT-punched QUIC transport for RustDesk.
//!
//! Shares `QuicRelayTransport` and `MediaPath` with the relay path so LAN IP direct,
//! same-egress intranet ID direct, and WAN UDP/IPv6 hole-punched sessions all get BBR,
//! unreliable video datagrams with adaptive FEC, input datagrams, and a second QUIC
//! bidirectional stream for bulk traffic.

use std::{
    fmt, io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use hbb_common::{
    anyhow::anyhow,
    base64::{engine::general_purpose::STANDARD, Engine},
    bytes::BytesMut,
    log, socket_client,
    tokio::{self, net::UdpSocket},
    ResultType, Stream,
};
use quinn::{
    congestion::BbrConfig,
    crypto::rustls::{QuicClientConfig, QuicServerConfig},
    ClientConfig, Endpoint, EndpointConfig, Incoming, ServerConfig, TransportConfig,
};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::WebPkiSupportedAlgorithms,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    DigitallySignedStruct, SignatureScheme,
};
use sha2::{Digest, Sha256};

use crate::{
    quic_relay::{
        configure_udp_buffers, QuicMode, QuicRelayTransport, CONNECTION_RECEIVE_WINDOW,
        IDLE_TIMEOUT, KEEP_ALIVE, SEND_WINDOW, STREAM_RECEIVE_WINDOW,
    },
    relay_media::MediaPath,
};

#[path = "quic_direct_udp.rs"]
mod udp_socket;
use udp_socket::TokioUdpQuicSocket;

pub(crate) const DIRECT_ALPN: &[u8] = b"rustdesk-direct/1";
const DIRECT_SNI: &str = "rustdesk-direct";
pub(crate) const SESSION_STREAM_HELLO: &[u8] = b"RDQ1";
pub(crate) const BULK_STREAM_HELLO: &[u8] = b"RDB1";
pub(crate) const DIRECT_QUIC_HEADSTART: Duration = Duration::from_millis(180);
const DATAGRAM_BUFFER_BYTES: usize = 2 * 1024 * 1024;
const DIRECT_MAX_BIDI_STREAMS: u32 = 4;

pub(crate) fn cert_fingerprint(der: &[u8]) -> String {
    format!("quic-sha256:{}", STANDARD.encode(Sha256::digest(der)))
}

pub(crate) fn local_cert_fingerprint() -> ResultType<String> {
    Ok(server_identity()?.fingerprint.clone())
}

struct DirectIdentity {
    server_config: ServerConfig,
    fingerprint: String,
}

static IDENTITY: OnceLock<Result<DirectIdentity, String>> = OnceLock::new();

fn build_transport_config() -> ResultType<Arc<TransportConfig>> {
    let mut transport = TransportConfig::default();
    transport.max_idle_timeout(Some(IDLE_TIMEOUT.try_into()?));
    transport.keep_alive_interval(Some(KEEP_ALIVE));
    transport.congestion_controller_factory(Arc::new(BbrConfig::default()));
    transport.max_concurrent_bidi_streams(DIRECT_MAX_BIDI_STREAMS.into());
    transport.max_concurrent_uni_streams(0u32.into());
    transport.send_window(SEND_WINDOW);
    transport.stream_receive_window(STREAM_RECEIVE_WINDOW.try_into()?);
    transport.receive_window(CONNECTION_RECEIVE_WINDOW.try_into()?);
    transport.datagram_receive_buffer_size(Some(DATAGRAM_BUFFER_BYTES));
    transport.datagram_send_buffer_size(DATAGRAM_BUFFER_BYTES);
    Ok(Arc::new(transport))
}

fn server_identity() -> ResultType<&'static DirectIdentity> {
    let entry = IDENTITY.get_or_init(|| {
        let cert = rcgen::generate_simple_self_signed(vec![DIRECT_SNI.to_owned()])
            .map_err(|e| e.to_string())?;
        let cert_der = CertificateDer::from(cert.cert.der().to_vec());
        let fingerprint = cert_fingerprint(cert_der.as_ref());
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()));
        let mut crypto = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der)
            .map_err(|e| e.to_string())?;
        crypto.alpn_protocols = vec![DIRECT_ALPN.to_vec()];
        let quic_crypto = QuicServerConfig::try_from(crypto).map_err(|e| e.to_string())?;
        let mut server_config = ServerConfig::with_crypto(Arc::new(quic_crypto));
        let transport = build_transport_config().map_err(|e| e.to_string())?;
        server_config.transport_config(transport);
        log::info!("Direct QUIC identity ready ({})", fingerprint);
        Ok(DirectIdentity {
            server_config,
            fingerprint,
        })
    });
    match entry {
        Ok(id) => Ok(id),
        Err(err) => Err(anyhow!("Direct QUIC identity unavailable: {}", err)),
    }
}

struct PeerCertVerifier {
    captured_fp: Arc<Mutex<Option<String>>>,
    supported: WebPkiSupportedAlgorithms,
}

impl PeerCertVerifier {
    fn new(captured_fp: Arc<Mutex<Option<String>>>) -> Self {
        Self {
            captured_fp,
            supported: rustls::crypto::ring::default_provider().signature_verification_algorithms,
        }
    }
}

impl fmt::Debug for PeerCertVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeerCertVerifier").finish_non_exhaustive()
    }
}

impl ServerCertVerifier for PeerCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fail = || rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding);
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
        let fp = cert_fingerprint(end_entity.as_ref());
        let mut slot = self.captured_fp.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(fp);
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

fn direct_client_config() -> ResultType<(ClientConfig, Arc<Mutex<Option<String>>>)> {
    let captured_fp = Arc::new(Mutex::new(None));
    let mut crypto = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PeerCertVerifier::new(captured_fp.clone())))
        .with_no_client_auth();
    crypto.alpn_protocols = vec![DIRECT_ALPN.to_vec()];
    let mut config = ClientConfig::new(Arc::new(QuicClientConfig::try_from(crypto)?));
    config.transport_config(build_transport_config()?);
    Ok((config, captured_fp))
}

#[cfg(unix)]
fn is_dual_stack_v6(socket: &std::net::UdpSocket) -> bool {
    use std::os::unix::io::AsRawFd;
    let mut val: hbb_common::libc::c_int = 1;
    let mut len = std::mem::size_of::<hbb_common::libc::c_int>() as hbb_common::libc::socklen_t;
    let rc = unsafe {
        hbb_common::libc::getsockopt(
            socket.as_raw_fd(),
            hbb_common::libc::IPPROTO_IPV6,
            hbb_common::libc::IPV6_V6ONLY,
            &mut val as *mut _ as *mut hbb_common::libc::c_void,
            &mut len,
        )
    };
    rc == 0 && val == 0
}

fn bind_any_udp(port: u16) -> io::Result<std::net::UdpSocket> {
    #[cfg(unix)]
    if let Ok(sock) = std::net::UdpSocket::bind(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port))) {
        if is_dual_stack_v6(&sock) {
            configure_udp_buffers(&sock);
            return Ok(sock);
        }
    }
    let sock = std::net::UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
    configure_udp_buffers(&sock);
    Ok(sock)
}

pub fn listen_any(port: u16) -> ResultType<Endpoint> {
    let id = server_identity()?;
    let sock = bind_any_udp(port)?;
    let runtime =
        quinn::default_runtime().ok_or_else(|| anyhow!("no async runtime for direct QUIC"))?;
    Ok(Endpoint::new(
        EndpointConfig::default(),
        Some(id.server_config.clone()),
        sock,
        runtime,
    )?)
}

pub fn listen_addr(addr: SocketAddr) -> ResultType<Endpoint> {
    let id = server_identity()?;
    let sock = std::net::UdpSocket::bind(addr)?;
    configure_udp_buffers(&sock);
    let runtime =
        quinn::default_runtime().ok_or_else(|| anyhow!("no async runtime for direct QUIC"))?;
    Ok(Endpoint::new(
        EndpointConfig::default(),
        Some(id.server_config.clone()),
        sock,
        runtime,
    )?)
}

pub async fn accept_incoming(
    incoming: Incoming,
    endpoint_keepalive: Option<Endpoint>,
    timeout: Duration,
) -> ResultType<(Stream, SocketAddr, Arc<MediaPath>)> {
    let local_cert_fp = server_identity()?.fingerprint.clone();
    let (connection, send, recv) = tokio::time::timeout(timeout, async {
        let connection = incoming.await?;
        let (send, mut recv) = connection.accept_bi().await?;
        let mut hello = [0u8; 4];
        recv.read_exact(&mut hello).await?;
        if &hello != SESSION_STREAM_HELLO {
            hbb_common::bail!("unexpected direct QUIC session header");
        }
        Ok::<_, hbb_common::anyhow::Error>((connection, send, recv))
    })
    .await
    .map_err(|_| anyhow!("direct QUIC accept timed out"))??;

    let remote = connection.remote_address();
    let local_addr = endpoint_keepalive
        .as_ref()
        .and_then(|e| e.local_addr().ok())
        .unwrap_or(remote);
    let (stream, transport) = QuicRelayTransport::wrap_direct(
        connection,
        endpoint_keepalive,
        local_addr,
        send,
        recv,
        QuicMode::DirectServer { local_cert_fp },
    );
    let media = crate::relay_media::spawn_unregistered(transport, remote);
    Ok((stream, remote, media))
}

pub async fn accept_one_or_pending(
    endpoint: Option<Endpoint>,
    per_conn_timeout: Duration,
) -> (Stream, SocketAddr, Arc<MediaPath>) {
    let Some(ep) = endpoint else {
        return std::future::pending().await;
    };
    while let Some(incoming) = ep.accept().await {
        match accept_incoming(incoming, Some(ep.clone()), per_conn_timeout).await {
            Ok(res) => return res,
            Err(err) => log::debug!("Direct QUIC accept skipped: {}", err),
        }
    }
    std::future::pending().await
}

pub async fn accept_from_punched_udp(
    socket: Arc<UdpSocket>,
    peer_addr: SocketAddr,
    first_pkt: Option<BytesMut>,
    timeout: Duration,
) -> ResultType<(Stream, Arc<MediaPath>)> {
    let id = server_identity()?;
    let runtime =
        quinn::default_runtime().ok_or_else(|| anyhow!("no async runtime for punched QUIC"))?;
    let abstract_sock =
        TokioUdpQuicSocket::new(socket, first_pkt.map(|pkt| (pkt.freeze(), peer_addr)));
    let endpoint = Endpoint::new_with_abstract_socket(
        EndpointConfig::default(),
        Some(id.server_config.clone()),
        abstract_sock,
        runtime,
    )?;
    let incoming = tokio::time::timeout(timeout, endpoint.accept())
        .await
        .map_err(|_| anyhow!("punched QUIC accept timed out"))?
        .ok_or_else(|| anyhow!("punched QUIC endpoint closed"))?;
    let (stream, _, media) = accept_incoming(incoming, Some(endpoint), timeout).await?;
    Ok((stream, media))
}

async fn finish_client_connect(
    endpoint: Endpoint,
    addr: SocketAddr,
    timeout: Duration,
) -> ResultType<(Stream, Arc<QuicRelayTransport>)> {
    let (config, fp_slot) = direct_client_config()?;
    let (connection, send, recv) = tokio::time::timeout(timeout, async {
        let connection = endpoint.connect_with(config, addr, DIRECT_SNI)?.await?;
        let (mut send, recv) = connection.open_bi().await?;
        send.write_all(SESSION_STREAM_HELLO).await?;
        Ok::<_, hbb_common::anyhow::Error>((connection, send, recv))
    })
    .await
    .map_err(|_| anyhow!("direct QUIC connect timed out"))??;

    let peer_cert_fp = fp_slot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| anyhow!("direct QUIC peer certificate fingerprint missing"))?;
    let local_addr = endpoint.local_addr().unwrap_or(addr);
    Ok(QuicRelayTransport::wrap_direct(
        connection,
        Some(endpoint),
        local_addr,
        send,
        recv,
        QuicMode::DirectClient { peer_cert_fp },
    ))
}

pub async fn connect_addr_unregistered(
    addr: SocketAddr,
    timeout: Duration,
) -> ResultType<(Stream, Arc<QuicRelayTransport>)> {
    let bind: SocketAddr = if addr.is_ipv6() {
        SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
    } else {
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
    };
    let sock = std::net::UdpSocket::bind(bind)?;
    configure_udp_buffers(&sock);
    let runtime =
        quinn::default_runtime().ok_or_else(|| anyhow!("no async runtime for direct QUIC"))?;
    let endpoint = Endpoint::new(EndpointConfig::default(), None, sock, runtime)?;
    finish_client_connect(endpoint, addr, timeout).await
}

pub async fn connect_from_punched_udp(
    socket: Arc<UdpSocket>,
    peer_addr: SocketAddr,
    timeout: Duration,
) -> ResultType<(Stream, Arc<QuicRelayTransport>)> {
    let runtime =
        quinn::default_runtime().ok_or_else(|| anyhow!("no async runtime for punched QUIC"))?;
    let abstract_sock = TokioUdpQuicSocket::new(socket, None);
    let endpoint = Endpoint::new_with_abstract_socket(
        EndpointConfig::default(),
        None,
        abstract_sock,
        runtime,
    )?;
    finish_client_connect(endpoint, peer_addr, timeout).await
}

fn commit_client_quic(
    stream: Stream,
    transport: Arc<QuicRelayTransport>,
) -> (Stream, &'static str) {
    crate::relay_media::spawn(transport, stream.local_addr());
    (stream, "QUIC")
}

pub async fn connect_target_or_tcp(
    target: &str,
    local_tcp_bind: Option<SocketAddr>,
    timeout_ms: u64,
) -> ResultType<(Stream, &'static str)> {
    let resolved = tokio::net::lookup_host(target)
        .await
        .ok()
        .and_then(|mut it| it.next());
    let Some(addr) = resolved else {
        let tcp = socket_client::connect_tcp_local(target, local_tcp_bind, timeout_ms).await?;
        return Ok((tcp, "TCP"));
    };

    let quic_fut = connect_addr_unregistered(addr, Duration::from_millis(timeout_ms));
    tokio::pin!(quic_fut);

    let headstart_done = tokio::select! {
        res = &mut quic_fut => match res {
            Ok((stream, transport)) => return Ok(commit_client_quic(stream, transport)),
            Err(err) => {
                log::debug!("Direct QUIC to {} failed ({}), falling back to TCP", target, err);
                let tcp = socket_client::connect_tcp_local(target, local_tcp_bind, timeout_ms).await?;
                return Ok((tcp, "TCP"));
            }
        },
        _ = tokio::time::sleep(DIRECT_QUIC_HEADSTART) => true,
    };

    debug_assert!(headstart_done);
    let tcp_fut = socket_client::connect_tcp_local(target, local_tcp_bind, timeout_ms);
    tokio::pin!(tcp_fut);

    tokio::select! {
        res = &mut quic_fut => match res {
            Ok((stream, transport)) => Ok(commit_client_quic(stream, transport)),
            Err(_) => Ok((tcp_fut.await?, "TCP")),
        },
        res = &mut tcp_fut => match res {
            Ok(tcp) => Ok((tcp, "TCP")),
            Err(tcp_err) => match quic_fut.await {
                Ok((stream, transport)) => Ok(commit_client_quic(stream, transport)),
                Err(_) => Err(tcp_err),
            },
        },
    }
}

#[cfg(test)]
#[path = "quic_direct_tests.rs"]
mod tests;
