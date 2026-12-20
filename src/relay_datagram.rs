//! Unreliable media path over the QUIC relay transport.
//!
//! A media frame is split into chunks, each chunk into shards across QUIC DATAGRAM
//! frames, and each shard group carries two Reed-Solomon parity shards so losing a couple
//! of datagrams does not cost the frame. A group only uses the shards its bytes reach, so
//! a small frame costs a few datagrams instead of padding a whole group onto the wire. The
//! datagrams travel end to end: the relay forwards them between the paired peers and never
//! reassembles them itself.
//!
//! Nothing here depends on the protobuf wire format. Support is negotiated by probing the
//! datagram channel directly, so a peer that does not know this protocol simply never
//! answers, and the caller keeps media on the reliable stream.

use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

/// Bumped when the frame layout changes in a way older peers cannot skip. A peer of
/// another version ignores the probe, so both sides stay on the reliable stream.
const VERSION: u8 = 2;

const KIND_PROBE: u8 = 1;
const KIND_PROBE_ACK: u8 = 2;
const KIND_PROBE_NACK: u8 = 3;
const KIND_DATA: u8 = 4;
/// A single message that fits one datagram, for state a lost copy simply supersedes.
const KIND_MESSAGE: u8 = 5;

/// Most data shards one group may carry. 16 keeps the header overhead near 3% at
/// 1200-byte datagrams while staying inside the two-parity budget below.
const SHARD_COUNT: u8 = 16;
/// Parity shards per group in legacy mode. Two recovers any two lost shards of the group.
const PARITY_COUNT: u8 = 2;
/// Maximum parity shards supported in adaptive Cauchy MDS FEC mode.
pub const MAX_PARITY_COUNT: u8 = 4;

/// Frames kept behind the last frame that completed. Anything further back can no longer
/// arrive in time for the live stream, and keeping it would grow the maps without bound.
const MAX_FRAME_WINDOW: u64 = 64;
/// Most chunks one frame may declare, which bounds the buffer a peer can ask for.
const MAX_CHUNKS: u16 = 256;

/// Smallest end-to-end datagram size worth using; below this a group costs more in
/// headers than it gains.
pub const MIN_USABLE_MTU: usize = 900;

/// Peer's server loop drains `KIND_MESSAGE` datagrams (mouse moves, heartbeats, loss feedback).
pub const CAP_INPUT_DATAGRAM: u8 = 1 << 0;
/// Peer supports per-frame adaptive FEC parity (1..=4) encoded in bits 5..=7 of header byte 15.
pub const CAP_ADAPTIVE_FEC: u8 = 1 << 1;

/// Bounded hold time for an out-of-order completed frame while an earlier frame's shards are still
/// arriving. Prevents a fast small delta frame from immediately abandoning an in-flight larger one.
pub const REORDER_WAIT: Duration = Duration::from_millis(20);

/// `version, kind, frame_id, group_seq, index, count, total_len, chunk_len, chunks, len`.
const DATA_HEADER: usize = 26;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame<'a> {
    /// Sender's usable datagram size, asking whether the peer takes media this way.
    Probe {
        mtu: usize,
    },
    /// Peer accepts; `mtu` is the peer's own limit, so the sender takes the minimum.
    ProbeAck {
        mtu: usize,
    },
    ProbeNack,
    Data(Shard<'a>),
    /// A whole message in one datagram: small, ordered only against itself, and useless
    /// once the peer has a newer one.
    Message(&'a [u8]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shard<'a> {
    /// Identifies one media frame; every chunk of it shares this id.
    pub frame_id: u64,
    /// Which chunk of the frame this shard belongs to.
    pub group_seq: u32,
    /// `0..count` are data shards, `count..count + parity_count` are parity shards.
    pub index: u8,
    /// Data shards in this group; the parity shards follow it.
    pub count: u8,
    /// Parity shards in this group (`2` for legacy tag 0, `1..=4` for adaptive Cauchy tags).
    pub parity_count: u8,
    /// Whether parity shards use the adaptive Cauchy MDS matrix (`tag != 0`).
    pub adaptive_fec: bool,
    /// Length of the whole frame, before chunking and padding.
    pub total_len: u32,
    /// Length of this chunk, before padding.
    pub chunk_len: u16,
    /// Number of chunks the frame was split into.
    pub chunks: u16,
    pub payload: &'a [u8],
}

pub fn encode_probe(mtu: usize) -> Vec<u8> {
    let mut out = vec![VERSION, KIND_PROBE, 0, 0];
    out[2..4].copy_from_slice(&(mtu as u16).to_be_bytes());
    out
}

pub fn encode_probe_with_caps(mtu: usize, caps: u8) -> Vec<u8> {
    let mut out = encode_probe(mtu);
    out.push(caps);
    out
}

pub fn encode_probe_ack(mtu: usize) -> Vec<u8> {
    let mut out = vec![VERSION, KIND_PROBE_ACK, 0, 0];
    out[2..4].copy_from_slice(&(mtu as u16).to_be_bytes());
    out
}

pub fn encode_probe_ack_with_caps(mtu: usize, caps: u8) -> Vec<u8> {
    let mut out = encode_probe_ack(mtu);
    out.push(caps);
    out
}

/// Optional capability bitmask appended as byte 4 of `KIND_PROBE` / `KIND_PROBE_ACK`.
/// Older `VERSION = 2` peers send 4-byte probes and ignore byte 4, returning `0` here.
pub fn parse_probe_caps(buf: &[u8]) -> u8 {
    if buf.first() == Some(&VERSION) && matches!(buf.get(1), Some(&KIND_PROBE | &KIND_PROBE_ACK)) {
        buf.get(4).copied().unwrap_or(0)
    } else {
        0
    }
}

pub fn encode_probe_nack() -> Vec<u8> {
    vec![VERSION, KIND_PROBE_NACK]
}

pub fn encode_message(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 2);
    out.extend_from_slice(&[VERSION, KIND_MESSAGE]);
    out.extend_from_slice(payload);
    out
}

pub fn parse(buf: &[u8]) -> Option<Frame<'_>> {
    let (&version, rest) = buf.split_first()?;
    if version != VERSION {
        return None;
    }
    let (&kind, rest) = rest.split_first()?;
    match kind {
        KIND_PROBE | KIND_PROBE_ACK => {
            let mtu = u16::from_be_bytes(rest.get(0..2)?.try_into().ok()?) as usize;
            Some(if kind == KIND_PROBE {
                Frame::Probe { mtu }
            } else {
                Frame::ProbeAck { mtu }
            })
        }
        KIND_PROBE_NACK => Some(Frame::ProbeNack),
        KIND_MESSAGE if !rest.is_empty() => Some(Frame::Message(rest)),
        KIND_DATA => {
            let frame_id = u64::from_be_bytes(rest.get(0..8)?.try_into().ok()?);
            let group_seq = u32::from_be_bytes(rest.get(8..12)?.try_into().ok()?);
            let index = *rest.get(12)?;
            let raw_count = *rest.get(13)?;
            let tag = (raw_count >> 5) & 0x07;
            let count = raw_count & 0x1F;
            let (parity_count, adaptive_fec) = match tag {
                0 => (PARITY_COUNT, false),
                1..=4 => (tag, true),
                _ => return None,
            };
            let total_len = u32::from_be_bytes(rest.get(14..18)?.try_into().ok()?);
            let chunk_len = u16::from_be_bytes(rest.get(18..20)?.try_into().ok()?);
            let chunks = u16::from_be_bytes(rest.get(20..22)?.try_into().ok()?);
            let len = u16::from_be_bytes(rest.get(22..24)?.try_into().ok()?) as usize;
            let payload = rest.get(24..24 + len)?;
            let total = count as usize + parity_count as usize;
            if !(1..=SHARD_COUNT).contains(&count)
                || index as usize >= total
                || group_seq >= chunks as u32
                || chunks == 0
                || chunks > MAX_CHUNKS
            {
                return None;
            }
            // The frame cannot be longer than the shards its chunks could carry; a chunk
            // may use the full group width even when this one does not.
            let bound = (chunks as usize)
                .saturating_mul(SHARD_COUNT as usize)
                .saturating_mul(len);
            if total_len as usize > bound {
                return None;
            }
            Some(Frame::Data(Shard {
                frame_id,
                group_seq,
                index,
                count,
                parity_count,
                adaptive_fec,
                total_len,
                chunk_len,
                chunks,
                payload,
            }))
        }
        _ => None,
    }
}

/// Payload bytes each shard carries at `mtu`.
pub fn shard_capacity(mtu: usize) -> usize {
    mtu.saturating_sub(DATA_HEADER)
}

/// Largest frame one group can carry at `mtu`.
fn group_capacity(mtu: usize) -> usize {
    shard_capacity(mtu) * SHARD_COUNT as usize
}

/// Split `payload` into datagram-sized shards, chunked into groups of up to
/// `SHARD_COUNT` shards.
///
/// A shard is zero-padded to its group, so callers must not depend on datagram length to
/// recover the payload; `chunk_len` and `total_len` carry the real sizes.
pub fn shard_payload(frame_id: u64, payload: &[u8], mtu: usize) -> Vec<Vec<u8>> {
    shard_payload_with_parity(frame_id, payload, mtu, None)
}

/// Split `payload` into datagram-sized shards. When `adaptive_parity` is `None`, encodes
/// legacy `16+2` Vandermonde (`tag=0`) for full compatibility with older `VERSION=2` peers.
/// When `Some(p)` (`1..=4`), encodes Cauchy MDS parity with tag `p` in bits 5..=7 of byte 15.
pub fn shard_payload_with_parity(
    frame_id: u64,
    payload: &[u8],
    mtu: usize,
    adaptive_parity: Option<u8>,
) -> Vec<Vec<u8>> {
    let capacity = group_capacity(mtu);
    let chunks = payload.len().div_ceil(capacity).max(1);
    let parity_per_group = adaptive_parity
        .map(|p| p.clamp(1, MAX_PARITY_COUNT) as usize)
        .unwrap_or(PARITY_COUNT as usize);
    let mut out = Vec::with_capacity(chunks * (SHARD_COUNT as usize + parity_per_group));
    for (seq, chunk) in payload.chunks(capacity).enumerate() {
        out.extend(shard_chunk(
            frame_id,
            seq as u32,
            chunk,
            payload.len() as u32,
            chunks as u16,
            mtu,
            adaptive_parity,
        ));
    }
    if payload.is_empty() {
        out.extend(shard_chunk(frame_id, 0, &[], 0, 1, mtu, adaptive_parity));
    }
    out
}

fn shard_chunk(
    frame_id: u64,
    group_seq: u32,
    chunk: &[u8],
    total_len: u32,
    chunks: u16,
    mtu: usize,
    adaptive_parity: Option<u8>,
) -> Vec<Vec<u8>> {
    let capacity = shard_capacity(mtu).max(1);
    // Only the shards this chunk's bytes reach are sent; a short last chunk would
    // otherwise pad a whole group of zeroes onto the wire.
    let count = chunk
        .len()
        .div_ceil(capacity)
        .clamp(1, SHARD_COUNT as usize);
    let (parity_count, adaptive_fec, wire_count) = match adaptive_parity {
        Some(p) => {
            let p_cnt = p.clamp(1, MAX_PARITY_COUNT);
            (p_cnt as usize, true, (p_cnt << 5) | (count as u8))
        }
        None => (PARITY_COUNT as usize, false, count as u8),
    };
    // A frame that fits one group sizes its shards to the bytes it carries, so a small
    // frame costs short datagrams instead of full-size ones padded with zeroes. A frame
    // over several groups keeps full-size shards, which keeps its length bound a single
    // number and wastes at most one shard on its last chunk.
    let shard_len = if chunks == 1 {
        chunk.len().div_ceil(count).clamp(1, capacity)
    } else {
        capacity
    };
    let mut data = vec![0u8; shard_len * count];
    let copy = chunk.len().min(data.len());
    data[..copy].copy_from_slice(&chunk[..copy]);

    let mut out = Vec::with_capacity(count + parity_count);
    for i in 0..count {
        let piece = &data[i * shard_len..(i + 1) * shard_len];
        out.push(data_frame(
            frame_id,
            group_seq,
            i as u8,
            total_len,
            chunk.len() as u16,
            chunks,
            wire_count,
            piece,
        ));
    }
    for p in 0..parity_count {
        let mut parity = vec![0u8; shard_len];
        for i in 0..count {
            let coef = if adaptive_fec {
                gf::cauchy(p, i)
            } else {
                gf::pat(count + p, i)
            };
            let piece = &data[i * shard_len..(i + 1) * shard_len];
            for (dst, src) in parity.iter_mut().zip(piece) {
                *dst ^= gf::mul(coef, *src);
            }
        }
        out.push(data_frame(
            frame_id,
            group_seq,
            (count + p) as u8,
            total_len,
            chunk.len() as u16,
            chunks,
            wire_count,
            &parity,
        ));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn data_frame(
    frame_id: u64,
    group_seq: u32,
    index: u8,
    total_len: u32,
    chunk_len: u16,
    chunks: u16,
    count: u8,
    payload: &[u8],
) -> Vec<u8> {
    let mut out = vec![0u8; DATA_HEADER + payload.len()];
    out[0] = VERSION;
    out[1] = KIND_DATA;
    out[2..10].copy_from_slice(&frame_id.to_be_bytes());
    out[10..14].copy_from_slice(&group_seq.to_be_bytes());
    out[14] = index;
    out[15] = count;
    out[16..20].copy_from_slice(&total_len.to_be_bytes());
    out[20..22].copy_from_slice(&chunk_len.to_be_bytes());
    out[22..24].copy_from_slice(&chunks.to_be_bytes());
    out[24..26].copy_from_slice(&(payload.len() as u16).to_be_bytes());
    out[26..].copy_from_slice(payload);
    out
}

#[derive(Default)]
struct Group {
    shards: HashMap<u8, Vec<u8>>,
    /// Declared shard size, taken from the first shard; shards of another size are dropped.
    shard_len: usize,
    /// Data shards in the group, taken from the first shard; a group is one geometry.
    count: u8,
    /// Parity shards in the group, taken from the first shard.
    parity_count: u8,
    /// Whether parity rows use adaptive Cauchy MDS coefficients.
    adaptive_fec: bool,
}

/// Rebuilds frames from shards: groups first, then the chunks of each frame.
#[derive(Default)]
pub struct Reassembler {
    groups: HashMap<(u64, u32), Group>,
    frames: HashMap<u64, Partial>,
    /// Completed frames waiting briefly for an earlier frame to finish reassembly.
    ready: BTreeMap<u64, Vec<u8>>,
    /// When the oldest pending gap in `ready` first appeared.
    gap_since: Option<Instant>,
    /// Highest frame id already delivered, so late shards are dropped instead of buffered.
    finished: u64,
    /// Frames rebuilt in full since a caller last read this.
    pub completed: u64,
    /// Frames given up on because too much of them was lost.
    pub abandoned: u64,
    /// Shards received, counted before any decision is made about them.
    pub shards: u64,
}

struct Partial {
    chunks: Vec<Option<Vec<u8>>>,
    total_len: usize,
}

/// A media frame rebuilt from its shards.
pub struct Complete {
    /// Frame id from the wire. The sender numbers the frames it publishes, so a break in
    /// the sequence is a frame that never arrived.
    pub id: u64,
    /// Frames the sender published between the previous frame delivered here and this one
    /// that never arrived. Frames delivered out of order are not counted: their id is
    /// already below `finished`, so their shards are dropped as stale instead.
    pub gap: u64,
    pub payload: Vec<u8>,
}

impl Reassembler {
    pub fn push(&mut self, shard: Shard<'_>) -> Option<Complete> {
        let (id, payload) = self.ingest_shard(shard)?;
        let gap = id - self.finished - 1;
        self.finished = id;
        self.completed += 1;
        // Frames older than this one can never complete now, and their shards would
        // otherwise sit in the maps for the rest of the session.
        self.drop_before(self.finished);
        Some(Complete { id, gap, payload })
    }

    /// Reassemble `shard` with bounded out-of-order tolerance (`REORDER_WAIT`).
    /// Contiguous frames are delivered with zero delay; an early-completing later frame
    /// waits briefly so an in-flight larger predecessor is not destroyed prematurely.
    pub fn push_reordered(&mut self, shard: Shard<'_>, now: Instant) -> Vec<Complete> {
        let mut out = Vec::new();
        if let Some((id, payload)) = self.ingest_shard(shard) {
            self.ready.insert(id, payload);
            self.completed += 1;
            self.drain_contiguous(now, &mut out);
        }
        self.expire_ready(now, &mut out);
        out
    }

    /// Flush any held out-of-order frames whose missing predecessor timed out.
    pub fn expire_reordered(&mut self, now: Instant) -> Vec<Complete> {
        let mut out = Vec::new();
        self.expire_ready(now, &mut out);
        out
    }

    /// Whether completed frames are waiting for an earlier frame to arrive.
    pub fn has_pending_gap(&self) -> bool {
        !self.ready.is_empty()
    }

    fn ingest_shard(&mut self, shard: Shard<'_>) -> Option<(u64, Vec<u8>)> {
        self.shards += 1;
        if shard.frame_id <= self.finished || self.ready.contains_key(&shard.frame_id) {
            return None;
        }
        if self.frames.get(&shard.frame_id).is_some_and(|p| {
            p.chunks
                .get(shard.group_seq as usize)
                .is_some_and(Option::is_some)
        }) {
            return None;
        }
        // A frame far behind the last completed one can never be useful any more; retire
        // it so a run of lost frames does not keep its shards for the whole session.
        if shard.frame_id - self.finished > MAX_FRAME_WINDOW {
            self.drop_before(shard.frame_id - MAX_FRAME_WINDOW - 1);
        }
        let key = (shard.frame_id, shard.group_seq);
        let len = shard.payload.len();
        let group = self.groups.entry(key).or_insert_with(|| Group {
            shards: HashMap::new(),
            shard_len: len,
            count: shard.count,
            parity_count: shard.parity_count,
            adaptive_fec: shard.adaptive_fec,
        });
        if group.shard_len != len
            || group.count != shard.count
            || group.parity_count != shard.parity_count
            || group.adaptive_fec != shard.adaptive_fec
        {
            // A different shard size or group width means the peer changed MTU mid-frame;
            // nothing in this group can be rebuilt consistently any more.
            self.abandon(shard.frame_id);
            return None;
        }
        group.shards.insert(shard.index, shard.payload.to_vec());

        let parity_count = shard.parity_count as usize;
        let total = shard.count as usize + parity_count;
        let have = self.groups.get(&key).map(|g| g.shards.len()).unwrap_or(0);
        if total.saturating_sub(have) > parity_count {
            // Still missing more shards than the parity could rebuild; the rest of the
            // group may yet arrive, so keep it until a later frame retires this one.
            return None;
        }
        let Some(chunk) = self.solve(key, shard) else {
            self.abandon(shard.frame_id);
            return None;
        };
        self.take_frame(shard, chunk)
    }

    fn drain_contiguous(&mut self, now: Instant, out: &mut Vec<Complete>) {
        let before = self.finished;
        while let Some(payload) = self.ready.remove(&(self.finished + 1)) {
            self.finished += 1;
            out.push(Complete {
                id: self.finished,
                gap: 0,
                payload,
            });
        }
        if self.finished > before {
            self.drop_before(self.finished);
            self.gap_since = (!self.ready.is_empty()).then_some(now);
        } else if !self.ready.is_empty() {
            self.gap_since.get_or_insert(now);
        }
    }

    fn expire_ready(&mut self, now: Instant, out: &mut Vec<Complete>) {
        while let Some(&first_id) = self.ready.keys().next() {
            let timed_out = self
                .gap_since
                .map_or(false, |t| now.saturating_duration_since(t) >= REORDER_WAIT);
            let window_exceeded = first_id.saturating_sub(self.finished) > MAX_FRAME_WINDOW;
            if !timed_out && !window_exceeded {
                break;
            }
            let Some(payload) = self.ready.remove(&first_id) else {
                break;
            };
            let gap = first_id - self.finished - 1;
            self.finished = first_id;
            self.drop_before(self.finished);
            out.push(Complete {
                id: first_id,
                gap,
                payload,
            });
            self.drain_contiguous(now, out);
        }
    }

    fn abandon(&mut self, frame_id: u64) {
        if self.frames.remove(&frame_id).is_some() {
            self.abandoned += 1;
        }
        self.groups.retain(|(id, _), _| *id != frame_id);
    }

    fn solve(&mut self, key: (u64, u32), shard: Shard<'_>) -> Option<Vec<u8>> {
        let group = self.groups.remove(&key)?;
        let shard_len = group.shard_len;
        let count = group.count as usize;
        let mut data: Vec<Option<Vec<u8>>> = vec![None; count];
        for i in 0..count {
            if let Some(bytes) = group.shards.get(&(i as u8)) {
                data[i] = Some(bytes.clone());
            }
        }
        let missing: Vec<usize> = (0..count).filter(|i| data[*i].is_none()).collect();
        if !missing.is_empty() {
            let recovered = reconstruct(
                &group.shards,
                &data,
                &missing,
                shard_len,
                count,
                group.parity_count as usize,
                group.adaptive_fec,
            )?;
            for (k, idx) in missing.iter().enumerate() {
                data[*idx] = Some(recovered[k].clone());
            }
        }
        let mut out = Vec::with_capacity(shard_len * count);
        for chunk in data {
            out.extend_from_slice(&chunk?);
        }
        let chunk_len = shard.chunk_len as usize;
        if chunk_len > out.len() {
            return None;
        }
        out.truncate(chunk_len);
        Some(out)
    }

    fn take_frame(&mut self, shard: Shard<'_>, chunk: Vec<u8>) -> Option<(u64, Vec<u8>)> {
        let partial = self
            .frames
            .entry(shard.frame_id)
            .or_insert_with(|| Partial {
                chunks: vec![None; shard.chunks as usize],
                total_len: shard.total_len as usize,
            });
        if partial.chunks.len() != shard.chunks as usize
            || partial.total_len != shard.total_len as usize
        {
            self.abandon(shard.frame_id);
            return None;
        }
        partial.chunks[shard.group_seq as usize] = Some(chunk);
        if partial.chunks.iter().any(|c| c.is_none()) {
            return None;
        }
        let mut partial = self.frames.remove(&shard.frame_id)?;
        self.groups.retain(|(id, _), _| *id != shard.frame_id);
        let mut payload = Vec::with_capacity(partial.total_len);
        for chunk in partial.chunks.drain(..).flatten() {
            payload.extend_from_slice(&chunk);
        }
        if payload.len() != partial.total_len {
            return None;
        }
        Some((shard.frame_id, payload))
    }

    fn drop_before(&mut self, finished: u64) {
        // A frame removed here never completed, so it counts as lost; an id can appear in
        // both maps, and must still count once.
        let mut stale: Vec<u64> = Vec::new();
        self.groups.retain(|(id, _), _| {
            if *id > finished {
                return true;
            }
            if !stale.contains(id) {
                stale.push(*id);
            }
            false
        });
        self.frames.retain(|id, _| {
            if *id > finished {
                return true;
            }
            if !stale.contains(id) {
                stale.push(*id);
            }
            false
        });
        self.abandoned += stale.len() as u64;
    }
}

/// Recover the missing data shards from the parity shards that arrived.
///
/// Each parity shard `p` satisfies `parity_p = sum_j coef(p, j) * data_j` over GF(256).
/// Moving the shards that did arrive to the right-hand side leaves a square system in the
/// missing shards, which is solved by Gauss-Jordan elimination.
fn reconstruct(
    shards: &HashMap<u8, Vec<u8>>,
    data: &[Option<Vec<u8>>],
    missing: &[usize],
    shard_len: usize,
    count: usize,
    parity_count: usize,
    adaptive_fec: bool,
) -> Option<Vec<Vec<u8>>> {
    let m = missing.len();
    let mut matrix: Vec<Vec<u8>> = Vec::with_capacity(m);
    let mut rhs: Vec<Vec<u8>> = Vec::with_capacity(m);
    for p in 0..parity_count {
        let Some(parity) = shards.get(&((count + p) as u8)) else {
            continue;
        };
        let coef = |j: usize| {
            if adaptive_fec {
                gf::cauchy(p, j)
            } else {
                gf::pat(count + p, j)
            }
        };
        let row: Vec<u8> = missing.iter().map(|&j| coef(j)).collect();
        let mut acc = parity.clone();
        for (j, bytes) in data.iter().enumerate() {
            let Some(bytes) = bytes else { continue };
            let c = coef(j);
            if c != 0 {
                for (dst, src) in acc.iter_mut().zip(bytes) {
                    *dst ^= gf::mul(c, *src);
                }
            }
        }
        matrix.push(row);
        rhs.push(acc);
        if matrix.len() == m {
            break;
        }
    }
    if matrix.len() < m {
        return None;
    }
    for col in 0..m {
        let pivot = (col..m).find(|r| matrix[*r][col] != 0)?;
        matrix.swap(col, pivot);
        rhs.swap(col, pivot);
        let inv = gf::inv(matrix[col][col]);
        for k in 0..m {
            matrix[col][k] = gf::mul(matrix[col][k], inv);
        }
        for k in 0..shard_len {
            rhs[col][k] = gf::mul(rhs[col][k], inv);
        }
        for r in 0..m {
            if r == col {
                continue;
            }
            let factor = matrix[r][col];
            if factor == 0 {
                continue;
            }
            for k in 0..m {
                matrix[r][k] ^= gf::mul(factor, matrix[col][k]);
            }
            for k in 0..shard_len {
                rhs[r][k] ^= gf::mul(factor, rhs[col][k]);
            }
        }
    }
    Some(rhs)
}

mod gf {
    /// Multiply in GF(2^8) modulo x^8 + x^4 + x^3 + x^2 + 1.
    pub fn mul(mut a: u8, mut b: u8) -> u8 {
        let mut acc = 0u8;
        for _ in 0..8 {
            if b & 1 != 0 {
                acc ^= a;
            }
            let carry = a & 0x80;
            a <<= 1;
            if carry != 0 {
                a ^= 0x1d;
            }
            b >>= 1;
        }
        acc
    }

    pub fn pow(mut base: u8, mut exp: usize) -> u8 {
        let mut acc = 1u8;
        while exp > 0 {
            if exp & 1 == 1 {
                acc = mul(acc, base);
            }
            base = mul(base, base);
            exp >>= 1;
        }
        acc
    }

    /// Coefficient of data shard `col` in parity row `row`: a Vandermonde evaluation at
    /// the distinct point `row + 1`.
    pub fn pat(row: usize, col: usize) -> u8 {
        pow(row as u8 + 1, col)
    }

    /// Cauchy MDS coefficient `1 / ((parity_row | 0x20) ^ data_col)` in GF(2^8).
    /// Disjoint row (`0x20..0x24`) and column (`0x00..0x0f`) sets guarantee every square
    /// submatrix up to 16x4 is nonsingular.
    pub fn cauchy(parity_row: usize, col: usize) -> u8 {
        inv(((parity_row as u8) | 0x20) ^ (col as u8))
    }

    pub fn inv(a: u8) -> u8 {
        // a^254 is the inverse for every non-zero element; zero has none, and the
        // elimination above never selects a zero pivot.
        pow(a, 254)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MTU: usize = 1200;

    fn frames(payload: &[u8]) -> Vec<Vec<u8>> {
        shard_payload(1, payload, MTU)
    }

    fn parsed(bufs: &[Vec<u8>]) -> Vec<Shard<'_>> {
        bufs.iter()
            .filter_map(|buf| match parse(buf) {
                Some(Frame::Data(shard)) => Some(shard),
                _ => None,
            })
            .collect()
    }

    fn payload_of(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    fn run(payload: &[u8], drop_indexes: &[u8]) -> Option<Vec<u8>> {
        let bufs = frames(payload);
        let mut r = Reassembler::default();
        for shard in parsed(&bufs)
            .into_iter()
            .filter(|s| !drop_indexes.contains(&s.index))
        {
            if let Some(frame) = r.push(shard) {
                return Some(frame.payload);
            }
        }
        None
    }

    #[test]
    fn probe_roundtrip() {
        assert_eq!(parse(&encode_probe(1200)), Some(Frame::Probe { mtu: 1200 }));
        assert_eq!(
            parse(&encode_probe_ack(1300)),
            Some(Frame::ProbeAck { mtu: 1300 })
        );
        assert_eq!(parse(&encode_probe_nack()), Some(Frame::ProbeNack));
    }

    #[test]
    fn parse_rejects_bad_input() {
        assert_eq!(parse(&[9, KIND_PROBE, 0, 0]), None);
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[VERSION]), None);
        assert_eq!(parse(&[VERSION, KIND_DATA, 0]), None);
    }

    #[test]
    fn shards_fit_mtu() {
        for buf in frames(&payload_of(group_capacity(MTU))) {
            assert!(buf.len() <= MTU);
        }
        assert_eq!(frames(&payload_of(group_capacity(MTU))).len(), 18);
    }

    #[test]
    fn single_group_roundtrip() {
        let payload = payload_of(group_capacity(MTU) - 7);
        assert_eq!(run(&payload, &[]).as_deref(), Some(&payload[..]));
    }

    #[test]
    fn multi_chunk_frame_roundtrip() {
        // A 1080p keyframe is well past one group.
        let payload = payload_of(group_capacity(MTU) * 3 + 517);
        assert_eq!(run(&payload, &[]).as_deref(), Some(&payload[..]));
    }

    #[test]
    fn recovers_two_lost_shards_per_group() {
        let payload = payload_of(group_capacity(MTU) * 2);
        assert_eq!(run(&payload, &[3, 11]).as_deref(), Some(&payload[..]));
        assert_eq!(run(&payload, &[5, 16]).as_deref(), Some(&payload[..]));
    }

    #[test]
    fn short_frame_costs_short_datagrams() {
        let payload = payload_of(300);
        let bufs = frames(&payload);
        assert_eq!(bufs.len(), 3);
        assert!(bufs.iter().all(|buf| buf.len() == DATA_HEADER + 300));
        assert_eq!(run(&payload, &[]).as_deref(), Some(&payload[..]));
    }

    #[test]
    fn short_frame_uses_few_datagrams() {
        // A 1080p P frame at Balanced quality is about 5.8 KB: five data shards carry it,
        // not a full group of sixteen.
        let payload = payload_of(5_800);
        assert_eq!(frames(&payload).len(), 7);
        assert_eq!(run(&payload, &[]).as_deref(), Some(&payload[..]));
        assert_eq!(run(&payload, &[0, 6]).as_deref(), Some(&payload[..]));
    }

    #[test]
    fn unsolvable_frame_is_retired_by_a_later_one() {
        let payload = payload_of(5_800);
        let bufs = frames(&payload);
        let mut r = Reassembler::default();
        for shard in parsed(&bufs)
            .into_iter()
            .filter(|s| ![0, 1, 6].contains(&s.index))
        {
            assert!(r.push(shard).is_none());
        }
        // The group itself is kept while its remaining shards may still arrive.
        assert!(!r.groups.is_empty());
        // The next frame that completes retires it.
        let later = shard_payload(2, &payload, MTU);
        let mut released = None;
        for shard in parsed(&later) {
            released = released.or(r.push(shard));
        }
        let released = released.as_ref().expect("frame 2 completes");
        assert_eq!(released.payload, payload);
        // The frame that could not be rebuilt is reported as lost, not as delivered, and
        // the hole is visible to the receiver instead of silently breaking the decoder.
        assert_eq!(released.gap, 1);
        assert_eq!(released.id, 2);
        assert!(r.groups.is_empty());
        assert!(r.frames.is_empty());
        assert_eq!(r.completed, 1);
        // The frame that could not be rebuilt is reported as lost, not as delivered.
        assert_eq!(r.abandoned, 1);
        // A frame that follows a delivered one reports no hole.
        let next = shard_payload(3, &payload, MTU);
        let mut delivered = None;
        for shard in parsed(&next) {
            delivered = delivered.or(r.push(shard));
        }
        assert_eq!(delivered.expect("frame 3 completes").gap, 0);
    }

    #[test]
    fn frames_far_behind_are_retired() {
        let payload = payload_of(5_800);
        let mut r = Reassembler::default();
        for id in 1..=(MAX_FRAME_WINDOW + 8) {
            let bufs = shard_payload(id, &payload, MTU);
            let first = parsed(&bufs).into_iter().next().unwrap();
            assert!(r.push(first).is_none());
        }
        assert!(r.groups.len() <= MAX_FRAME_WINDOW as usize + 1);
        assert!(r.abandoned >= 1);
    }

    #[test]
    fn rejects_a_frame_with_too_many_chunks() {
        let mut buf = frames(&payload_of(16)).remove(0);
        buf[22..24].copy_from_slice(&(MAX_CHUNKS + 1).to_be_bytes());
        assert_eq!(parse(&buf), None);
    }

    #[test]
    fn rejects_a_frame_longer_than_its_chunks() {
        let mut buf = frames(&payload_of(16)).remove(0);
        buf[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(parse(&buf), None);
    }

    #[test]
    fn gives_up_beyond_the_parity_budget() {
        let payload = payload_of(group_capacity(MTU));
        assert_eq!(run(&payload, &[1, 2, 17]), None);
    }

    #[test]
    fn empty_payload_roundtrips() {
        assert_eq!(run(&[], &[]).as_deref(), Some(&[][..]));
    }

    #[test]
    fn drops_late_shards() {
        let payload = payload_of(group_capacity(MTU));
        let bufs = frames(&payload);
        let mut r = Reassembler::default();
        for shard in parsed(&bufs) {
            r.push(shard);
        }
        for shard in parsed(&bufs) {
            assert!(r.push(shard).is_none());
        }
    }

    #[test]
    fn probe_caps_backward_compatible() {
        let legacy_probe = encode_probe(1200);
        assert_eq!(parse(&legacy_probe), Some(Frame::Probe { mtu: 1200 }));
        assert_eq!(parse_probe_caps(&legacy_probe), 0);

        let caps_probe = encode_probe_with_caps(1200, CAP_INPUT_DATAGRAM);
        assert_eq!(parse(&caps_probe), Some(Frame::Probe { mtu: 1200 }));
        assert_eq!(parse_probe_caps(&caps_probe), CAP_INPUT_DATAGRAM);

        let caps_ack = encode_probe_ack_with_caps(1300, CAP_INPUT_DATAGRAM);
        assert_eq!(parse(&caps_ack), Some(Frame::ProbeAck { mtu: 1300 }));
        assert_eq!(parse_probe_caps(&caps_ack), CAP_INPUT_DATAGRAM);
    }

    #[test]
    fn reorder_window_recovers_small_frame_arriving_before_large_frame() {
        let large = payload_of(group_capacity(MTU) + 512);
        let small = payload_of(300);
        let t0 = Instant::now();
        let mut r = Reassembler::default();

        // Small frame 2 completes before large frame 1 finishes arriving.
        for shard in parsed(&shard_payload(2, &small, MTU)) {
            assert!(r.push_reordered(shard, t0).is_empty());
        }
        assert!(r.has_pending_gap());
        assert_eq!(r.abandoned, 0);

        // Large frame 1 finishes 6 ms later: both frames deliver in order with zero gap.
        let mut out = Vec::new();
        for shard in parsed(&shard_payload(1, &large, MTU)) {
            out.extend(r.push_reordered(shard, t0 + Duration::from_millis(6)));
        }
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].id, out[0].gap), (1, 0));
        assert_eq!(out[0].payload, large);
        assert_eq!((out[1].id, out[1].gap), (2, 0));
        assert_eq!(out[1].payload, small);
        assert!(!r.has_pending_gap());
        assert_eq!(r.abandoned, 0);
    }

    #[test]
    fn reorder_window_expires_true_loss_after_20ms() {
        let payload = payload_of(5_800);
        let t0 = Instant::now();
        let mut r = Reassembler::default();

        // Frame 1 loses 3 shards (beyond 2-parity budget), so it cannot recover.
        for shard in parsed(&shard_payload(1, &payload, MTU))
            .into_iter()
            .filter(|s| ![0, 1, 6].contains(&s.index))
        {
            assert!(r.push_reordered(shard, t0).is_empty());
        }
        // Frame 2 completes at t0 and is held during REORDER_WAIT.
        for shard in parsed(&shard_payload(2, &payload, MTU)) {
            assert!(r.push_reordered(shard, t0).is_empty());
        }
        assert!(r
            .expire_reordered(t0 + Duration::from_millis(10))
            .is_empty());

        // At 20 ms, frame 1 is retired as abandoned and frame 2 releases with gap == 1.
        let out = r.expire_reordered(t0 + REORDER_WAIT);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].id, out[0].gap), (2, 1));
        assert_eq!(out[0].payload, payload);
        assert!(!r.has_pending_gap());
        assert_eq!(r.abandoned, 1);
    }

    #[test]
    fn adaptive_fec_recovers_one_to_four_losses_and_preserves_legacy_wire_format() {
        let cap = shard_capacity(MTU);

        // Legacy mode (`None`) keeps byte 15 upper 3 bits == 0.
        let legacy_payload = payload_of(cap * 6);
        let legacy = shard_payload_with_parity(1, &legacy_payload, MTU, None);
        assert_eq!(legacy.len(), 6 + 2);
        assert_eq!(legacy[0][15] >> 5, 0);

        // 1-parity clean-link mode recovers 1 dropped shard with half the parity overhead.
        let p1_payload = payload_of(cap * 6);
        let p1 = shard_payload_with_parity(2, &p1_payload, MTU, Some(1));
        assert_eq!(p1.len(), 6 + 1);
        let mut r = Reassembler::default();
        let mut got = None;
        for s in parsed(&p1).into_iter().filter(|s| s.index != 3) {
            if let Some(c) = r.push(s) {
                got = Some(c.payload);
            }
        }
        assert_eq!(got.as_deref(), Some(p1_payload.as_slice()));

        // 3-parity Cauchy MDS recovers count=14 with missing (0, 2, 9) where Vandermonde is singular.
        let p3_payload = payload_of(cap * 14);
        let p3 = shard_payload_with_parity(3, &p3_payload, MTU, Some(3));
        assert_eq!(p3.len(), 14 + 3);
        let mut got = None;
        for s in parsed(&p3)
            .into_iter()
            .filter(|s| ![0, 2, 9].contains(&s.index))
        {
            if let Some(c) = r.push(s) {
                got = Some(c.payload);
            }
        }
        assert_eq!(got.as_deref(), Some(p3_payload.as_slice()));

        // 4-parity Cauchy MDS recovers count=7 with missing (0, 1, 2, 4).
        let p4_payload = payload_of(cap * 7);
        let p4 = shard_payload_with_parity(4, &p4_payload, MTU, Some(4));
        assert_eq!(p4.len(), 7 + 4);
        let mut got = None;
        for s in parsed(&p4)
            .into_iter()
            .filter(|s| ![0, 1, 2, 4].contains(&s.index))
        {
            if let Some(c) = r.push(s) {
                got = Some(c.payload);
            }
        }
        assert_eq!(got.as_deref(), Some(p4_payload.as_slice()));

        // Probe capability bit negotiation.
        let caps = CAP_INPUT_DATAGRAM | CAP_ADAPTIVE_FEC;
        let probe = encode_probe_with_caps(1400, caps);
        assert_eq!(parse_probe_caps(&probe), caps);
    }
}
