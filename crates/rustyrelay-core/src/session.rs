use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ringbuf::traits::{Consumer, Producer};
use rustyrelay_proto::{CodecKind, DeviceRole, FLAG_MUTED, LatencyPreset, Packet, StreamConfig};
use serde::{Deserialize, Serialize};

use crate::audio_io::{open_capture_stream, open_playback_stream};
use crate::browser_bridge::{AudioBroadcaster, start_browser_bridge};
use crate::codec::{AudioCodec, Pcm16Codec};
use crate::discovery::{AdvertiseConfig, ServiceAdvertiser, local_ipv4_address};
use crate::error::RelayError;
use crate::jitter::JitterBuffer;
use crate::meter::AtomicMeter;
use crate::transport::{
    MAX_UDP_DATAGRAM, PinRateLimiter, accept_pair_request_with_limiter, bind_udp, recv_packet,
    request_pair, send_packet,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AudioQuality {
    /// 48 kHz stereo PCM16 (~1536 kbps).
    #[default]
    Studio,
    /// 24 kHz stereo PCM16 (~768 kbps, 2x less bandwidth).
    Balanced,
    /// 24 kHz mono PCM16 (~384 kbps, 4x less bandwidth).
    DataSaver,
    /// 16 kHz mono PCM16 (~256 kbps, 6x less bandwidth — best for weak Wi-Fi).
    UltraSaver,
}

impl AudioQuality {
    pub fn from_str_lossy(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("balanced") | Some("medium") => Self::Balanced,
            Some("data-saver") | Some("low") => Self::DataSaver,
            Some("ultra-saver") | Some("tiny") => Self::UltraSaver,
            _ => Self::Studio,
        }
    }

    /// Returns `(target_sample_rate, target_channels, decimate_factor)` given capture rate.
    pub fn target_params(self, src_rate: u32, src_channels: u16) -> (u32, u16, usize) {
        let safe_ch = src_channels.max(1);
        match self {
            Self::Studio => (src_rate, safe_ch, 1),
            Self::Balanced => {
                if src_rate >= 44_100 {
                    (src_rate / 2, safe_ch.min(2), 2)
                } else {
                    (src_rate, safe_ch.min(2), 1)
                }
            }
            Self::DataSaver => {
                if src_rate >= 44_100 {
                    (src_rate / 2, 1, 2)
                } else {
                    (src_rate, 1, 1)
                }
            }
            Self::UltraSaver => {
                if src_rate >= 44_100 {
                    (src_rate / 3, 1, 3)
                } else {
                    (src_rate / 2, 1, 2)
                }
            }
        }
    }
}

fn downsample_pcm(
    src: &[f32],
    src_ch: usize,
    dst_ch: usize,
    decimate: usize,
    out: &mut Vec<f32>,
) {
    out.clear();
    if src_ch == 0 {
        return;
    }
    let step = decimate.max(1);
    let total_frames = src.len() / src_ch;
    let mut f = 0usize;
    while f < total_frames {
        let base = f * src_ch;
        if dst_ch == 1 {
            let mut sum = 0.0f32;
            for c in 0..src_ch {
                sum += src[base + c];
            }
            out.push(sum / src_ch as f32);
        } else {
            for c in 0..dst_ch {
                out.push(src[base + c.min(src_ch - 1)]);
            }
        }
        f += step;
    }
}

#[derive(Clone, Default)]
pub struct StopToken {
    flag: Arc<AtomicBool>,
    kick_queue: Arc<Mutex<Vec<String>>>,
}

impl StopToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stop(&self) {
        self.flag.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }

    pub fn kick_peer(&self, label: impl Into<String>) {
        if let Ok(mut q) = self.kick_queue.lock() {
            q.push(label.into());
        }
    }

    pub fn drain_kicks(&self) -> Vec<String> {
        self.kick_queue
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStats {
    pub packets_sent: u64,
    pub packets_received: u64,
    pub bytes_transferred: u64,
    pub packets_lost: u64,
    pub late_dropped: u64,
    pub underruns: u64,
    pub loss_percent: f32,
    pub peak_db: f32,
    pub rms_db: f32,
    pub elapsed_secs: f32,
    #[serde(default)]
    pub connected_peers: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SenderOptions {
    pub device: Option<String>,
    pub use_microphone: bool,
    pub target: Option<SocketAddr>,
    pub bind_ip: String,
    pub audio_port: u16,
    pub control_port: u16,
    pub pin: Option<String>,
    pub device_name: String,
    pub muted: Arc<AtomicBool>,
    pub stats_interval: Duration,
    /// Optional local HTTP/WebSocket port to serve the browser WebAudio test receiver.
    pub web_port: Option<u16>,
    /// Advertise this sender via mDNS (`_rustyrelay._udp.local.`) on the LAN.
    pub advertise_mdns: bool,
    /// Run browser-only mode (skip waiting for a UDP/TCP native receiver).
    pub web_only: bool,
    /// Bandwidth / audio quality preset.
    pub quality: AudioQuality,
}

#[derive(Debug, Clone)]
pub struct ReceiverOptions {
    pub device: Option<String>,
    pub bind_ip: String,
    pub audio_port: u16,
    pub connect_control: Option<SocketAddr>,
    pub pin: Option<String>,
    pub device_name: String,
    pub latency: LatencyPreset,
    pub stats_interval: Duration,
}

fn default_frame_samples(channels: u16) -> usize {
    let bytes_per_frame = usize::from(channels.max(1)) * 2;
    1280 / bytes_per_frame
}

/// Runs a headless PC audio sender loop until `stop` is triggered.
pub fn run_sender_session(
    opts: SenderOptions,
    stop: StopToken,
    mut on_stats: impl FnMut(&SessionStats),
) -> Result<SessionStats, RelayError> {
    let ring_capacity = 48_000 * 2;
    let mut capture = open_capture_stream(
        opts.device.as_deref(),
        opts.use_microphone,
        ring_capacity,
        Arc::clone(&opts.muted),
    )?;

    let (tx_rate, tx_channels, decimate) = opts.quality.target_params(capture.sample_rate, capture.channels);
    let src_ch = usize::from(capture.channels.max(1));
    let dst_ch = usize::from(tx_channels);
    let out_frame_samples = default_frame_samples(tx_channels);
    let src_frame_samples = out_frame_samples * decimate;
    let samples_per_packet = src_frame_samples * src_ch;
    let stream_cfg = StreamConfig::new(
        CodecKind::Pcm16,
        tx_rate,
        tx_channels,
        opts.audio_port,
    );

    // Always advertise mDNS when enabled so the PC name appears on mobile even with Browser Listen on.
    let _advertiser = if opts.advertise_mdns {
        match ServiceAdvertiser::start(AdvertiseConfig {
            instance_name: &opts.device_name,
            role: DeviceRole::Sender,
            audio_port: opts.audio_port,
            control_port: opts.control_port,
            pin_required: opts.pin.is_some(),
        }) {
            Ok(adv) => {
                eprintln!("[rustyrelay] advertising via mDNS as {}", adv.fullname());
                Some(adv)
            }
            Err(err) => {
                eprintln!("[rustyrelay] mDNS advertise skipped: {err}");
                None
            }
        }
    } else {
        None
    };

    let (broadcaster, _bridge) = if let Some(web_port) = opts.web_port {
        let b = AudioBroadcaster::new(tx_rate, tx_channels);
        let addr: SocketAddr = format!("{}:{web_port}", opts.bind_ip)
            .parse()
            .map_err(|e| RelayError::InvalidConfig(format!("invalid web bridge bind addr: {e}")))?;
        let handle = start_browser_bridge(addr, b.clone(), stop.clone())?;
        let shown_ip = local_ipv4_address()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "127.0.0.1".to_owned());
        eprintln!(
            "[rustyrelay] browser WebAudio receiver: http://{shown_ip}:{}/",
            handle.bind_addr.port()
        );
        (Some(b), Some(handle))
    } else {
        (None, None)
    };

    // Keep native UDP targets & friendly names in shared lists so Browser Listen AND multiple phones work together.
    let udp_targets: Arc<Mutex<Vec<SocketAddr>>> = Arc::new(Mutex::new(Vec::new()));
    let peer_labels: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    if let Some(addr) = opts.target {
        if let Ok(mut list) = udp_targets.lock() {
            list.push(addr);
        }
        if let Ok(mut labels) = peer_labels.lock() {
            labels.push(format!("Direct · {addr}"));
        }
    }

    if opts.target.is_none() && !opts.web_only {
        let bind_addr: SocketAddr = format!("{}:{}", opts.bind_ip, opts.control_port)
            .parse()
            .map_err(|e| RelayError::InvalidConfig(format!("invalid control bind addr: {e}")))?;
        let listener = TcpListener::bind(bind_addr)?;
        listener.set_nonblocking(true)?;
        let targets_bg = Arc::clone(&udp_targets);
        let labels_bg = Arc::clone(&peer_labels);
        let stop_bg = stop.clone();
        let dev_name_bg = opts.device_name.clone();
        let pin_bg = opts.pin.clone();
        let cfg_bg = stream_cfg.clone();

        thread::spawn(move || {
            let mut limiter = PinRateLimiter::default();
            let mut keepalives = Vec::new();
            while !stop_bg.is_stopped() {
                match accept_pair_request_with_limiter(
                    &listener,
                    &dev_name_bg,
                    pin_bg.as_deref(),
                    &cfg_bg,
                    &mut limiter,
                ) {
                    Ok((audio_target, peer_name, session_id, stream)) => {
                        let tag = match audio_target.ip() {
                            std::net::IpAddr::V4(v4) => crate::discovery::classify_ipv4_label(v4),
                            std::net::IpAddr::V6(_) => "Wi-Fi",
                        };
                        let label = format!("{peer_name} · {tag} · {}", audio_target.ip());
                        eprintln!(
                            "[rustyrelay] paired with receiver '{peer_name}' (session {session_id}) -> {audio_target}"
                        );
                        if let Ok(mut list) = targets_bg.lock() {
                            if !list.contains(&audio_target) {
                                list.push(audio_target);
                            }
                        }
                        if let Ok(mut labels) = labels_bg.lock() {
                            if !labels.contains(&label) {
                                labels.push(label);
                            }
                        }
                        keepalives.push(stream);
                    }
                    Err(RelayError::Io(ref io_err))
                        if io_err.kind() == std::io::ErrorKind::WouldBlock =>
                    {
                        thread::sleep(Duration::from_millis(40));
                    }
                    Err(err) => {
                        eprintln!("[rustyrelay] pairing listener: {err}");
                        thread::sleep(Duration::from_millis(120));
                    }
                }
            }
        });
    }

    let udp_bind: SocketAddr = format!("{}:0", opts.bind_ip)
        .parse()
        .map_err(|e| RelayError::InvalidConfig(format!("invalid UDP bind addr: {e}")))?;
    let socket = bind_udp(udp_bind)?;

    let mut codec = Pcm16Codec::new(tx_rate, tx_channels, out_frame_samples)?;
    let mut pcm_buf = Vec::with_capacity(samples_per_packet);
    let mut resampled = Vec::with_capacity(out_frame_samples * dst_ch);
    let mut encoded = Vec::with_capacity(1400);
    let mut wire = [0u8; MAX_UDP_DATAGRAM];

    let started = Instant::now();
    let mut last_report = started;
    let mut seq = 0u32;
    let mut timestamp = 0u32;
    let mut stats = SessionStats::default();

    while !stop.is_stopped() {
        while pcm_buf.len() < samples_per_packet {
            if let Some(sample) = capture.consumer.try_pop() {
                pcm_buf.push(sample);
            } else {
                break;
            }
        }

        if pcm_buf.len() < samples_per_packet {
            // Sleep calmly for 3 ms (< half a 6.67 ms audio frame) to eliminate Windows busy-spin CPU spikes.
            thread::sleep(Duration::from_millis(3));
            continue;
        }

        if decimate == 1 && dst_ch == src_ch {
            codec.encode(&pcm_buf[..samples_per_packet], &mut encoded)?;
        } else {
            downsample_pcm(&pcm_buf[..samples_per_packet], src_ch, dst_ch, decimate, &mut resampled);
            codec.encode(&resampled, &mut encoded)?;
        }
        pcm_buf.clear();

        let flags = if opts.muted.load(Ordering::Relaxed) {
            FLAG_MUTED
        } else {
            0
        };
        if let Some(ref b) = broadcaster {
            b.broadcast(&encoded);
        }
        let mut sent = 0usize;
        if let Ok(list) = udp_targets.lock() {
            if !list.is_empty() {
                let pkt = Packet::new(
                    CodecKind::Pcm16,
                    seq,
                    timestamp,
                    flags,
                    encoded.clone(),
                )?;
                for &addr in list.iter() {
                    if let Ok(n) = send_packet(&socket, addr, &pkt, &mut wire) {
                        sent += n;
                    }
                }
            }
        }
        if sent == 0 {
            sent = encoded.len();
        }

        seq = seq.wrapping_add(1);
        timestamp = timestamp.wrapping_add(out_frame_samples as u32);
        stats.packets_sent += 1;
        stats.bytes_transferred += sent as u64;

        let now = Instant::now();
        // Process any peer removal requests from the PC UI
        for kicked in stop.drain_kicks() {
            if let Some(ref b) = broadcaster {
                b.disconnect_label(&kicked);
            }
            let ip_part = kicked.rsplit(" · ").next().unwrap_or("");
            if let Ok(mut list) = udp_targets.lock() {
                list.retain(|addr| addr.ip().to_string() != ip_part);
            }
            if let Ok(mut labels) = peer_labels.lock() {
                labels.retain(|l| l != &kicked);
            }
        }

        if now.duration_since(last_report) >= opts.stats_interval {
            stats.peak_db = AtomicMeter::linear_to_db(capture.meter.take_peak());
            stats.rms_db = AtomicMeter::linear_to_db(capture.meter.rms());
            stats.elapsed_secs = now.duration_since(started).as_secs_f32();
            let mut combined = peer_labels.lock().map(|l| l.clone()).unwrap_or_default();
            if let Some(ref b) = broadcaster {
                combined.extend(b.client_labels());
            }
            stats.connected_peers = combined;
            on_stats(&stats);
            last_report = now;
        }
    }

    stats.elapsed_secs = started.elapsed().as_secs_f32();
    Ok(stats)
}

/// Runs a headless PC audio receiver loop until `stop` is triggered.
pub fn run_receiver_session(
    opts: ReceiverOptions,
    stop: StopToken,
    mut on_stats: impl FnMut(&SessionStats),
) -> Result<SessionStats, RelayError> {
    let bind_addr: SocketAddr = format!("{}:{}", opts.bind_ip, opts.audio_port)
        .parse()
        .map_err(|e| RelayError::InvalidConfig(format!("invalid UDP bind addr: {e}")))?;
    let socket = bind_udp(bind_addr)?;
    let local_udp_port = socket.local_addr()?.port();

    let (sample_rate, channels, frame_samples, _control_keepalive) = match opts.connect_control {
        Some(ctrl_addr) => {
            let (session_id, cfg, stream) = request_pair(
                ctrl_addr,
                &opts.device_name,
                opts.pin.clone(),
                local_udp_port,
            )?;
            eprintln!(
                "[rustyrelay] paired with sender {ctrl_addr} (session {session_id}, {} Hz, {} ch)",
                cfg.sample_rate, cfg.channels
            );
            (
                cfg.sample_rate,
                cfg.channels,
                cfg.frame_samples as usize,
                Some(stream),
            )
        }
        None => (48_000, 2, default_frame_samples(2), None),
    };

    let mut playback = open_playback_stream(opts.device.as_deref(), 48_000 * 2)?;
    let mut codec = Pcm16Codec::new(sample_rate, channels, frame_samples)?;
    let frame_ms = (frame_samples as f32 / sample_rate.max(1) as f32) * 1000.0;
    let mut jitter = JitterBuffer::new(opts.latency, frame_ms);

    let mut wire = [0u8; MAX_UDP_DATAGRAM];
    let mut decoded = Vec::with_capacity(frame_samples * usize::from(channels));
    let started = Instant::now();
    let mut last_report = started;
    let mut stats = SessionStats::default();

    while !stop.is_stopped() {
        match recv_packet(&socket, &mut wire) {
            Ok(Some((pkt, _src))) => {
                stats.bytes_transferred += (rustyrelay_proto::HEADER_LEN + pkt.payload.len()) as u64;
                if pkt.header.codec == CodecKind::Pcm16 {
                    jitter.push(pkt.header.seq, pkt.payload);
                }
            }
            Ok(None) => {}
            Err(err) => {
                eprintln!("[rustyrelay] dropped invalid packet: {err}");
            }
        }

        while let Some(payload) = jitter.pop() {
            if codec.decode(&payload, &mut decoded).is_ok() {
                for &s in &decoded {
                    let _ = playback.producer.try_push(s);
                }
            }
        }

        let now = Instant::now();
        if now.duration_since(last_report) >= opts.stats_interval {
            let js = jitter.stats();
            stats.packets_received = js.received;
            stats.packets_lost = js.lost;
            stats.late_dropped = js.late_dropped;
            stats.underruns = js.underruns;
            stats.loss_percent = js.loss_percent();
            stats.peak_db = AtomicMeter::linear_to_db(playback.meter.take_peak());
            stats.rms_db = AtomicMeter::linear_to_db(playback.meter.rms());
            stats.elapsed_secs = now.duration_since(started).as_secs_f32();
            on_stats(&stats);
            last_report = now;
        }
    }

    let js = jitter.stats();
    stats.packets_received = js.received;
    stats.packets_lost = js.lost;
    stats.late_dropped = js.late_dropped;
    stats.underruns = js.underruns;
    stats.loss_percent = js.loss_percent();
    stats.elapsed_secs = started.elapsed().as_secs_f32();
    Ok(stats)
}
