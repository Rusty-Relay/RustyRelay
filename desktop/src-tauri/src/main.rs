#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::OpenOptions;
use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustyrelay_core::{
    AudioDeviceInfo, AudioQuality, DiscoveredPeer, ReceiverOptions, SenderOptions, SessionStats,
    StopToken, discover_peers, list_devices, local_ipv4_address, run_receiver_session,
    run_sender_session,
};
use rustyrelay_proto::{DEFAULT_AUDIO_PORT, DEFAULT_CONTROL_PORT, LatencyPreset};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, State};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SystemInfo {
    hostname: String,
    lan_ip: String,
    audio_port: u16,
    control_port: u16,
    author: String,
    repo_url: String,
    version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionEvent {
    mode: String,
    running: bool,
    web_url: Option<String>,
    stats: SessionStats,
    error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartSenderArgs {
    device: Option<String>,
    use_microphone: bool,
    target_addr: Option<String>,
    audio_port: Option<u16>,
    control_port: Option<u16>,
    pin: Option<String>,
    enable_web: bool,
    web_port: Option<u16>,
    web_only: bool,
    advertise_mdns: bool,
    device_name: Option<String>,
    quality: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartReceiverArgs {
    device: Option<String>,
    connect_addr: String,
    audio_port: Option<u16>,
    pin: Option<String>,
    latency: Option<String>,
    device_name: Option<String>,
}

struct AppState {
    stop_token: Mutex<Option<StopToken>>,
    muted: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            stop_token: Mutex::new(None),
            muted: Arc::new(AtomicBool::new(false)),
            running: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn host_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "RustyRelay-PC".to_owned())
}

fn lan_ip() -> String {
    local_ipv4_address()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "127.0.0.1".to_owned())
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            let dir = PathBuf::from(base).join("RustyRelay");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join("crash.log");
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(file, "panic: {info}");
            }
        }
    }));
}

const APP_REPO_OWNER: &str = "Sujalx77";
const APP_REPO_NAME: &str = "RustyRelay";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateStatus {
    current_version: String,
    latest_version: Option<String>,
    update_available: bool,
    download_url: Option<String>,
    release_url: Option<String>,
    message: String,
}

fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split(['.', '-', '+']);
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err("Only http/https URLs are allowed".to_owned());
    }
    if trimmed.chars().any(|c| c.is_control() || matches!(c, '"' | '&' | '|' | ';' | '`')) {
        return Err("URL contains invalid characters".to_owned());
    }
    Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", trimmed])
        .spawn()
        .map_err(|e| format!("Failed to open link: {e}"))?;
    Ok(())
}

#[tauri::command]
async fn check_for_update() -> Result<UpdateStatus, String> {
    let current = env!("CARGO_PKG_VERSION").to_owned();
    let api_url = format!("https://api.github.com/repos/{APP_REPO_OWNER}/{APP_REPO_NAME}/releases/latest");
    let current_clone = current.clone();

    tauri::async_runtime::spawn_blocking(move || {
        // Use raw UTF-8 Invoke-WebRequest so PowerShell 5.1 never mangles non-ASCII release notes.
        let ps_script = format!(
            "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
             try {{ \
               $r = Invoke-WebRequest -UseBasicParsing -Uri '{api_url}' -Headers @{{'User-Agent'='RustyRelay-Updater'}} -TimeoutSec 10; \
               [Console]::Out.Write($r.Content) \
             }} catch {{ \
               if ($_.Exception.Response.StatusCode.value__ -eq 404) {{ \
                 [Console]::Out.Write('__NOT_FOUND__') \
               }} else {{ \
                 throw \
               }} \
             }}"
        );

        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
            .output()
            .map_err(|e| format!("Failed to check updates: {e}"))?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Update check failed: {}", err.trim()));
        }

        let raw = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if raw == "__NOT_FOUND__" {
            return Ok(UpdateStatus {
                current_version: current_clone.clone(),
                latest_version: None,
                update_available: false,
                download_url: None,
                release_url: Some(format!("https://github.com/{APP_REPO_OWNER}/{APP_REPO_NAME}/releases")),
                message: format!("No published GitHub release yet (running v{current_clone})."),
            });
        }

        let json: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| format!("Invalid release metadata: {e}"))?;
        let tag = json
            .get("tag_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let release_url = json
            .get("html_url")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let download_url = json
            .get("assets")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter().find_map(|asset| {
                    let name = asset.get("name")?.as_str()?.to_ascii_lowercase();
                    if name.ends_with(".exe") && name.contains("setup") {
                        asset.get("browser_download_url")?.as_str().map(ToOwned::to_owned)
                    } else {
                        None
                    }
                })
            });

        let cur_ver = parse_semver(&current_clone).unwrap_or((0, 0, 0));
        let lat_ver = parse_semver(&tag).unwrap_or((0, 0, 0));
        let update_available = lat_ver > cur_ver;
        let message = if update_available {
            format!("Update available: {tag} (current: v{current_clone}).")
        } else {
            format!("You're up to date (v{current_clone}).")
        };

        Ok(UpdateStatus {
            current_version: current_clone,
            latest_version: if tag.is_empty() { None } else { Some(tag) },
            update_available,
            download_url,
            release_url,
            message,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn install_update(download_url: String) -> Result<(), String> {
    let url = download_url.trim().to_owned();
    let expected_prefix = format!("https://github.com/{APP_REPO_OWNER}/{APP_REPO_NAME}/releases/download/");
    if !url.starts_with(&expected_prefix) {
        return Err("Refusing update download from untrusted URL.".to_owned());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let dest = std::env::temp_dir().join("rustyrelay_update_setup.exe");
        let ps_script = format!(
            "Invoke-WebRequest -UseBasicParsing -Uri '{}' -OutFile '{}' -TimeoutSec 120",
            url.replace('\'', "''"),
            dest.to_string_lossy().replace('\'', "''")
        );
        let status = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
            .status()
            .map_err(|e| format!("Failed to download update: {e}"))?;
        if !status.success() {
            return Err("Update download failed.".to_owned());
        }
        Command::new(&dest)
            .spawn()
            .map_err(|e| format!("Failed to launch updater: {e}"))?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

const AUTOSTART_REG_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const AUTOSTART_VALUE_NAME: &str = "RustyRelay";

#[tauri::command]
fn get_autostart() -> bool {
    Command::new("reg")
        .args(["query", AUTOSTART_REG_KEY, "/v", AUTOSTART_VALUE_NAME])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[tauri::command]
fn set_autostart(enabled: bool) -> Result<bool, String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("Failed to locate exe: {e}"))?;
        let quoted = format!("\"{}\"", exe.to_string_lossy());
        let status = Command::new("reg")
            .args([
                "add",
                AUTOSTART_REG_KEY,
                "/v",
                AUTOSTART_VALUE_NAME,
                "/t",
                "REG_SZ",
                "/d",
                &quoted,
                "/f",
            ])
            .status()
            .map_err(|e| format!("Failed to update startup setting: {e}"))?;
        if !status.success() {
            return Err("Could not enable Start with Windows.".to_owned());
        }
        Ok(true)
    } else {
        let _ = Command::new("reg")
            .args(["delete", AUTOSTART_REG_KEY, "/v", AUTOSTART_VALUE_NAME, "/f"])
            .status();
        Ok(false)
    }
}

#[tauri::command]
fn get_system_info() -> SystemInfo {
    SystemInfo {
        hostname: host_name(),
        lan_ip: lan_ip(),
        audio_port: DEFAULT_AUDIO_PORT,
        control_port: DEFAULT_CONTROL_PORT,
        author: "Sujalx7".to_owned(),
        repo_url: "https://github.com/Sujalx77".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    }
}

#[tauri::command]
fn get_audio_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    list_devices().map_err(|e| e.to_string())
}

#[tauri::command]
async fn scan_lan_peers(timeout_secs: Option<u64>) -> Result<Vec<DiscoveredPeer>, String> {
    let secs = timeout_secs.unwrap_or(2).clamp(1, 10);
    tauri::async_runtime::spawn_blocking(move || {
        discover_peers(Duration::from_secs(secs)).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn set_muted(muted: bool, state: State<'_, AppState>) {
    state.muted.store(muted, Ordering::Relaxed);
}

#[tauri::command]
fn stop_session(state: State<'_, AppState>) {
    if let Ok(mut guard) = state.stop_token.lock() {
        if let Some(token) = guard.take() {
            token.stop();
        }
    }
    state.running.store(false, Ordering::Relaxed);
}

#[tauri::command]
fn start_sender(
    app: tauri::AppHandle,
    args: StartSenderArgs,
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    stop_session(state.clone());

    let stop = StopToken::new();
    {
        let mut guard = state
            .stop_token
            .lock()
            .map_err(|_| "failed to lock session state".to_owned())?;
        *guard = Some(stop.clone());
    }
    state.running.store(true, Ordering::Relaxed);

    let target = match args.target_addr.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => Some(
            s.parse::<SocketAddr>()
                .map_err(|e| format!("invalid target address '{s}': {e}"))?,
        ),
        _ => None,
    };

    let web_port = if args.enable_web || args.web_only {
        Some(args.web_port.unwrap_or(8080))
    } else {
        None
    };
    let web_url = web_port.map(|p| format!("http://{}:{p}/", lan_ip()));
    let web_url_emit = web_url.clone();
    let muted = Arc::clone(&state.muted);
    let running = Arc::clone(&state.running);

    let opts = SenderOptions {
        device: args.device,
        use_microphone: args.use_microphone,
        target,
        bind_ip: "0.0.0.0".to_owned(),
        audio_port: args.audio_port.unwrap_or(DEFAULT_AUDIO_PORT),
        control_port: args.control_port.unwrap_or(DEFAULT_CONTROL_PORT),
        pin: args.pin.and_then(|p| {
            let t = p.trim().to_owned();
            if t.is_empty() { None } else { Some(t) }
        }),
        device_name: args
            .device_name
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(host_name),
        muted,
        stats_interval: Duration::from_millis(250),
        web_port,
        advertise_mdns: args.advertise_mdns,
        web_only: args.web_only,
        quality: AudioQuality::from_str_lossy(args.quality.as_deref()),
    };

    let _ = app.emit(
        "session-update",
        SessionEvent {
            mode: "send".to_owned(),
            running: true,
            web_url: web_url.clone(),
            stats: SessionStats::default(),
            error: None,
        },
    );

    tauri::async_runtime::spawn_blocking(move || {
        let app_cb = app.clone();
        let web_cb = web_url_emit.clone();
        let res = run_sender_session(opts, stop, move |stats| {
            let _ = app_cb.emit(
                "session-update",
                SessionEvent {
                    mode: "send".to_owned(),
                    running: true,
                    web_url: web_cb.clone(),
                    stats: stats.clone(),
                    error: None,
                },
            );
        });
        running.store(false, Ordering::Relaxed);
        let (stats, error) = match res {
            Ok(s) => (s, None),
            Err(e) => (SessionStats::default(), Some(e.to_string())),
        };
        let _ = app.emit(
            "session-update",
            SessionEvent {
                mode: "send".to_owned(),
                running: false,
                web_url: None,
                stats,
                error,
            },
        );
    });

    Ok(web_url)
}

#[tauri::command]
fn start_receiver(
    app: tauri::AppHandle,
    args: StartReceiverArgs,
    state: State<'_, AppState>,
) -> Result<(), String> {
    stop_session(state.clone());

    let connect_str = args.connect_addr.trim().to_owned();
    let connect_control = if connect_str.is_empty() {
        None
    } else {
        Some(
            connect_str
                .parse::<SocketAddr>()
                .map_err(|e| format!("invalid sender address '{connect_str}': {e}"))?,
        )
    };

    let latency = match args.latency.as_deref() {
        Some("ultra-low") => LatencyPreset::UltraLow,
        Some("stable") => LatencyPreset::Stable,
        _ => LatencyPreset::Balanced,
    };

    let stop = StopToken::new();
    {
        let mut guard = state
            .stop_token
            .lock()
            .map_err(|_| "failed to lock session state".to_owned())?;
        *guard = Some(stop.clone());
    }
    state.running.store(true, Ordering::Relaxed);
    let running = Arc::clone(&state.running);

    let opts = ReceiverOptions {
        device: args.device,
        bind_ip: "0.0.0.0".to_owned(),
        audio_port: args.audio_port.unwrap_or(DEFAULT_AUDIO_PORT),
        connect_control,
        pin: args.pin.and_then(|p| {
            let t = p.trim().to_owned();
            if t.is_empty() { None } else { Some(t) }
        }),
        device_name: args
            .device_name
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(host_name),
        latency,
        stats_interval: Duration::from_millis(250),
    };

    let _ = app.emit(
        "session-update",
        SessionEvent {
            mode: "receive".to_owned(),
            running: true,
            web_url: None,
            stats: SessionStats::default(),
            error: None,
        },
    );

    tauri::async_runtime::spawn_blocking(move || {
        let app_cb = app.clone();
        let res = run_receiver_session(opts, stop, move |stats| {
            let _ = app_cb.emit(
                "session-update",
                SessionEvent {
                    mode: "receive".to_owned(),
                    running: true,
                    web_url: None,
                    stats: stats.clone(),
                    error: None,
                },
            );
        });
        running.store(false, Ordering::Relaxed);
        let (stats, error) = match res {
            Ok(s) => (s, None),
            Err(e) => (SessionStats::default(), Some(e.to_string())),
        };
        let _ = app.emit(
            "session-update",
            SessionEvent {
                mode: "receive".to_owned(),
                running: false,
                web_url: None,
                stats,
                error,
            },
        );
    });

    Ok(())
}

fn configure_portable_webview2() {
    if std::env::var_os("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER").is_some() {
        return;
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("webview2"));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let base = PathBuf::from(local).join("Programs");
        candidates.push(base.join("rustyrelay-webview2"));
        candidates.push(base.join("rustyrar-webview2"));
    }
    for dir in candidates {
        if dir.join("msedgewebview2.exe").is_file() {
            // Safe here: called at the very start of main() before spawning threads.
            unsafe {
                std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &dir);
            }
            break;
        }
    }
}

fn main() {
    install_panic_hook();
    configure_portable_webview2();
    tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            get_system_info,
            get_audio_devices,
            scan_lan_peers,
            set_muted,
            start_sender,
            start_receiver,
            stop_session,
            open_url,
            check_for_update,
            install_update,
            get_autostart,
            set_autostart,
        ])
        .run(tauri::generate_context!())
        .unwrap_or_else(|err| eprintln!("RustyRelay GUI failed to start: {err}"));
}
