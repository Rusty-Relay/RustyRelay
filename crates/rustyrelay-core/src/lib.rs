pub mod audio_io;
pub mod browser_bridge;
pub mod codec;
pub mod crypto;
pub mod discovery;
pub mod error;
pub mod jitter;
pub mod meter;
pub mod session;
pub mod transport;

pub use audio_io::{
    AudioDeviceInfo, AudioDirection, CaptureStream, PlaybackStream, list_devices,
    open_capture_stream, open_playback_stream,
};
pub use browser_bridge::{
    AudioBroadcaster, BrowserBridgeHandle, bridge_html, start_browser_bridge,
};
pub use codec::{AudioCodec, Pcm16Codec};
pub use crypto::SessionCipher;
pub use discovery::{
    AdvertiseConfig, DiscoveredPeer, SERVICE_TYPE, ServiceAdvertiser, classify_ipv4_label,
    discover_peers, list_local_ipv4s, local_ipv4_address,
};
pub use error::RelayError;
pub use jitter::{JitterBuffer, JitterStats};
pub use meter::AtomicMeter;
pub use session::{
    AudioQuality, ReceiverOptions, SenderOptions, SessionStats, StopToken, run_receiver_session,
    run_sender_session,
};
pub use transport::{
    MAX_CONTROL_LINE_BYTES, MAX_PIN_ATTEMPTS, MAX_UDP_DATAGRAM, PIN_LOCKOUT_DURATION,
    PinRateLimiter, accept_pair_request, accept_pair_request_with_limiter, bind_udp,
    constant_time_eq, recv_packet, request_pair, send_packet, validate_device_name,
};
