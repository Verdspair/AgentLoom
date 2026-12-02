use std::collections::BTreeSet;
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::{Deserialize, Serialize};

use crate::error::{NetError, Result};
use crate::lan_ip::is_usable_lan_ipv4;
use crate::peer::PROTOCOL_VERSION;

pub const MDNS_SERVICE_TYPE: &str = "_agentloom._tcp.local.";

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
        ];
        let info = ServiceInfo::new(MDNS_SERVICE_TYPE, &label, &host_name, (), port, &props[..])
            .map_err(|err| NetError::Invalid(format!("mdns service info failed: {err}")))?
            .enable_addr_auto();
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
    while std::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        match receiver.recv_timeout(remaining.min(Duration::from_millis(100))) {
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
                        found.push(DiscoveredPeer {
                            instance_name: info.get_fullname().to_string(),
                            host: addr.to_string(),
                            port,
                            base_url,
                            device_id,
                            version,
                        });
                    }
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = daemon.shutdown();
    Ok(found)
}
