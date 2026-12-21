use serde::{Deserialize, Serialize};

use crate::{CodecKind, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, PROTOCOL_VERSION};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceRole {
    Sender,
    Receiver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LatencyPreset {
    UltraLow,
    Balanced,
    Stable,
}

impl LatencyPreset {
    /// Target jitter buffer depth in milliseconds.
    pub fn target_buffer_ms(self) -> u32 {
        match self {
            Self::UltraLow => 10,
            Self::Balanced => 25,
            Self::Stable => 60,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::UltraLow => "Ultra Low",
            Self::Balanced => "Balanced",
            Self::Stable => "Stable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamConfig {
    pub sample_rate: u32,
    pub channels: u16,
    pub frame_samples: u32,
    pub codec: String,
    pub audio_port: u16,
}

impl StreamConfig {
    pub fn new(codec: CodecKind, sample_rate: u32, channels: u16, audio_port: u16) -> Self {
        // Keep PCM16 payloads safely under 1400 bytes MTU budget.
        let frame_samples = match codec {
            CodecKind::Pcm16 => {
                let bytes_per_frame = usize::from(channels.max(1)) * 2;
                let max_frames = 1280 / bytes_per_frame;
                max_frames as u32
            }
            CodecKind::Opus => sample_rate / 100, // 10 ms frame
        };
        Self {
            sample_rate,
            channels,
            frame_samples,
            codec: codec.label().to_ascii_lowercase(),
            audio_port,
        }
    }

    pub fn default_pcm16(audio_port: u16) -> Self {
        Self::new(
            CodecKind::Pcm16,
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
            audio_port,
        )
    }

    pub fn codec_kind(&self) -> CodecKind {
        if self.codec.eq_ignore_ascii_case("opus") {
            CodecKind::Opus
        } else {
            CodecKind::Pcm16
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlMessage {
    Hello {
        protocol_version: u8,
        device_name: String,
        role: DeviceRole,
        pin_required: bool,
    },
    Pair {
        device_name: String,
        pin: Option<String>,
        listen_udp_port: u16,
    },
    PairOk {
        session_id: String,
        config: StreamConfig,
    },
    PairRejected {
        reason: String,
    },
    StatsPing {
        client_ms: u64,
    },
    StatsPong {
        client_ms: u64,
    },
    Stop {
        session_id: String,
    },
}

impl ControlMessage {
    pub fn hello(device_name: impl Into<String>, role: DeviceRole, pin_required: bool) -> Self {
        Self::Hello {
            protocol_version: PROTOCOL_VERSION,
            device_name: device_name.into(),
            role,
            pin_required,
        }
    }

    pub fn encode_line(&self) -> Result<String, serde_json::Error> {
        let mut s = serde_json::to_string(self)?;
        s.push('\n');
        Ok(s)
    }

    pub fn decode_line(line: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(line.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_json_line_roundtrip() {
        let msg = ControlMessage::Pair {
            device_name: "STUDIO-PC".to_owned(),
            pin: Some("482910".to_owned()),
            listen_udp_port: 59100,
        };
        let line = msg.encode_line().unwrap();
        assert!(line.ends_with('\n'));
        let decoded = ControlMessage::decode_line(&line).unwrap();
        assert_eq!(decoded, msg);
    }

    #[test]
    fn pcm16_frame_size_fits_udp_mtu() {
        let cfg = StreamConfig::default_pcm16(59100);
        let payload_bytes = cfg.frame_samples as usize * cfg.channels as usize * 2;
        assert!(payload_bytes <= 1400);
    }
}
