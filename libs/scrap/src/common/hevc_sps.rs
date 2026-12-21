use base::message_proto::EncodedVideoFrames;

const HEVC_NAL_SPS: u8 = 33;
const MAX_SPS_RBSP_BYTES: usize = 256;

/// Inspects an H.265 frame batch for an HEVC SPS NAL unit and returns
/// `Some(true)` when `chroma_format_idc == 3` (4:4:4), `Some(false)` for
/// other chroma formats (e.g. 4:2:0), or `None` when no SPS is present.
pub fn detect_hevc_frames_i444(frames: &EncodedVideoFrames) -> Option<bool> {
    frames
        .frames
        .iter()
        .filter_map(|f| detect_hevc_annexb_i444(&f.data))
        .last()
}

fn detect_hevc_annexb_i444(data: &[u8]) -> Option<bool> {
    let mut i = 0;
    let mut detected = None;
    while let Some((nal_start, nal_end, next_i)) = next_annexb_nal(data, i) {
        let nal = &data[nal_start..nal_end];
        if nal.len() >= 16 && ((nal[0] >> 1) & 0x3F) == HEVC_NAL_SPS {
            if let Some(chroma_format_idc) = parse_sps_chroma_format_idc(&nal[2..]) {
                detected = Some(chroma_format_idc == 3);
            }
        }
        i = next_i;
    }
    detected
}

fn next_annexb_nal(data: &[u8], from: usize) -> Option<(usize, usize, usize)> {
    let start_code = find_start_code(data, from)?;
    let nal_start = start_code.0 + start_code.1;
    if nal_start >= data.len() {
        return None;
    }
    match find_start_code(data, nal_start) {
        Some((next_pos, _)) => Some((nal_start, next_pos, next_pos)),
        None => Some((nal_start, data.len(), data.len())),
    }
}

fn find_start_code(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut i = from;
    while i + 2 < data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 1 {
                return Some((i, 3));
            }
            if i + 3 < data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                return Some((i, 4));
            }
        }
        i += 1;
    }
    None
}

fn unescape_rbsp(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len().min(MAX_SPS_RBSP_BYTES));
    let mut zeros = 0u8;
    for &b in payload {
        if out.len() >= MAX_SPS_RBSP_BYTES {
            break;
        }
        if zeros >= 2 && b == 0x03 {
            zeros = 0;
            continue;
        }
        out.push(b);
        if b == 0 {
            zeros = zeros.saturating_add(1);
        } else {
            zeros = 0;
        }
    }
    out
}

fn parse_sps_chroma_format_idc(nal_payload: &[u8]) -> Option<u32> {
    let rbsp = unescape_rbsp(nal_payload);
    let mut br = BitReader::new(&rbsp);
    // sps_video_parameter_set_id(4), sps_max_sub_layers_minus1(3), sps_temporal_id_nesting_flag(1)
    let _vps_id = br.read_bits(4)?;
    let max_sub_layers_minus1 = br.read_bits(3)? as usize;
    if max_sub_layers_minus1 > 6 {
        return None;
    }
    let _nesting = br.read_bits(1)?;

    // profile_tier_level(1, max_sub_layers_minus1): 12 bytes of general profile/tier/level
    br.skip_bits(96)?;
    if max_sub_layers_minus1 > 0 {
        let mut sub_profile = [false; 6];
        let mut sub_level = [false; 6];
        for i in 0..max_sub_layers_minus1 {
            sub_profile[i] = br.read_bits(1)? != 0;
            sub_level[i] = br.read_bits(1)? != 0;
        }
        br.skip_bits((8 - max_sub_layers_minus1) * 2)?;
        for i in 0..max_sub_layers_minus1 {
            if sub_profile[i] {
                br.skip_bits(88)?;
            }
            if sub_level[i] {
                br.skip_bits(8)?;
            }
        }
    }

    let _sps_id = br.read_ue()?;
    br.read_ue()
}

struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    fn skip_bits(&mut self, n: usize) -> Option<()> {
        let next = self.bit_pos.checked_add(n)?;
        if next > self.data.len() * 8 {
            return None;
        }
        self.bit_pos = next;
        Some(())
    }

    fn read_bits(&mut self, n: usize) -> Option<u32> {
        if n > 32 || self.bit_pos + n > self.data.len() * 8 {
            return None;
        }
        let mut val = 0u32;
        for _ in 0..n {
            let byte = self.data[self.bit_pos / 8];
            let shift = 7 - (self.bit_pos % 8);
            val = (val << 1) | u32::from((byte >> shift) & 1);
            self.bit_pos += 1;
        }
        Some(val)
    }

    fn read_ue(&mut self) -> Option<u32> {
        let mut zeros = 0usize;
        while self.read_bits(1)? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        if zeros == 0 {
            return Some(0);
        }
        let suffix = self.read_bits(zeros)?;
        Some(((1u32 << zeros) - 1) + suffix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_apple_m5_hevc_main444_sps() {
        // Real Annex-B VPS + SPS + PPS emitted by Apple M5 VideoToolbox HEVC_Main444_AutoLevel.
        let sample: &[u8] = &[
            0x00, 0x00, 0x00, 0x01, 0x40, 0x01, 0x0c, 0x01, 0xff, 0xff, 0x04, 0x08, 0x00, 0x00,
            0x03, 0x00, 0xbe, 0x08, 0x00, 0x00, 0x03, 0x00, 0x00, 0x1e, 0x17, 0x02, 0x40, 0x00,
            0x00, 0x00, 0x01, 0x42, 0x01, 0x01, 0x04, 0x08, 0x00, 0x00, 0x03, 0x00, 0xbe, 0x08,
            0x00, 0x00, 0x03, 0x00, 0x00, 0x1e, 0x90, 0x02, 0x84, 0x08, 0x38, 0x18, 0x7c, 0x40,
        ];
        assert_eq!(detect_hevc_annexb_i444(sample), Some(true));
    }

    #[test]
    fn detects_rtx4090_nvenc_hevc_rext_444_sps() {
        // Real Annex-B VPS + SPS emitted by RTX 4090 hevc_nvenc (profile=rext, rgb_mode=yuv444).
        let sample: &[u8] = &[
            0x00, 0x00, 0x00, 0x01, 0x40, 0x01, 0x0c, 0x01, 0xff, 0xff, 0x24, 0x08, 0x00, 0x00,
            0x03, 0x00, 0x9e, 0x08, 0x00, 0x00, 0x03, 0x00, 0x00, 0x78, 0x97, 0x02, 0x40, 0x00,
            0x00, 0x00, 0x01, 0x42, 0x01, 0x01, 0x24, 0x08, 0x00, 0x00, 0x03, 0x00, 0x9e, 0x08,
            0x00, 0x00, 0x03, 0x00, 0x00, 0x78, 0x90, 0x01, 0x01, 0x00, 0x80, 0xb2, 0xcb, 0xa5,
        ];
        assert_eq!(detect_hevc_annexb_i444(sample), Some(true));
    }

    #[test]
    fn detects_hevc_main_420_sps() {
        // Synthetic HEVC Main (4:2:0) SPS: sps_id=0 (1), chroma_format_idc=1 (010) -> 0b1010_0000 = 0xA0.
        let sps_420: &[u8] = &[
            0x00, 0x00, 0x00, 0x01, 0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90,
            0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x5d, 0xa0, 0x02, 0x80, 0x80,
        ];
        assert_eq!(detect_hevc_annexb_i444(sps_420), Some(false));
    }

    #[test]
    fn returns_none_for_non_sps_slice() {
        // TRAIL_R slice (NAL type 1: (0x02 >> 1) & 0x3F = 1)
        let p_frame: &[u8] = &[0x00, 0x00, 0x00, 0x01, 0x02, 0x01, 0xd0, 0x12, 0x34, 0x56];
        assert_eq!(detect_hevc_annexb_i444(p_frame), None);
    }

    #[test]
    fn handles_multi_sub_layer_sps() {
        // max_sub_layers_minus1 = 1 (bits 0000_001_1 = 0x03), 12-byte general PTL,
        // sub_layer[0]: profile=0, level=1 (01) + 14 reserved zero bits = 0x40, 0x00,
        // sub_layer_level_idc[0] = 0x5d, then sps_id=0 (1) + chroma_format_idc=3 (00100) = 0b1001_0000 = 0x90.
        let sps: &[u8] = &[
            0x00, 0x00, 0x01, 0x42, 0x01, 0x03, 0x04, 0x08, 0x00, 0x00, 0x03, 0x00, 0xbe, 0x08,
            0x00, 0x00, 0x03, 0x00, 0x00, 0x1e, 0x40, 0x00, 0x5d, 0x90, 0x00,
        ];
        assert_eq!(detect_hevc_annexb_i444(sps), Some(true));
    }
}
