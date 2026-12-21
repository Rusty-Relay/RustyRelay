use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustyrelay_proto::{
    ControlMessage, DeviceRole, HEADER_LEN, MAX_PAYLOAD_LEN, Packet, StreamConfig,
};

use crate::error::RelayError;

pub const MAX_UDP_DATAGRAM: usize = HEADER_LEN + MAX_PAYLOAD_LEN;
pub const MAX_CONTROL_LINE_BYTES: usize = 4096;
pub const MAX_DEVICE_NAME_LEN: usize = 64;
pub const MAX_PIN_ATTEMPTS: u32 = 5;
pub const PIN_LOCKOUT_DURATION: Duration = Duration::from_secs(30);

/// Constant-time string equality check to reduce timing side-channels on pairing PINs.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let max_len = ab.len().max(bb.len());
    let mut diff = ab.len() ^ bb.len();
    for i in 0..max_len {
        let x = ab.get(i).copied().unwrap_or(0);
        let y = bb.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

/// Validates and trims a peer-supplied device name (rejects control characters).
pub fn validate_device_name(name: &str) -> Result<String, RelayError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_DEVICE_NAME_LEN {
        return Err(RelayError::Control(format!(
            "device_name length must be 1..={MAX_DEVICE_NAME_LEN}"
        )));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(RelayError::Control(
            "device_name must not contain control characters".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Rate limiter for pairing PIN attempts to block local brute-force guessing.
#[derive(Debug, Clone)]
pub struct PinRateLimiter {
    failed_attempts: u32,
    locked_until: Option<Instant>,
    max_attempts: u32,
    lockout_duration: Duration,
}

impl Default for PinRateLimiter {
    fn default() -> Self {
        Self::new(MAX_PIN_ATTEMPTS, PIN_LOCKOUT_DURATION)
    }
}

impl PinRateLimiter {
    pub fn new(max_attempts: u32, lockout_duration: Duration) -> Self {
        Self {
            failed_attempts: 0,
            locked_until: None,
            max_attempts: max_attempts.max(1),
            lockout_duration,
        }
    }

    pub fn check_allowed(&mut self) -> Result<(), RelayError> {
        if let Some(until) = self.locked_until {
            if Instant::now() < until {
                let secs = until.saturating_duration_since(Instant::now()).as_secs().max(1);
                return Err(RelayError::PairRejected(format!(
                    "too many failed PIN attempts; try again in {secs}s"
                )));
            }
            self.locked_until = None;
            self.failed_attempts = 0;
        }
        Ok(())
    }

    pub fn record_failure(&mut self) {
        self.failed_attempts = self.failed_attempts.saturating_add(1);
        if self.failed_attempts >= self.max_attempts {
            self.locked_until = Some(Instant::now() + self.lockout_duration);
        }
    }

    pub fn record_success(&mut self) {
        self.failed_attempts = 0;
        self.locked_until = None;
    }
}

pub fn bind_udp(bind_addr: SocketAddr) -> Result<UdpSocket, RelayError> {
    let socket = UdpSocket::bind(bind_addr)?;
    socket.set_read_timeout(Some(Duration::from_millis(50)))?;
    socket.set_write_timeout(Some(Duration::from_millis(200)))?;
    Ok(socket)
}

pub fn send_packet(
    socket: &UdpSocket,
    target: SocketAddr,
    packet: &Packet,
    scratch: &mut [u8; MAX_UDP_DATAGRAM],
) -> Result<usize, RelayError> {
    let written = packet.encode_into(scratch)?;
    let sent = socket.send_to(&scratch[..written], target)?;
    Ok(sent)
}

pub fn recv_packet(
    socket: &UdpSocket,
    scratch: &mut [u8; MAX_UDP_DATAGRAM],
) -> Result<Option<(Packet, SocketAddr)>, RelayError> {
    match socket.recv_from(scratch) {
        Ok((len, src)) => {
            let pkt = Packet::decode(&scratch[..len])?;
            Ok(Some((pkt, src)))
        }
        Err(err)
            if err.kind() == std::io::ErrorKind::WouldBlock
                || err.kind() == std::io::ErrorKind::TimedOut =>
        {
            Ok(None)
        }
        Err(err) => Err(RelayError::Io(err)),
    }
}

pub fn write_control(stream: &mut TcpStream, msg: &ControlMessage) -> Result<(), RelayError> {
    let line = msg.encode_line()?;
    stream.write_all(line.as_bytes())?;
    stream.flush()?;
    Ok(())
}

pub fn read_control(reader: &mut BufReader<TcpStream>) -> Result<ControlMessage, RelayError> {
    let mut line = String::new();
    let mut limited = reader.take((MAX_CONTROL_LINE_BYTES as u64) + 1);
    let n = limited.read_line(&mut line)?;
    if n == 0 {
        return Err(RelayError::Control("peer closed control connection".into()));
    }
    if line.len() > MAX_CONTROL_LINE_BYTES {
        return Err(RelayError::Control(format!(
            "control message exceeded max size ({MAX_CONTROL_LINE_BYTES} bytes)"
        )));
    }
    let msg = ControlMessage::decode_line(&line)?;
    Ok(msg)
}

pub fn generate_session_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("rr-{:x}", nanos & 0xFFFF_FFFF)
}

/// Server-side TCP pairing handshake (used by sender awaiting a receiver).
pub fn accept_pair_request(
    listener: &TcpListener,
    device_name: &str,
    expected_pin: Option<&str>,
    config: &StreamConfig,
) -> Result<(SocketAddr, String, String, TcpStream), RelayError> {
    let mut limiter = PinRateLimiter::default();
    accept_pair_request_with_limiter(listener, device_name, expected_pin, config, &mut limiter)
}

/// Server-side TCP pairing handshake with explicit PIN rate limiting and input validation.
pub fn accept_pair_request_with_limiter(
    listener: &TcpListener,
    device_name: &str,
    expected_pin: Option<&str>,
    config: &StreamConfig,
    limiter: &mut PinRateLimiter,
) -> Result<(SocketAddr, String, String, TcpStream), RelayError> {
    let (mut stream, peer_addr) = listener.accept()?;
    // Windows Winsock accepted sockets inherit non-blocking mode from the listener.
    // Force blocking mode here so read/write timeouts work instead of instantly failing with WouldBlock!
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.set_nodelay(true)?;

    if let Err(err) = limiter.check_allowed() {
        eprintln!("[rustyrelay][security] blocked pairing attempt from {peer_addr}: {err}");
        let _ = write_control(
            &mut stream,
            &ControlMessage::PairRejected {
                reason: err.to_string(),
            },
        );
        return Err(err);
    }

    write_control(
        &mut stream,
        &ControlMessage::hello(device_name, DeviceRole::Sender, expected_pin.is_some()),
    )?;

    let mut reader = BufReader::new(stream.try_clone()?);
    match read_control(&mut reader)? {
        ControlMessage::Pair {
            device_name: peer_name,
            pin,
            listen_udp_port,
        } => {
            let safe_peer_name = match validate_device_name(&peer_name) {
                Ok(n) => n,
                Err(err) => {
                    let _ = write_control(
                        &mut stream,
                        &ControlMessage::PairRejected {
                            reason: err.to_string(),
                        },
                    );
                    return Err(err);
                }
            };
            if listen_udp_port == 0 {
                let reason = "invalid listen_udp_port: must be 1..=65535".to_owned();
                let _ = write_control(
                    &mut stream,
                    &ControlMessage::PairRejected {
                        reason: reason.clone(),
                    },
                );
                return Err(RelayError::Control(reason));
            }

            if let Some(required) = expected_pin {
                let provided = pin.as_deref().unwrap_or("");
                if !constant_time_eq(provided, required) {
                    limiter.record_failure();
                    eprintln!(
                        "[rustyrelay][security] rejected invalid pairing PIN from {peer_addr} (device '{safe_peer_name}')"
                    );
                    let reason = "invalid pairing PIN".to_owned();
                    let _ = write_control(
                        &mut stream,
                        &ControlMessage::PairRejected {
                            reason: reason.clone(),
                        },
                    );
                    return Err(RelayError::PairRejected(reason));
                }
            }

            limiter.record_success();
            let session_id = generate_session_id();
            write_control(
                &mut stream,
                &ControlMessage::PairOk {
                    session_id: session_id.clone(),
                    config: config.clone(),
                },
            )?;
            let audio_target = SocketAddr::new(peer_addr.ip(), listen_udp_port);
            Ok((audio_target, safe_peer_name, session_id, stream))
        }
        other => Err(RelayError::Control(format!(
            "expected pair request, got {other:?}"
        ))),
    }
}

/// Client-side TCP pairing handshake (used by receiver connecting to a sender).
pub fn request_pair(
    control_addr: SocketAddr,
    device_name: &str,
    pin: Option<String>,
    listen_udp_port: u16,
) -> Result<(String, StreamConfig, TcpStream), RelayError> {
    let mut stream = TcpStream::connect_timeout(&control_addr, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.set_nodelay(true)?;

    let mut reader = BufReader::new(stream.try_clone()?);
    match read_control(&mut reader)? {
        ControlMessage::Hello {
            protocol_version,
            pin_required,
            ..
        } => {
            if protocol_version != rustyrelay_proto::PROTOCOL_VERSION {
                return Err(RelayError::Control(format!(
                    "protocol version mismatch: remote={protocol_version}, local={}",
                    rustyrelay_proto::PROTOCOL_VERSION
                )));
            }
            if pin_required && pin.is_none() {
                return Err(RelayError::PairRejected("PIN required by sender".into()));
            }
        }
        other => {
            return Err(RelayError::Control(format!(
                "expected hello message, got {other:?}"
            )));
        }
    }

    write_control(
        &mut stream,
        &ControlMessage::Pair {
            device_name: device_name.to_owned(),
            pin,
            listen_udp_port,
        },
    )?;

    match read_control(&mut reader)? {
        ControlMessage::PairOk { session_id, config } => Ok((session_id, config, stream)),
        ControlMessage::PairRejected { reason } => Err(RelayError::PairRejected(reason)),
        other => Err(RelayError::Control(format!(
            "expected pair_ok or pair_rejected, got {other:?}"
        ))),
    }
}
