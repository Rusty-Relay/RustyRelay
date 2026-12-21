#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, FontData, FontDefinitions, FontFamily, FontId,
    IconData, Layout, Margin, Rect, RichText, Rounding, Sense, Stroke, TextureHandle,
    TextureOptions, pos2, vec2,
};
use qrcode::{Color as QrColor, QrCode};
use rustyrelay_core::{
    AudioDeviceInfo, AudioDirection, AudioQuality, DiscoveredPeer, ReceiverOptions, SenderOptions,
    SessionStats, StopToken, classify_ipv4_label, discover_peers, list_devices, list_local_ipv4s,
    local_ipv4_address, run_receiver_session, run_sender_session,
};
use rustyrelay_proto::{DEFAULT_AUDIO_PORT, DEFAULT_CONTROL_PORT, LatencyPreset};
use serde::{Deserialize, Serialize};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon as TrayIconImg, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

const AUTOSTART_REG_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const AUTOSTART_VALUE_NAME: &str = "RustyRelay";
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hidden_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}
const APP_REPO: &str = "Sujalx77/RustyRelay";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const LOGO_PNG: &[u8] = include_bytes!("../../../desktop/src-tauri/icons/icon.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Send,
    Receive,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum ThemeMode {
    Dark,
    Light,
    SoftGray,
}

#[derive(Debug, Clone, Copy)]
struct Palette {
    bg: Color32,
    rail: Color32,
    surface: Color32,
    elevated: Color32,
    line: Color32,
    text: Color32,
    muted: Color32,
    subtle: Color32,
    accent: Color32,
    accent_hover: Color32,
    on_accent: Color32,
    live: Color32,
    warn: Color32,
    danger: Color32,
}

impl ThemeMode {
    fn palette(self) -> Palette {
        match self {
            Self::Dark => Palette {
                bg: Color32::from_rgb(0x12, 0x12, 0x14),
                rail: Color32::from_rgb(0x16, 0x17, 0x19),
                surface: Color32::from_rgb(0x1a, 0x1b, 0x1e),
                elevated: Color32::from_rgb(0x23, 0x24, 0x28),
                line: Color32::from_rgb(0x2c, 0x2e, 0x33),
                text: Color32::from_rgb(0xec, 0xeb, 0xe8),
                muted: Color32::from_rgb(0x9e, 0x9e, 0xa3),
                subtle: Color32::from_rgb(0x72, 0x72, 0x77),
                accent: Color32::from_rgb(0xea, 0x71, 0x28),
                accent_hover: Color32::from_rgb(0xf2, 0x82, 0x3b),
                on_accent: Color32::from_rgb(0x12, 0x12, 0x14),
                live: Color32::from_rgb(0x22, 0xc5, 0x5e),
                warn: Color32::from_rgb(0xf5, 0x9e, 0x0b),
                danger: Color32::from_rgb(0xef, 0x44, 0x44),
            },
            Self::Light => Palette {
                bg: Color32::from_rgb(0xf5, 0xf5, 0xf4),
                rail: Color32::from_rgb(0xec, 0xec, 0xeb),
                surface: Color32::from_rgb(0xfb, 0xfb, 0xfa),
                elevated: Color32::from_rgb(0xff, 0xff, 0xff),
                line: Color32::from_rgb(0xdf, 0xde, 0xdc),
                text: Color32::from_rgb(0x18, 0x18, 0x1a),
                muted: Color32::from_rgb(0x59, 0x59, 0x5e),
                subtle: Color32::from_rgb(0x76, 0x76, 0x7b),
                accent: Color32::from_rgb(0xc2, 0x41, 0x0c),
                accent_hover: Color32::from_rgb(0xd4, 0x4c, 0x12),
                on_accent: Color32::WHITE,
                live: Color32::from_rgb(0x15, 0x80, 0x3d),
                warn: Color32::from_rgb(0xb4, 0x53, 0x09),
                danger: Color32::from_rgb(0xb9, 0x1c, 0x1c),
            },
            Self::SoftGray => Palette {
                bg: Color32::from_rgb(0x1b, 0x1b, 0x1d),
                rail: Color32::from_rgb(0x20, 0x20, 0x22),
                surface: Color32::from_rgb(0x25, 0x26, 0x28),
                elevated: Color32::from_rgb(0x2f, 0x30, 0x34),
                line: Color32::from_rgb(0x3a, 0x3b, 0x40),
                text: Color32::from_rgb(0xea, 0xe9, 0xe6),
                muted: Color32::from_rgb(0xa4, 0xa4, 0xa8),
                subtle: Color32::from_rgb(0x80, 0x80, 0x84),
                accent: Color32::from_rgb(0xf0, 0x80, 0x36),
                accent_hover: Color32::from_rgb(0xf6, 0x90, 0x4b),
                on_accent: Color32::from_rgb(0x12, 0x12, 0x14),
                live: Color32::from_rgb(0x22, 0xc5, 0x5e),
                warn: Color32::from_rgb(0xf5, 0x9e, 0x0b),
                danger: Color32::from_rgb(0xef, 0x44, 0x44),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedSettings {
    device_name: String,
    theme: ThemeMode,
    web_port: String,
    enable_web: bool,
}

impl Default for SavedSettings {
    fn default() -> Self {
        Self {
            device_name: default_hostname(),
            theme: ThemeMode::Dark,
            web_port: "8080".to_owned(),
            enable_web: true,
        }
    }
}

fn load_logo_image() -> Option<(ColorImage, IconData)> {
    let img = image::load_from_memory(LOGO_PNG).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    let rgba = img.into_raw();
    let color = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    let icon = IconData {
        rgba,
        width: w,
        height: h,
    };
    Some((color, icon))
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    // Use native crisp Windows fonts (Segoe UI + Consolas) instead of blocky default font.
    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe".to_owned(), FontData::from_owned(bytes));
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.insert(0, "segoe".to_owned());
        }
    }
    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\seguiemj.ttf") {
        fonts
            .font_data
            .insert("emoji".to_owned(), FontData::from_owned(bytes));
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.push("emoji".to_owned());
        }
    }
    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts
            .font_data
            .insert("consola".to_owned(), FontData::from_owned(bytes));
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
            fam.insert(0, "consola".to_owned());
        }
    }
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.spacing.button_padding = vec2(12.0, 7.0);
    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.spacing.interact_size = vec2(40.0, 32.0);
    style.visuals.window_rounding = Rounding::same(10.0);
    ctx.set_style(style);
}

fn settings_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join("RustyRelay").join("native_settings.json"))
}

fn load_settings() -> SavedSettings {
    let Some(path) = settings_path() else {
        return SavedSettings::default();
    };
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_settings(s: &SavedSettings) {
    if let Some(path) = settings_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(s) {
            let _ = fs::write(path, json);
        }
    }
}

fn default_hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "RustyRelay-PC".to_owned())
}

fn get_autostart() -> bool {
    hidden_cmd("reg")
        .args(["query", AUTOSTART_REG_KEY, "/v", AUTOSTART_VALUE_NAME])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn set_autostart(enabled: bool) -> bool {
    if enabled {
        if let Ok(exe) = std::env::current_exe() {
            let quoted = format!("\"{}\"", exe.to_string_lossy());
            return hidden_cmd("reg")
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
                .map(|s| s.success())
                .unwrap_or(false);
        }
        false
    } else {
        let _ = hidden_cmd("reg")
            .args(["delete", AUTOSTART_REG_KEY, "/v", AUTOSTART_VALUE_NAME, "/f"])
            .status();
        false
    }
}

fn open_url(url: &str) {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return;
    }
    let _ = Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
}

struct SharedState {
    running: bool,
    mode: String,
    stats: SessionStats,
    error: Option<String>,
    peers: Vec<DiscoveredPeer>,
    scanning: bool,
    update_msg: Option<String>,
    update_available: bool,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            running: false,
            mode: "send".to_owned(),
            stats: SessionStats::default(),
            error: None,
            peers: Vec::new(),
            scanning: false,
            update_msg: None,
            update_available: false,
        }
    }
}

fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split(['.', '-', '+']);
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

struct RustyRelayApp {
    tab: Tab,
    tab_changed_at: Instant,
    settings: SavedSettings,
    lan_ip: String,
    local_ips: Vec<(String, String)>,
    devices: Vec<AudioDeviceInfo>,
    selected_device: String,
    use_mic: bool,
    quality: AudioQuality,
    pin: String,
    connect_addr: String,
    latency: LatencyPreset,
    autostart: bool,
    show_qr: bool,
    qr_texture: Option<TextureHandle>,
    qr_cached_url: String,
    logo_texture: Option<TextureHandle>,
    smoothed_peak_db: f32,
    smoothed_rms_db: f32,
    muted: Arc<AtomicBool>,
    stop_token: Option<StopToken>,
    shared: Arc<Mutex<SharedState>>,
    copied_until: Option<Instant>,
    background_mode: Arc<AtomicBool>,
    last_interaction: Instant,
    _tray: Option<TrayIcon>,
    started_at: Instant,
}

#[cfg(target_os = "windows")]
mod win32_tray {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicIsize, Ordering};

    const SW_HIDE: i32 = 0;
    const SW_RESTORE: i32 = 9;
    const SW_SHOW: i32 = 5;

    static WINDOW_HWND: AtomicIsize = AtomicIsize::new(0);

    unsafe extern "system" {
        fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> isize;
        fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
    }

    pub fn capture_hwnd() {
        let title: Vec<u16> = OsStr::new("RustyRelay")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if hwnd != 0 {
            WINDOW_HWND.store(hwnd, Ordering::Relaxed);
        }
    }

    pub fn hide_to_tray() {
        if WINDOW_HWND.load(Ordering::Relaxed) == 0 {
            capture_hwnd();
        }
        let hwnd = WINDOW_HWND.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    pub fn show_from_tray() {
        let hwnd = WINDOW_HWND.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                ShowWindow(hwnd, SW_SHOW);
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
        }
    }
}

fn build_tray_icon(logo_rgba: Option<&IconData>) -> (Option<TrayIcon>, Option<tray_icon::menu::MenuId>, Option<tray_icon::menu::MenuId>) {
    let menu = Menu::new();
    let show_item = MenuItem::new("Show RustyRelay", true, None);
    let quit_item = MenuItem::new("Quit", true, None);
    let show_id = show_item.id().clone();
    let quit_id = quit_item.id().clone();
    let _ = menu.append(&show_item);
    let _ = menu.append(&quit_item);

    let icon = logo_rgba
        .and_then(|d| TrayIconImg::from_rgba(d.rgba.clone(), d.width, d.height).ok());
    let mut builder = TrayIconBuilder::new()
        .with_tooltip("RustyRelay — Running in background")
        .with_menu(Box::new(menu));
    if let Some(i) = icon {
        builder = builder.with_icon(i);
    }
    match builder.build() {
        Ok(tray) => (Some(tray), Some(show_id), Some(quit_id)),
        Err(_) => (None, None, None),
    }
}

impl RustyRelayApp {
    fn new(cc: &eframe::CreationContext<'_>, logo_color: Option<ColorImage>, tray_icon_data: Option<IconData>) -> Self {
        setup_fonts(&cc.egui_ctx);
        let logo_texture = logo_color
            .map(|img| cc.egui_ctx.load_texture("rr_logo", img, TextureOptions::LINEAR));
        let (tray, tray_show_id, tray_quit_id) = build_tray_icon(tray_icon_data.as_ref());
        let background_mode = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(SharedState::default()));

        // Dedicated background thread watches tray events even when the window is hidden
        // (because winit stops calling update() while Visible(false) — 0% CPU & 0% GPU).
        if let (Some(show_id), Some(quit_id)) = (tray_show_id, tray_quit_id) {
            let bg_flag = Arc::clone(&background_mode);
            let ctx_menu = cc.egui_ctx.clone();
            thread::spawn(move || {
                while let Ok(ev) = MenuEvent::receiver().recv() {
                    if ev.id == show_id {
                        bg_flag.store(false, Ordering::Relaxed);
                        #[cfg(target_os = "windows")]
                        win32_tray::show_from_tray();
                        ctx_menu.request_repaint();
                    } else if ev.id == quit_id {
                        bg_flag.store(false, Ordering::Relaxed);
                        #[cfg(target_os = "windows")]
                        win32_tray::show_from_tray();
                        ctx_menu.send_viewport_cmd(egui::ViewportCommand::Close);
                        break;
                    }
                }
            });

            let bg_flag2 = Arc::clone(&background_mode);
            let ctx_icon = cc.egui_ctx.clone();
            thread::spawn(move || {
                while let Ok(ev) = TrayIconEvent::receiver().recv() {
                    if matches!(
                        ev,
                        TrayIconEvent::Click { button: MouseButton::Left, .. }
                            | TrayIconEvent::DoubleClick { .. }
                    ) {
                        bg_flag2.store(false, Ordering::Relaxed);
                        #[cfg(target_os = "windows")]
                        win32_tray::show_from_tray();
                        ctx_icon.request_repaint();
                    }
                }
            });
        }

        let settings = load_settings();
        let local_ips = list_local_ipv4s();
        // Prefer Wi-Fi IP for Browser Listen / QR code so phone browsers on Wi-Fi load instantly!
        let lan_ip = local_ips
            .iter()
            .find(|(tag, _)| tag == "Wi-Fi")
            .or_else(|| local_ips.first())
            .map(|(_, ip)| ip.clone())
            .or_else(|| local_ipv4_address().map(|ip| ip.to_string()))
            .unwrap_or_else(|| "127.0.0.1".to_owned());
        let devices = list_devices().unwrap_or_default();
        let now = Instant::now();
        let app = Self {
            tab: Tab::Send,
            tab_changed_at: now,
            settings,
            lan_ip,
            local_ips,
            devices,
            selected_device: String::new(),
            use_mic: false,
            quality: AudioQuality::Studio,
            pin: String::new(),
            connect_addr: String::new(),
            latency: LatencyPreset::Balanced,
            autostart: get_autostart(),
            show_qr: false,
            qr_texture: None,
            qr_cached_url: String::new(),
            logo_texture,
            smoothed_peak_db: -60.0,
            smoothed_rms_db: -60.0,
            muted: Arc::new(AtomicBool::new(false)),
            stop_token: None,
            shared,
            copied_until: None,
            background_mode,
            last_interaction: now,
            _tray: tray,
            started_at: now,
        };
        // Silently check GitHub Releases once on launch to light up the red dot if newer version exists.
        app.check_updates(&cc.egui_ctx, true);
        app
    }

    fn effective_name(&self) -> String {
        let t = self.settings.device_name.trim();
        if t.is_empty() {
            default_hostname()
        } else {
            t.to_owned()
        }
    }

    fn web_url(&self) -> String {
        let p = self.settings.web_port.trim();
        let port = if p.is_empty() { "8080" } else { p };
        format!("http://{}:{port}/", self.lan_ip)
    }

    fn switch_tab(&mut self, next: Tab) {
        if self.tab != next {
            self.tab = next;
            self.tab_changed_at = Instant::now();
        }
    }

    fn stop_session(&mut self) {
        if let Some(tok) = self.stop_token.take() {
            tok.stop();
        }
        if let Ok(mut s) = self.shared.lock() {
            s.running = false;
        }
    }

    fn start_send(&mut self, ctx: &egui::Context) {
        self.stop_session();
        let stop = StopToken::new();
        self.stop_token = Some(stop.clone());
        let web_port = if self.settings.enable_web {
            self.settings.web_port.trim().parse::<u16>().ok()
        } else {
            None
        };
        let opts = SenderOptions {
            device: if self.selected_device.is_empty() {
                None
            } else {
                Some(self.selected_device.clone())
            },
            use_microphone: self.use_mic,
            target: None,
            bind_ip: "0.0.0.0".to_owned(),
            audio_port: DEFAULT_AUDIO_PORT,
            control_port: DEFAULT_CONTROL_PORT,
            pin: {
                let p = self.pin.trim();
                if p.is_empty() { None } else { Some(p.to_owned()) }
            },
            device_name: self.effective_name(),
            muted: Arc::clone(&self.muted),
            stats_interval: Duration::from_millis(120),
            web_port,
            advertise_mdns: true,
            web_only: false,
            quality: self.quality,
        };
        if let Ok(mut s) = self.shared.lock() {
            s.running = true;
            s.mode = "send".to_owned();
            s.error = None;
            s.stats = SessionStats::default();
        }
        let shared = Arc::clone(&self.shared);
        let egui_ctx = ctx.clone();
        thread::spawn(move || {
            let shared_cb = Arc::clone(&shared);
            let ctx_cb = egui_ctx.clone();
            let res = run_sender_session(opts, stop, move |stats| {
                if let Ok(mut s) = shared_cb.lock() {
                    s.stats = stats.clone();
                }
                if !ctx_cb.input(|i| i.viewport().minimized.unwrap_or(false)) {
                    ctx_cb.request_repaint();
                }
            });
            if let Ok(mut s) = shared.lock() {
                s.running = false;
                if let Err(err) = res {
                    s.error = Some(err.to_string());
                }
            }
            egui_ctx.request_repaint();
        });
    }

    fn start_receive(&mut self, addr_str: String, ctx: &egui::Context) {
        self.stop_session();
        let trimmed = addr_str.trim();
        let connect_control = if trimmed.is_empty() {
            // Blank address = direct UDP 59100 listener (for Phone -> PC wireless mic!)
            None
        } else {
            match trimmed.parse::<SocketAddr>() {
                Ok(a) => Some(a),
                Err(e) => {
                    if let Ok(mut s) = self.shared.lock() {
                        s.error = Some(format!("Invalid address '{addr_str}': {e}"));
                    }
                    return;
                }
            }
        };
        let stop = StopToken::new();
        self.stop_token = Some(stop.clone());
        let opts = ReceiverOptions {
            device: if self.selected_device.is_empty() {
                None
            } else {
                Some(self.selected_device.clone())
            },
            bind_ip: "0.0.0.0".to_owned(),
            audio_port: DEFAULT_AUDIO_PORT,
            connect_control,
            pin: {
                let p = self.pin.trim();
                if p.is_empty() { None } else { Some(p.to_owned()) }
            },
            device_name: self.effective_name(),
            latency: self.latency,
            stats_interval: Duration::from_millis(120),
        };
        if let Ok(mut s) = self.shared.lock() {
            s.running = true;
            s.mode = "receive".to_owned();
            s.error = None;
            s.stats = SessionStats::default();
        }
        let shared = Arc::clone(&self.shared);
        let egui_ctx = ctx.clone();
        thread::spawn(move || {
            let shared_cb = Arc::clone(&shared);
            let ctx_cb = egui_ctx.clone();
            let res = run_receiver_session(opts, stop, move |stats| {
                if let Ok(mut s) = shared_cb.lock() {
                    s.stats = stats.clone();
                }
                if !ctx_cb.input(|i| i.viewport().minimized.unwrap_or(false)) {
                    ctx_cb.request_repaint();
                }
            });
            if let Ok(mut s) = shared.lock() {
                s.running = false;
                if let Err(err) = res {
                    s.error = Some(err.to_string());
                }
            }
            egui_ctx.request_repaint();
        });
    }

    fn scan_peers(&self, ctx: &egui::Context) {
        if let Ok(mut s) = self.shared.lock() {
            if s.scanning {
                return;
            }
            s.scanning = true;
        }
        let shared = Arc::clone(&self.shared);
        let egui_ctx = ctx.clone();
        thread::spawn(move || {
            let found = discover_peers(Duration::from_secs(2)).unwrap_or_default();
            if let Ok(mut s) = shared.lock() {
                s.peers = found;
                s.scanning = false;
            }
            egui_ctx.request_repaint();
        });
    }

    fn check_updates(&self, ctx: &egui::Context, silent: bool) {
        if !silent {
            if let Ok(mut s) = self.shared.lock() {
                s.update_msg = Some("Checking GitHub releases...".to_owned());
            }
        }
        let shared = Arc::clone(&self.shared);
        let egui_ctx = ctx.clone();
        thread::spawn(move || {
            let ps = format!(
                "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
                 try {{ (Invoke-WebRequest -UseBasicParsing -Uri 'https://api.github.com/repos/{APP_REPO}/releases/latest' -Headers @{{'User-Agent'='RustyRelay'}} -TimeoutSec 10).Content }} \
                 catch {{ if ($_.Exception.Response.StatusCode.value__ -eq 404) {{ '__404__' }} else {{ throw }} }}"
            );
            let cur_ver = parse_semver(APP_VERSION).unwrap_or((0, 0, 0));
            let (msg, is_newer) = match hidden_cmd("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
                .output()
            {
                Ok(out) if out.status.success() => {
                    let raw = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                    if raw == "__404__" {
                        (format!("No published GitHub release yet (running v{APP_VERSION})."), false)
                    } else if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                        let tag = v.get("tag_name").and_then(|t| t.as_str()).unwrap_or("");
                        let lat_ver = parse_semver(tag).unwrap_or((0, 0, 0));
                        let newer = lat_ver > cur_ver;
                        if tag.is_empty() {
                            (format!("Running v{APP_VERSION}."), false)
                        } else if newer {
                            (format!("New version available: {tag} (current: v{APP_VERSION})"), true)
                        } else {
                            (format!("You're up to date (v{APP_VERSION})."), false)
                        }
                    } else {
                        ("Could not parse release metadata.".to_owned(), false)
                    }
                }
                _ => ("Update check failed (check internet connection).".to_owned(), false),
            };
            if let Ok(mut s) = shared.lock() {
                s.update_available = is_newer;
                if !silent || is_newer {
                    s.update_msg = Some(msg);
                }
            }
            egui_ctx.request_repaint();
        });
    }

    fn ensure_qr(&mut self, ctx: &egui::Context, url: &str) {
        if self.qr_cached_url == url && self.qr_texture.is_some() {
            return;
        }
        let Ok(code) = QrCode::new(url.as_bytes()) else {
            return;
        };
        let width = code.width();
        let scale = 4usize;
        let pad = 2usize;
        let img_side = (width + pad * 2) * scale;
        let mut pixels = vec![Color32::from_rgb(0x12, 0x12, 0x14); img_side * img_side];
        for y in 0..width {
            for x in 0..width {
                if code[(x, y)] == QrColor::Dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let px = (x + pad) * scale + dx;
                            let py = (y + pad) * scale + dy;
                            pixels[py * img_side + px] = Color32::from_rgb(0xec, 0xeb, 0xe8);
                        }
                    }
                }
            }
        }
        let image = ColorImage {
            size: [img_side, img_side],
            pixels,
        };
        self.qr_texture = Some(ctx.load_texture("rr_qr", image, TextureOptions::NEAREST));
        self.qr_cached_url = url.to_owned();
    }

    fn card_frame(p: Palette) -> egui::Frame {
        egui::Frame::none()
            .fill(p.surface)
            .stroke(Stroke::new(1.0_f32, p.line))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::same(16.0))
    }

    fn pill_button(
        ui: &mut egui::Ui,
        label: &str,
        width: f32,
        height: f32,
        bg: Color32,
        hover_bg: Color32,
        border: Color32,
        text_color: Color32,
    ) -> bool {
        let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        let hover_t = ui.ctx().animate_bool_responsive(resp.id.with("hov"), resp.hovered());
        let fill = Color32::from_rgba_unmultiplied(
            ((bg.r() as f32) + (hover_bg.r() as f32 - bg.r() as f32) * hover_t) as u8,
            ((bg.g() as f32) + (hover_bg.g() as f32 - bg.g() as f32) * hover_t) as u8,
            ((bg.b() as f32) + (hover_bg.b() as f32 - bg.b() as f32) * hover_t) as u8,
            255,
        );
        let draw_rect = if resp.is_pointer_button_down_on() {
            rect.shrink(1.0)
        } else {
            rect
        };
        ui.painter()
            .rect(draw_rect, Rounding::same(8.0), fill, Stroke::new(1.0_f32, border));
        ui.painter().text(
            draw_rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(13.0),
            text_color,
        );
        resp.clicked()
    }

    fn draw_toggle(ui: &mut egui::Ui, on: &mut bool, p: Palette) -> bool {
        let size = vec2(40.0, 22.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let clicked = resp.clicked();
        if clicked {
            *on = !*on;
        }
        let t = ui.ctx().animate_bool_responsive(resp.id, *on);
        let bg = Color32::from_rgb(
            ((p.bg.r() as f32) + (p.accent.r() as f32 - p.bg.r() as f32) * t) as u8,
            ((p.bg.g() as f32) + (p.accent.g() as f32 - p.bg.g() as f32) * t) as u8,
            ((p.bg.b() as f32) + (p.accent.b() as f32 - p.bg.b() as f32) * t) as u8,
        );
        let border = if *on { p.accent } else { p.line };
        ui.painter()
            .rect(rect, Rounding::same(11.0), bg, Stroke::new(1.0_f32, border));
        let x = rect.left() + 11.0 + t * 18.0;
        let thumb_color = if *on { p.on_accent } else { p.text };
        ui.painter()
            .circle_filled(pos2(x, rect.center().y), 7.5, thumb_color);
        clicked
    }

    fn draw_segmented_two(
        ui: &mut egui::Ui,
        left_label: &str,
        right_label: &str,
        is_right: &mut bool,
        p: Palette,
    ) {
        let total_w = ui.available_width();
        let (outer, _) = ui.allocate_exact_size(vec2(total_w, 38.0), Sense::hover());
        ui.painter()
            .rect(outer, Rounding::same(8.0), p.bg, Stroke::new(1.0_f32, p.line));
        let half_w = (outer.width() - 10.0) / 2.0;
        let slide_id = ui.id().with("seg_slide");
        let t = ui
            .ctx()
            .animate_bool_responsive(slide_id, *is_right);

        // Sliding active pill animation
        let pill_x = outer.left() + 4.0 + t * (half_w + 2.0);
        let pill_rect = Rect::from_min_size(pos2(pill_x, outer.top() + 4.0), vec2(half_w, 30.0));
        ui.painter()
            .rect_filled(pill_rect, Rounding::same(6.0), p.elevated);

        let left_rect = Rect::from_min_size(pos2(outer.left() + 4.0, outer.top() + 4.0), vec2(half_w, 30.0));
        let right_rect = Rect::from_min_size(pos2(outer.left() + 6.0 + half_w, outer.top() + 4.0), vec2(half_w, 30.0));

        let l_resp = ui.interact(left_rect, ui.id().with("seg_l"), Sense::click());
        let r_resp = ui.interact(right_rect, ui.id().with("seg_r"), Sense::click());
        if l_resp.clicked() {
            *is_right = false;
        }
        if r_resp.clicked() {
            *is_right = true;
        }
        ui.painter().text(
            left_rect.center(),
            Align2::CENTER_CENTER,
            left_label,
            FontId::proportional(12.5),
            if !*is_right { p.text } else { p.muted },
        );
        ui.painter().text(
            right_rect.center(),
            Align2::CENTER_CENTER,
            right_label,
            FontId::proportional(12.5),
            if *is_right { p.text } else { p.muted },
        );
    }
}

impl eframe::App for RustyRelayApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let p = self.settings.theme.palette();
        let mut visuals = if self.settings.theme == ThemeMode::Light {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        visuals.panel_fill = p.bg;
        visuals.window_fill = p.bg;
        visuals.override_text_color = Some(p.text);
        visuals.widgets.inactive.bg_fill = p.elevated;
        visuals.widgets.inactive.weak_bg_fill = p.elevated;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.line);
        visuals.widgets.inactive.rounding = Rounding::same(8.0);
        visuals.widgets.hovered.bg_fill = p.elevated;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent);
        visuals.widgets.hovered.rounding = Rounding::same(8.0);
        visuals.extreme_bg_color = p.bg;
        ctx.set_visuals(visuals);

        let (running, mode, stats, error, peers, scanning, update_msg, update_available) = {
            let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            (
                s.running,
                s.mode.clone(),
                s.stats.clone(),
                s.error.clone(),
                s.peers.clone(),
                s.scanning,
                s.update_msg.clone(),
                s.update_available,
            )
        };

        // Hidden in system tray: 0% GPU rendering (watcher thread wakes us up instantly).
        if self.background_mode.load(Ordering::Relaxed) {
            return;
        }

        // Glowing orange border-trace startup splash (1.5s, 0 overhead after).
        let boot_secs = self.started_at.elapsed().as_secs_f32();
        if boot_secs < 1.5 {
            let t = (boot_secs / 1.5).clamp(0.0, 1.0);
            let trace_p = (t / 0.58).clamp(0.0, 1.0);
            let logo_alpha = ((t - 0.25) / 0.40).clamp(0.0, 1.0);
            let text_alpha = ((t - 0.42) / 0.35).clamp(0.0, 1.0);
            let exit_fade = if t > 0.85 {
                (1.0 - (t - 0.85) / 0.15).clamp(0.0, 1.0)
            } else {
                1.0
            };

            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(Color32::BLACK))
                .show(ctx, |ui| {
                    let center = ui.max_rect().center();
                    let s = 112.0_f32;
                    let half = s * 0.5;
                    let icon_rect = Rect::from_center_size(pos2(center.x, center.y - 22.0), vec2(s, s));
                    let painter = ui.painter();

                    // Dark squircle base
                    painter.rect_filled(icon_rect, Rounding::same(24.0), Color32::from_rgb(0x11, 0x11, 0x13).gamma_multiply(exit_fade));

                    // Logo emblem fades in as the glowing beam traces the border
                    if let Some(tex) = &self.logo_texture {
                        painter.image(
                            tex.id(),
                            icon_rect,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE.gamma_multiply(logo_alpha * exit_fade),
                        );
                    }

                    // Build rounded-square perimeter points for the sweeping orange light beam
                    let rad = 24.0_f32;
                    let mut pts: Vec<egui::Pos2> = Vec::with_capacity(96);
                    let steps_side = 12usize;
                    let steps_arc = 10usize;
                    let cx = icon_rect.center().x;
                    let cy = icon_rect.center().y;
                    let l = cx - half + rad;
                    let r = cx + half - rad;
                    let tp = cy - half + rad;
                    let b = cy + half - rad;

                    // Top edge
                    for i in 0..=steps_side { pts.push(pos2(l + (r - l) * (i as f32 / steps_side as f32), cy - half)); }
                    // Top-right arc
                    for i in 1..=steps_arc { let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_2 * (i as f32 / steps_arc as f32); pts.push(pos2(r + a.cos() * rad, tp + a.sin() * rad)); }
                    // Right edge
                    for i in 1..=steps_side { pts.push(pos2(cx + half, tp + (b - tp) * (i as f32 / steps_side as f32))); }
                    // Bottom-right arc
                    for i in 1..=steps_arc { let a = std::f32::consts::FRAC_PI_2 * (i as f32 / steps_arc as f32); pts.push(pos2(r + a.cos() * rad, b + a.sin() * rad)); }
                    // Bottom edge
                    for i in 1..=steps_side { pts.push(pos2(r - (r - l) * (i as f32 / steps_side as f32), cy + half)); }
                    // Bottom-left arc
                    for i in 1..=steps_arc { let a = std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_2 * (i as f32 / steps_arc as f32); pts.push(pos2(l + a.cos() * rad, b + a.sin() * rad)); }
                    // Left edge
                    for i in 1..=steps_side { pts.push(pos2(cx - half, b - (b - tp) * (i as f32 / steps_side as f32))); }
                    // Top-left arc
                    for i in 1..=steps_arc { let a = std::f32::consts::PI + std::f32::consts::FRAC_PI_2 * (i as f32 / steps_arc as f32); pts.push(pos2(l + a.cos() * rad, tp + a.sin() * rad)); }

                    let total = pts.len();
                    let head = ((total as f32) * trace_p).round() as usize;
                    let glow_fade = (1.0 - ((t - 0.55) / 0.35).clamp(0.0, 1.0)) * exit_fade;
                    if head > 1 && glow_fade > 0.01 {
                        let slice = &pts[..head.min(total)];
                        // Soft outer orange halo
                        painter.add(egui::Shape::line(
                            slice.to_vec(),
                            Stroke::new(6.0_f32, Color32::from_rgb(0xea, 0x71, 0x28).gamma_multiply(0.28 * glow_fade)),
                        ));
                        // Crisp bright warm core stroke
                        painter.add(egui::Shape::line(
                            slice.to_vec(),
                            Stroke::new(2.0_f32, Color32::from_rgb(0xff, 0xb8, 0x6c).gamma_multiply(glow_fade)),
                        ));
                    }

                    // Crisp "RustyRelay" wordmark fading in below the logo
                    painter.text(
                        pos2(center.x, center.y + 62.0),
                        Align2::CENTER_CENTER,
                        "RUSTYRELAY",
                        FontId::proportional(20.0),
                        Color32::WHITE.gamma_multiply(text_alpha * exit_fade),
                    );
                });
            ctx.request_repaint_after(Duration::from_millis(16));
            return;
        }

        // Track user input for automatic Eco Idle mode (drops UI to 1 FPS after 10s without clicks/moves!)
        let user_active = ctx.input(|i| {
            i.pointer.any_click()
                || i.pointer.any_down()
                || i.pointer.delta().length_sq() > 0.5
                || !i.events.is_empty()
        });
        if user_active {
            self.last_interaction = Instant::now();
        }
        let eco_idle = self.last_interaction.elapsed() > Duration::from_secs(5);

        // Detect whether the window is minimized so we drop straight to 0% GPU in background!
        let is_minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));

        // Smooth meter decay animation — cleanly shows -60 dB when idle (no false red clipping!).
        if !is_minimized {
            let target_peak = if running { stats.peak_db } else { -60.0 };
            let target_rms = if running { stats.rms_db } else { -60.0 };
            let lerp_speed = 0.45_f32;
            self.smoothed_peak_db += (target_peak - self.smoothed_peak_db) * lerp_speed;
            self.smoothed_rms_db += (target_rms - self.smoothed_rms_db) * lerp_speed;
            if running {
                let interval = if eco_idle {
                    Duration::from_millis(1000) // Eco Idle: ~0% CPU / 0% GPU
                } else {
                    Duration::from_millis(180)
                };
                ctx.request_repaint_after(interval);
            }
        }

        // Subtle tab transition progress (0 -> 1 over 180ms)
        let tab_elapsed = self.tab_changed_at.elapsed().as_secs_f32();
        let tab_t = (tab_elapsed / 0.18).clamp(0.0, 1.0);
        if tab_t < 1.0 && !is_minimized {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        let ease = 1.0 - (1.0 - tab_t).powi(3);
        let slide_y = (1.0 - ease) * 8.0;

        // Left Slim Navigation Rail (176px) — native OS title bar restored!
        #[cfg(target_os = "windows")]
        win32_tray::capture_hwnd();
        egui::SidePanel::left("nav_rail")
            .exact_width(176.0)
            .frame(
                egui::Frame::none()
                    .fill(p.rail)
                    .stroke(Stroke::new(1.0_f32, p.line))
                    .inner_margin(Margin::symmetric(12.0, 18.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let row_h = 30.0;
                    let (logo_rect, _) = ui.allocate_exact_size(vec2(26.0, row_h), Sense::hover());
                    if let Some(tex) = &self.logo_texture {
                        let sq = Rect::from_center_size(logo_rect.center(), vec2(26.0, 26.0));
                        ui.painter().image(
                            tex.id(),
                            sq,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    ui.add_space(4.0);
                    let (title_rect, _) = ui.allocate_exact_size(vec2(108.0, row_h), Sense::hover());
                    ui.painter().text(
                        pos2(title_rect.left(), title_rect.center().y),
                        Align2::LEFT_CENTER,
                        "RustyRelay",
                        FontId::proportional(15.5),
                        p.text,
                    );
                });
                ui.add_space(22.0);

                for (target, label) in [
                    (Tab::Send, "Send"),
                    (Tab::Receive, "Receive"),
                    (Tab::Settings, "Settings"),
                ] {
                    let active = self.tab == target;
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                    let bg_t = ui.ctx().animate_bool_responsive(resp.id.with("act"), active);
                    if bg_t > 0.01 {
                        let fill = p.elevated.gamma_multiply(bg_t);
                        ui.painter().rect_filled(rect, Rounding::same(8.0), fill);
                        let bar = Rect::from_min_max(
                            pos2(rect.left() - 8.0, rect.top() + 8.0),
                            pos2(rect.left() - 5.0, rect.bottom() - 8.0),
                        );
                        ui.painter()
                            .rect_filled(bar, Rounding::same(2.0), p.accent.gamma_multiply(bg_t));
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, Rounding::same(8.0), p.surface);
                    }
                    ui.painter().text(
                        pos2(rect.left() + 14.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(13.5),
                        if active { p.text } else { p.muted },
                    );
                    if target == Tab::Settings && update_available {
                        ui.painter().circle_filled(
                            pos2(rect.right() - 16.0, rect.center().y),
                            4.5,
                            p.danger,
                        );
                    }
                    if resp.clicked() {
                        self.switch_tab(target);
                    }
                    ui.add_space(4.0);
                }

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.label(RichText::new("Made by Sujal🌸").size(11.0).color(p.muted));
                    ui.label(
                        RichText::new(format!("v{APP_VERSION} · Native Rust"))
                            .size(11.0)
                            .color(p.subtle),
                    );
                });
            });

        // Right Inspector Rail (252px)
        egui::SidePanel::right("inspector")
            .exact_width(252.0)
            .frame(
                egui::Frame::none()
                    .fill(p.rail)
                    .stroke(Stroke::new(1.0_f32, p.line))
                    .inner_margin(Margin::same(14.0)),
            )
            .show(ctx, |ui| {
                Self::card_frame(p).show(ui, |ui| {
                    ui.label(RichText::new("This PC").size(11.0).strong().color(p.subtle));
                    ui.add_space(4.0);
                    ui.label(RichText::new(self.effective_name()).strong().size(14.0).color(p.text));
                    for (tag, ip) in &self.local_ips {
                        let col = if tag == "USB" { p.live } else { p.muted };
                        ui.label(RichText::new(format!("{ip} · {tag}")).monospace().size(11.5).color(col));
                    }
                });
                ui.add_space(12.0);

                Self::card_frame(p).show(ui, |ui| {
                    ui.label(RichText::new("Audio device").size(11.0).strong().color(p.subtle));
                    ui.add_space(6.0);
                    let want_input = self.tab == Tab::Send && self.use_mic;
                    let selected_label = if self.selected_device.is_empty() {
                        "System default"
                    } else {
                        &self.selected_device
                    };
                    egui::ComboBox::from_id_salt("device_picker")
                        .width(ui.available_width())
                        .height(300.0)
                        .selected_text(selected_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.selected_device, String::new(), "System default");
                            for d in &self.devices {
                                let match_dir = if want_input {
                                    d.direction == AudioDirection::Input
                                } else {
                                    d.direction == AudioDirection::Output
                                };
                                if match_dir {
                                    ui.selectable_value(&mut self.selected_device, d.name.clone(), &d.name);
                                }
                            }
                        });
                });
                ui.add_space(12.0);

                Self::card_frame(p).show(ui, |ui| {
                    ui.label(RichText::new("Stats").size(11.0).strong().color(p.subtle));
                    ui.add_space(8.0);
                    egui::Grid::new("stats_grid")
                        .num_columns(2)
                        .spacing([22.0, 12.0])
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("{:.0} dB", self.smoothed_peak_db))
                                            .strong()
                                            .size(15.5)
                                            .monospace(),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                );
                                ui.label(RichText::new("Peak level").size(11.0).color(p.muted));
                            });
                            ui.vertical(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("{:.1}%", stats.loss_percent))
                                            .strong()
                                            .size(15.5)
                                            .monospace(),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                );
                                ui.label(RichText::new("Packet loss").size(11.0).color(p.muted));
                            });
                            ui.end_row();
                            ui.vertical(|ui| {
                                let pkts = if mode == "send" {
                                    stats.packets_sent
                                } else {
                                    stats.packets_received
                                };
                                ui.label(RichText::new(format!("{pkts}")).strong().size(18.0).monospace());
                                ui.label(RichText::new("Packets").size(11.0).color(p.muted));
                            });
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format!("{:.0}s", stats.elapsed_secs))
                                        .strong()
                                        .size(18.0)
                                        .monospace(),
                                );
                                ui.label(RichText::new("Elapsed").size(11.0).color(p.muted));
                            });
                            ui.end_row();
                        });
                });

                // Bottom-right Background button -> hide to Windows hidden icons tray (0% GPU)
                ui.with_layout(Layout::bottom_up(Align::RIGHT), |ui| {
                    if Self::pill_button(
                        ui,
                        "Background",
                        ui.available_width(),
                        34.0,
                        p.elevated,
                        p.accent,
                        p.line,
                        p.text,
                    ) {
                        if self._tray.is_some() {
                            self.background_mode.store(true, Ordering::Relaxed);
                            #[cfg(target_os = "windows")]
                            win32_tray::hide_to_tray();
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    }
                });
            });

        // Center Workspace
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(p.bg).inner_margin(Margin::same(22.0)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space(slide_y);
                    if let Some(err) = error {
                        egui::Frame::none()
                            .fill(p.surface)
                            .stroke(Stroke::new(1.0_f32, p.danger))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::same(12.0))
                            .show(ui, |ui| {
                                ui.label(RichText::new(err).color(p.danger).size(12.5));
                            });
                        ui.add_space(12.0);
                    }

                    match self.tab {
                        Tab::Send => self.draw_send(ui, ctx, p, running, &mode, &stats),
                        Tab::Receive => self.draw_receive(ui, ctx, p, running, &mode, &peers, scanning),
                        Tab::Settings => self.draw_settings(ui, ctx, p, update_msg.as_deref()),
                    }
                });
            });
    }
}

impl RustyRelayApp {
    fn draw_status_pill(&self, ui: &mut egui::Ui, active: bool, active_label: &str, p: Palette) {
        let label = if active { active_label } else { "Idle" };
        let (rect, _) = ui.allocate_exact_size(vec2(96.0, 26.0), Sense::hover());
        let border = if active { p.live.gamma_multiply(0.55) } else { p.line };
        let text_col = if active { p.live } else { p.muted };
        ui.painter()
            .rect(rect, Rounding::same(13.0), p.elevated, Stroke::new(1.0_f32, border));

        let pulse = 1.0_f32;
        ui.painter()
            .circle_filled(pos2(rect.left() + 14.0, rect.center().y), 3.5, text_col.gamma_multiply(pulse));
        ui.painter().text(
            pos2(rect.left() + 24.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(11.5),
            text_col,
        );
    }

    fn draw_send(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        p: Palette,
        running: bool,
        mode: &str,
        stats: &SessionStats,
    ) {
        let active = running && mode == "send";
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Send").strong().size(20.0).color(p.text));
                ui.label(
                    RichText::new("Stream this PC's audio to Android or any phone browser.")
                        .size(12.5)
                        .color(p.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.draw_status_pill(ui, active, "Streaming", p);
            });
        });
        ui.add_space(14.0);

        Self::card_frame(p).show(ui, |ui| {
            Self::draw_segmented_two(ui, "PC Audio", "Mic Input", &mut self.use_mic, p);
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Audio quality").size(11.5).color(p.muted));
                    ui.add_space(4.0);
                    egui::ComboBox::from_id_salt("quality_box")
                        .width(172.0)
                        .selected_text(match self.quality {
                            AudioQuality::Studio => "Studio (48 kHz)",
                            AudioQuality::Balanced => "Balanced (24 kHz)",
                            AudioQuality::DataSaver => "Data Saver (mono)",
                            AudioQuality::UltraSaver => "Ultra Saver (16k)",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.quality, AudioQuality::Studio, "Studio (48 kHz stereo · ~1.5 Mbps)");
                            ui.selectable_value(&mut self.quality, AudioQuality::Balanced, "Balanced (24 kHz stereo · ~768 kbps)");
                            ui.selectable_value(&mut self.quality, AudioQuality::DataSaver, "Data Saver (24 kHz mono · ~384 kbps)");
                            ui.selectable_value(&mut self.quality, AudioQuality::UltraSaver, "Ultra Saver (16 kHz mono · ~256 kbps)");
                        });
                });
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("PIN (optional)").size(11.5).color(p.muted));
                    ui.add_space(4.0);
                    ui.add_enabled(
                        !running,
                        egui::TextEdit::singleline(&mut self.pin)
                            .desired_width(82.0)
                            .hint_text("Open")
                            .margin(vec2(8.0, 7.0)),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::BOTTOM), |ui| {
                    let clicked = if active {
                        Self::pill_button(ui, "Stop", 108.0, 36.0, p.elevated, p.surface, p.danger, p.danger)
                    } else {
                        Self::pill_button(ui, "Start Streaming", 124.0, 36.0, p.accent, p.accent_hover, p.accent, p.on_accent)
                    };
                    if clicked {
                        if active {
                            self.stop_session();
                        } else {
                            self.start_send(ctx);
                        }
                    }
                });
            });
        });
        ui.add_space(14.0);

        // Connected Devices Card (shows paired phones, browsers, + direct Remove button)
        if active && !stats.connected_peers.is_empty() {
            Self::card_frame(p).show(ui, |ui| {
                ui.label(RichText::new("Connected Devices").strong().size(14.0).color(p.text));
                ui.add_space(6.0);
                for peer_label in &stats.connected_peers {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("●").color(p.live).size(11.0));
                        ui.label(RichText::new(peer_label).monospace().size(12.0).color(p.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if Self::pill_button(ui, "Remove", 70.0, 24.0, p.elevated, p.danger, p.line, p.danger) {
                                if let Some(ref tok) = self.stop_token {
                                    tok.kick_peer(peer_label.clone());
                                }
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
            });
            ui.add_space(14.0);
        }

        // Browser Listen Card
        Self::card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Browser Listen").strong().size(14.5).color(p.text));
                    ui.label(
                        RichText::new("Runs simultaneously with the Android app — zero download needed on phone.")
                            .size(12.0)
                            .color(p.muted),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if Self::draw_toggle(ui, &mut self.settings.enable_web, p) {
                        save_settings(&self.settings);
                    }
                });
            });

            if self.settings.enable_web {
                ui.add_space(12.0);
                let url = self.web_url();
                let copied = self
                    .copied_until
                    .is_some_and(|t| Instant::now() < t);

                egui::Frame::none()
                    .fill(p.bg)
                    .stroke(Stroke::new(1.0_f32, p.line))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&url).monospace().color(p.accent).size(13.0));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if Self::pill_button(
                                    ui,
                                    if copied { "Copied" } else { "Copy" },
                                    66.0,
                                    28.0,
                                    p.elevated,
                                    p.surface,
                                    p.line,
                                    p.text,
                                ) {
                                    ctx.copy_text(url.clone());
                                    self.copied_until = Some(Instant::now() + Duration::from_secs(2));
                                }
                                ui.add_space(6.0);
                                if Self::pill_button(
                                    ui,
                                    if self.show_qr { "Hide QR" } else { "QR" },
                                    68.0,
                                    28.0,
                                    p.elevated,
                                    p.surface,
                                    p.line,
                                    p.text,
                                ) {
                                    self.show_qr = !self.show_qr;
                                }
                            });
                        });
                    });

                if self.show_qr {
                    self.ensure_qr(ctx, &url);
                    if let Some(tex) = &self.qr_texture {
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.image((tex.id(), vec2(116.0, 116.0)));
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new("Scan with your phone camera").strong().size(13.0));
                                ui.label(
                                    RichText::new("Opens the live Browser Listen receiver\non the same Wi-Fi — no app needed.")
                                        .size(12.0)
                                        .color(p.muted),
                                );
                            });
                        });
                    }
                }
            }
        });
        ui.add_space(14.0);

        // Live Signal Monitor Card
        Self::card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Signal Monitor").strong().size(14.5).color(p.text));
                    ui.label(
                        RichText::new(if active {
                            format!("{} packets streamed", stats.packets_sent)
                        } else {
                            "Start streaming to view live peak and RMS audio levels.".to_owned()
                        })
                        .size(12.0)
                        .color(p.muted),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let is_muted = self.muted.load(Ordering::Relaxed);
                    if Self::pill_button(
                        ui,
                        if is_muted { "Muted" } else { "Mute" },
                        76.0,
                        30.0,
                        if is_muted { p.surface } else { p.elevated },
                        p.surface,
                        if is_muted { p.danger } else { p.line },
                        if is_muted { p.danger } else { p.text },
                    ) {
                        self.muted.store(!is_muted, Ordering::Relaxed);
                    }
                });
            });
            ui.add_space(12.0);
            for (lbl, db) in [("PK", self.smoothed_peak_db), ("RMS", self.smoothed_rms_db)] {
                let frac = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
                let fill = if db > -3.0 {
                    p.danger
                } else if db > -12.0 {
                    p.warn
                } else {
                    p.live
                };
                ui.horizontal(|ui| {
                    ui.allocate_ui(vec2(28.0, 14.0), |ui| {
                        ui.label(RichText::new(lbl).size(11.0).strong().color(p.muted));
                    });
                    let bar_w = (ui.available_width() - 58.0).max(80.0);
                    let (bar_rect, _) = ui.allocate_exact_size(vec2(bar_w, 8.0), Sense::hover());
                    ui.painter()
                        .rect(bar_rect, Rounding::same(4.0), p.bg, Stroke::new(1.0_f32, p.line));
                    if frac > 0.005 {
                        let filled = Rect::from_min_max(
                            bar_rect.min,
                            pos2(bar_rect.left() + bar_rect.width() * frac, bar_rect.bottom()),
                        );
                        ui.painter().rect_filled(filled, Rounding::same(4.0), fill);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{db:.0} dB")).monospace().size(11.0).color(p.muted));
                    });
                });
                ui.add_space(6.0);
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_receive(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        p: Palette,
        running: bool,
        mode: &str,
        peers: &[DiscoveredPeer],
        scanning: bool,
    ) {
        let active = running && mode == "receive";
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Receive").strong().size(20.0).color(p.text));
                ui.label(
                    RichText::new("Connect to another RustyRelay PC on your network.")
                        .size(12.5)
                        .color(p.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.draw_status_pill(ui, active, "Connected", p);
            });
        });
        ui.add_space(14.0);

        Self::card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Sender address (blank = Phone Mic)").size(11.5).color(p.muted));
                    ui.add_space(4.0);
                    ui.add_enabled(
                        !running,
                        egui::TextEdit::singleline(&mut self.connect_addr)
                            .desired_width(210.0)
                            .hint_text("Blank for Phone Mic")
                            .margin(vec2(10.0, 7.0)),
                    );
                });
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("Latency").size(11.5).color(p.muted));
                    ui.add_space(4.0);
                    egui::ComboBox::from_id_salt("recv_lat")
                        .width(140.0)
                        .selected_text(self.latency.label())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.latency, LatencyPreset::UltraLow, "Ultra Low (10 ms)");
                            ui.selectable_value(&mut self.latency, LatencyPreset::Balanced, "Balanced (25 ms)");
                            ui.selectable_value(&mut self.latency, LatencyPreset::Stable, "Stable (60 ms)");
                        });
                });
                ui.with_layout(Layout::right_to_left(Align::BOTTOM), |ui| {
                    let clicked = if active {
                        Self::pill_button(ui, "Stop", 104.0, 36.0, p.elevated, p.surface, p.danger, p.danger)
                    } else if self.connect_addr.trim().is_empty() {
                        Self::pill_button(ui, "Listen (Mic)", 108.0, 36.0, p.accent, p.accent_hover, p.accent, p.on_accent)
                    } else {
                        Self::pill_button(ui, "Connect", 104.0, 36.0, p.accent, p.accent_hover, p.accent, p.on_accent)
                    };
                    if clicked {
                        if active {
                            self.stop_session();
                        } else {
                            let addr = self.connect_addr.clone();
                            self.start_receive(addr, ctx);
                        }
                    }
                });
            });
        });
        ui.add_space(14.0);

        Self::card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("LAN Peers (mDNS)").strong().size(14.5).color(p.text));
                    ui.label(RichText::new("Click any discovered sender to connect immediately.").size(12.0).color(p.muted));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if Self::pill_button(
                        ui,
                        if scanning { "Scanning..." } else { "Scan" },
                        86.0,
                        30.0,
                        p.elevated,
                        p.surface,
                        p.line,
                        p.text,
                    ) && !scanning
                    {
                        self.scan_peers(ctx);
                    }
                });
            });
            ui.add_space(10.0);
            if peers.is_empty() {
                ui.label(RichText::new("No senders found yet. Click Scan or enter an IP above.").size(12.0).color(p.muted));
            } else {
                for peer in peers {
                    let addr = format!("{}:{}", peer.ip, peer.control_port);
                    egui::Frame::none()
                        .fill(p.bg)
                        .stroke(Stroke::new(1.0_f32, p.line))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::symmetric(12.0, 10.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    let net_tag = match peer.ip {
                                        std::net::IpAddr::V4(v4) => classify_ipv4_label(v4),
                                        std::net::IpAddr::V6(_) => "Wi-Fi",
                                    };
                                    ui.label(RichText::new(format!("{} · {net_tag}", peer.name)).strong().color(p.text));
                                    ui.label(RichText::new(&addr).monospace().size(11.5).color(p.muted));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if Self::pill_button(ui, "Connect", 82.0, 28.0, p.accent, p.accent_hover, p.accent, p.on_accent) {
                                        self.connect_addr = addr.clone();
                                        self.start_receive(addr, ctx);
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
            }
        });
    }

    fn draw_settings(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        p: Palette,
        update_msg: Option<&str>,
    ) {
        ui.label(RichText::new("Settings").strong().size(20.0).color(p.text));
        ui.label(
            RichText::new("Ultra-lightweight pure-Rust native GUI (zero WebView2).")
                .size(12.5)
                .color(p.muted),
        );
        ui.add_space(14.0);

        Self::card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Device Name").strong().size(14.0).color(p.text));
            ui.label(RichText::new("Shown on phones and other PCs during LAN discovery.").size(12.0).color(p.muted));
            ui.add_space(8.0);
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.settings.device_name)
                        .desired_width(280.0)
                        .margin(vec2(10.0, 7.0)),
                )
                .changed()
            {
                save_settings(&self.settings);
            }
        });
        ui.add_space(12.0);

        Self::card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Theme").strong().size(14.0).color(p.text));
            ui.label(RichText::new("60/30/10 studio neutral palette with warm Rust accent.").size(12.0).color(p.muted));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                for (m, label) in [
                    (ThemeMode::Dark, "Dark"),
                    (ThemeMode::Light, "Light"),
                    (ThemeMode::SoftGray, "Soft Gray"),
                ] {
                    let active = self.settings.theme == m;
                    if Self::pill_button(
                        ui,
                        label,
                        88.0,
                        32.0,
                        if active { p.accent } else { p.elevated },
                        if active { p.accent_hover } else { p.surface },
                        if active { p.accent } else { p.line },
                        if active { p.on_accent } else { p.text },
                    ) {
                        self.settings.theme = m;
                        save_settings(&self.settings);
                    }
                    ui.add_space(6.0);
                }
            });
        });
        ui.add_space(12.0);

        Self::card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Start with Windows").strong().size(14.0).color(p.text));
                    ui.label(RichText::new("Automatically launch RustyRelay when you sign in.").size(12.0).color(p.muted));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut v = self.autostart;
                    if Self::draw_toggle(ui, &mut v, p) {
                        self.autostart = set_autostart(v);
                    }
                });
            });
        });
        ui.add_space(12.0);

        Self::card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Updates").strong().size(14.0).color(p.text));
                    ui.label(RichText::new(format!("Current version: v{APP_VERSION}")).size(12.0).color(p.muted));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if Self::pill_button(ui, "Check now", 94.0, 32.0, p.elevated, p.surface, p.line, p.text) {
                        self.check_updates(ctx, false);
                    }
                });
            });
            if let Some(msg) = update_msg {
                ui.add_space(6.0);
                ui.label(RichText::new(msg).size(12.0).color(p.muted));
            }
        });
        ui.add_space(12.0);

        Self::card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("About RustyRelay").strong().size(14.0).color(p.text));
            ui.label(
                RichText::new(format!("Version {APP_VERSION} · Clean-room Rust audio streaming by Sujalx7"))
                    .size(12.0)
                    .color(p.muted),
            );
            ui.add_space(4.0);
            if ui
                .link(RichText::new("https://github.com/Sujalx77").monospace().color(p.accent))
                .clicked()
            {
                open_url("https://github.com/Sujalx77");
            }
        });
    }
}

fn main() -> eframe::Result<()> {
    let loaded = load_logo_image();
    let (logo_color, win_icon) = match loaded {
        Some((c, i)) => (Some(c), Some(i)),
        None => (None, None),
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("RustyRelay")
        .with_decorations(true)
        .with_inner_size([960.0, 620.0])
        .with_min_inner_size([780.0, 500.0]);
    let tray_icon_data = win_icon.clone();
    if let Some(icon) = win_icon {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "RustyRelay",
        options,
        Box::new(|cc| Ok(Box::new(RustyRelayApp::new(cc, logo_color, tray_icon_data)))),
    )
}
