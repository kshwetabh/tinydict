//! Minimal WAV reader: PCM 16-bit or float32, mono/stereo, resampled to 16 kHz mono f32.

use std::path::Path;

pub struct Wav {
    /// 16 kHz mono f32 samples in [-1, 1].
    pub samples: Vec<f32>,
    pub orig_rate: u32,
    pub orig_channels: u16,
}

pub fn read_wav(path: &Path) -> Result<Wav, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse_wav(&bytes)
}

pub fn parse_wav(b: &[u8]) -> Result<Wav, String> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16)> = None; // tag, channels, rate, bits
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= b.len() {
        let id = &b[pos..pos + 4];
        let size = u32::from_le_bytes([b[pos + 4], b[pos + 5], b[pos + 6], b[pos + 7]]) as usize;
        let start = pos + 8;
        let end = start.saturating_add(size).min(b.len());
        let chunk = &b[start..end];
        if id == b"fmt " {
            if chunk.len() < 16 {
                return Err("fmt chunk too short".into());
            }
            let mut tag = u16::from_le_bytes([chunk[0], chunk[1]]);
            let channels = u16::from_le_bytes([chunk[2], chunk[3]]);
            let rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            let bits = u16::from_le_bytes([chunk[14], chunk[15]]);
            if tag == 0xFFFE && chunk.len() >= 26 {
                tag = u16::from_le_bytes([chunk[24], chunk[25]]);
            }
            fmt = Some((tag, channels, rate, bits));
        } else if id == b"data" && data.is_none() {
            data = Some(chunk);
        }
        // chunks are word-aligned
        pos = start.saturating_add(size).saturating_add(size & 1);
    }
    let (tag, channels, rate, bits) = fmt.ok_or("missing fmt chunk")?;
    let raw = data.ok_or("missing data chunk")?;
    if channels == 0 || rate == 0 {
        return Err("invalid fmt chunk (zero channels or rate)".into());
    }
    if channels > 2 {
        return Err(format!("unsupported channel count: {channels} (mono/stereo only)"));
    }
    let ch = channels as usize;
    let mono: Vec<f32> = match (tag, bits) {
        (1, 16) => raw
            .chunks_exact(2 * ch)
            .map(|frame| {
                let mut acc = 0.0f32;
                for c in 0..ch {
                    let s = i16::from_le_bytes([frame[2 * c], frame[2 * c + 1]]);
                    acc += s as f32 / 32768.0;
                }
                acc / ch as f32
            })
            .collect(),
        (3, 32) => raw
            .chunks_exact(4 * ch)
            .map(|frame| {
                let mut acc = 0.0f32;
                for c in 0..ch {
                    acc += f32::from_le_bytes([frame[4 * c], frame[4 * c + 1], frame[4 * c + 2], frame[4 * c + 3]]);
                }
                acc / ch as f32
            })
            .collect(),
        _ => return Err(format!("unsupported WAV format: tag {tag}, {bits} bits (need PCM16 or float32)")),
    };
    let samples = if rate == 16000 { mono } else { resample_linear(&mono, rate, 16000) };
    Ok(Wav { samples, orig_rate: rate, orig_channels: channels })
}

/// Basic linear resampler; good enough for testing with non-16k files.
/// (Live capture asks PipeWire for 16 kHz directly, so this is never on the hot path.)
fn resample_linear(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if x.is_empty() || from == to {
        return x.to_vec();
    }
    let out_len = ((x.len() as u64 * to as u64) + (from as u64 / 2)) / from as u64;
    let out_len = out_len as usize;
    let step = from as f64 / to as f64;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let t = i as f64 * step;
        let idx = t.floor() as usize;
        let frac = (t - idx as f64) as f32;
        let a = x[idx.min(x.len() - 1)];
        let b = x[(idx + 1).min(x.len() - 1)];
        out.push(a + (b - a) * frac);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav_header(tag: u16, channels: u16, rate: u32, bits: u16, data_len: u32) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data_len).to_le_bytes());
        v.extend_from_slice(b"WAVE");
        v.extend_from_slice(b"fmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&tag.to_le_bytes());
        v.extend_from_slice(&channels.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&(rate * channels as u32 * (bits as u32 / 8)).to_le_bytes());
        v.extend_from_slice(&(channels * (bits / 8)).to_le_bytes());
        v.extend_from_slice(&bits.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_len.to_le_bytes());
        v
    }

    #[test]
    fn parses_pcm16_stereo_to_mono() {
        let mut b = wav_header(1, 2, 16000, 16, 8);
        for s in [16384i16, -16384, 32767, 32767] {
            b.extend_from_slice(&s.to_le_bytes());
        }
        let w = parse_wav(&b).unwrap();
        assert_eq!(w.orig_rate, 16000);
        assert_eq!(w.orig_channels, 2);
        assert_eq!(w.samples.len(), 2);
        assert!(w.samples[0].abs() < 1e-4);
    }

    #[test]
    fn resamples_48k_to_16k() {
        let n = 4800usize;
        let mut b = wav_header(3, 1, 48000, 32, (n * 4) as u32);
        for i in 0..n {
            b.extend_from_slice(&((i as f32 / 48000.0 * 440.0).sin()).to_le_bytes());
        }
        let w = parse_wav(&b).unwrap();
        assert_eq!(w.samples.len(), 1600);
    }
}
