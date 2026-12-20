//! `quinn::AsyncUdpSocket` adapter over an existing `Arc<tokio::net::UdpSocket>`.
//!
//! Used by NAT-punched QUIC so the already-open UDP mapping can be handed to `quinn`
//! without calling `Arc::try_unwrap` or re-registering an fd with Tokio, while replaying
//! the first datagram consumed by `punch_udp_negotiate` and dropping trailing punch packets.

use std::{
    fmt,
    future::Future,
    io::{self, IoSliceMut},
    net::SocketAddr,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

use hbb_common::{
    bytes::Bytes,
    tokio::{self, net::UdpSocket},
};
use quinn::{
    udp::{RecvMeta, Transmit},
    AsyncUdpSocket, UdpPoller,
};

use crate::quic_relay::configure_tokio_udp_buffers;

struct TokioUdpPoller {
    socket: Arc<UdpSocket>,
    fut: Mutex<Option<Pin<Box<dyn Future<Output = io::Result<()>> + Send>>>>,
}

impl fmt::Debug for TokioUdpPoller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokioUdpPoller").finish_non_exhaustive()
    }
}

impl UdpPoller for TokioUdpPoller {
    fn poll_writable(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let mut guard = self.fut.lock().unwrap_or_else(|e| e.into_inner());
        let fut = guard.get_or_insert_with(|| {
            let socket = self.socket.clone();
            Box::pin(async move { socket.writable().await })
        });
        let res = fut.as_mut().poll(cx);
        if res.is_ready() {
            *guard = None;
        }
        res
    }
}

pub(super) struct TokioUdpQuicSocket {
    socket: Arc<UdpSocket>,
    first: Mutex<Option<(Bytes, SocketAddr)>>,
}

impl fmt::Debug for TokioUdpQuicSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokioUdpQuicSocket").finish_non_exhaustive()
    }
}

impl TokioUdpQuicSocket {
    pub(super) fn new(socket: Arc<UdpSocket>, first: Option<(Bytes, SocketAddr)>) -> Arc<Self> {
        configure_tokio_udp_buffers(&socket);
        Arc::new(Self {
            socket,
            first: Mutex::new(first),
        })
    }
}

impl AsyncUdpSocket for TokioUdpQuicSocket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        Box::pin(TokioUdpPoller {
            socket: self.socket.clone(),
            fut: Mutex::new(None),
        })
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        self.socket
            .try_send_to(transmit.contents, transmit.destination)
            .map(|_| ())
    }

    fn poll_recv(
        &self,
        cx: &mut Context<'_>,
        bufs: &mut [IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        if bufs.is_empty() || meta.is_empty() {
            return Poll::Ready(Ok(0));
        }
        if let Some((pkt, addr)) = self.first.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let n = pkt.len().min(bufs[0].len());
            bufs[0][..n].copy_from_slice(&pkt[..n]);
            meta[0] = RecvMeta {
                addr,
                len: n,
                stride: n,
                ecn: None,
                dst_ip: None,
            };
            return Poll::Ready(Ok(1));
        }
        loop {
            let mut rbuf = tokio::io::ReadBuf::new(&mut bufs[0]);
            let addr = match self.socket.poll_recv_from(cx, &mut rbuf) {
                Poll::Ready(Ok(addr)) => addr,
                Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                Poll::Pending => return Poll::Pending,
            };
            let len = rbuf.filled().len();
            if len == 0 || crate::common::is_punch_control_packet(rbuf.filled()) {
                continue;
            }
            meta[0] = RecvMeta {
                addr,
                len,
                stride: len,
                ecn: None,
                dst_ip: None,
            };
            return Poll::Ready(Ok(1));
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }
}
