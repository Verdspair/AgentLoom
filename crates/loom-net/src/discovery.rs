use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::{Deserialize, Serialize};

use crate::error::{NetError, Result};

pub const MDNS_SERVICE_TYPE: &str = "_agentloom._tcp.local.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredPeer {
    pub instance_name: String,
    pub host: String,
    pub port: u16,
    pub base_url: String,
}

pub struct LanAdvertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

impl LanAdvertiser {
    pub fn start(instance_name: &str, port: u16) -> Result<Self> {
        let daemon = ServiceDaemon::new()
            .map_err(|err| NetError::Invalid(format!("mdns init failed: {err}")))?;
        let host_name = format!("{instance_name}.local.");
        let info = ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            instance_name,
            &host_name,
            (),
            port,
            &[("v", "1")][..],
        )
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
    while std::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        match receiver.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(ServiceEvent::ServiceResolved(info)) => {
                if let Some(addr) = info.get_addresses_v4().into_iter().next() {
                    let port = info.get_port();
                    found.push(DiscoveredPeer {
                        instance_name: info.get_fullname().to_string(),
                        host: addr.to_string(),
                        port,
                        base_url: format!("http://{addr}:{port}"),
                    });
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = daemon.shutdown();
    Ok(found)
}
