# Windows Firewall & Local Network Guide

RustyRelay streams audio strictly over your **local private network** (no cloud servers, no public internet relay).

## Ports Used

| Protocol | Port | Purpose |
| --- | --- | --- |
| **UDP** | `59100` | Low-latency audio stream packets (`RR` header + PCM16/Opus payload) |
| **TCP** | `59101` | Control handshake (`Hello`, `Pair`, optional PIN check, stats ping) |
| **UDP** | `5353` | Standard mDNS multicast (`_rustyrelay._udp.local.`) for automatic discovery |
| **TCP** | `8080` *(optional)* | Browser WebAudio test bridge (`rustyrelay serve-web --port 8080`) |

## First-Run Firewall Prompt

When you run `rustyrelay.exe` the first time, Windows Defender Firewall may ask for network access:
- ✅ Check **Private networks** (home / office Wi-Fi or Ethernet).
- ⬜ Leave **Public networks** unchecked unless you explicitly understand the network.

If discovery finds no peers or a phone browser cannot open `http://<PC-IP>:8080/`, verify:
1. Both devices are on the **same Wi-Fi / LAN subnet** (guest Wi-Fi often enables AP/client isolation).
2. Your Windows network profile is set to **Private** (Settings → Network & internet → Wi-Fi/Ethernet → Network profile type).
3. You can always bypass mDNS by connecting directly with:
   - `rustyrelay receive --connect <SENDER-IP>:59101`
   - or `rustyrelay send --to <RECEIVER-IP>:59100`
