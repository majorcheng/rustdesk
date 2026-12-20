//! Multi-candidate UDP hole-punching ("QUIC-ICE Lite").
//!
//! Gathers local host interface addresses, carries them in protobuf unknown field 1001 so the
//! shared `hbb_common` submodule stays untouched, probes all peer candidates in parallel on one
//! unconnected UDP socket, learns peer-reflexive (`prflx`) source addresses, and negotiates
//! Direct QUIC vs legacy KCP within the existing 12-byte `RDP?`/`RDP!` packets.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use hbb_common::{
    bail,
    bytes::{Bytes, BytesMut},
    log,
    protobuf::{SpecialFields, UnknownValueRef},
    tokio::{self, net::UdpSocket, time::Instant},
    AddrMangle, ResultType,
};

use crate::common::{
    is_quic_initial_packet, is_quic_punch_tid, make_quic_punch_tid, punch_packet, punch_tid,
    PUNCH_ACK, PUNCH_PROBE, PUNCH_QUIC_ACK_XOR,
};

pub const FIELD_UDP_CANDIDATES: u32 = 1001;
pub const MAX_CANDIDATES: usize = 8;
pub const MAX_WIRE_BYTES: usize = 256;
pub const DIRECT_UDP_RELAY_HEADSTART: Duration = Duration::from_millis(200);
const MAX_ACTIVE_TARGETS: usize = 16;
const SYMMETRIC_PORT_OFFSETS: [i32; 6] = [1, 2, 3, 4, -1, -2];

pub struct UdpPunchWinner {
    pub peer_addr: SocketAddr,
    pub use_quic: bool,
    pub first_packet: Option<BytesMut>,
}

fn is_ipv4_benchmark_fake_ip(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 198 && (octets[1] == 18 || octets[1] == 19)
}

fn is_ipv6_unicast_link_local(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}

pub fn is_valid_wire_candidate(addr: &SocketAddr) -> bool {
    if addr.port() == 0 {
        return false;
    }
    match addr.ip() {
        IpAddr::V4(ip) => {
            !ip.is_unspecified()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_broadcast()
                && !ip.is_multicast()
                && !is_ipv4_benchmark_fake_ip(ip)
        }
        IpAddr::V6(ip) => {
            !ip.is_unspecified()
                && !ip.is_loopback()
                && !ip.is_multicast()
                && !is_ipv6_unicast_link_local(ip)
        }
    }
}

#[cfg(not(target_os = "ios"))]
fn is_ignored_interface_name(raw: &str) -> bool {
    let name = raw.to_ascii_lowercase();
    const IGNORED: &[&str] = &[
        "docker",
        "veth",
        "br-",
        "virbr",
        "vboxnet",
        "vmnet",
        "wsl",
        "vethernet",
        "hyper-v",
        "loopback",
        "awdl",
        "llw",
        "anpi",
        "ap1",
        "gif",
        "stf",
        "xhc",
    ];
    IGNORED.iter().any(|pat| name.contains(pat))
}

fn candidate_priority(ip: IpAddr) -> u8 {
    match ip {
        IpAddr::V4(v4) if v4.is_private() => 0,
        IpAddr::V4(v4) if v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64 => 1,
        IpAddr::V4(_) => 2,
        IpAddr::V6(_) => 3,
    }
}

#[cfg(not(target_os = "ios"))]
pub fn gather_host_candidates(port: u16) -> Vec<SocketAddr> {
    if port == 0 {
        return Vec::new();
    }
    let mut addrs: Vec<SocketAddr> = Vec::new();
    for iface in default_net::get_interfaces() {
        if !iface.is_up()
            || iface.is_loopback()
            || is_ignored_interface_name(&iface.name)
            || iface
                .friendly_name
                .as_deref()
                .is_some_and(is_ignored_interface_name)
        {
            continue;
        }
        for net in &iface.ipv4 {
            let addr = SocketAddr::new(IpAddr::V4(net.addr), port);
            if is_valid_wire_candidate(&addr) && !addrs.contains(&addr) {
                addrs.push(addr);
            }
        }
        for net in &iface.ipv6 {
            let addr = SocketAddr::new(IpAddr::V6(net.addr), port);
            if is_valid_wire_candidate(&addr) && !addrs.contains(&addr) {
                addrs.push(addr);
            }
        }
    }
    addrs.sort_by_key(|a| candidate_priority(a.ip()));
    addrs.truncate(MAX_CANDIDATES);
    addrs
}

#[cfg(target_os = "ios")]
pub fn gather_host_candidates(_port: u16) -> Vec<SocketAddr> {
    Vec::new()
}

pub fn encode_candidates(addrs: &[SocketAddr]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut count = 0usize;
    for addr in addrs {
        if count >= MAX_CANDIDATES || !is_valid_wire_candidate(addr) {
            continue;
        }
        let encoded = AddrMangle::encode(*addr);
        if encoded.is_empty() || encoded.len() > u8::MAX as usize {
            continue;
        }
        if out.len() + 1 + encoded.len() > MAX_WIRE_BYTES {
            break;
        }
        out.push(encoded.len() as u8);
        out.extend_from_slice(&encoded);
        count += 1;
    }
    out
}

pub fn decode_candidates(bytes: &[u8]) -> Vec<SocketAddr> {
    if bytes.is_empty() || bytes.len() > MAX_WIRE_BYTES {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut idx = 0usize;
    while idx < bytes.len() && out.len() < MAX_CANDIDATES {
        let len = bytes[idx] as usize;
        idx += 1;
        if len == 0 || idx + len > bytes.len() {
            break;
        }
        let addr = AddrMangle::decode(&bytes[idx..idx + len]);
        idx += len;
        if is_valid_wire_candidate(&addr) && !out.contains(&addr) {
            out.push(addr);
        }
    }
    out
}

pub(crate) fn encode_candidate_list_inner(
    addrs: &[SocketAddr],
    allow_loopback: bool,
) -> Vec<Bytes> {
    let mut out = Vec::new();
    for addr in addrs {
        if out.len() >= MAX_CANDIDATES {
            break;
        }
        let valid = if allow_loopback {
            addr.port() > 0 && !addr.ip().is_unspecified()
        } else {
            is_valid_wire_candidate(addr)
        };
        if valid {
            out.push(Bytes::from(AddrMangle::encode(*addr)));
        }
    }
    out
}

pub(crate) fn decode_candidate_list_inner(
    items: &[Bytes],
    allow_loopback: bool,
) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    for raw in items.iter().take(MAX_CANDIDATES) {
        if raw.is_empty() || raw.len() > 64 {
            continue;
        }
        let addr = AddrMangle::decode(raw);
        let valid = if allow_loopback {
            addr.port() > 0 && !addr.ip().is_unspecified()
        } else {
            is_valid_wire_candidate(&addr)
        };
        if valid && !out.contains(&addr) {
            out.push(addr);
        }
    }
    out
}

pub fn attach_candidates(fields: &mut SpecialFields, addrs: &[SocketAddr]) {
    let encoded = encode_candidates(addrs);
    fields.mut_unknown_fields().remove(FIELD_UDP_CANDIDATES);
    if !encoded.is_empty() {
        fields
            .mut_unknown_fields()
            .add_length_delimited(FIELD_UDP_CANDIDATES, encoded);
    }
}

pub fn extract_candidates(fields: &SpecialFields) -> Vec<SocketAddr> {
    match fields.unknown_fields().get(FIELD_UDP_CANDIDATES) {
        Some(UnknownValueRef::LengthDelimited(bytes)) => decode_candidates(bytes),
        _ => Vec::new(),
    }
}

pub fn build_punch_targets(
    primary: Option<SocketAddr>,
    remote_candidates: &[SocketAddr],
    symmetric_hint: bool,
) -> Vec<SocketAddr> {
    let mut targets = Vec::new();
    for &addr in remote_candidates {
        if addr.port() > 0 && !addr.ip().is_unspecified() && !targets.contains(&addr) {
            targets.push(addr);
        }
    }
    if let Some(addr) = primary {
        if addr.port() > 0 && !addr.ip().is_unspecified() && !targets.contains(&addr) {
            targets.push(addr);
        }
        if symmetric_hint {
            append_port_predictions(&mut targets, addr);
        }
    }
    targets
}

fn append_port_predictions(targets: &mut Vec<SocketAddr>, addr: SocketAddr) {
    let IpAddr::V4(v4) = addr.ip() else {
        return;
    };
    if v4.is_private() || v4.is_loopback() || v4.is_link_local() || addr.port() <= 1024 {
        return;
    }
    for delta in SYMMETRIC_PORT_OFFSETS {
        if targets.len() >= 14 {
            break;
        }
        let port = addr.port() as i32 + delta;
        if (1025..=65535).contains(&port) {
            let predicted = SocketAddr::new(IpAddr::V4(v4), port as u16);
            if !targets.contains(&predicted) {
                targets.push(predicted);
            }
        }
    }
}

fn matching_target_for_family(socket: &UdpSocket, addr: SocketAddr) -> Option<SocketAddr> {
    let local = socket.local_addr().ok()?;
    let addr = hbb_common::try_into_v4(addr);
    match (local, addr) {
        (SocketAddr::V4(_), SocketAddr::V4(_)) => Some(addr),
        (SocketAddr::V6(_), SocketAddr::V6(_)) => Some(addr),
        (SocketAddr::V6(_), SocketAddr::V4(v4)) => Some(SocketAddr::new(
            IpAddr::V6(v4.ip().to_ipv6_mapped()),
            v4.port(),
        )),
        (SocketAddr::V4(_), SocketAddr::V6(_)) => None,
    }
}

async fn send_probe_all(socket: &UdpSocket, probe: &[u8], targets: &[SocketAddr]) {
    for &target in targets {
        if let Some(dst) = matching_target_for_family(socket, target) {
            let _ = socket.send_to(probe, dst).await;
        }
    }
}

struct PunchState {
    tid: u64,
    probe: [u8; 12],
    listen: bool,
    targets: Vec<SocketAddr>,
    probes_seen: u32,
    acked: bool,
    peer_quic: bool,
    confirmed_peer: Option<SocketAddr>,
    started: Instant,
}

async fn handle_punch_datagram(
    socket: &UdpSocket,
    state: &mut PunchState,
    pkt: &[u8],
    from: SocketAddr,
) -> Option<UdpPunchWinner> {
    let from = hbb_common::try_into_v4(from);
    if from.ip().is_unspecified() || from.port() == 0 {
        return None;
    }
    let ack = punch_tid(pkt, &PUNCH_ACK);
    if ack == Some(state.tid ^ PUNCH_QUIC_ACK_XOR) || ack == Some(state.tid) {
        if ack == Some(state.tid ^ PUNCH_QUIC_ACK_XOR) {
            state.peer_quic = true;
        }
        state.confirmed_peer = Some(from);
        state.acked = true;
        if !state.listen {
            log::debug!(
                "UDP multi-punch confirmed (quic={}) via {from} in {:?} ({} targets)",
                state.peer_quic,
                state.started.elapsed(),
                state.targets.len()
            );
            return Some(UdpPunchWinner {
                peer_addr: from,
                use_quic: state.peer_quic,
                first_packet: None,
            });
        }
        return None;
    }
    if let Some(peer_tid) = punch_tid(pkt, &PUNCH_PROBE) {
        state.probes_seen += 1;
        let reply_tid = if is_quic_punch_tid(peer_tid) {
            state.peer_quic = true;
            peer_tid ^ PUNCH_QUIC_ACK_XOR
        } else {
            peer_tid
        };
        if let Some(dst) = matching_target_for_family(socket, from) {
            let _ = socket
                .send_to(&punch_packet(&PUNCH_ACK, reply_tid), dst)
                .await;
            if !state.targets.contains(&from) && state.targets.len() < MAX_ACTIVE_TARGETS {
                state.targets.push(from);
                let _ = socket.send_to(&state.probe, dst).await;
            }
        }
        return None;
    }
    if ack.is_none() && !pkt.is_empty() {
        let acceptable = state.confirmed_peer == Some(from)
            || (state.confirmed_peer.is_none()
                && (state.targets.contains(&from)
                    || (state.probes_seen > 0 && is_quic_initial_packet(pkt))));
        if acceptable {
            let use_quic = state.peer_quic || is_quic_initial_packet(pkt);
            log::debug!(
                "UDP multi-punch confirmed by {} bytes from {from} (quic={use_quic}) in {:?}",
                pkt.len(),
                state.started.elapsed()
            );
            return Some(UdpPunchWinner {
                peer_addr: from,
                use_quic,
                first_packet: Some(BytesMut::from(pkt)),
            });
        }
    }
    None
}

pub async fn punch_udp_multi(
    socket: Arc<UdpSocket>,
    initial_targets: &[SocketAddr],
    listen: bool,
    max_time: Duration,
) -> ResultType<UdpPunchWinner> {
    let targets: Vec<SocketAddr> = initial_targets
        .iter()
        .copied()
        .filter(|a| a.port() > 0 && !a.ip().is_unspecified())
        .collect();
    if targets.is_empty() && !listen {
        bail!("UDP multi-candidate punch has no targets");
    }
    let tid = make_quic_punch_tid(hbb_common::rand::random::<u32>());
    let probe = punch_packet(&PUNCH_PROBE, tid);
    let mut data = [0u8; 2048];
    while socket.try_recv_from(&mut data).is_ok() {}

    let mut state = PunchState {
        tid,
        probe,
        listen,
        targets,
        probes_seen: 0,
        acked: false,
        peer_quic: false,
        confirmed_peer: None,
        started: Instant::now(),
    };
    let mut retry_interval = Duration::from_millis(20);
    const MAX_INTERVAL: Duration = Duration::from_millis(200);
    let mut probes_sent = 0u32;
    let mut recv_errors = 0u32;

    if !state.targets.is_empty() {
        send_probe_all(&socket, &state.probe, &state.targets).await;
        probes_sent += 1;
    }
    let deadline = state.started + max_time;
    let mut next_probe = state.started + retry_interval;

    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                bail!(
                    "UDP multi-punch timed out ({} targets, {probes_sent} rounds, {} probes seen, acked={}, {recv_errors} recv errors)",
                    state.targets.len(),
                    state.probes_seen,
                    state.acked
                );
            }
            _ = tokio::time::sleep_until(next_probe) => {
                if !state.targets.is_empty() {
                    send_probe_all(&socket, &state.probe, &state.targets).await;
                    probes_sent += 1;
                }
                retry_interval = std::cmp::min(retry_interval.mul_f64(1.5), MAX_INTERVAL);
                next_probe = Instant::now() + retry_interval;
            }
            res = socket.recv_from(&mut data) => match res {
                Err(e) => {
                    recv_errors += 1;
                    if recv_errors == 1 {
                        log::debug!("UDP multi-punch recv error (treated as loss): {e}");
                    }
                    hbb_common::sleep(0.01).await;
                }
                Ok((n, from)) => {
                    if let Some(winner) = handle_punch_datagram(&socket, &mut state, &data[..n], from).await {
                        return Ok(winner);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "udp_candidates_tests.rs"]
mod tests;
