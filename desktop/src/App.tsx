import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import QRCode from "qrcode";
import logoUrl from "./assets/logo.png";
import {
  Check,
  Copy,
  Globe,
  Headphones,
  Mic,
  QrCode,
  Radio,
  RefreshCw,
  Settings as SettingsIcon,
  Square,
  Play,
  Volume2,
  VolumeX,
  Wifi,
} from "lucide-react";

type Tab = "send" | "receive" | "settings";
type Theme = "dark" | "light" | "soft";
type SourceMode = "loopback" | "mic";
type LatencyMode = "ultra-low" | "balanced" | "stable";
type AudioQualityMode = "studio" | "balanced" | "data-saver";

interface SystemInfo {
  hostname: string;
  lanIp: string;
  audioPort: number;
  controlPort: number;
  author: string;
  repoUrl: string;
  version: string;
}

interface AudioDeviceInfo {
  index: number;
  name: string;
  direction: "input" | "output";
  isDefault: boolean;
  defaultSampleRate: number;
  channels: number;
  supportsLoopback: boolean;
}

interface DiscoveredPeer {
  name: string;
  host: string;
  ip: string;
  audioPort: number;
  controlPort: number;
  role: "sender" | "receiver";
  pinRequired: boolean;
}

interface SessionStats {
  packetsSent: number;
  packetsReceived: number;
  bytesTransferred: number;
  packetsLost: number;
  lateDropped: number;
  underruns: number;
  lossPercent: number;
  peakDb: number;
  rmsDb: number;
  elapsedSecs: number;
}

interface SessionEvent {
  mode: string;
  running: boolean;
  webUrl: string | null;
  stats: SessionStats;
  error: string | null;
}

interface UpdateStatus {
  currentVersion: string;
  latestVersion: string | null;
  updateAvailable: boolean;
  downloadUrl: string | null;
  releaseUrl: string | null;
  message: string;
}

const EMPTY_STATS: SessionStats = {
  packetsSent: 0,
  packetsReceived: 0,
  bytesTransferred: 0,
  packetsLost: 0,
  lateDropped: 0,
  underruns: 0,
  lossPercent: 0,
  peakDb: -60,
  rmsDb: -60,
  elapsedSecs: 0,
};

function dbToPercent(db: number): number {
  return Math.max(0, Math.min(1, (db + 60) / 60));
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export default function App() {
  const [tab, setTab] = useState<Tab>("send");
  const [theme, setTheme] = useState<Theme>("dark");
  const [sysInfo, setSysInfo] = useState<SystemInfo>({
    hostname: "RustyRelay-PC",
    lanIp: "127.0.0.1",
    audioPort: 59100,
    controlPort: 59101,
    author: "Sujalx7",
    repoUrl: "https://github.com/Sujalx77",
    version: "0.1.0",
  });
  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [sourceMode, setSourceMode] = useState<SourceMode>("loopback");
  const [selectedDevice, setSelectedDevice] = useState<string>("");
  const [pin, setPin] = useState<string>("");
  const [enableWeb, setEnableWeb] = useState<boolean>(true);
  const [webOnly, setWebOnly] = useState<boolean>(false);
  const [webPort, setWebPort] = useState<string>("8080");
  const [quality, setQuality] = useState<AudioQualityMode>("studio");
  const [customName, setCustomName] = useState<string>(() => localStorage.getItem("rr_device_name") || "");
  const [copied, setCopied] = useState<boolean>(false);
  const [showQr, setShowQr] = useState<boolean>(false);
  const [qrDataUrl, setQrDataUrl] = useState<string | null>(null);

  const [connectAddr, setConnectAddr] = useState<string>("");
  const [latency, setLatency] = useState<LatencyMode>("balanced");
  const [peers, setPeers] = useState<DiscoveredPeer[]>([]);
  const [scanning, setScanning] = useState<boolean>(false);

  const [running, setRunning] = useState<boolean>(false);
  const [activeMode, setActiveMode] = useState<string>("send");
  const [activeWebUrl, setActiveWebUrl] = useState<string | null>(null);
  const [muted, setMuted] = useState<boolean>(false);
  const [stats, setStats] = useState<SessionStats>(EMPTY_STATS);
  const [error, setError] = useState<string | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState<boolean>(false);
  const [installingUpdate, setInstallingUpdate] = useState<boolean>(false);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [autostart, setAutostart] = useState<boolean>(false);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  useEffect(() => {
    invoke<SystemInfo>("get_system_info")
      .then(setSysInfo)
      .catch(() => {});
    invoke<AudioDeviceInfo[]>("get_audio_devices")
      .then(setDevices)
      .catch((e) => setError(String(e)));
    invoke<boolean>("get_autostart")
      .then(setAutostart)
      .catch(() => {});

    const unlisten = listen<SessionEvent>("session-update", (ev) => {
      const p = ev.payload;
      setRunning(p.running);
      setActiveMode(p.mode);
      setActiveWebUrl(p.webUrl);
      setStats(p.stats);
      if (p.error) setError(p.error);
    });

    return () => {
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }, []);

  const filteredDevices = useMemo(() => {
    if (tab === "receive") {
      return devices.filter((d) => d.direction === "output");
    }
    if (sourceMode === "mic") {
      return devices.filter((d) => d.direction === "input");
    }
    return devices.filter((d) => d.direction === "output");
  }, [devices, tab, sourceMode]);

  const previewWebUrl = `http://${sysInfo.lanIp}:${webPort || "8080"}/`;
  const displayedUrl = activeWebUrl || previewWebUrl;

  useEffect(() => {
    if (!showQr || !enableWeb) return;
    QRCode.toDataURL(displayedUrl, {
      width: 168,
      margin: 1,
      color: { dark: "#ecebe8", light: "#121214" },
    })
      .then(setQrDataUrl)
      .catch(() => setQrDataUrl(null));
  }, [showQr, enableWeb, displayedUrl]);

  const effectiveName = customName.trim() || sysInfo.hostname;

  async function handleStartSend() {
    setError(null);
    const parsedPort = Number.parseInt(webPort, 10);
    const safeWebPort = Number.isFinite(parsedPort) && parsedPort > 0 && parsedPort <= 65535 ? parsedPort : 8080;
    try {
      const url = await invoke<string | null>("start_sender", {
        args: {
          device: selectedDevice || null,
          useMicrophone: sourceMode === "mic",
          targetAddr: null,
          audioPort: sysInfo.audioPort,
          controlPort: sysInfo.controlPort,
          pin: pin || null,
          enableWeb,
          webPort: safeWebPort,
          webOnly: enableWeb && webOnly,
          advertiseMdns: true,
          deviceName: effectiveName,
          quality,
        },
      });
      setRunning(true);
      setActiveMode("send");
      setActiveWebUrl(url);
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleStartReceive(addrOverride?: string) {
    setError(null);
    const addr = (addrOverride ?? connectAddr).trim();
    if (addrOverride) setConnectAddr(addrOverride);
    try {
      await invoke("start_receiver", {
        args: {
          device: selectedDevice || null,
          connectAddr: addr,
          audioPort: sysInfo.audioPort,
          pin: pin || null,
          latency,
          deviceName: effectiveName,
        },
      });
      setRunning(true);
      setActiveMode("receive");
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleStop() {
    await invoke("stop_session").catch(() => {});
    setRunning(false);
    setActiveWebUrl(null);
  }

  async function handleMuteToggle() {
    const next = !muted;
    setMuted(next);
    await invoke("set_muted", { muted: next }).catch(() => {});
  }

  async function handleScanPeers() {
    setScanning(true);
    setError(null);
    try {
      const found = await invoke<DiscoveredPeer[]>("scan_lan_peers", { timeoutSecs: 2 });
      setPeers(found);
    } catch (e) {
      setError(String(e));
    } finally {
      setScanning(false);
    }
  }

  async function handleCopyUrl() {
    try {
      await navigator.clipboard.writeText(displayedUrl);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // Fallback if clipboard unavailable
    }
  }

  async function handleOpenUrl(url: string) {
    try {
      await invoke("open_url", { url });
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleCheckUpdate() {
    setCheckingUpdate(true);
    setUpdateError(null);
    try {
      const status = await invoke<UpdateStatus>("check_for_update");
      setUpdateStatus(status);
    } catch (e) {
      setUpdateError(String(e));
    } finally {
      setCheckingUpdate(false);
    }
  }

  async function handleToggleAutostart() {
    try {
      const next = await invoke<boolean>("set_autostart", { enabled: !autostart });
      setAutostart(next);
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleInstallUpdate() {
    if (!updateStatus?.downloadUrl) return;
    setInstallingUpdate(true);
    setUpdateError(null);
    try {
      await invoke("install_update", { downloadUrl: updateStatus.downloadUrl });
    } catch (e) {
      setUpdateError(String(e));
    } finally {
      setInstallingUpdate(false);
    }
  }

  const peakPct = dbToPercent(stats.peakDb);
  const rmsPct = dbToPercent(stats.rmsDb);
  const meterClass = stats.peakDb > -3 ? "clip" : stats.peakDb > -12 ? "warn" : "";

  return (
    <div className="app-shell">
      {/* Column 1: Slim Navigation Rail */}
      <aside className="nav-rail">
        <div className="brand">
          <img
            src={logoUrl}
            alt="RustyRelay logo"
            style={{ width: 28, height: 28, borderRadius: 7, display: "block", flexShrink: 0 }}
          />
          <span>RustyRelay</span>
        </div>

        <button className={`nav-btn ${tab === "send" ? "active" : ""}`} onClick={() => setTab("send")}>
          <Radio size={15} />
          Send
        </button>
        <button className={`nav-btn ${tab === "receive" ? "active" : ""}`} onClick={() => setTab("receive")}>
          <Headphones size={15} />
          Receive
        </button>
        <button className={`nav-btn ${tab === "settings" ? "active" : ""}`} onClick={() => setTab("settings")}>
          <SettingsIcon size={15} />
          Settings
        </button>

        <div className="nav-footer">
          <div>v{sysInfo.version}</div>
          <div>by {sysInfo.author}</div>
        </div>
      </aside>

      {/* Column 2: Main Workspace */}
      <main className="workspace">
        {error && <div className="error-banner">{error}</div>}

        {tab === "send" && (
          <>
            <div className="page-header">
              <div>
                <h1 className="page-title">Send</h1>
                <p className="page-sub">Stream this PC's audio to another device or any phone browser.</p>
              </div>
              <span className={`status-pill ${running && activeMode === "send" ? "live" : ""}`}>
                <span className="status-dot" />
                {running && activeMode === "send" ? "Streaming" : "Idle"}
              </span>
            </div>

            <section className="card">
              <div className="segmented">
                <button
                  className={`seg-btn ${sourceMode === "loopback" ? "active" : ""}`}
                  onClick={() => {
                    setSourceMode("loopback");
                    setSelectedDevice("");
                  }}
                >
                  <Volume2 size={13} style={{ verticalAlign: "-2px", marginRight: 6 }} />
                  PC Audio
                </button>
                <button
                  className={`seg-btn ${sourceMode === "mic" ? "active" : ""}`}
                  onClick={() => {
                    setSourceMode("mic");
                    setSelectedDevice("");
                  }}
                >
                  <Mic size={13} style={{ verticalAlign: "-2px", marginRight: 6 }} />
                  Mic Input
                </button>
              </div>

              <div className="row">
                <div className="field">
                  <label className="label">Audio quality / bandwidth</label>
                  <select
                    className="select"
                    value={quality}
                    onChange={(e) => setQuality(e.target.value as AudioQualityMode)}
                    disabled={running}
                  >
                    <option value="studio">Studio (48 kHz stereo · ~1.5 Mbps)</option>
                    <option value="balanced">Balanced (24 kHz stereo · ~768 kbps)</option>
                    <option value="data-saver">Data Saver (24 kHz mono · ~384 kbps)</option>
                  </select>
                </div>
                <div className="field">
                  <label className="label">Pairing PIN (optional)</label>
                  <input
                    className="input mono"
                    placeholder="Leave blank for open LAN"
                    value={pin}
                    onChange={(e) => setPin(e.target.value)}
                    disabled={running}
                  />
                </div>
                <div style={{ alignSelf: "flex-end" }}>
                  {running && activeMode === "send" ? (
                    <button className="btn btn-danger" onClick={handleStop}>
                      <Square size={14} /> Stop
                    </button>
                  ) : (
                    <button className="btn btn-primary" onClick={handleStartSend}>
                      <Play size={14} /> Start Streaming
                    </button>
                  )}
                </div>
              </div>
            </section>

            {/* Browser Listen Card — Zero App Download */}
            <section className="card">
              <div className="switch-row">
                <div>
                  <h2 className="card-title">
                    <Globe size={15} /> Browser Listen
                  </h2>
                  <p className="card-desc">Let any phone, tablet, or laptop listen in a browser — no app download needed.</p>
                </div>
                <button
                  className="toggle"
                  role="switch"
                  aria-checked={enableWeb}
                  aria-label="Toggle Browser Listen"
                  onClick={() => setEnableWeb((v) => !v)}
                  disabled={running}
                >
                  <span className="toggle-thumb" />
                </button>
              </div>

              {enableWeb && (
                <>
                  <div className="row" style={{ marginTop: 12 }}>
                    <div className="field" style={{ maxWidth: 120 }}>
                      <label className="label">HTTP Port</label>
                      <input
                        className="input mono"
                        value={webPort}
                        onChange={(e) => setWebPort(e.target.value)}
                        disabled={running}
                      />
                    </div>
                    <div className="field">
                      <label className="label">Mode</label>
                      <select
                        className="select"
                        value={webOnly ? "web-only" : "both"}
                        onChange={(e) => setWebOnly(e.target.value === "web-only")}
                        disabled={running}
                      >
                        <option value="web-only">Browser Listen only (instant start)</option>
                        <option value="both">Browser Listen + Native PC receiver</option>
                      </select>
                    </div>
                  </div>

                  <div className="url-box">
                    <span className="url-text mono">{displayedUrl}</span>
                    <div className="row" style={{ gap: 6, flexWrap: "nowrap" }}>
                      <button
                        className="btn"
                        style={{ height: 28, padding: "0 10px", fontSize: 12 }}
                        onClick={() => setShowQr((v) => !v)}
                        title="Show QR code to scan with your phone"
                      >
                        <QrCode size={13} />
                        {showQr ? "Hide QR" : "QR"}
                      </button>
                      <button className="btn" style={{ height: 28, padding: "0 10px", fontSize: 12 }} onClick={handleCopyUrl}>
                        {copied ? <Check size={13} /> : <Copy size={13} />}
                        {copied ? "Copied" : "Copy"}
                      </button>
                    </div>
                  </div>
                  {showQr && qrDataUrl && (
                    <div
                      style={{
                        marginTop: 12,
                        display: "flex",
                        alignItems: "center",
                        gap: 14,
                        padding: 12,
                        borderRadius: 8,
                        background: "var(--rr-bg)",
                        border: "1px solid var(--rr-line)",
                      }}
                    >
                      <img
                        src={qrDataUrl}
                        alt="Browser Listen QR Code"
                        style={{ width: 112, height: 112, borderRadius: 6, display: "block" }}
                      />
                      <div>
                        <div style={{ fontWeight: 600, fontSize: 13 }}>Scan with your phone camera</div>
                        <div className="card-desc" style={{ marginTop: 4 }}>
                          Opens <span className="mono">{displayedUrl}</span> directly in your phone browser on the same Wi-Fi — no app download needed.
                        </div>
                      </div>
                    </div>
                  )}
                </>
              )}
            </section>

            {/* Signal Monitor */}
            <section className="card">
              <div className="card-head">
                <div>
                  <h2 className="card-title">Signal Monitor</h2>
                  <p className="card-desc">
                    {running && activeMode === "send"
                      ? `${stats.packetsSent} packets · ${formatBytes(stats.bytesTransferred)}`
                      : "Start streaming to view live peak and RMS levels."}
                  </p>
                </div>
                <button className="btn" onClick={handleMuteToggle} aria-label="Mute or unmute">
                  {muted ? <VolumeX size={14} /> : <Volume2 size={14} />}
                  {muted ? "Muted" : "Mute"}
                </button>
              </div>
              <div className="meter-wrap">
                <div className="meter-row">
                  <span>PK</span>
                  <div className="meter-track">
                    <div className={`meter-fill ${meterClass}`} style={{ transform: `scaleX(${peakPct})` }} />
                  </div>
                  <span className="mono tabular" style={{ textAlign: "right" }}>
                    {stats.peakDb.toFixed(0)} dB
                  </span>
                </div>
                <div className="meter-row">
                  <span>RMS</span>
                  <div className="meter-track">
                    <div className={`meter-fill ${meterClass}`} style={{ transform: `scaleX(${rmsPct})` }} />
                  </div>
                  <span className="mono tabular" style={{ textAlign: "right" }}>
                    {stats.rmsDb.toFixed(0)} dB
                  </span>
                </div>
              </div>
            </section>
          </>
        )}

        {tab === "receive" && (
          <>
            <div className="page-header">
              <div>
                <h1 className="page-title">Receive</h1>
                <p className="page-sub">Connect to another RustyRelay PC on your local network.</p>
              </div>
              <span className={`status-pill ${running && activeMode === "receive" ? "live" : ""}`}>
                <span className="status-dot" />
                {running && activeMode === "receive" ? "Connected" : "Idle"}
              </span>
            </div>

            <section className="card">
              <div className="row">
                <div className="field">
                  <label className="label">Sender address (IP:59101)</label>
                  <input
                    className="input mono"
                    placeholder="192.168.1.4:59101"
                    value={connectAddr}
                    onChange={(e) => setConnectAddr(e.target.value)}
                    disabled={running}
                  />
                </div>
                <div className="field" style={{ maxWidth: 130 }}>
                  <label className="label">PIN (optional)</label>
                  <input
                    className="input mono"
                    placeholder="482910"
                    value={pin}
                    onChange={(e) => setPin(e.target.value)}
                    disabled={running}
                  />
                </div>
              </div>

              <div className="row" style={{ marginTop: 12 }}>
                <div className="field">
                  <label className="label">Latency preset (Balanced recommended on Wi-Fi)</label>
                  <select
                    className="select"
                    value={latency}
                    onChange={(e) => setLatency(e.target.value as LatencyMode)}
                    disabled={running}
                  >
                    <option value="ultra-low">Ultra Low (10 ms — best for Ethernet/USB)</option>
                    <option value="balanced">Balanced (25 ms — recommended for Wi-Fi)</option>
                    <option value="stable">Stable (60 ms — smoothest on busy Wi-Fi)</option>
                  </select>
                </div>
                <div style={{ alignSelf: "flex-end" }}>
                  {running && activeMode === "receive" ? (
                    <button className="btn btn-danger" onClick={handleStop}>
                      <Square size={14} /> Disconnect
                    </button>
                  ) : (
                    <button className="btn btn-primary" onClick={() => handleStartReceive()}>
                      <Play size={14} /> Connect
                    </button>
                  )}
                </div>
              </div>
            </section>

            <section className="card">
              <div className="card-head">
                <div>
                  <h2 className="card-title">
                    <Wifi size={15} /> LAN Peers (mDNS)
                  </h2>
                  <p className="card-desc">Automatically discovered RustyRelay senders on your Wi-Fi.</p>
                </div>
                <button className="btn" onClick={handleScanPeers} disabled={scanning}>
                  <RefreshCw size={13} />
                  {scanning ? "Scanning..." : "Scan"}
                </button>
              </div>

              {peers.length === 0 ? (
                <p className="card-desc">No senders found yet. Click Scan or enter the sender IP above.</p>
              ) : (
                <div className="peer-list">
                  {peers.map((peer) => {
                    const addr = `${peer.ip}:${peer.controlPort}`;
                    return (
                      <div key={`${peer.name}-${addr}`} className="peer-item">
                        <div>
                          <div style={{ fontWeight: 600 }}>{peer.name}</div>
                          <div className="mono" style={{ fontSize: 11, color: "var(--rr-text-muted)" }}>
                            {addr} {peer.pinRequired ? "· PIN required" : ""}
                          </div>
                        </div>
                        <button className="btn" onClick={() => handleStartReceive(addr)} disabled={running}>
                          Connect
                        </button>
                      </div>
                    );
                  })}
                </div>
              )}
            </section>
          </>
        )}

        {tab === "settings" && (
          <>
            <div className="page-header">
              <div>
                <h1 className="page-title">Settings</h1>
                <p className="page-sub">Appearance, ports, and app info.</p>
              </div>
            </div>

            <section className="card">
              <div className="card-head">
                <div>
                  <h2 className="card-title">Device Name</h2>
                  <p className="card-desc">Shown on phones and other PCs during LAN discovery.</p>
                </div>
              </div>
              <input
                className="input"
                placeholder={sysInfo.hostname}
                value={customName}
                onChange={(e) => {
                  const val = e.target.value;
                  setCustomName(val);
                  localStorage.setItem("rr_device_name", val);
                }}
              />
            </section>

            <section className="card">
              <div className="card-head">
                <div>
                  <h2 className="card-title">Theme</h2>
                  <p className="card-desc">60/30/10 studio neutral palette with warm Rust accent.</p>
                </div>
              </div>
              <div className="row">
                {(["dark", "light", "soft"] as Theme[]).map((t) => (
                  <button
                    key={t}
                    className={`btn ${theme === t ? "btn-primary" : ""}`}
                    onClick={() => setTheme(t)}
                  >
                    {t === "dark" ? "Dark" : t === "light" ? "Light" : "Soft Gray"}
                  </button>
                ))}
              </div>
            </section>

            <section className="card">
              <div className="switch-row">
                <div>
                  <h2 className="card-title">Start with Windows</h2>
                  <p className="card-desc">Automatically launch RustyRelay when you sign in to your PC.</p>
                </div>
                <button
                  className="toggle"
                  role="switch"
                  aria-checked={autostart}
                  aria-label="Toggle Start with Windows"
                  onClick={handleToggleAutostart}
                >
                  <span className="toggle-thumb" />
                </button>
              </div>
            </section>

            <section className="card">
              <h2 className="card-title">Network Ports</h2>
              <p className="card-desc" style={{ marginTop: 6 }}>
                Audio UDP: <span className="mono">{sysInfo.audioPort}</span> · Control TCP:{" "}
                <span className="mono">{sysInfo.controlPort}</span> · Browser Listen:{" "}
                <span className="mono">{webPort || "8080"}</span>
              </p>
              <p className="card-desc" style={{ marginTop: 8 }}>
                RustyRelay runs strictly on your local private network (no cloud relay).
                Browser Listen enforces same-origin WebSocket protection and security headers.
              </p>
            </section>

            <section className="card">
              <div className="card-head">
                <div>
                  <h2 className="card-title">Updates</h2>
                  <p className="card-desc">Current version: v{sysInfo.version}</p>
                </div>
                <button className="btn" onClick={handleCheckUpdate} disabled={checkingUpdate}>
                  <RefreshCw size={13} />
                  {checkingUpdate ? "Checking..." : "Check now"}
                </button>
              </div>
              {updateStatus && (
                <div className="row" style={{ justifyContent: "space-between", marginTop: 6 }}>
                  <span className="card-desc" style={{ color: updateStatus.updateAvailable ? "var(--rr-live)" : "var(--rr-text-muted)" }}>
                    {updateStatus.message}
                  </span>
                  <div className="row">
                    {updateStatus.updateAvailable && updateStatus.downloadUrl && (
                      <button className="btn btn-primary" onClick={handleInstallUpdate} disabled={installingUpdate}>
                        {installingUpdate ? "Downloading..." : "Update now"}
                      </button>
                    )}
                    {updateStatus.releaseUrl && (
                      <button className="btn" onClick={() => handleOpenUrl(updateStatus.releaseUrl!)}>
                        Release page
                      </button>
                    )}
                  </div>
                </div>
              )}
              {updateError && (
                <div className="error-banner" style={{ marginTop: 10 }}>
                  {updateError}
                </div>
              )}
            </section>

            <section className="card">
              <h2 className="card-title">About RustyRelay</h2>
              <p className="card-desc" style={{ marginTop: 6 }}>
                Version {sysInfo.version} · Clean-room Rust audio streaming utility by{" "}
                <strong>{sysInfo.author}</strong>
              </p>
              <button
                type="button"
                className="mono"
                onClick={() => handleOpenUrl(sysInfo.repoUrl)}
                style={{
                  marginTop: 6,
                  padding: 0,
                  border: "none",
                  background: "transparent",
                  fontSize: 12,
                  color: "var(--rr-accent)",
                  cursor: "pointer",
                  textDecoration: "underline",
                  textUnderlineOffset: 3,
                }}
              >
                {sysInfo.repoUrl}
              </button>
            </section>
          </>
        )}
      </main>

      {/* Column 3: Right Inspector Rail */}
      <aside className="inspector">
        <div className="insp-card">
          <div className="insp-label">This PC</div>
          <div style={{ fontWeight: 600 }}>{effectiveName}</div>
          <div className="mono" style={{ fontSize: 12, color: "var(--rr-text-muted)", marginTop: 2 }}>
            {sysInfo.lanIp}
          </div>
        </div>

        <div className="insp-card">
          <div className="insp-label">Audio device</div>
          <select
            className="select"
            value={selectedDevice}
            onChange={(e) => setSelectedDevice(e.target.value)}
            disabled={running}
          >
            <option value="">System default</option>
            {filteredDevices.map((d) => (
              <option key={`${d.direction}-${d.index}-${d.name}`} value={d.name}>
                {d.name}
              </option>
            ))}
          </select>
        </div>

        <div className="insp-card">
          <div className="insp-label">Stats</div>
          <div className="stat-grid">
            <div>
              <div className="stat-val tabular">{stats.peakDb.toFixed(0)} dB</div>
              <div className="stat-name">Peak level</div>
            </div>
            <div>
              <div className="stat-val tabular">{stats.lossPercent.toFixed(1)}%</div>
              <div className="stat-name">Packet loss</div>
            </div>
            <div>
              <div className="stat-val tabular">
                {activeMode === "send" ? stats.packetsSent : stats.packetsReceived}
              </div>
              <div className="stat-name">Packets</div>
            </div>
            <div>
              <div className="stat-val tabular">{stats.elapsedSecs.toFixed(0)}s</div>
              <div className="stat-name">Elapsed</div>
            </div>
          </div>
        </div>
      </aside>
    </div>
  );
}
