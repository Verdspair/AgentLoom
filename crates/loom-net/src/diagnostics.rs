use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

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
    let parsed: Option<SocketAddr> = host_port.parse().ok();

    match parsed {
        Some(addr) => {
            let fake = is_fakeip_v4(addr.ip());
            steps.push(DiagnosticStep {
                step: 1,
                layer_name: "Address & FakeIP Check".into(),
                status: if fake { "blocked" } else { "ok" }.into(),
                detail: if fake {
                    format!(
                        "Address {} falls inside 198.18.0.0/16 FakeIP range",
                        addr.ip()
                    )
                } else {
                    format!("Direct numeric LAN address {}", addr.ip())
                },
                suggestion: if fake {
                    Some(
                        "Add your LAN host to Mihomo/Clash fake-ip-filter or use direct LAN IPv4."
                            .into(),
                    )
                } else {
                    None
                },
            });

            let started = Instant::now();
            match TcpStream::connect_timeout(&addr, Duration::from_millis(800)) {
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
                    steps.push(DiagnosticStep {
                        step: 2,
                        layer_name: "TCP Reachability".into(),
                        status: "blocked".into(),
                        detail: format!("Failed to reach {addr}: {err}"),
                        suggestion: Some(
                            "Verify loom daemon is running on the target machine and firewall permits the port on Private LAN."
                                .into(),
                        ),
                    });
                }
            }
        }
        None => {
            let fallback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 18790);
            steps.push(DiagnosticStep {
                step: 1,
                layer_name: "Address & FakeIP Check".into(),
                status: "warning".into(),
                detail: format!(
                    "Target '{host_port}' is not an IP:port; cross-subnet homes should prefer direct IP:port such as {fallback}"
                ),
                suggestion: Some("Enter the peer's IPv4 address and port directly.".into()),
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

    #[test]
    fn detects_fakeip_and_probes_local_listener() {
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
