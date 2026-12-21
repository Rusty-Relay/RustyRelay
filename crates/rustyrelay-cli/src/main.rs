use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use rustyrelay_core::{
    AudioDirection, ReceiverOptions, SenderOptions, StopToken, discover_peers, list_devices,
    run_receiver_session, run_sender_session,
};
use rustyrelay_proto::{DEFAULT_AUDIO_PORT, DEFAULT_CONTROL_PORT, LatencyPreset};

#[derive(Debug, Parser)]
#[command(
    name = "rustyrelay",
    version,
    about = "Clean-room, low-latency audio streaming utility written in Rust",
    after_help = "Author: Sujalx7 — https://github.com/Sujalx77"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum LatencyArg {
    UltraLow,
    Balanced,
    Stable,
}

impl From<LatencyArg> for LatencyPreset {
    fn from(value: LatencyArg) -> Self {
        match value {
            LatencyArg::UltraLow => LatencyPreset::UltraLow,
            LatencyArg::Balanced => LatencyPreset::Balanced,
            LatencyArg::Stable => LatencyPreset::Stable,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// List available audio output (loopback) and input (microphone) devices.
    Devices,
    /// Capture PC audio (or microphone) and stream it over UDP.
    Send {
        /// Substring of the device name to capture (defaults to system default).
        #[arg(long)]
        device: Option<String>,
        /// Capture from an input device (microphone) instead of system output loopback.
        #[arg(long, default_value_t = false)]
        mic: bool,
        /// Direct UDP destination IP:PORT (skips TCP control pairing handshake).
        #[arg(long)]
        to: Option<SocketAddr>,
        /// Local IP to bind control/UDP sockets.
        #[arg(long, default_value = "0.0.0.0")]
        bind: String,
        /// Advertised audio UDP port.
        #[arg(long, default_value_t = DEFAULT_AUDIO_PORT)]
        port: u16,
        /// Control TCP port for pairing when `--to` is omitted.
        #[arg(long, default_value_t = DEFAULT_CONTROL_PORT)]
        control_port: u16,
        /// Optional pairing PIN required from receivers.
        #[arg(long)]
        pin: Option<String>,
        /// Friendly device name announced during pairing.
        #[arg(long)]
        name: Option<String>,
        /// Also serve a browser WebAudio test receiver on this HTTP/WS port.
        #[arg(long)]
        web_port: Option<u16>,
        /// Disable mDNS LAN advertisement.
        #[arg(long, default_value_t = false)]
        no_mdns: bool,
    },
    /// Stream PC audio straight to any phone or PC browser on your Wi-Fi.
    ServeWeb {
        /// Substring of the device name to capture (defaults to system default).
        #[arg(long)]
        device: Option<String>,
        /// Capture from an input device (microphone) instead of system output loopback.
        #[arg(long, default_value_t = false)]
        mic: bool,
        /// Local IP to bind the HTTP/WebSocket bridge.
        #[arg(long, default_value = "0.0.0.0")]
        bind: String,
        /// HTTP/WebSocket port for the browser receiver page.
        #[arg(long, default_value_t = 8080)]
        port: u16,
    },
    /// Receive a RustyRelay UDP audio stream and play it locally.
    Receive {
        /// Substring of the output device name (defaults to system default).
        #[arg(long)]
        device: Option<String>,
        /// Local IP to bind the UDP receiver socket.
        #[arg(long, default_value = "0.0.0.0")]
        bind: String,
        /// Local UDP port to listen on.
        #[arg(long, default_value_t = DEFAULT_AUDIO_PORT)]
        port: u16,
        /// Sender control TCP address (IP:PORT) to pair with.
        #[arg(long)]
        connect: Option<SocketAddr>,
        /// Pairing PIN if required by the sender.
        #[arg(long)]
        pin: Option<String>,
        /// Friendly device name announced during pairing.
        #[arg(long)]
        name: Option<String>,
        /// Jitter buffer latency preset.
        #[arg(long, value_enum, default_value_t = LatencyArg::Balanced)]
        latency: LatencyArg,
    },
    /// Discover RustyRelay devices on the local network via mDNS.
    Discover {
        /// How many seconds to listen for mDNS advertisements.
        #[arg(long, default_value_t = 3)]
        timeout: u64,
    },
}

fn default_host_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "RustyRelay-PC".to_owned())
}

fn main() {
    let cli = Cli::parse();
    let result = match cli.command {
        Commands::Devices => cmd_devices(),
        Commands::Send {
            device,
            mic,
            to,
            bind,
            port,
            control_port,
            pin,
            name,
            web_port,
            no_mdns,
        } => cmd_send(
            device,
            mic,
            to,
            bind,
            port,
            control_port,
            pin,
            name,
            web_port,
            !no_mdns,
            false,
        ),
        Commands::ServeWeb {
            device,
            mic,
            bind,
            port,
        } => cmd_send(
            device,
            mic,
            None,
            bind,
            DEFAULT_AUDIO_PORT,
            DEFAULT_CONTROL_PORT,
            None,
            None,
            Some(port),
            false,
            true,
        ),
        Commands::Receive {
            device,
            bind,
            port,
            connect,
            pin,
            name,
            latency,
        } => cmd_receive(device, bind, port, connect, pin, name, latency.into()),
        Commands::Discover { timeout } => cmd_discover(timeout),
    };

    if let Err(err) = result {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn cmd_devices() -> Result<(), Box<dyn std::error::Error>> {
    let devices = list_devices()?;
    if devices.is_empty() {
        println!("No audio devices found.");
        return Ok(());
    }

    println!("Outputs (supports WASAPI loopback capture on Windows):");
    for dev in devices
        .iter()
        .filter(|d| d.direction == AudioDirection::Output)
    {
        let marker = if dev.is_default { "*" } else { " " };
        let loop_tag = if dev.supports_loopback {
            " [loopback]"
        } else {
            ""
        };
        println!(
            "  {marker} [{:>2}] {} ({} Hz, {} ch){loop_tag}",
            dev.index, dev.name, dev.default_sample_rate, dev.channels
        );
    }

    println!("\nInputs (microphones / line-in):");
    for dev in devices
        .iter()
        .filter(|d| d.direction == AudioDirection::Input)
    {
        let marker = if dev.is_default { "*" } else { " " };
        println!(
            "  {marker} [{:>2}] {} ({} Hz, {} ch)",
            dev.index, dev.name, dev.default_sample_rate, dev.channels
        );
    }
    Ok(())
}

fn cmd_discover(timeout_secs: u64) -> Result<(), Box<dyn std::error::Error>> {
    println!("[rustyrelay] scanning local network for _rustyrelay._udp.local. ({timeout_secs}s)...");
    let peers = discover_peers(Duration::from_secs(timeout_secs.max(1)))?;
    if peers.is_empty() {
        println!("No RustyRelay peers discovered.");
        println!("Fallback: connect directly with `rustyrelay receive --connect <IP:59101>`.");
        return Ok(());
    }
    for peer in peers {
        let pin_tag = if peer.pin_required { " [PIN]" } else { "" };
        println!(
            "  • {} ({:?})  {}:{} (ctrl {}){pin_tag}",
            peer.name, peer.role, peer.ip, peer.audio_port, peer.control_port
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn cmd_send(
    device: Option<String>,
    use_microphone: bool,
    target: Option<SocketAddr>,
    bind_ip: String,
    audio_port: u16,
    control_port: u16,
    pin: Option<String>,
    name: Option<String>,
    web_port: Option<u16>,
    advertise_mdns: bool,
    web_only: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let opts = SenderOptions {
        device,
        use_microphone,
        target,
        bind_ip: bind_ip.clone(),
        audio_port,
        control_port,
        pin,
        device_name: name.unwrap_or_else(default_host_name),
        muted: Arc::new(AtomicBool::new(false)),
        stats_interval: Duration::from_secs(1),
        web_port,
        advertise_mdns,
        web_only,
        quality: rustyrelay_core::AudioQuality::Studio,
    };

    if web_only {
        println!("[rustyrelay] browser bridge mode active (Ctrl+C to stop)");
    } else {
        match target {
            Some(addr) => println!("[rustyrelay] sending audio directly to {addr} (Ctrl+C to stop)"),
            None => println!(
                "[rustyrelay] waiting for receiver on TCP {bind_ip}:{control_port} (Ctrl+C to stop)"
            ),
        }
    }

    run_sender_session(opts, StopToken::new(), |stats| {
        println!(
            "sent={} pkts  bytes={}  peak={:.1} dB  rms={:.1} dB  elapsed={:.1}s",
            stats.packets_sent,
            stats.bytes_transferred,
            stats.peak_db,
            stats.rms_db,
            stats.elapsed_secs
        );
    })?;
    Ok(())
}

fn cmd_receive(
    device: Option<String>,
    bind_ip: String,
    audio_port: u16,
    connect_control: Option<SocketAddr>,
    pin: Option<String>,
    name: Option<String>,
    latency: LatencyPreset,
) -> Result<(), Box<dyn std::error::Error>> {
    let opts = ReceiverOptions {
        device,
        bind_ip: bind_ip.clone(),
        audio_port,
        connect_control,
        pin,
        device_name: name.unwrap_or_else(default_host_name),
        latency,
        stats_interval: Duration::from_secs(1),
    };

    println!(
        "[rustyrelay] listening on UDP {bind_ip}:{audio_port} (latency: {}, Ctrl+C to stop)",
        latency.label()
    );

    run_receiver_session(opts, StopToken::new(), |stats| {
        println!(
            "recv={} pkts  lost={} ({:.2}%)  late={}  underruns={}  peak={:.1} dB  elapsed={:.1}s",
            stats.packets_received,
            stats.packets_lost,
            stats.loss_percent,
            stats.late_dropped,
            stats.underruns,
            stats.peak_db,
            stats.elapsed_secs
        );
    })?;
    Ok(())
}
