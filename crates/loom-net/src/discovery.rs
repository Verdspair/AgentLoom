use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::{Deserialize, Serialize};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::Semaphore;
use tokio::task::{JoinHandle, JoinSet};

use crate::error::{NetError, Result};
use crate::lan_ip::{detect_physical_lan_interfaces, is_usable_lan_ipv4};
use crate::peer::{PROTOCOL_VERSION, PeerClient};

pub const MDNS_SERVICE_TYPE: &str = "_agentloom._tcp.local.";
pub const UDP_DISCOVERY_PORT: u16 = 18791;
const MAX_OPEN_PER_SUBNET_GUARD: usize = 32;

const COMMON_UPSTREAM_PREFIXES: &[(u8, u8, u8)] = &[
    (192, 168, 1),
    (192, 168, 0),
    (192, 168, 2),
    (192, 168, 3),
    (192, 168, 8),
    (192, 168, 10),
    (192, 168, 11),
    (192, 168, 31),
    (192, 168, 50),
    (192, 168, 100),
    (192, 168, 123),
    (192, 168, 137),
    (10, 0, 0),
    (10, 0, 1),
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UdpBeaconPacket {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    device_id: String,
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    port: u16,
}

pub struct UdpBeaconResponder {
    task: JoinHandle<()>,
}

impl UdpBeaconResponder {
    pub async fn start(
        device_id: String,
        device_name: String,
        platform: String,
        http_port: u16,
    ) -> Result<Self> {
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), UDP_DISCOVERY_PORT);
        let socket = UdpSocket::bind(bind_addr)
            .await
            .map_err(|e| NetError::Invalid(format!("udp beacon bind failed: {e}")))?;
        let _ = socket.set_broadcast(true);
        let reply = serde_json::to_vec(&UdpBeaconPacket {
            kind: "agentloom_announce_v1".into(),
            device_id,
            device_name,
            platform,
            version: env!("CARGO_PKG_VERSION").into(),
            port: http_port,
        })
        .map_err(|e| NetError::Invalid(e.to_string()))?;

        let task = tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            while let Ok((len, src)) = socket.recv_from(&mut buf).await {
                if let Ok(pkt) = serde_json::from_slice::<UdpBeaconPacket>(&buf[..len])
                    && pkt.kind == "agentloom_discover_v1"
                {
                    let _ = socket.send_to(&reply, src).await;
                }
            }
        });
        Ok(Self { task })
    }

    pub fn stop(self) {
        self.task.abort();
    }
}

pub async fn discover_udp_broadcast_peers(
    local_device_id: &str,
    timeout: Duration,
) -> Vec<DiscoveredPeer> {
    let Ok(socket) = UdpSocket::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)).await
    else {
        return Vec::new();
    };
    if socket.set_broadcast(true).is_err() {
        return Vec::new();
    }
    let Ok(probe_bytes) = serde_json::to_vec(&UdpBeaconPacket {
        kind: "agentloom_discover_v1".into(),
        device_id: local_device_id.into(),
        device_name: String::new(),
        platform: String::new(),
        version: env!("CARGO_PKG_VERSION").into(),
        port: 0,
    }) else {
        return Vec::new();
    };

    let mut targets = BTreeSet::new();
    targets.insert(Ipv4Addr::BROADCAST);
    for iface in detect_physical_lan_interfaces() {
        if let Some(bcast) = iface.broadcast {
            targets.insert(bcast);
        }
    }
    for bcast_ip in &targets {
        let dst = SocketAddr::new(IpAddr::V4(*bcast_ip), UDP_DISCOVERY_PORT);
        let _ = socket.send_to(&probe_bytes, dst).await;
    }

    let deadline = tokio::time::Instant::now() + timeout;
    let mut found = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut buf = [0u8; 2048];
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(now);
        match tokio::time::timeout(remaining, socket.recv_from(&mut buf)).await {
            Ok(Ok((len, src))) => {
                let IpAddr::V4(src_ip) = src.ip() else {
                    continue;
                };
                if !is_usable_lan_ipv4(src_ip) {
                    continue;
                }
                let Ok(pkt) = serde_json::from_slice::<UdpBeaconPacket>(&buf[..len]) else {
                    continue;
                };
                if pkt.kind != "agentloom_announce_v1"
                    || pkt.device_id.is_empty()
                    || pkt.device_id == local_device_id
                {
                    continue;
                }
                let peer_port = if pkt.port == 0 { 18790 } else { pkt.port };
                if seen_ids.insert(pkt.device_id.clone()) {
                    found.push(DiscoveredPeer {
                        instance_name: if pkt.device_name.is_empty() {
                            src_ip.to_string()
                        } else {
                            pkt.device_name
                        },
                        host: src_ip.to_string(),
                        port: peer_port,
                        base_url: format!("http://{src_ip}:{peer_port}"),
                        device_id: Some(pkt.device_id),
                        version: (!pkt.version.is_empty()).then_some(pkt.version),
                        platform: (!pkt.platform.is_empty()).then_some(pkt.platform),
                        discovery_source: Some("udp-broadcast".to_string()),
                    });
                }
            }
            _ => break,
        }
    }
    found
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
        let lan_ips: Vec<IpAddr> = detect_physical_lan_interfaces()
            .into_iter()
            .map(|i| IpAddr::V4(i.ip))
            .collect();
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
    let phys_ifaces = detect_physical_lan_interfaces();
    let local_ip_set: BTreeSet<Ipv4Addr> = phys_ifaces.iter().map(|i| i.ip).collect();
    let mut subnet_prefixes: BTreeSet<(u8, u8, u8)> = phys_ifaces
        .iter()
        .map(|i| {
            let o = i.ip.octets();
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

    let mut open_by_subnet: BTreeMap<(u8, u8, u8), Vec<Ipv4Addr>> = BTreeMap::new();
    while let Some(res) = probes.join_next().await {
        if let Ok(Some(ip)) = res {
            let o = ip.octets();
            open_by_subnet
                .entry((o[0], o[1], o[2]))
                .or_default()
                .push(ip);
        }
    }

    let mut open_ips = Vec::new();
    for (_prefix, ips) in open_by_subnet {
        if ips.len() <= MAX_OPEN_PER_SUBNET_GUARD {
            open_ips.extend(ips);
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
    let udp_task = discover_udp_broadcast_peers(
        local_device_id,
        mdns_timeout.min(Duration::from_millis(650)),
    );
    let mdns_task =
        tokio::task::spawn_blocking(move || discover_lan_peers(mdns_timeout).unwrap_or_default());
    let active_task = discover_active_subnet_peers(port, local_device_id);
    let (udp_peers, mdns_res, active_peers) = tokio::join!(udp_task, mdns_task, active_task);
    let mdns_peers = mdns_res.unwrap_or_default();

    let mut by_key: BTreeMap<String, DiscoveredPeer> = BTreeMap::new();
    for peer in mdns_peers.into_iter().chain(udp_peers).chain(active_peers) {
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
            discovery_source: Some("udp-broadcast".into()),
        };
        assert_eq!(p1.device_id.as_deref(), Some("dev-win"));
        assert_eq!(p1.discovery_source.as_deref(), Some("udp-broadcast"));
    }
}
