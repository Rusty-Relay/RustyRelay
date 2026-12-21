use rustyrelay_proto::{CodecKind, MAX_PAYLOAD_LEN};

use crate::error::RelayError;

/// Clean-room audio codec trait.
///
/// Phase 1 ships with `Pcm16Codec` (zero C/CMake dependencies, guaranteed crisp
/// playback on `windows-gnu`). Opus support can be added cleanly behind a
/// feature flag implementing this same trait.
pub trait AudioCodec: Send {
    fn kind(&self) -> CodecKind;
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> u16;
    fn frame_samples(&self) -> usize;
    fn encode(&mut self, pcm_f32: &[f32], out: &mut Vec<u8>) -> Result<(), RelayError>;
    fn decode(&mut self, payload: &[u8], out_f32: &mut Vec<f32>) -> Result<(), RelayError>;
}

#[derive(Debug, Clone)]
pub struct Pcm16Codec {
    sample_rate: u32,
    channels: u16,
    frame_samples: usize,
}

impl Pcm16Codec {
    pub fn new(sample_rate: u32, channels: u16, frame_samples: usize) -> Result<Self, RelayError> {
        if sample_rate == 0 {
            return Err(RelayError::InvalidConfig("sample rate must be > 0".into()));
        }
        if channels == 0 {
            return Err(RelayError::InvalidConfig("channels must be > 0".into()));
        }
        let max_bytes = frame_samples
            .saturating_mul(usize::from(channels))
            .saturating_mul(2);
        if frame_samples == 0 || max_bytes > MAX_PAYLOAD_LEN {
            return Err(RelayError::InvalidConfig(format!(
                "PCM16 frame size ({max_bytes} bytes) must be in 1..={MAX_PAYLOAD_LEN}"
            )));
        }
        Ok(Self {
            sample_rate,
            channels,
            frame_samples,
        })
    }
}

impl AudioCodec for Pcm16Codec {
    fn kind(&self) -> CodecKind {
        CodecKind::Pcm16
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn frame_samples(&self) -> usize {
        self.frame_samples
    }

    fn encode(&mut self, pcm_f32: &[f32], out: &mut Vec<u8>) -> Result<(), RelayError> {
        let byte_len = pcm_f32.len().saturating_mul(2);
        if byte_len > MAX_PAYLOAD_LEN {
            return Err(RelayError::Codec(format!(
                "encoded PCM16 frame too large: {byte_len} bytes (max {MAX_PAYLOAD_LEN})"
            )));
        }
        out.clear();
        out.reserve(byte_len);
        for &sample in pcm_f32 {
            let clamped = if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let q = (clamped * i16::MAX as f32).round() as i16;
            out.extend_from_slice(&q.to_le_bytes());
        }
        Ok(())
    }

    fn decode(&mut self, payload: &[u8], out_f32: &mut Vec<f32>) -> Result<(), RelayError> {
        if !payload.len().is_multiple_of(2) {
            return Err(RelayError::Codec(format!(
                "PCM16 payload length {} is not even",
                payload.len()
            )));
        }
        out_f32.clear();
        out_f32.reserve(payload.len() / 2);
        let inv = 1.0f32 / (i16::MAX as f32);
        for chunk in payload.chunks_exact(2) {
            let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
            out_f32.push(f32::from(sample) * inv);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm16_roundtrip_and_clamping() {
        let mut codec = Pcm16Codec::new(48_000, 2, 320).expect("valid config");
        let input = vec![0.0, 0.5, -0.5, 1.5, -1.5, f32::NAN];
        let mut wire = Vec::new();
        codec.encode(&input, &mut wire).expect("encode ok");
        assert_eq!(wire.len(), input.len() * 2);

        let mut decoded = Vec::new();
        codec.decode(&wire, &mut decoded).expect("decode ok");
        assert_eq!(decoded.len(), input.len());
        assert!((decoded[0] - 0.0).abs() < 1e-4);
        assert!((decoded[1] - 0.5).abs() < 1e-3);
        assert!((decoded[2] + 0.5).abs() < 1e-3);
        assert!((decoded[3] - 1.0).abs() < 1e-4);
        assert!((decoded[4] + 1.0).abs() < 1e-4);
        assert_eq!(decoded[5], 0.0);
    }

    #[test]
    fn pcm16_rejects_oversized_frame() {
        let err = Pcm16Codec::new(48_000, 2, 400);
        assert!(err.is_err());
    }
}
