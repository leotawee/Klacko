//! WAV reader shared by the engines: PCM 16/32-bit or float32, mono or stereo (also as
//! WAVE_FORMAT_EXTENSIBLE), decoded to interleaved float stereo. Must never panic on
//! truncated or corrupt input.

/// Decoded audio: interleaved stereo samples in [-1, 1] and the source sample rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Pcm {
    pub samples: Vec<f32>,
    pub rate: u32,
}

impl Pcm {
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }
}

fn le16(p: &[u8]) -> u16 {
    u16::from_le_bytes([p[0], p[1]])
}

fn le32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

pub fn decode(data: &[u8]) -> Option<Pcm> {
    let n = data.len();
    if n <= 11 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return None;
    }

    let mut ch = 0u16;
    let mut bits = 0u16;
    let mut tag = 0u16;
    let mut rate = 0u32;
    let mut ok = true;
    let mut pcm = None;

    let mut o = 12usize;
    while ok && o + 8 <= n {
        let chunk = &data[o..];
        let sz = le32(&chunk[4..]) as usize;
        if sz > n - o - 8 {
            break;
        }

        if &chunk[0..4] == b"fmt " && sz >= 16 {
            tag = le16(&chunk[8..]);
            ch = le16(&chunk[10..]);
            rate = le32(&chunk[12..]);
            bits = le16(&chunk[22..]);
            // WAVE_FORMAT_EXTENSIBLE keeps the real format at the start of the sub-format
            // GUID, 24 bytes into the format body (which begins after the chunk header).
            if tag == 0xFFFE && sz >= 40 {
                tag = le16(&chunk[8 + 24..]);
            }
            ok = (tag == 1 || tag == 3)
                && (1..=2).contains(&ch)
                && (bits == 16 || bits == 32)
                && rate != 0;
        } else if &chunk[0..4] == b"data" {
            if ch == 0 {
                break;
            }
            let bytes = usize::from(bits / 8);
            let frames = sz / (usize::from(ch) * bytes);
            if frames > 0 {
                let body = &chunk[8..];
                let mut samples = Vec::with_capacity(frames * 2);
                for i in 0..frames * 2 {
                    let idx = (i / 2 * usize::from(ch) + if ch == 2 { i % 2 } else { 0 }) * bytes;
                    let p = &body[idx..];
                    samples.push(match (bits, tag) {
                        (16, _) => f32::from(i16::from_le_bytes([p[0], p[1]])) / 32768.0,
                        (_, 1) => le32(p) as i32 as f32 / 2_147_483_648.0,
                        // NaN or infinity would poison the whole mix; play them as silence.
                        _ => match f32::from_bits(le32(p)) {
                            v if v.is_finite() => v,
                            _ => 0.0,
                        },
                    });
                }
                pcm = Some(Pcm { samples, rate });
            }
            break;
        }
        o += 8 + sz + (sz & 1);
    }

    if ok { pcm } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn riff(fmt: &[u8], data_claim: u32, data: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF\0\0\0\0WAVE");
        v.extend_from_slice(b"fmt ");
        v.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
        v.extend_from_slice(fmt);
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_claim.to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    fn fmt(tag: u16, ch: u16, rate: u32, bits: u16) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(&tag.to_le_bytes());
        f.extend_from_slice(&ch.to_le_bytes());
        f.extend_from_slice(&rate.to_le_bytes());
        f.extend_from_slice(&(rate * u32::from(ch) * u32::from(bits / 8)).to_le_bytes());
        f.extend_from_slice(&(ch * bits / 8).to_le_bytes());
        f.extend_from_slice(&bits.to_le_bytes());
        f
    }

    fn pcm16(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn mono16_decodes() {
        let data = pcm16(&[0, 16384, -32768, 32767]);
        let w = riff(&fmt(1, 1, 44100, 16), data.len() as u32, &data);
        let p = decode(&w).unwrap();
        assert_eq!(p.frames(), 4);
        assert_eq!(p.rate, 44100);
        assert_eq!(p.samples[0], p.samples[1]);
        assert_eq!(p.samples[2], 0.5);
        assert_eq!(p.samples[4], -1.0);
    }

    #[test]
    fn stereo16_keeps_channels() {
        let data = pcm16(&[1000, -1000, 2000, -2000]);
        let w = riff(&fmt(1, 2, 44100, 16), data.len() as u32, &data);
        let p = decode(&w).unwrap();
        assert_eq!(p.frames(), 2);
        assert_eq!(p.samples[0], 1000.0 / 32768.0);
        assert_eq!(p.samples[1], -1000.0 / 32768.0);
    }

    #[test]
    fn stereo32_pcm() {
        let data: Vec<u8> = [i32::MAX, i32::MIN, 0, 0]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let w = riff(&fmt(1, 2, 44100, 32), data.len() as u32, &data);
        let p = decode(&w).unwrap();
        assert_eq!(p.frames(), 2);
        assert!((p.samples[0] - 1.0).abs() < 1e-6);
        assert_eq!(p.samples[1], -1.0);
    }

    #[test]
    fn float_mono32() {
        let data: Vec<u8> = [0.25f32, -0.5]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let w = riff(&fmt(3, 1, 44100, 32), data.len() as u32, &data);
        let p = decode(&w).unwrap();
        assert_eq!(p.frames(), 2);
        assert_eq!(p.samples[0], 0.25);
        assert_eq!(p.samples[2], -0.5);
    }

    #[test]
    fn non_finite_float32_decodes_to_silence() {
        let data: Vec<u8> = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.5]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let w = riff(&fmt(3, 1, 44100, 32), data.len() as u32, &data);
        let p = decode(&w).unwrap();
        assert_eq!(p.frames(), 4);
        // Mono is duplicated to stereo by the decoder.
        assert_eq!(p.samples, [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.5, 1.5]);
    }

    #[test]
    fn extensible_mono16() {
        let mut f = fmt(0xFFFE, 1, 44100, 16);
        f.resize(40, 0);
        f[24..26].copy_from_slice(&1u16.to_le_bytes());
        let data = pcm16(&[0, 1, 2, 3]);
        let w = riff(&f, data.len() as u32, &data);
        assert_eq!(decode(&w).unwrap().frames(), 4);
    }

    #[test]
    fn claimed_data_beyond_file_is_rejected() {
        let data = pcm16(&[0, 0, 0, 0]);
        let w = riff(&fmt(1, 1, 44100, 16), 200, &data);
        assert!(decode(&w).is_none());
    }

    #[test]
    fn truncated_file_is_rejected() {
        let data = pcm16(&[0, 0, 0, 0]);
        let w = riff(&fmt(1, 1, 44100, 16), data.len() as u32, &data);
        assert!(decode(&w[..w.len() - 4]).is_none());
    }

    #[test]
    fn no_samples_is_rejected() {
        let w = riff(&fmt(1, 1, 44100, 16), 0, &[]);
        assert!(decode(&w).is_none());
    }

    #[test]
    fn unsupported_formats_are_rejected() {
        let data = pcm16(&[0, 0, 0, 0, 0, 0]);
        assert!(decode(&riff(&fmt(1, 3, 44100, 16), data.len() as u32, &data)).is_none());
        assert!(decode(&riff(&fmt(1, 1, 44100, 24), 6, &[0; 6])).is_none());
        assert!(decode(&riff(&fmt(2, 1, 44100, 16), data.len() as u32, &data)).is_none());
    }

    #[test]
    fn garbage_never_panics() {
        assert!(decode(b"").is_none());
        assert!(decode(b"RIFF0000WAVE").is_none());
        let good = riff(&fmt(1, 2, 44100, 16), 8, &pcm16(&[1, 2, 3, 4]));
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..100_000 {
            let mut w = good.clone();
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let i = (seed as usize) % w.len();
            w[i] = (seed >> 32) as u8;
            let _ = decode(&w);
            let _ = decode(&w[..i]);
        }
    }
}
