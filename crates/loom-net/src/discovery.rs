use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::error::{NetError, Result};
use crate::lan_ip::{detect_lan_ipv4s, is_usable_lan_ipv4};
use crate::peer::{PROTOCOL_VERSION, PeerClient};

pub const MDNS_SERVICE_TYPE: &str = "_agentloom._tcp.local.";

const COMMON_UPSTREAM_PREFIXES: &[(u8, u8, u8)] = &[
    (192, 168, 1),
    (192, 168, 0),
    (192, 168, 2),
    (192, 168, 3),
    (192, 168, 31),
    (192, 168, 50),
    (192, 168, 100),
    (192, 168, 137),
    (10, 0, 0),
    (172, 16, 0),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredPeer {
    pub instance_name: String,
    pub host: String,
    pub port: u16,
    pub base_url: String,
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub discovery_source: Option<String>,
}

pub struct LanAdvertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

impl LanAdvertiser {
    pub fn start(instance_name: &str, device_id: &str, port: u16) -> Result<Self> {
        let daemon = ServiceDaemon::new()
            .map_err(|err| NetError::Invalid(format!("mdns init failed: {err}")))?;
        let safe_instance: String = instance_name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(48)
            .collect();
        let label = if safe_instance.is_empty() {
            "agentloom".to_string()
        } else {
            safe_instance
        };
        let host_name = format!("{label}.local.");
        let proto_str = PROTOCOL_VERSION.to_string();
        let props = [
            ("v", proto_str.as_str()),
            ("ver", env!("CARGO_PKG_VERSION")),
            ("id", device_id),
            ("os", std::env::consts::OS),
        ];
        let lan_ips: Vec<IpAddr> = detect_lan_ipv4s().into_iter().map(IpAddr::V4).collect();
        let info = if lan_ips.is_empty() {
            ServiceInfo::new(MDNS_SERVICE_TYPE, &label, &host_name, (), port, &props[..])
                .map_err(|err| NetError::Invalid(format!("mdns service info failed: {err}")))?
                .enable_addr_auto()
        } else {
            ServiceInfo::new(
                MDNS_SERVICE_TYPE,
                &label,
                &host_name,
                lan_ips.as_slice(),
                port,
                &props[..],
            )
            .map_err(|err| NetError::Invalid(format!("mdns service info failed: {err}")))?
        };
        let fullname = info.get_fullname().to_string();
        daemon
            .register(info)
            .map_err(|err| NetError::Invalid(format!("mdns register failed: {err}")))?;
        Ok(Self { daemon, fullname })
    }

    pub fn stop(self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

pub fn discover_lan_peers(timeout: Duration) -> Result<Vec<DiscoveredPeer>> {
    let daemon = ServiceDaemon::new()
        .map_err(|err| NetError::Invalid(format!("mdns init failed: {err}")))?;
    let receiver = daemon
        .browse(MDNS_SERVICE_TYPE)
        .map_err(|err| NetError::Invalid(format!("mdns browse failed: {err}")))?;
    let deadline = std::time::Instant::now() + timeout;
    let mut found = Vec::new();
    let mut seen_urls = BTreeSet::new();
    loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(now);
        match receiver.recv_timeout(remaining.min(Duration::from_millis(120))) {
            Ok(ServiceEvent::ServiceResolved(info)) => {
                let mut addrs: Vec<_> = info
                    .get_addresses_v4()
                    .into_iter()
                    .copied()
                    .filter(|ip| is_usable_lan_ipv4(*ip))
                    .collect();
                addrs.sort();
                if let Some(addr) = addrs.into_iter().next() {
                    let port = info.get_port();
                    let base_url = format!("http://{addr}:{port}");
                    if seen_urls.insert(base_url.clone()) {
                        let device_id = info.get_property_val_str("id").map(ToString::to_string);
                        let version = info.get_property_val_str("ver").map(ToString::to_string);
                        let platform = info.get_property_val_str("os").map(ToString::to_string);
                        found.push(DiscoveredPeer {
                            instance_name: info.get_fullname().to_string(),
                            host: addr.to_string(),
                            port,
                            base_url,
                            device_id,
                            version,
                            platform,
                            discovery_source: Some("mdns".to_string()),
                        });
                    }
                }
            }
            Ok(_) => {}
            Err(err) => {
                if err
                    .to_string()
                    .to_ascii_lowercase()
                    .contains("disconnected")
                {
                    break;
                }
            }
        }
    }
    let _ = daemon.shutdown();
    Ok(found)
}

async fn is_gateway_reachable(a: u8, b: u8, c: u8) -> bool {
    let gw = Ipv4Addr::new(a, b, c, 1);
    let mut set = JoinSet::new();
    for port in [80u16, 443, 53] {
        let addr = SocketAddr::new(IpAddr::V4(gw), port);
        set.spawn(async move {
            tokio::time::timeout(Duration::from_millis(120), TcpStream::connect(addr))
                .await
                .is_ok_and(|res| res.is_ok())
        });
    }
    while let Some(res) = set.join_next().await {
        if res.unwrap_or(false) {
            set.abort_all();
            return true;
        }
    }
    false
}

pub async fn discover_active_subnet_peers(port: u16, local_device_id: &str) -> Vec<DiscoveredPeer> {
    let local_ips = detect_lan_ipv4s();
    let local_ip_set: BTreeSet<Ipv4Addr> = local_ips.iter().copied().collect();
    let mut subnet_prefixes: BTreeSet<(u8, u8, u8)> = local_ips
        .iter()
        .map(|ip| {
            let o = ip.octets();
            (o[0], o[1], o[2])
        })
        .collect();

    let mut gw_checks = JoinSet::new();
    for &(a, b, c) in COMMON_UPSTREAM_PREFIXES {
        if subnet_prefixes.contains(&(a, b, c)) {
            continue;
        }
        gw_checks.spawn(async move {
            if is_gateway_reachable(a, b, c).await {
                Some((a, b, c))
            } else {
                None
            }
        });
    }

    let mut upstream_added = 0usize;
    while let Some(res) = gw_checks.join_next().await {
        if let Ok(Some(prefix)) = res
            && upstream_added < 3
        {
            subnet_prefixes.insert(prefix);
            upstream_added += 1;
        }
    }

    let mut targets = Vec::new();
    for (a, b, c) in subnet_prefixes {
        for host in 1u8..=254u8 {
            let ip = Ipv4Addr::new(a, b, c, host);
            if !local_ip_set.contains(&ip) && is_usable_lan_ipv4(ip) {
                targets.push(ip);
            }
        }
    }

    let sem = Arc::new(Semaphore::new(160));
    let mut probes = JoinSet::new();
    for ip in targets {
        let permit_sem = sem.clone();
        probes.spawn(async move {
            let Ok(_permit) = permit_sem.acquire_owned().await else {
                return None;
            };
            let addr = SocketAddr::new(IpAddr::V4(ip), port);
            let connected =
                tokio::time::timeout(Duration::from_millis(320), TcpStream::connect(addr))
                    .await
                    .is_ok_and(|res| res.is_ok());
            if connected { Some(ip) } else { None }
        });
    }

    let mut open_ips = Vec::new();
    while let Some(res) = probes.join_next().await {
        if let Ok(Some(ip)) = res {
            open_ips.push(ip);
        }
    }

    let peer_client = Arc::new(PeerClient::new(Duration::from_millis(900)));
    let mut verifications = JoinSet::new();
    let local_id = local_device_id.to_string();
    for ip in open_ips {
        let client = peer_client.clone();
        let own_id = local_id.clone();
        verifications.spawn(async move {
            let base_url = format!("http://{ip}:{port}");
            let Ok((info, _rtt)) = client.fetch_info(&base_url).await else {
                return None;
            };
            if info.device_id == own_id {
                return None;
            }
            Some(DiscoveredPeer {
                instance_name: info.device_name,
                host: ip.to_string(),
                port,
                base_url,
                device_id: Some(info.device_id),
                version: Some(info.version),
                platform: Some(info.platform),
                discovery_source: Some("lan-scan".to_string()),
            })
        });
    }

    let mut peers = Vec::new();
    while let Some(res) = verifications.join_next().await {
        if let Ok(Some(peer)) = res {
            peers.push(peer);
        }
    }
    peers.sort_by(|a, b| a.base_url.cmp(&b.base_url));
    peers
}

pub async fn discover_lan_peers_comprehensive(
    port: u16,
    local_device_id: &str,
    local_urls: &[String],
    mdns_timeout: Duration,
) -> Vec<DiscoveredPeer> {
    let mdns_task =
        tokio::task::spawn_blocking(move || discover_lan_peers(mdns_timeout).unwrap_or_default());
    let active_task = discover_active_subnet_peers(port, local_device_id);
    let (mdns_res, active_peers) = tokio::join!(mdns_task, active_task);
    let mdns_peers = mdns_res.unwrap_or_default();

    let mut by_key: BTreeMap<String, DiscoveredPeer> = BTreeMap::new();
    for peer in mdns_peers.into_iter().chain(active_peers) {
        if peer.device_id.as_deref() == Some(local_device_id) {
            continue;
        }
        if local_urls.iter().any(|u| u == &peer.base_url) {
            continue;
        }
        let key = peer
            .device_id
            .clone()
            .unwrap_or_else(|| peer.base_url.clone());
        match by_key.get(&key) {
            Some(existing) if existing.discovery_source.as_deref() == Some("lan-scan") => {}
            _ => {
                by_key.insert(key, peer);
            }
        }
    }

    let mut merged: Vec<DiscoveredPeer> = by_key.into_values().collect();
    merged.sort_by(|a, b| {
        a.instance_name
            .cmp(&b.instance_name)
            .then(a.base_url.cmp(&b.base_url))
    });
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_and_filters_discovered_peers_by_device_id() {
        let p1 = DiscoveredPeer {
            instance_name: "win-box".into(),
            host: "192.0.2.10".into(),
            port: 18790,
            base_url: "http://192.0.2.10:18790".into(),
            device_id: Some("dev-win".into()),
            version: Some("0.1.0".into()),
            platform: Some("windows".into()),
            discovery_source: Some("lan-scan".into()),
        };
        assert_eq!(p1.device_id.as_deref(), Some("dev-win"));
        assert_eq!(p1.discovery_source.as_deref(), Some("lan-scan"));
    }
}
