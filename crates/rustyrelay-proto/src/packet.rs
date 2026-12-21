use thiserror::Error;

pub const MAGIC: [u8; 2] = [0x52, 0x52]; // "RR"
pub const PROTOCOL_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 16;
pub const MAX_PAYLOAD_LEN: usize = 1400;

pub const FLAG_KEYFRAME: u16 = 0b0000_0001;
pub const FLAG_MUTED: u16 = 0b0000_0010;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CodecKind {
    Opus = 0,
    Pcm16 = 1,
}

impl CodecKind {
    pub fn from_wire(byte: u8) -> Result<Self, PacketError> {
        match byte {
            0 => Ok(Self::Opus),
            1 => Ok(Self::Pcm16),
            other => Err(PacketError::UnknownCodec(other)),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Opus => "Opus",
            Self::Pcm16 => "PCM16",
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PacketError {
    #[error("packet too short: got {0} bytes, need at least {HEADER_LEN}")]
    TooShort(usize),
    #[error("invalid packet magic bytes")]
    InvalidMagic,
    #[error("unsupported protocol version: {0} (expected {PROTOCOL_VERSION})")]
    UnsupportedVersion(u8),
    #[error("unknown codec id: {0}")]
    UnknownCodec(u8),
    #[error("payload too large: {0} bytes (max {MAX_PAYLOAD_LEN})")]
    PayloadTooLarge(usize),
    #[error("payload length mismatch: header claims {expected}, buffer has {actual}")]
    LengthMismatch { expected: usize, actual: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketHeader {
    pub version: u8,
    pub codec: CodecKind,
    pub seq: u32,
    pub timestamp: u32,
    pub payload_len: u16,
    pub flags: u16,
}

impl PacketHeader {
    pub fn new(codec: CodecKind, seq: u32, timestamp: u32, payload_len: u16, flags: u16) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            codec,
            seq,
            timestamp,
            payload_len,
            flags,
        }
    }

    pub fn is_muted(&self) -> bool {
        self.flags & FLAG_MUTED != 0
    }

    pub fn is_keyframe(&self) -> bool {
        self.flags & FLAG_KEYFRAME != 0
    }

    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut buf = [0u8; HEADER_LEN];
        buf[0..2].copy_from_slice(&MAGIC);
        buf[2] = self.version;
        buf[3] = self.codec as u8;
        buf[4..8].copy_from_slice(&self.seq.to_be_bytes());
        buf[8..12].copy_from_slice(&self.timestamp.to_be_bytes());
        buf[12..14].copy_from_slice(&self.payload_len.to_be_bytes());
        buf[14..16].copy_from_slice(&self.flags.to_be_bytes());
        buf
    }

    pub fn decode(raw: &[u8]) -> Result<Self, PacketError> {
        if raw.len() < HEADER_LEN {
            return Err(PacketError::TooShort(raw.len()));
        }
        if raw[0] != MAGIC[0] || raw[1] != MAGIC[1] {
            return Err(PacketError::InvalidMagic);
        }
        let version = raw[2];
        if version != PROTOCOL_VERSION {
            return Err(PacketError::UnsupportedVersion(version));
        }
        let codec = CodecKind::from_wire(raw[3])?;
        let seq = u32::from_be_bytes([raw[4], raw[5], raw[6], raw[7]]);
        let timestamp = u32::from_be_bytes([raw[8], raw[9], raw[10], raw[11]]);
        let payload_len = u16::from_be_bytes([raw[12], raw[13]]);
        if usize::from(payload_len) > MAX_PAYLOAD_LEN {
            return Err(PacketError::PayloadTooLarge(usize::from(payload_len)));
        }
        let flags = u16::from_be_bytes([raw[14], raw[15]]);
        Ok(Self {
            version,
            codec,
            seq,
            timestamp,
            payload_len,
            flags,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub header: PacketHeader,
    pub payload: Vec<u8>,
}

impl Packet {
    pub fn new(
        codec: CodecKind,
        seq: u32,
        timestamp: u32,
        flags: u16,
        payload: Vec<u8>,
    ) -> Result<Self, PacketError> {
        if payload.len() > MAX_PAYLOAD_LEN {
            return Err(PacketError::PayloadTooLarge(payload.len()));
        }
        let payload_len = u16::try_from(payload.len())
            .map_err(|_| PacketError::PayloadTooLarge(payload.len()))?;
        Ok(Self {
            header: PacketHeader::new(codec, seq, timestamp, payload_len, flags),
            payload,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>, PacketError> {
        if self.payload.len() > MAX_PAYLOAD_LEN {
            return Err(PacketError::PayloadTooLarge(self.payload.len()));
        }
        if usize::from(self.header.payload_len) != self.payload.len() {
            return Err(PacketError::LengthMismatch {
                expected: usize::from(self.header.payload_len),
                actual: self.payload.len(),
            });
        }
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        out.extend_from_slice(&self.header.encode());
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    pub fn encode_into(&self, dst: &mut [u8]) -> Result<usize, PacketError> {
        let total = HEADER_LEN + self.payload.len();
        if self.payload.len() > MAX_PAYLOAD_LEN {
            return Err(PacketError::PayloadTooLarge(self.payload.len()));
        }
        if dst.len() < total {
            return Err(PacketError::LengthMismatch {
                expected: total,
                actual: dst.len(),
            });
        }
        dst[0..HEADER_LEN].copy_from_slice(&self.header.encode());
        dst[HEADER_LEN..total].copy_from_slice(&self.payload);
        Ok(total)
    }

    pub fn decode(raw: &[u8]) -> Result<Self, PacketError> {
        let header = PacketHeader::decode(raw)?;
        let expected = usize::from(header.payload_len);
        let actual = raw.len() - HEADER_LEN;
        if actual != expected {
            return Err(PacketError::LengthMismatch { expected, actual });
        }
        Ok(Self {
            header,
            payload: raw[HEADER_LEN..].to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_roundtrip_works() {
        let pkt = Packet::new(CodecKind::Pcm16, 42, 48_000, FLAG_KEYFRAME, vec![1, 2, 3, 4])
            .unwrap();
        let bytes = pkt.encode().unwrap();
        assert_eq!(bytes.len(), HEADER_LEN + 4);
        assert_eq!(&bytes[0..2], b"RR");

        let decoded = Packet::decode(&bytes).unwrap();
        assert_eq!(decoded, pkt);
        assert!(decoded.header.is_keyframe());
        assert!(!decoded.header.is_muted());
    }

    #[test]
    fn rejects_malformed_packets() {
        assert_eq!(Packet::decode(&[0u8; 4]), Err(PacketError::TooShort(4)));

        let mut bad_magic = Packet::new(CodecKind::Opus, 1, 0, 0, vec![0xAA])
            .unwrap()
            .encode()
            .unwrap();
        bad_magic[0] = b'X';
        assert_eq!(Packet::decode(&bad_magic), Err(PacketError::InvalidMagic));

        let mut bad_ver = Packet::new(CodecKind::Opus, 1, 0, 0, vec![0xAA])
            .unwrap()
            .encode()
            .unwrap();
        bad_ver[2] = 99;
        assert_eq!(
            Packet::decode(&bad_ver),
            Err(PacketError::UnsupportedVersion(99))
        );

        assert_eq!(
            Packet::new(CodecKind::Pcm16, 1, 0, 0, vec![0u8; MAX_PAYLOAD_LEN + 1]),
            Err(PacketError::PayloadTooLarge(MAX_PAYLOAD_LEN + 1))
        );

        let mut truncated = Packet::new(CodecKind::Pcm16, 1, 0, 0, vec![1, 2, 3, 4])
            .unwrap()
            .encode()
            .unwrap();
        truncated.pop();
        assert_eq!(
            Packet::decode(&truncated),
            Err(PacketError::LengthMismatch {
                expected: 4,
                actual: 3
            })
        );
    }
}
