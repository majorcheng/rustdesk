//! Unreliable media path over the QUIC relay transport.
//!
//! A media frame is split into chunks, each chunk into shards across QUIC DATAGRAM
//! frames, and each shard group carries two Reed-Solomon parity shards so losing a couple
//! of datagrams does not cost the frame. The datagrams travel end to end: the relay
//! forwards them between the paired peers and never reassembles them itself.
//!
//! Nothing here depends on the protobuf wire format. Support is negotiated by probing the
//! datagram channel directly, so a peer that does not know this protocol simply never
//! answers, and the caller keeps media on the reliable stream.

use std::collections::HashMap;

/// Bumped when the frame layout changes in a way older peers cannot skip.
const VERSION: u8 = 1;

const KIND_PROBE: u8 = 1;
const KIND_PROBE_ACK: u8 = 2;
const KIND_PROBE_NACK: u8 = 3;
const KIND_DATA: u8 = 4;

/// Data shards per group. 16 keeps the header overhead near 3% at 1200-byte datagrams
/// while staying inside the two-parity budget below.
const SHARD_COUNT: u8 = 16;
/// Parity shards per group. Two recovers any two lost shards of the group.
const PARITY_COUNT: u8 = 2;

/// Smallest end-to-end datagram size worth using; below this a group costs more in
/// headers than it gains.
pub const MIN_USABLE_MTU: usize = 900;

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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shard<'a> {
    /// Identifies one media frame; every chunk of it shares this id.
    pub frame_id: u64,
    /// Which chunk of the frame this shard belongs to.
    pub group_seq: u32,
    /// `0..SHARD_COUNT` are data shards, `SHARD_COUNT..` are parity shards.
    pub index: u8,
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

pub fn encode_probe_ack(mtu: usize) -> Vec<u8> {
    let mut out = vec![VERSION, KIND_PROBE_ACK, 0, 0];
    out[2..4].copy_from_slice(&(mtu as u16).to_be_bytes());
    out
}

pub fn encode_probe_nack() -> Vec<u8> {
    vec![VERSION, KIND_PROBE_NACK]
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
        KIND_DATA => {
            let frame_id = u64::from_be_bytes(rest.get(0..8)?.try_into().ok()?);
            let group_seq = u32::from_be_bytes(rest.get(8..12)?.try_into().ok()?);
            let index = *rest.get(12)?;
            let count = *rest.get(13)?;
            let total_len = u32::from_be_bytes(rest.get(14..18)?.try_into().ok()?);
            let chunk_len = u16::from_be_bytes(rest.get(18..20)?.try_into().ok()?);
            let chunks = u16::from_be_bytes(rest.get(20..22)?.try_into().ok()?);
            let len = u16::from_be_bytes(rest.get(22..24)?.try_into().ok()?) as usize;
            let payload = rest.get(24..24 + len)?;
            let total = count as usize + PARITY_COUNT as usize;
            if count != SHARD_COUNT
                || index as usize >= total
                || group_seq >= chunks as u32
                || chunks == 0
            {
                return None;
            }
            Some(Frame::Data(Shard {
                frame_id,
                group_seq,
                index,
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

/// Split `payload` into datagram-sized shards, chunked into groups of `SHARD_COUNT`.
///
/// Each shard is zero-padded to a whole group, so callers must not depend on datagram
/// length to recover the payload; `chunk_len` and `total_len` carry the real sizes.
pub fn shard_payload(frame_id: u64, payload: &[u8], mtu: usize) -> Vec<Vec<u8>> {
    let capacity = group_capacity(mtu);
    let chunks = payload.len().div_ceil(capacity).max(1);
    let mut out = Vec::with_capacity(chunks * (SHARD_COUNT as usize + PARITY_COUNT as usize));
    for (seq, chunk) in payload.chunks(capacity).enumerate() {
        out.extend(shard_chunk(
            frame_id,
            seq as u32,
            chunk,
            payload.len() as u32,
            chunks as u16,
            mtu,
        ));
    }
    if payload.is_empty() {
        out.extend(shard_chunk(frame_id, 0, &[], 0, 1, mtu));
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
) -> Vec<Vec<u8>> {
    let shard_len = shard_capacity(mtu);
    let mut data = vec![0u8; shard_len * SHARD_COUNT as usize];
    let copy = chunk.len().min(data.len());
    data[..copy].copy_from_slice(&chunk[..copy]);

    let mut out = Vec::with_capacity(SHARD_COUNT as usize + PARITY_COUNT as usize);
    for i in 0..SHARD_COUNT as usize {
        let piece = &data[i * shard_len..(i + 1) * shard_len];
        out.push(data_frame(
            frame_id,
            group_seq,
            i as u8,
            total_len,
            chunk.len() as u16,
            chunks,
            piece,
        ));
    }
    for p in 0..PARITY_COUNT as usize {
        let mut parity = vec![0u8; shard_len];
        for i in 0..SHARD_COUNT as usize {
            let coef = gf::pat(SHARD_COUNT as usize + p, i);
            let piece = &data[i * shard_len..(i + 1) * shard_len];
            for (dst, src) in parity.iter_mut().zip(piece) {
                *dst ^= gf::mul(coef, *src);
            }
        }
        out.push(data_frame(
            frame_id,
            group_seq,
            (SHARD_COUNT as usize + p) as u8,
            total_len,
            chunk.len() as u16,
            chunks,
            &parity,
        ));
    }
    out
}

fn data_frame(
    frame_id: u64,
    group_seq: u32,
    index: u8,
    total_len: u32,
    chunk_len: u16,
    chunks: u16,
    payload: &[u8],
) -> Vec<u8> {
    let mut out = vec![0u8; DATA_HEADER + payload.len()];
    out[0] = VERSION;
    out[1] = KIND_DATA;
    out[2..10].copy_from_slice(&frame_id.to_be_bytes());
    out[10..14].copy_from_slice(&group_seq.to_be_bytes());
    out[14] = index;
    out[15] = SHARD_COUNT;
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
}

/// Rebuilds frames from shards: groups first, then the chunks of each frame.
#[derive(Default)]
pub struct Reassembler {
    groups: HashMap<(u64, u32), Group>,
    frames: HashMap<u64, Partial>,
    /// Highest frame id already delivered, so late shards are dropped instead of buffered.
    finished: u64,
}

struct Partial {
    chunks: Vec<Option<Vec<u8>>>,
    total_len: usize,
}

impl Reassembler {
    pub fn push(&mut self, shard: Shard<'_>) -> Option<Vec<u8>> {
        if shard.frame_id <= self.finished {
            return None;
        }
        let key = (shard.frame_id, shard.group_seq);
        let len = shard.payload.len();
        let group = self.groups.entry(key).or_insert_with(|| Group {
            shards: HashMap::new(),
            shard_len: len,
        });
        if group.shard_len != len {
            // A different shard size means the peer changed MTU mid-frame; nothing in
            // this group can be rebuilt consistently any more.
            self.abandon(shard.frame_id);
            return None;
        }
        group.shards.insert(shard.index, shard.payload.to_vec());

        let total = SHARD_COUNT as usize + PARITY_COUNT as usize;
        let have = self.groups.get(&key).map(|g| g.shards.len()).unwrap_or(0);
        if total - have > PARITY_COUNT as usize
            || (have < SHARD_COUNT as usize && !self.can_solve(&key))
        {
            return None;
        }
        let Some(chunk) = self.solve(key, shard) else {
            self.abandon(shard.frame_id);
            return None;
        };
        self.take_frame(shard, chunk)
    }

    fn abandon(&mut self, frame_id: u64) {
        self.groups.retain(|(id, _), _| *id != frame_id);
        self.frames.remove(&frame_id);
    }

    fn can_solve(&self, key: &(u64, u32)) -> bool {
        let Some(group) = self.groups.get(key) else {
            return false;
        };
        let missing = (0..SHARD_COUNT as usize)
            .filter(|i| !group.shards.contains_key(&(*i as u8)))
            .count();
        let parity = (0..PARITY_COUNT as usize)
            .filter(|p| {
                group
                    .shards
                    .contains_key(&((SHARD_COUNT as usize + p) as u8))
            })
            .count();
        missing <= parity
    }

    fn solve(&mut self, key: (u64, u32), shard: Shard<'_>) -> Option<Vec<u8>> {
        let group = self.groups.remove(&key)?;
        let shard_len = group.shard_len;
        let mut data: Vec<Option<Vec<u8>>> = vec![None; SHARD_COUNT as usize];
        for i in 0..SHARD_COUNT as usize {
            if let Some(bytes) = group.shards.get(&(i as u8)) {
                data[i] = Some(bytes.clone());
            }
        }
        let missing: Vec<usize> = (0..SHARD_COUNT as usize)
            .filter(|i| data[*i].is_none())
            .collect();
        if !missing.is_empty() {
            let recovered = reconstruct(&group.shards, &data, &missing, shard_len)?;
            for (k, idx) in missing.iter().enumerate() {
                data[*idx] = Some(recovered[k].clone());
            }
        }
        let mut out = Vec::with_capacity(shard_len * SHARD_COUNT as usize);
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

    fn take_frame(&mut self, shard: Shard<'_>, chunk: Vec<u8>) -> Option<Vec<u8>> {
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
        let mut payload = Vec::with_capacity(partial.total_len);
        for chunk in partial.chunks.drain(..).flatten() {
            payload.extend_from_slice(&chunk);
        }
        if payload.len() != partial.total_len {
            return None;
        }
        self.finished = shard.frame_id;
        Some(payload)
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
) -> Option<Vec<Vec<u8>>> {
    let m = missing.len();
    let mut matrix: Vec<Vec<u8>> = Vec::with_capacity(m);
    let mut rhs: Vec<Vec<u8>> = Vec::with_capacity(m);
    for p in 0..PARITY_COUNT as usize {
        let Some(parity) = shards.get(&((SHARD_COUNT as usize + p) as u8)) else {
            continue;
        };
        let row: Vec<u8> = missing
            .iter()
            .map(|&j| gf::pat(SHARD_COUNT as usize + p, j))
            .collect();
        let mut acc = parity.clone();
        for (j, bytes) in data.iter().enumerate() {
            let Some(bytes) = bytes else { continue };
            let coef = gf::pat(SHARD_COUNT as usize + p, j);
            if coef != 0 {
                for (dst, src) in acc.iter_mut().zip(bytes) {
                    *dst ^= gf::mul(coef, *src);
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
                return Some(frame);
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
}
