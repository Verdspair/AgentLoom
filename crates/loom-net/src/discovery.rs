use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use chrono::Utc;
use mdns_sd::{DaemonEvent, IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};
use tokio::{
    sync::{Semaphore, oneshot},
    task::JoinHandle,
    time::{Instant, timeout, timeout_at},
};
use uuid::Uuid;

use crate::{
    error::{NetError, Result},
    provider::{
        ConnectivityPolicy, DiscoveryKind, DiscoverySource, EndpointHint, ProviderFuture,
        RouteVerifier, TransportProtocol,
    },
};

pub const MDNS_SERVICE_TYPE: &str = "_agentloom._tcp.local.";
const MAX_HINTS: usize = 128;
const ADVERTISEMENT_VERSION: &str = "1";
const BROWSE_TIMEOUT: Duration = Duration::from_secs(2);
const ANNOUNCE_TIMEOUT: Duration = Duration::from_secs(3);
const ADVERTISEMENT_LIFETIME: Duration = Duration::from_secs(60);
const HINT_LIFETIME: chrono::Duration = chrono::Duration::seconds(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StaticEndpoint {
    pub address: SocketAddr,
    pub interface: IpAddr,
    pub capability_bits: u64,
}

pub struct StaticDiscovery {
    policy: Arc<ConnectivityPolicy>,
    protocol: TransportProtocol,
    endpoints: Vec<StaticEndpoint>,
}

impl StaticDiscovery {
    pub fn new(
        policy: Arc<ConnectivityPolicy>,
        protocol: TransportProtocol,
        endpoints: Vec<StaticEndpoint>,
    ) -> Result<Self> {
        if endpoints.len() > MAX_HINTS {
            return Err(NetError::RateLimited);
        }
        if endpoints
            .iter()
            .any(|endpoint| !valid_path(endpoint.address, endpoint.interface))
        {
            return Err(NetError::Invalid("static endpoint"));
        }
        Ok(Self {
            policy,
            protocol,
            endpoints,
        })
    }
}

impl DiscoverySource for StaticDiscovery {
    fn discover(&self) -> ProviderFuture<'_, Vec<EndpointHint>> {
        Box::pin(async move {
            let mut hints = BTreeMap::new();
            for endpoint in &self.endpoints {
                let hint = EndpointHint {
                    address: endpoint.address,
                    source: DiscoveryKind::Static,
                    interface: endpoint.interface,
                    expires_at: None,
                    capability_bits: endpoint.capability_bits,
                };
                if self.policy.allows_interface(hint.interface)
                    && self.policy.allows_endpoint(&hint, self.protocol)
                {
                    hints.entry((hint.address, hint.interface)).or_insert(hint);
                }
            }
            Ok(hints.into_values().collect())
        })
    }
}

fn numeric_unicast(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            address.octets()[0] != 0 && !address.is_multicast() && !address.is_broadcast()
        }
        IpAddr::V6(address) => {
            !address.is_unspecified()
                && !address.is_multicast()
                && address.to_ipv4_mapped().is_none()
        }
    }
}

fn valid_path(address: SocketAddr, interface: IpAddr) -> bool {
    if address.port() == 0
        || address.is_ipv4() != interface.is_ipv4()
        || !numeric_unicast(address.ip())
        || !numeric_unicast(interface)
    {
        return false;
    }
    if let SocketAddr::V6(address) = address {
        return address.flowinfo() == 0
            && address.ip().is_unicast_link_local() == (address.scope_id() != 0);
    }
    true
}

pub struct MdnsDiscovery {
    policy: Arc<ConnectivityPolicy>,
    interface: SocketAddr,
    approved_destinations: BTreeSet<SocketAddr>,
    route: Arc<dyn RouteVerifier>,
    browse_slot: Semaphore,
    advertise_slot: Arc<Semaphore>,
}

impl MdnsDiscovery {
    pub fn new_unrestricted(
        policy: Arc<ConnectivityPolicy>,
        interface: SocketAddr,
        approved_destinations: Vec<SocketAddr>,
        route: Arc<dyn RouteVerifier>,
    ) -> Result<Self> {
        if policy.strict_lan() || !policy.allows_interface(interface.ip()) {
            return Err(NetError::PolicyDenied);
        }
        let mut nonzero_port = interface;
        nonzero_port.set_port(1);
        if interface.port() != 0
            || !valid_path(nonzero_port, interface.ip())
            || approved_destinations
                .iter()
                .any(|address| !valid_path(*address, interface.ip()))
        {
            return Err(NetError::Invalid("mDNS interface or endpoint"));
        }
        if approved_destinations.len() > MAX_HINTS {
            return Err(NetError::RateLimited);
        }
        Ok(Self {
            policy,
            interface,
            approved_destinations: approved_destinations.into_iter().collect(),
            route,
            browse_slot: Semaphore::new(1),
            advertise_slot: Arc::new(Semaphore::new(1)),
        })
    }

    pub async fn advertise(
        &self,
        local: SocketAddr,
        capability_bits: u64,
    ) -> Result<MdnsAdvertisement> {
        let mut interface = local;
        interface.set_port(0);
        if interface != self.interface
            || !self
                .policy
                .allows_listener(local, TransportProtocol::ControlTcp)
        {
            return Err(NetError::PolicyDenied);
        }
        let running = self
            .advertise_slot
            .clone()
            .try_acquire_owned()
            .map_err(|_| NetError::RateLimited)?;
        let service = private_service_info(local, capability_bits)?;
        let mut daemon = MdnsDaemon::start_unrestricted(self.interface.ip())?;
        let monitor = daemon
            .service
            .monitor()
            .map_err(|_| NetError::Unavailable)?;
        let fullname = service.get_fullname().to_owned();
        daemon.register(service, fullname.clone())?;
        let deadline = Instant::now() + ANNOUNCE_TIMEOUT;
        loop {
            if Instant::now() >= deadline {
                return Err(NetError::Timeout);
            }
            match timeout_at(deadline, monitor.recv_async()).await {
                Ok(Ok(DaemonEvent::Announce(name, _))) if name == fullname => break,
                Ok(Ok(DaemonEvent::Error(_) | DaemonEvent::NameChange(_))) | Ok(Err(_)) => {
                    return Err(NetError::Unavailable);
                }
                Err(_) => return Err(NetError::Timeout),
                _ => {}
            }
        }
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            let _running = running;
            let _ = timeout(ADVERTISEMENT_LIFETIME, stopped).await;
            daemon.finish().await;
        });
        Ok(MdnsAdvertisement { stop, task })
    }

    fn service_hints(&self, service: &ServiceInfo) -> Vec<EndpointHint> {
        let Some(capability_bits) = advertised_capabilities(service) else {
            return Vec::new();
        };
        let expires_at = Some(Utc::now() + HINT_LIFETIME);
        self.approved_destinations
            .iter()
            .copied()
            .filter_map(|address| {
                if address.port() != service.get_port()
                    || !service.get_addresses().contains(&address.ip())
                {
                    return None;
                }
                let hint = EndpointHint {
                    address,
                    source: DiscoveryKind::Mdns,
                    interface: self.interface.ip(),
                    expires_at,
                    capability_bits,
                };
                (self
                    .policy
                    .allows_endpoint(&hint, TransportProtocol::ControlTcp)
                    && self.route.permits(self.interface, address))
                .then_some(hint)
            })
            .collect()
    }
}

impl DiscoverySource for MdnsDiscovery {
    fn discover(&self) -> ProviderFuture<'_, Vec<EndpointHint>> {
        Box::pin(async move {
            if self.approved_destinations.is_empty() {
                return Ok(Vec::new());
            }
            let _running = self
                .browse_slot
                .try_acquire()
                .map_err(|_| NetError::RateLimited)?;
            let daemon = MdnsDaemon::start_unrestricted(self.interface.ip())?;
            let events = daemon
                .service
                .browse(MDNS_SERVICE_TYPE)
                .map_err(|_| NetError::Unavailable)?;
            let deadline = Instant::now() + BROWSE_TIMEOUT;
            let mut services = BTreeMap::new();
            while Instant::now() < deadline {
                match timeout_at(deadline, events.recv_async()).await {
                    Ok(Ok(ServiceEvent::ServiceResolved(service))) => {
                        let hints = self.service_hints(&service);
                        let name = service.get_fullname().to_ascii_lowercase();
                        if hints.is_empty() {
                            services.remove(&name);
                        } else if services.len() < MAX_HINTS || services.contains_key(&name) {
                            services.insert(name, hints);
                        }
                    }
                    Ok(Ok(ServiceEvent::ServiceRemoved(_, name))) => {
                        services.remove(&name.to_ascii_lowercase());
                    }
                    Ok(Ok(ServiceEvent::SearchStopped(_))) | Ok(Err(_)) => {
                        return Err(NetError::Unavailable);
                    }
                    Err(_) => break,
                    _ => {}
                }
            }
            let mut hints = BTreeMap::new();
            for hint in services.into_values().flatten() {
                if self
                    .policy
                    .allows_endpoint(&hint, TransportProtocol::ControlTcp)
                    && self.route.permits(self.interface, hint.address)
                {
                    hints.entry(hint.address).or_insert(hint);
                }
            }
            Ok(hints.into_values().collect())
        })
    }
}

struct MdnsDaemon {
    service: ServiceDaemon,
    registered: Option<String>,
}

impl MdnsDaemon {
    fn start_unrestricted(interface: IpAddr) -> Result<Self> {
        let daemon = Self {
            service: ServiceDaemon::new().map_err(|_| NetError::Unavailable)?,
            registered: None,
        };
        daemon
            .service
            .disable_interface(IfKind::All)
            .map_err(|_| NetError::Unavailable)?;
        daemon
            .service
            .enable_interface(IfKind::Addr(interface))
            .map_err(|_| NetError::Unavailable)?;
        daemon
            .service
            .set_ip_check_interval(0)
            .map_err(|_| NetError::Unavailable)?;
        Ok(daemon)
    }

    fn register(&mut self, service: ServiceInfo, fullname: String) -> Result<()> {
        self.registered = Some(fullname);
        self.service
            .register(service)
            .map_err(|_| NetError::Unavailable)
    }

    async fn finish(mut self) {
        if let Some(fullname) = &self.registered
            && let Ok(events) = self.service.unregister(fullname)
        {
            self.registered = None;
            let _ = timeout(Duration::from_secs(1), events.recv_async()).await;
        }
    }
}

impl Drop for MdnsDaemon {
    fn drop(&mut self) {
        if let Some(fullname) = self.registered.take() {
            let _ = self.service.unregister(&fullname);
        }
        let _ = self.service.shutdown();
    }
}

pub struct MdnsAdvertisement {
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl MdnsAdvertisement {
    pub async fn stop(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

fn private_service_info(local: SocketAddr, capability_bits: u64) -> Result<ServiceInfo> {
    let instance = Uuid::new_v4().simple().to_string();
    let hostname = format!("{}.local.", Uuid::new_v4().simple());
    let tag = Uuid::new_v4().simple().to_string();
    let capabilities = format!("{capability_bits:016x}");
    let txt = [
        ("v", ADVERTISEMENT_VERSION),
        ("tag", &tag),
        ("cap", &capabilities),
    ];
    ServiceInfo::new(
        MDNS_SERVICE_TYPE,
        &instance,
        &hostname,
        local.ip(),
        local.port(),
        &txt[..],
    )
    .map_err(|_| NetError::Invalid("mDNS advertisement"))
}

fn advertised_capabilities(service: &ServiceInfo) -> Option<u64> {
    if !service.get_type().eq_ignore_ascii_case(MDNS_SERVICE_TYPE)
        || !opaque_label(
            &service.get_fullname().to_ascii_lowercase(),
            MDNS_SERVICE_TYPE,
        )
        || !opaque_label(&service.get_hostname().to_ascii_lowercase(), "local.")
        || service.get_properties().len() != 3
        || service.get_property_val_str("v")? != ADVERTISEMENT_VERSION
        || !exact_hex(service.get_property_val_str("tag")?, 32)
    {
        return None;
    }
    let cap = service.get_property_val_str("cap")?;
    if !exact_hex(cap, 16) {
        return None;
    }
    u64::from_str_radix(cap, 16).ok()
}

fn opaque_label(name: &str, suffix: &str) -> bool {
    name.strip_suffix(suffix)
        .and_then(|prefix| prefix.strip_suffix('.'))
        .is_some_and(|label| exact_hex(label, 32))
}

fn exact_hex(value: &str, length: usize) -> bool {
    value.len() == length && value.as_bytes().iter().all(u8::is_ascii_hexdigit)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORT: u16 = 6700;
    const LOCAL: &str = "192.0.2.1:0";
    const REMOTE: &str = "192.0.2.20:6700";

    fn policy(strict: bool) -> ConnectivityPolicy {
        let mut policy = ConnectivityPolicy::new(strict);
        policy
            .approve_interface(LOCAL.parse::<SocketAddr>().unwrap().ip())
            .unwrap();
        policy
            .approve_network("192.0.2.0/24".parse().unwrap())
            .unwrap();
        policy
            .approve_port(TransportProtocol::ControlTcp, PORT)
            .unwrap();
        policy
            .approve_static_endpoint(REMOTE.parse().unwrap())
            .unwrap();
        policy
    }

    struct ExactRoute {
        local: SocketAddr,
        remote: SocketAddr,
    }

    impl RouteVerifier for ExactRoute {
        fn permits(&self, local: SocketAddr, remote: SocketAddr) -> bool {
            (local, remote) == (self.local, self.remote)
        }
    }

    fn route() -> Arc<dyn RouteVerifier> {
        Arc::new(ExactRoute {
            local: LOCAL.parse().unwrap(),
            remote: REMOTE.parse().unwrap(),
        })
    }

    #[tokio::test]
    async fn static_accepts_only_approved_numeric_paths() {
        let approved = StaticEndpoint {
            address: REMOTE.parse().unwrap(),
            interface: LOCAL.parse::<SocketAddr>().unwrap().ip(),
            capability_bits: 17,
        };
        let wrong_interface = StaticEndpoint {
            interface: "192.0.2.2".parse().unwrap(),
            ..approved
        };
        let wrong_destination = StaticEndpoint {
            address: "192.0.2.21:6700".parse().unwrap(),
            ..approved
        };
        let wrong_port = StaticEndpoint {
            address: "192.0.2.20:6701".parse().unwrap(),
            ..approved
        };
        let discovery = StaticDiscovery::new(
            Arc::new(policy(true)),
            TransportProtocol::ControlTcp,
            vec![
                approved,
                wrong_interface,
                wrong_destination,
                wrong_port,
                approved,
            ],
        )
        .unwrap();
        assert_eq!(
            discovery.discover().await.unwrap(),
            vec![EndpointHint {
                address: approved.address,
                source: DiscoveryKind::Static,
                interface: approved.interface,
                expires_at: None,
                capability_bits: 17,
            }]
        );
    }

    #[test]
    fn static_rejects_unusable_paths() {
        let bad = StaticEndpoint {
            address: "[fe80::1]:6700".parse().unwrap(),
            interface: "fe80::2".parse().unwrap(),
            capability_bits: 0,
        };
        assert!(matches!(
            StaticDiscovery::new(
                Arc::new(policy(true)),
                TransportProtocol::ControlTcp,
                vec![bad],
            ),
            Err(NetError::Invalid(_))
        ));
        assert!(valid_path(
            "[fe80::1%2]:6700".parse().unwrap(),
            bad.interface
        ));
        assert!(!valid_path(
            "[::ffff:192.0.2.20]:6700".parse().unwrap(),
            bad.interface
        ));
        assert!("example.local:6700".parse::<SocketAddr>().is_err());
    }

    #[test]
    fn mdns_rejects_strict_or_unapproved_interfaces_before_startup() {
        for (strict, interface) in [(true, LOCAL), (false, "192.0.2.2:0")] {
            assert!(matches!(
                MdnsDiscovery::new_unrestricted(
                    Arc::new(policy(strict)),
                    interface.parse().unwrap(),
                    vec![REMOTE.parse().unwrap()],
                    route(),
                ),
                Err(NetError::PolicyDenied)
            ));
        }
    }

    #[test]
    fn advertisements_use_only_fresh_opaque_names_and_three_txt_fields() {
        let address = REMOTE.parse().unwrap();
        let a = private_service_info(address, u64::MAX).unwrap();
        let b = private_service_info(address, u64::MAX).unwrap();
        assert!(opaque_label(a.get_fullname(), MDNS_SERVICE_TYPE));
        assert!(opaque_label(a.get_hostname(), "local."));
        assert_ne!(a.get_fullname(), b.get_fullname());
        assert_ne!(a.get_hostname(), b.get_hostname());
        assert_ne!(a.get_property_val_str("tag"), b.get_property_val_str("tag"));
        assert_eq!(
            a.get_properties()
                .iter()
                .map(|p| p.key())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["v", "tag", "cap"])
        );
        assert_eq!(advertised_capabilities(&a), Some(u64::MAX));
        assert!(!a.is_addr_auto());
    }

    #[test]
    fn mdns_hints_require_local_policy_exact_destination_and_current_route() {
        let approved: SocketAddr = REMOTE.parse().unwrap();
        let address_with_no_route: SocketAddr = "192.0.2.21:6700".parse().unwrap();
        let address_outside_policy: SocketAddr = "198.51.100.20:6700".parse().unwrap();
        let address_not_approved: SocketAddr = "192.0.2.22:6700".parse().unwrap();
        let approved_destinations = vec![approved, address_with_no_route, address_outside_policy];
        let route: Arc<dyn RouteVerifier> = Arc::new(ManyRoutes(vec![
            approved,
            address_outside_policy,
            address_not_approved,
        ]));
        let discovery = MdnsDiscovery::new_unrestricted(
            Arc::new(policy(false)),
            LOCAL.parse().unwrap(),
            approved_destinations,
            route,
        )
        .unwrap();
        let addresses = [
            approved.ip(),
            address_with_no_route.ip(),
            address_outside_policy.ip(),
            address_not_approved.ip(),
        ];
        let service = fixture_service(
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.local.",
            &addresses,
            &good_txt(),
        );
        let hints = discovery.service_hints(&service);
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].address, approved);
        assert_eq!(
            hints[0].interface,
            LOCAL.parse::<SocketAddr>().unwrap().ip()
        );
        assert_eq!(hints[0].source, DiscoveryKind::Mdns);
        assert_eq!(hints[0].capability_bits, 7);
        assert!(hints[0].expires_at.unwrap() > Utc::now());
    }

    struct ManyRoutes(Vec<SocketAddr>);

    impl RouteVerifier for ManyRoutes {
        fn permits(&self, local: SocketAddr, destination: SocketAddr) -> bool {
            local == LOCAL.parse().unwrap() && self.0.contains(&destination)
        }
    }

    fn good_txt() -> [(&'static str, &'static str); 3] {
        [
            ("v", "1"),
            ("tag", "cccccccccccccccccccccccccccccccc"),
            ("cap", "0000000000000007"),
        ]
    }

    fn fixture_service(host: &str, addresses: &[IpAddr], txt: &[(&str, &str)]) -> ServiceInfo {
        ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            host,
            addresses,
            PORT,
            txt,
        )
        .unwrap()
    }

    #[test]
    fn mdns_rejects_foreign_names_extra_txt_and_malformed_values() {
        let address = [REMOTE.parse::<SocketAddr>().unwrap().ip()];
        let local_host = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.local.";
        for host in ["office.local.", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.example."] {
            assert_eq!(
                advertised_capabilities(&fixture_service(host, &address, &good_txt())),
                None
            );
        }
        let mut extra = good_txt().to_vec();
        extra.push(("name", "extra"));
        assert_eq!(
            advertised_capabilities(&fixture_service(local_host, &address, &extra)),
            None
        );
        for (index, value) in [
            (0, "2"),
            (1, "not-opaque"),
            (2, "7"),
            (2, "gggggggggggggggg"),
        ] {
            let mut txt = good_txt();
            txt[index].1 = value;
            assert_eq!(
                advertised_capabilities(&fixture_service(local_host, &address, &txt)),
                None
            );
        }
    }
}
