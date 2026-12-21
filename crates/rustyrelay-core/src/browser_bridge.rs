use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use tungstenite::Message;

use crate::error::RelayError;
use crate::session::StopToken;

pub const MAX_BROWSER_CLIENTS: usize = 8;

const SECURITY_HEADERS: &str = concat!(
    "Content-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; connect-src 'self' ws: wss:; frame-ancestors 'none'; base-uri 'none'\r\n",
    "X-Frame-Options: DENY\r\n",
    "X-Content-Type-Options: nosniff\r\n",
    "Referrer-Policy: no-referrer\r\n",
    "Permissions-Policy: microphone=(), camera=(), geolocation=()\r\n",
    "Cross-Origin-Resource-Policy: same-origin\r\n",
    "Cross-Origin-Opener-Policy: same-origin\r\n",
    "Cache-Control: no-store\r\n",
);

fn parse_header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    for line in head.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case(name) {
                return Some(v.trim());
            }
        }
    }
    None
}

fn origin_matches_host(head: &str) -> bool {
    let Some(origin) = parse_header_value(head, "origin") else {
        // Non-browser clients (e.g., native tests) omit Origin.
        return true;
    };
    let Some(host) = parse_header_value(head, "host") else {
        return false;
    };
    let origin_host = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        .map(|rest| rest.split('/').next().unwrap_or(rest));
    matches!(origin_host, Some(oh) if oh.eq_ignore_ascii_case(host))
}

fn write_http_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    let mut drain = [0u8; 4096];
    let _ = stream.read(&mut drain);
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n{SECURITY_HEADERS}Connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

struct BrowserClient {
    id: u64,
    ip: String,
    tx: SyncSender<Vec<u8>>,
    alive: Arc<std::sync::atomic::AtomicBool>,
}

#[derive(Clone)]
pub struct AudioBroadcaster {
    clients: Arc<Mutex<Vec<BrowserClient>>>,
    next_id: Arc<std::sync::atomic::AtomicU64>,
    sample_rate: u32,
    channels: u16,
}

impl AudioBroadcaster {
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        Self {
            clients: Arc::new(Mutex::new(Vec::new())),
            next_id: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            sample_rate,
            channels,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn client_count(&self) -> usize {
        self.clients.lock().map(|c| c.len()).unwrap_or(0)
    }

    /// Returns friendly labels for currently connected browser clients.
    pub fn client_labels(&self) -> Vec<String> {
        self.clients
            .lock()
            .map(|list| {
                list.iter()
                    .filter(|c| c.alive.load(std::sync::atomic::Ordering::Relaxed))
                    .map(|c| format!("Browser #{} · Wi-Fi · {}", c.id, c.ip))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Disconnects a browser client matching the given label or IP.
    pub fn disconnect_label(&self, label: &str) {
        if let Ok(mut list) = self.clients.lock() {
            for c in list.iter() {
                let lbl = format!("Browser #{} · Wi-Fi · {}", c.id, c.ip);
                if lbl == label || c.ip == label {
                    c.alive.store(false, std::sync::atomic::Ordering::Relaxed);
                }
            }
            list.retain(|c| c.alive.load(std::sync::atomic::Ordering::Relaxed));
        }
    }

    /// Broadcasts one raw interleaved PCM16 frame to all connected browser clients.
    /// Slow clients drop old frames rather than stalling the audio sender thread.
    pub fn broadcast(&self, pcm16_frame: &[u8]) {
        let Ok(mut clients) = self.clients.lock() else {
            return;
        };
        if clients.is_empty() {
            return;
        }
        let payload = pcm16_frame.to_vec();
        clients.retain(|c| {
            if !c.alive.load(std::sync::atomic::Ordering::Relaxed) {
                return false;
            }
            match c.tx.try_send(payload.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) => true,
                Err(TrySendError::Disconnected(_)) => false,
            }
        });
    }

    fn subscribe(
        &self,
        ip: String,
    ) -> Option<(u64, std::sync::mpsc::Receiver<Vec<u8>>, Arc<std::sync::atomic::AtomicBool>)> {
        let mut clients = self.clients.lock().ok()?;
        // Drop only disconnected or removed clients before checking cap.
        clients.retain(|c| {
            c.alive.load(std::sync::atomic::Ordering::Relaxed)
                && !matches!(c.tx.try_send(Vec::new()), Err(TrySendError::Disconnected(_)))
        });
        if clients.len() >= MAX_BROWSER_CLIENTS {
            return None;
        }
        let id = self.next_id.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = sync_channel(48);
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        clients.push(BrowserClient {
            id,
            ip,
            tx,
            alive: Arc::clone(&alive),
        });
        Some((id, rx, alive))
    }
}

pub struct BrowserBridgeHandle {
    pub bind_addr: SocketAddr,
    stop: StopToken,
    _thread: thread::JoinHandle<()>,
}

impl BrowserBridgeHandle {
    pub fn stop(&self) {
        self.stop.stop();
    }
}

pub fn bridge_html(sample_rate: u32, channels: u16) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>RustyRelay — Browser Receiver</title>
  <style>
    :root {{
      --bg: #121214;
      --surface: #1a1b1e;
      --border: #2c2e33;
      --text: #ededef;
      --muted: #9a9da6;
      --accent: #ea7128;
    }}
    * {{ box-sizing: border-box; }}
    body {{
      margin: 0;
      min-height: 100vh;
      display: grid;
      place-items: center;
      background: var(--bg);
      color: var(--text);
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
      padding: 20px;
    }}
    .card {{
      width: 100%;
      max-width: 420px;
      background: var(--surface);
      border: 1px solid var(--border);
      border-radius: 14px;
      padding: 24px;
    }}
    h1 {{ margin: 0 0 6px; font-size: 20px; letter-spacing: -0.02em; }}
    .sub {{ color: var(--muted); font-size: 13px; margin: 0 0 20px; }}
    .row {{ display: flex; gap: 10px; align-items: center; margin-bottom: 16px; }}
    button {{
      flex: 1;
      height: 40px;
      border-radius: 8px;
      border: 1px solid var(--border);
      background: var(--accent);
      color: #fff;
      font-weight: 600;
      font-size: 14px;
      cursor: pointer;
    }}
    button.stop {{ background: #26282e; color: var(--text); }}
    input[type="range"] {{ flex: 1; accent-color: var(--accent); }}
    .stats {{
      display: grid;
      grid-template-columns: 1fr 1fr;
      gap: 10px;
      font-size: 12px;
      color: var(--muted);
      border-top: 1px solid var(--border);
      padding-top: 14px;
      margin-top: 14px;
    }}
    .val {{ color: var(--text); font-weight: 600; display: block; margin-top: 2px; }}
    .foot {{ margin-top: 14px; font-size: 11px; color: var(--muted); }}
    a {{ color: var(--accent); text-decoration: none; }}
  </style>
</head>
<body>
  <main class="card">
    <h1>RustyRelay</h1>
    <p class="sub">Browser WebAudio test receiver ({sample_rate} Hz, {channels} ch PCM16)</p>
    <div class="row">
      <button id="toggle">Start Listening</button>
    </div>
    <div class="row">
      <span style="font-size:13px;color:var(--muted)">Volume</span>
      <input id="vol" type="range" min="0" max="1" step="0.01" value="0.9" />
    </div>
    <div class="row">
      <span style="font-size:13px;color:var(--muted)">Latency</span>
      <select id="mode" style="flex:1;height:34px;border-radius:8px;border:1px solid var(--border);background:#121214;color:var(--text);padding:0 10px;font-size:13px;">
        <option value="turbo">Low (~30 ms · 5 GHz / USB)</option>
        <option value="balanced" selected>Balanced (~50 ms · Wi-Fi)</option>
        <option value="stable">Stable (~110 ms · Busy Wi-Fi)</option>
      </select>
    </div>
    <div class="stats">
      <div>Status<span id="status" class="val">Disconnected</span></div>
      <div>Buffer<span id="buf" class="val">0 ms</span></div>
      <div>Frames<span id="frames" class="val">0</span></div>
      <div>Dropped<span id="dropped" class="val">0</span></div>
    </div>
    <div class="foot">By Sujalx7 · <a href="https://github.com/Sujalx77" target="_blank" rel="noreferrer">github.com/Sujalx77</a></div>
    <audio id="keepalive" autoplay playsinline style="display:none"></audio>
  </main>
  <script>
    const btn = document.getElementById("toggle");
    const keepaliveEl = document.getElementById("keepalive");
    const statusEl = document.getElementById("status");
    const bufEl = document.getElementById("buf");
    const framesEl = document.getElementById("frames");
    const droppedEl = document.getElementById("dropped");
    const volEl = document.getElementById("vol");
    const modeEl = document.getElementById("mode");
    const MODES = {{
      turbo: {{ target: 0.025, max: 0.080 }},
      balanced: {{ target: 0.040, max: 0.140 }},
      stable: {{ target: 0.090, max: 0.260 }},
    }};
    let ws = null, ctx = null, gain = null, nextTime = 0, frames = 0, dropped = 0;
    let sr = {sample_rate}, ch = {channels};
    let userStopped = true, retryCount = 0, retryTimer = null;

    volEl.addEventListener("input", () => {{
      if (gain) gain.gain.value = parseFloat(volEl.value);
    }});

    function getMode() {{
      return MODES[modeEl.value] || MODES.balanced;
    }}

    function clearRetry() {{
      if (retryTimer) {{ clearTimeout(retryTimer); retryTimer = null; }}
    }}

    function stop() {{
      userStopped = true;
      retryCount = 0;
      clearRetry();
      if (ws) {{ const s = ws; ws = null; s.onclose = null; s.close(); }}
      if (ctx) {{ ctx.close(); ctx = null; gain = null; }}
      if (keepaliveEl) {{ try {{ keepaliveEl.pause(); keepaliveEl.srcObject = null; }} catch (_) {{}} }}
      if ("mediaSession" in navigator) {{
        try {{ navigator.mediaSession.playbackState = "none"; }} catch (_) {{}}
      }}
      btn.textContent = "Start Listening";
      btn.classList.remove("stop");
      statusEl.textContent = "Disconnected";
      bufEl.textContent = "0 ms";
    }}

    function scheduleReconnect() {{
      if (userStopped || retryTimer) return;
      retryCount++;
      const delayMs = Math.min(4000, 500 * Math.pow(1.6, Math.min(retryCount - 1, 5)));
      statusEl.textContent = `Reconnecting (${{retryCount}})...`;
      retryTimer = setTimeout(() => {{
        retryTimer = null;
        if (!userStopped) openSocket();
      }}, delayMs);
    }}

    function openSocket() {{
      const proto = location.protocol === "https:" ? "wss" : "ws";
      const sock = new WebSocket(`${{proto}}://${{location.host}}/ws`);
      sock.binaryType = "arraybuffer";
      ws = sock;
      if (retryCount === 0) statusEl.textContent = "Connecting...";

      sock.onopen = () => {{
        retryCount = 0;
        clearRetry();
        if (ctx && ctx.state === "suspended") ctx.resume().catch(() => {{}});
        nextTime = ctx ? ctx.currentTime + getMode().target : 0;
        statusEl.textContent = "Listening";
        btn.textContent = "Disconnect";
        btn.classList.add("stop");
      }};

      sock.onmessage = (ev) => {{
        if (typeof ev.data === "string") {{
          try {{
            const cfg = JSON.parse(ev.data);
            if (cfg.sampleRate) sr = cfg.sampleRate;
            if (cfg.channels) ch = cfg.channels;
          }} catch (_) {{}}
          return;
        }}
        if (!ctx) return;
        const m = getMode();
        const now = ctx.currentTime;
        const lead = nextTime - now;

        // Smooth drift clamp: drop stale backlog only when far past max buffer.
        if (lead > m.max) {{
          dropped++;
          nextTime = now + m.target;
          if (dropped % 5 === 1) droppedEl.textContent = String(dropped);
          return;
        }}

        const view = new Int16Array(ev.data);
        const frameCount = Math.floor(view.length / ch);
        if (!frameCount) return;
        const buf = ctx.createBuffer(ch, frameCount, sr);
        for (let c = 0; c < ch; c++) {{
          const out = buf.getChannelData(c);
          for (let i = 0; i < frameCount; i++) {{
            out[i] = view[i * ch + c] / 32768;
          }}
        }}
        const src = ctx.createBufferSource();
        src.buffer = buf;
        src.connect(gain);
        if (nextTime < now + 0.008) nextTime = now + m.target;
        src.start(nextTime);
        nextTime += buf.duration;
        frames++;
        if (frames % 15 === 0) {{
          framesEl.textContent = String(frames);
          bufEl.textContent = `${{Math.max(0, Math.round((nextTime - ctx.currentTime) * 1000))}} ms`;
        }}
      }};

      sock.onclose = () => {{
        if (ws === sock) ws = null;
        if (!userStopped) scheduleReconnect();
      }};
      sock.onerror = () => {{
        if (!userStopped) statusEl.textContent = "Connection lost...";
      }};
    }}

    document.addEventListener("visibilitychange", () => {{
      if (!userStopped && ctx && ctx.state === "suspended") {{
        ctx.resume().catch(() => {{}});
      }}
      if (!userStopped && !ws) {{
        clearRetry();
        openSocket();
      }}
    }});

    btn.addEventListener("click", async () => {{
      if (!userStopped) {{ stop(); return; }}
      userStopped = false;
      retryCount = 0;
      ctx = new (window.AudioContext || window.webkitAudioContext)({{
        sampleRate: sr,
        latencyHint: "interactive",
      }});
      gain = ctx.createGain();
      gain.gain.value = parseFloat(volEl.value);
      // Route WebAudio through a single <audio> MediaStream element so Android Chrome
      // shows a real media notification and keeps playing when minimized (no double audio).
      let routedViaAudioEl = false;
      try {{
        if (ctx.createMediaStreamDestination && keepaliveEl) {{
          const dest = ctx.createMediaStreamDestination();
          gain.connect(dest);
          keepaliveEl.srcObject = dest.stream;
          await keepaliveEl.play();
          routedViaAudioEl = true;
        }}
      }} catch (_) {{}}
      if (!routedViaAudioEl) {{
        gain.connect(ctx.destination);
      }}
      if (ctx.state === "suspended") await ctx.resume();
      // Keep audio alive when the mobile browser is minimized / backgrounded.
      ctx.onstatechange = () => {{
        if (!userStopped && ctx && ctx.state === "suspended") {{
          ctx.resume().catch(() => {{}});
        }}
      }};
      if ("mediaSession" in navigator) {{
        try {{
          navigator.mediaSession.metadata = new MediaMetadata({{
            title: "RustyRelay Live Audio",
            artist: "PC Stream",
          }});
          navigator.mediaSession.playbackState = "playing";
          navigator.mediaSession.setActionHandler("play", () => {{
            if (ctx && ctx.state === "suspended") ctx.resume().catch(() => {{}});
            if (keepaliveEl) keepaliveEl.play().catch(() => {{}});
          }});
          navigator.mediaSession.setActionHandler("pause", stop);
          navigator.mediaSession.setActionHandler("stop", stop);
        }} catch (_) {{}}
      }}
      nextTime = ctx.currentTime + getMode().target;
      frames = 0;
      dropped = 0;
      droppedEl.textContent = "0";
      btn.textContent = "Disconnect";
      btn.classList.add("stop");
      openSocket();
    }});
  </script>
</body>
</html>
"#
    )
}

fn handle_client(mut stream: TcpStream, broadcaster: AudioBroadcaster, stop: StopToken) {
    // Keep HTTP read timeout snappy so mobile browsers load the QR page in < 10 ms.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_nodelay(true);
    let peer_ip = stream
        .peer_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "unknown".to_owned());

    let mut peek_buf = [0u8; 4096];
    let n = match stream.peek(&mut peek_buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let head = String::from_utf8_lossy(&peek_buf[..n]);
    let first_line = head.lines().next().unwrap_or("");

    if !first_line.starts_with("GET ") {
        write_http_response(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain",
            "Method Not Allowed\n",
        );
        return;
    }

    if first_line.starts_with("GET /favicon.ico ") {
        let mut drain = [0u8; 2048];
        let _ = stream.read(&mut drain);
        let resp = "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.flush();
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return;
    }

    if first_line.starts_with("GET /ws ") {
        if !origin_matches_host(&head) {
            eprintln!("[rustyrelay][security] blocked cross-origin WebSocket upgrade");
            write_http_response(&mut stream, "403 Forbidden", "text/plain", "Forbidden\n");
            return;
        }
        let Some((_id, rx, alive)) = broadcaster.subscribe(peer_ip) else {
            write_http_response(
                &mut stream,
                "503 Service Unavailable",
                "text/plain",
                "Max browser clients reached\n",
            );
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let Ok(mut ws) = tungstenite::accept(stream) else {
            alive.store(false, std::sync::atomic::Ordering::Relaxed);
            return;
        };
        let cfg_json = format!(
            r#"{{"sampleRate":{},"channels":{},"format":"pcm16"}}"#,
            broadcaster.sample_rate(),
            broadcaster.channels()
        );
        if ws.send(Message::Text(cfg_json.into())).is_err() {
            alive.store(false, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        while !stop.is_stopped() && alive.load(std::sync::atomic::Ordering::Relaxed) {
            match rx.recv_timeout(Duration::from_millis(120)) {
                Ok(frame) if frame.is_empty() => continue,
                Ok(frame) => {
                    if ws.send(Message::Binary(frame.into())).is_err() {
                        break;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        alive.store(false, std::sync::atomic::Ordering::Relaxed);
        let _ = ws.close(None);
        return;
    }

    if first_line.starts_with("GET / ") || first_line.starts_with("GET /index.html ") {
        let body = bridge_html(broadcaster.sample_rate(), broadcaster.channels());
        write_http_response(&mut stream, "200 OK", "text/html; charset=utf-8", &body);
        return;
    }

    write_http_response(&mut stream, "404 Not Found", "text/plain", "Not Found\n");
}

/// Starts the local HTTP + WebSocket WebAudio bridge on `bind_addr`.
pub fn start_browser_bridge(
    bind_addr: SocketAddr,
    broadcaster: AudioBroadcaster,
    stop: StopToken,
) -> Result<BrowserBridgeHandle, RelayError> {
    let listener = TcpListener::bind(bind_addr)?;
    let actual_addr = listener.local_addr()?;
    listener.set_nonblocking(true)?;

    let stop_loop = stop.clone();
    let thread = thread::spawn(move || {
        while !stop_loop.is_stopped() {
            match listener.accept() {
                Ok((stream, _addr)) => {
                    let b = broadcaster.clone();
                    let s = stop_loop.clone();
                    thread::spawn(move || handle_client(stream, b, s));
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
    });

    Ok(BrowserBridgeHandle {
        bind_addr: actual_addr,
        stop,
        _thread: thread,
    })
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn browser_bridge_serves_webaudio_page() {
        let stop = StopToken::new();
        let broadcaster = AudioBroadcaster::new(48_000, 2);
        let handle = start_browser_bridge(
            "127.0.0.1:0".parse().expect("addr"),
            broadcaster,
            stop.clone(),
        )
        .expect("bridge started");

        let mut client = TcpStream::connect(handle.bind_addr).expect("connect");
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .expect("write");
        let mut resp = String::new();
        client.read_to_string(&mut resp).expect("read");
        stop.stop();

        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        assert!(resp.contains("RustyRelay"));
        assert!(resp.contains("AudioContext"));
        assert!(resp.contains("Sujalx7"));
    }
}
