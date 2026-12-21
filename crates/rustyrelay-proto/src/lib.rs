pub mod control;
pub mod packet;

pub use control::{ControlMessage, DeviceRole, LatencyPreset, StreamConfig};
pub use packet::{
    CodecKind, FLAG_KEYFRAME, FLAG_MUTED, HEADER_LEN, MAGIC, MAX_PAYLOAD_LEN, PROTOCOL_VERSION,
    Packet, PacketError, PacketHeader,
};

pub const DEFAULT_AUDIO_PORT: u16 = 59100;
pub const DEFAULT_CONTROL_PORT: u16 = 59101;
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
pub const DEFAULT_CHANNELS: u16 = 2;
