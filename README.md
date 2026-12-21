<p align="center"><img src="docs/assets/logo.png" width="96" alt="RustyRelay logo"></p>

<h1 align="center">RustyRelay</h1>

<p align="center"><b>Stream live PC audio to your phone or browser — without the bloat.</b><br>
Pure Rust native Windows app, ~58 MB RAM, zero WebView2, zero ads, works offline over Wi-Fi &amp; USB.</p>

<p align="center">
  <img src="docs/assets/screenshot-pc.png" width="880" alt="RustyRelay native Windows app showing Connected Devices, Browser Listen QR code, and live stats">
</p>

## Install

[View all releases](../../releases)

| Platform | Download | Run |
|----------|----------|-----|
| **Windows x64** | [RustyRelay-Setup-v0.2.0-win64.7z](../../releases) | Run installer → launch RustyRelay |

> [!IMPORTANT]
> RustyRelay is published **only** on GitHub Releases by **Sujalx7**. Every release includes `SHA256SUMS.txt` checksums to verify your download, requires **zero administrator rights** to install, and never sends your audio through any cloud server.

---

### Mobile &amp; Browser Screenshots

<table align="center">
  <tr>
    <td align="center"><b>Connected (Wi-Fi / USB)</b></td>
    <td align="center"><b>Latency Graph &amp; Controls</b></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/assets/screenshot-android-connect.png" width="265" alt="Android app connected over Wi-Fi with one-tap discovery and live buffer presets"></td>
    <td align="center"><img src="docs/assets/screenshot-android-graph.png" width="265" alt="Android app live latency graph, bitrate, packet loss, USB tethering, and wireless mic"></td>
  </tr>
  <tr>
    <td align="center"><b>Settings &amp; Updates</b></td>
    <td align="center"><b>Browser Listen (No Install)</b></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/assets/screenshot-android-settings.png" width="265" alt="Android app settings showing audio quality, network ports, update check, and about info"></td>
    <td align="center"><img src="docs/assets/screenshot-browser.png" width="265" alt="RustyRelay Browser Listen WebAudio receiver running with zero app install"></td>
  </tr>
</table>

---

### Why RustyRelay?

| Feature | Details |
| --- | --- |
| **Pure-Rust Native UI** | Built with `eframe`/`egui` — ~**58 MB RAM** (**6× lighter** than WebView2/Electron), zero WebView2 runtime needed |
| **Browser Listen (No Install)** | Scan the built-in offline **QR code** to listen on any phone, tablet, or laptop browser — with **auto-reconnect** |
| **Simultaneous Mode** | **Browser Listen** and **native Android** run at the exact same time |
| **USB + Wi-Fi Discovery** | Multi-IP mDNS clearly separates **`· USB`** and **`· Wi-Fi`** connections; USB needs **zero internet** |
| **Phone → PC Wireless Mic** | Use your Android phone's microphone as a live wireless PC mic (UDP `59100`) |
| **Hidden System Tray Mode** | Click **Background** to hide completely off the taskbar (**0% GPU**); restore anytime from the hidden tray (`^`) |
| **Eco Idle Mode** | Automatically drops UI to **1 FPS** after **5 seconds** without interaction while audio keeps streaming |
| **Bandwidth Presets** | `Studio` (`48 kHz stereo · ~1.5 Mbps`), `Balanced` (`~768 kbps`), `Data Saver` (`~384 kbps`), `Ultra Saver` (`~256 kbps`) |
| **Updates &amp; Polish** | Silent startup update check with a **red dot** on **Settings**, **Start with Windows**, **Dark / Light / Soft Gray** themes, and `1.5s` glowing splash animation |

---

### How It Works

```mermaid
flowchart LR
    A["Windows Audio (WASAPI)"] --> B["rustyrelay-core (Rust)"]
    B --> C["UDP 59100 + TCP 59101"]
    B --> D["HTTP/WS Bridge :8080"]
    C --> E["Android App (Wi-Fi / USB)"]
    C --> F["Another PC"]
    D --> G["Any Browser (QR Code)"]
```

---

### Security

RustyRelay streams strictly on your **local private network** (no cloud servers, no accounts, no ads):
- **Cross-Site WebSocket Hijacking (CSWSH) protection** (`Origin` vs `Host` enforcement on `/ws`)
- **Security headers:** `CSP`, `X-Frame-Options: DENY`, `nosniff`, `Referrer-Policy`, `Permissions-Policy`, `CORP` / `COOP`
- **PIN protection:** `constant_time_eq` + `PinRateLimiter` (5 failed attempts → 30 s lockout) + `4096`-byte control line cap
- **AEAD encryption module:** Tested `ChaCha20-Poly1305` cipher (`SessionCipher` in `crates/rustyrelay-core/src/crypto.rs`)
- **20 / 20** Rust unit, loopback, and security tests passing

---

<p align="center">
  Made by <b>Sujal🌸</b><br>
  <sub>Clean-room implementation built strictly on open standards (WASAPI loopback, PCM16, UDP/TCP, mDNS, WebAudio, ChaCha20-Poly1305).</sub>
</p>
