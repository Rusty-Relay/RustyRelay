use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use rustyrelay_proto::{DeviceRole, PROTOCOL_VERSION};
use serde::{Deserialize, Serialize};

use crate::error::RelayError;

pub const SERVICE_TYPE: &str = "_rustyrelay._udp.local.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredPeer {
    pub name: String,
    pub host: String,
    pub ip: IpAddr,
    pub audio_port: u16,
    pub control_port: u16,
    pub role: DeviceRole,
    pub pin_required: bool,
}

pub struct AdvertiseConfig<'a> {
    pub instance_name: &'a str,
    pub role: DeviceRole,
    pub audio_port: u16,
    pub control_port: u16,
    pub pin_required: bool,
}

/// Best-effort lookup of the machine's preferred LAN IPv4 address (sends no packets).
pub fn local_ipv4_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:53").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

/// Classifies an IPv4 address as USB tether vs Wi-Fi/LAN for clear UI labels.
pub fn classify_ipv4_label(ip: Ipv4Addr) -> &'static str {
    let octets = ip.octets();
    // Android USB tethering (RNDIS) commonly uses 192.168.42.x, 192.168.137.x, or 10.x.x.x
    if (octets[0] == 192 && octets[1] == 168 && octets[2] == 42)
        || (octets[0] == 192 && octets[1] == 168 && octets[2] == 137)
        || octets[0] == 10
    {
        "USB"
    } else {
        "Wi-Fi"
    }
}

/// Lists all active non-loopback IPv4 addresses tagged with "USB" or "Wi-Fi".
pub fn list_local_ipv4s() -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if let IpAddr::V4(ip) = iface.ip() {
                if ip.is_loopback() || ip.is_link_local() {
                    continue;
                }
                let name_lower = iface.name.to_ascii_lowercase();
                let tag = if name_lower.contains("rndis")
                    || name_lower.contains("usb")
                    || name_lower.contains("tether")
                    || name_lower.contains("ncm")
                {
                    "USB"
                } else {
                    classify_ipv4_label(ip)
                };
                out.push((tag.to_owned(), ip.to_string()));
            }
        }
    }
    if out.is_empty() {
        if let Some(ip) = local_ipv4_address() {
            out.push((classify_ipv4_label(ip).to_owned(), ip.to_string()));
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    out.dedup();
    out
}

fn sanitize_instance_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == ' ')
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "RustyRelay-PC".to_owned()
    } else {
        trimmed.chars().take(48).collect()
    }
}

pub struct ServiceAdvertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

impl ServiceAdvertiser {
    pub fn start(cfg: AdvertiseConfig<'_>) -> Result<Self, RelayError> {
        let daemon = ServiceDaemon::new()
            .map_err(|e| RelayError::Audio(format!("mDNS daemon error: {e}")))?;

        let instance = sanitize_instance_name(cfg.instance_name);
        let host_label = instance.to_ascii_lowercase().replace(' ', "-");
        let host_name = format!("{host_label}.local.");
        let ip_list: Vec<IpAddr> = list_local_ipv4s()
            .into_iter()
            .filter_map(|(_, s)| s.parse::<IpAddr>().ok())
            .collect();
        let addrs: Vec<IpAddr> = if ip_list.is_empty() {
            vec![local_ipv4_address()
                .map(IpAddr::V4)
                .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))]
        } else {
            ip_list
        };

        let role_str = match cfg.role {
            DeviceRole::Sender => "sender",
            DeviceRole::Receiver => "receiver",
        };
        let pin_str = if cfg.pin_required { "1" } else { "0" };
        let ctrl_str = cfg.control_port.to_string();
        let ver_str = PROTOCOL_VERSION.to_string();

        let props = [
            ("role", role_str),
            ("ctrl", ctrl_str.as_str()),
            ("pin", pin_str),
            ("ver", ver_str.as_str()),
        ];

        let info = ServiceInfo::new(
            SERVICE_TYPE,
            &instance,
            &host_name,
            addrs.as_slice(),
            cfg.audio_port,
            &props[..],
        )
        .map_err(|e| RelayError::InvalidConfig(format!("invalid mDNS service info: {e}")))?;

        let fullname = info.get_fullname().to_owned();
        daemon
            .register(info)
            .map_err(|e| RelayError::Io(std::io::Error::other(format!("mDNS register failed: {e}"))))?;

        Ok(Self { daemon, fullname })
    }

    pub fn fullname(&self) -> &str {
        &self.fullname
    }
}

impl Drop for ServiceAdvertiser {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

fn parse_role(value: Option<&str>) -> DeviceRole {
    match value {
        Some("receiver") => DeviceRole::Receiver,
        _ => DeviceRole::Sender,
    }
}

/// Discovers RustyRelay peers on the local network via mDNS.
pub fn discover_peers(timeout: Duration) -> Result<Vec<DiscoveredPeer>, RelayError> {
    let daemon = ServiceDaemon::new()
        .map_err(|e| RelayError::Io(std::io::Error::other(format!("mDNS daemon error: {e}"))))?;
    let receiver = daemon
        .browse(SERVICE_TYPE)
        .map_err(|e| RelayError::Io(std::io::Error::other(format!("mDNS browse failed: {e}"))))?;

    let deadline = Instant::now() + timeout;
    let mut peers: BTreeMap<String, DiscoveredPeer> = BTreeMap::new();

    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let wait = remaining.min(Duration::from_millis(150));
        match receiver.recv_timeout(wait) {
            Ok(ServiceEvent::ServiceResolved(info)) => {
                let ip = info
                    .get_addresses()
                    .iter()
                    .find(|addr| addr.is_ipv4())
                    .or_else(|| info.get_addresses().iter().next())
                    .copied();
                let Some(ip) = ip else {
                    continue;
                };
                let props = info.get_properties();
                let role = parse_role(props.get_property_val_str("role"));
                let control_port = props
                    .get_property_val_str("ctrl")
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(rustyrelay_proto::DEFAULT_CONTROL_PORT);
                let pin_required = props
                    .get_property_val_str("pin")
                    .is_some_and(|s| s == "1" || s.eq_ignore_ascii_case("true"));
                let raw_name = info.get_fullname();
                let display_name = raw_name
                    .strip_suffix(&format!(".{SERVICE_TYPE}"))
                    .unwrap_or(raw_name)
                    .to_owned();

                peers.insert(
                    raw_name.to_owned(),
                    DiscoveredPeer {
                        name: display_name,
                        host: info.get_hostname().trim_end_matches('.').to_owned(),
                        ip,
                        audio_port: info.get_port(),
                        control_port,
                        role,
                        pin_required,
                    },
                );
            }
            Ok(ServiceEvent::ServiceRemoved(_, fullname)) => {
                peers.remove(&fullname);
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }

    let _ = daemon.stop_browse(SERVICE_TYPE);
    let _ = daemon.shutdown();
    Ok(peers.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_instance_name_safely() {
        assert_eq!(sanitize_instance_name("My Studio PC!"), "My Studio PC");
        assert_eq!(sanitize_instance_name("   "), "RustyRelay-PC");
    }

    #[test]
    fn parses_roles_with_sender_default() {
        assert_eq!(parse_role(Some("receiver")), DeviceRole::Receiver);
        assert_eq!(parse_role(Some("sender")), DeviceRole::Sender);
        assert_eq!(parse_role(None), DeviceRole::Sender);
    }
}
