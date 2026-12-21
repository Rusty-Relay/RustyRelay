use rustyrelay_proto::PacketError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RelayError {
    #[error("audio device not found: {0}")]
    DeviceNotFound(String),
    #[error("no default audio device available for {0}")]
    NoDefaultDevice(&'static str),
    #[error("audio stream error: {0}")]
    Audio(String),
    #[error("packet error: {0}")]
    Packet(#[from] PacketError),
    #[error("codec error: {0}")]
    Codec(String),
    #[error("control protocol error: {0}")]
    Control(String),
    #[error("pairing rejected: {0}")]
    PairRejected(String),
    #[error("network I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
}
