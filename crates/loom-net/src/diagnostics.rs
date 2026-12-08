use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::lan_ip::{detect_physical_lan_interfaces, is_cgnat_overlay_v4};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticStep {
    pub step: u8,
    pub layer_name: String,
    pub status: String,
    pub detail: String,
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticReport {
    pub target: String,
    pub evaluated_at: DateTime<Utc>,
    pub steps: Vec<DiagnosticStep>,
}

pub fn is_fakeip_v4(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            octets[0] == 198 && (octets[1] == 18 || octets[1] == 19)
        }
        IpAddr::V6(_) => false,
    }
}

fn parse_or_resolve_target(host_port: &str) -> (Option<SocketAddr>, bool) {
    if let Ok(addr) = host_port.parse::<SocketAddr>() {
        return (Some(addr), false);
    }
    let with_default_port = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:18790")
    };
    if let Ok(addr) = with_default_port.parse::<SocketAddr>() {
        return (Some(addr), false);
    }
    if let Ok(mut resolved) = with_default_port.to_socket_addrs()
        && let Some(addr) = resolved.next()
    {
        return (Some(addr), true);
    }
    (None, true)
}

pub fn diagnose_peer(target_url_or_addr: &str) -> DiagnosticReport {
    let trimmed = target_url_or_addr.trim();
    let host_port = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed)
        .split('/')
        .next()
        .unwrap_or(trimmed);

    let mut steps = Vec::new();
    let (resolved, used_dns) = parse_or_resolve_target(host_port);

    match resolved {
        Some(addr) => {
            let fake = is_fakeip_v4(addr.ip());
            let overlay = match addr.ip() {
                IpAddr::V4(v4) => is_cgnat_overlay_v4(v4),
                IpAddr::V6(_) => false,
            };
            let detail = if fake {
                format!(
                    "Address {} falls inside 198.18.0.0/15 FakeIP range",
                    addr.ip()
                )
            } else if overlay {
                format!(
                    "Mesh VPN / overlay address {} (e.g. Tailscale/CGNAT)",
                    addr.ip()
                )
            } else if used_dns {
                format!("Resolved '{}' -> {}", host_port, addr)
            } else {
                format!("Direct numeric LAN address {}", addr.ip())
            };
            steps.push(DiagnosticStep {
                step: 1,
                layer_name: "Address & FakeIP Check".into(),
                status: if fake { "blocked" } else { "ok" }.into(),
                detail,
                suggestion: if fake {
                    Some(
                        "Add your LAN host to Clash/Mihomo fake-ip-filter or connect with the peer's direct LAN IPv4."
                            .into(),
                    )
                } else {
                    None
                },
            });

            let started = Instant::now();
            match TcpStream::connect_timeout(&addr, Duration::from_millis(850)) {
                Ok(_) => {
                    let rtt = started.elapsed().as_millis();
                    steps.push(DiagnosticStep {
                        step: 2,
                        layer_name: "TCP Reachability".into(),
                        status: "ok".into(),
                        detail: format!("Connected to {addr} in {rtt} ms"),
                        suggestion: None,
                    });
                }
                Err(err) => {
                    let cross_subnet = match addr.ip() {
                        IpAddr::V4(v4) if v4.is_private() => {
                            let local_ifaces = detect_physical_lan_interfaces();
                            !local_ifaces.is_empty()
                                && local_ifaces.iter().all(|iface| {
                                    let a = iface.ip.octets();
                                    let b = v4.octets();
                                    a[0] != b[0] || a[1] != b[1] || a[2] != b[2]
                                })
                        }
                        _ => false,
                    };
                    let suggestion = if cross_subnet {
                        "Target is in a different private subnet (common with a secondary router NAT). Initiate the connection FROM the other device to this device's Local Address (one-way connection carries full bidirectional sync), or set the secondary router to AP/Bridge mode."
                    } else {
                        "Check that AgentLoom is running and firewall allows TCP 18790 on LAN. On public/campus Wi-Fi with AP client isolation, use a personal hotspot or Tailscale/ZeroTier overlay address."
                    };
                    steps.push(DiagnosticStep {
                        step: 2,
                        layer_name: "TCP Reachability".into(),
                        status: "blocked".into(),
                        detail: format!("Failed to reach {addr}: {err}"),
                        suggestion: Some(suggestion.into()),
                    });
                }
            }
        }
        None => {
            steps.push(DiagnosticStep {
                step: 1,
                layer_name: "Address & DNS Resolution".into(),
                status: "blocked".into(),
                detail: format!("Could not parse or resolve '{host_port}'"),
                suggestion: Some(
                    "Copy the peer's Local Address (IP:18790) directly from its Devices page, or verify mDNS/DNS."
                        .into(),
                ),
            });
        }
    }

    DiagnosticReport {
        target: trimmed.to_string(),
        evaluated_at: Utc::now(),
        steps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn detects_fakeip_overlay_and_probes_local_listener() {
        assert!(is_fakeip_v4(IpAddr::V4(Ipv4Addr::new(198, 18, 0, 5))));
        assert!(!is_fakeip_v4(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10))));

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let report = diagnose_peer(&format!("http://{addr}"));
        assert_eq!(report.steps[0].status, "ok");
        assert_eq!(report.steps[1].status, "ok");

        let fake_report = diagnose_peer("http://198.18.0.5:18790");
        assert_eq!(fake_report.steps[0].status, "blocked");
    }
}
