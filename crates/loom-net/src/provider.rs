use crate::{
    control::{ControlMessage, ControlPeer},
    error::{NetError, Result},
};
use chrono::{DateTime, Utc};
use loom_crypto::device::DeviceId;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    str::FromStr,
    time::Duration,
};

pub type ProviderFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryKind {
    Mdns,
    Static,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointHint {
    pub address: SocketAddr,
    pub source: DiscoveryKind,
    pub interface: IpAddr,
    pub expires_at: Option<DateTime<Utc>>,
    pub capability_bits: u64,
}

pub trait DiscoverySource: Send + Sync {
    fn discover(&self) -> ProviderFuture<'_, Vec<EndpointHint>>;
}

pub trait AuthenticatedControl: Send {
    fn peer(&self) -> &ControlPeer;
    fn call(&mut self, message: ControlMessage) -> ProviderFuture<'_, ControlMessage>;
}

pub trait ControlProvider: Send + Sync {
    fn connect<'a>(
        &'a self,
        peer: &'a DeviceId,
        endpoint: &'a EndpointHint,
    ) -> ProviderFuture<'a, Box<dyn AuthenticatedControl>>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DataCapabilities {
    pub mirror: bool,
    pub object_pull: bool,
    pub asynchronous_store: bool,
    pub verified_persistent_receipt: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImmutableClosure {
    pub workspace: String,
    pub source: DeviceId,
    pub manifest: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportProgress {
    Pending,
    Staged,
}

pub trait DataProvider: Send + Sync {
    fn capabilities(&self) -> DataCapabilities;
    fn publish<'a>(
        &'a self,
        reference: &'a ImmutableClosure,
    ) -> ProviderFuture<'a, TransportProgress>;
    fn receive<'a>(
        &'a self,
        reference: &'a ImmutableClosure,
    ) -> ProviderFuture<'a, TransportProgress>;
}

pub struct TransportProvider {
    pub discovery: Box<dyn DiscoverySource>,
    pub control: Box<dyn ControlProvider>,
    pub data: Option<Box<dyn DataProvider>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TransportProtocol {
    ControlTcp,
    EnrollmentTcp,
    DataTcp,
    DataQuic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct IpNetwork {
    address: IpAddr,
    prefix: u8,
}

impl IpNetwork {
    pub fn new(address: IpAddr, prefix: u8) -> Result<Self> {
        let network = match address {
            IpAddr::V4(addr) if prefix <= 32 => {
                IpAddr::V4((u32::from(addr) & v4_mask(prefix)).into())
            }
            IpAddr::V6(addr) if prefix <= 128 && addr.to_ipv4_mapped().is_none() => {
                IpAddr::V6((u128::from(addr) & v6_mask(prefix)).into())
            }
            _ => return Err(NetError::Invalid("network prefix")),
        };
        Ok(Self {
            address: network,
            prefix,
        })
    }

    pub fn contains(self, address: IpAddr) -> bool {
        match (self.address, address) {
            (IpAddr::V4(network), IpAddr::V4(addr)) => {
                u32::from(network) == u32::from(addr) & v4_mask(self.prefix)
            }
            (IpAddr::V6(network), IpAddr::V6(addr)) if addr.to_ipv4_mapped().is_none() => {
                u128::from(network) == u128::from(addr) & v6_mask(self.prefix)
            }
            _ => false,
        }
    }
}

fn v4_mask(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    }
}
fn v6_mask(prefix: u8) -> u128 {
    if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - prefix)
    }
}

impl FromStr for IpNetwork {
    type Err = NetError;

    fn from_str(value: &str) -> Result<Self> {
        let (address, prefix) = value
            .split_once('/')
            .ok_or(NetError::Invalid("network prefix"))?;
        Self::new(
            address
                .parse()
                .map_err(|_| NetError::Invalid("network address"))?,
            prefix
                .parse()
                .map_err(|_| NetError::Invalid("network prefix"))?,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectivityPolicy {
    strict_lan: bool,
    interfaces: BTreeSet<IpAddr>,
    networks: BTreeSet<IpNetwork>,
    static_endpoints: BTreeSet<SocketAddr>,
    ports: BTreeMap<TransportProtocol, BTreeSet<u16>>,
}

impl Default for ConnectivityPolicy {
    fn default() -> Self {
        Self::new(true)
    }
}

impl ConnectivityPolicy {
    pub fn new(strict_lan: bool) -> Self {
        Self {
            strict_lan,
            interfaces: BTreeSet::new(),
            networks: BTreeSet::new(),
            static_endpoints: BTreeSet::new(),
            ports: BTreeMap::new(),
        }
    }

    pub fn strict_lan(&self) -> bool {
        self.strict_lan
    }

    pub fn approve_interface(&mut self, interface: IpAddr) -> Result<()> {
        if !unicast(interface) {
            return Err(NetError::Invalid("interface address"));
        }
        self.interfaces.insert(interface);
        Ok(())
    }

    pub fn approve_network(&mut self, network: IpNetwork) -> Result<()> {
        if network.prefix == 0 {
            return Err(NetError::Invalid("unrestricted network"));
        }
        self.networks.insert(network);
        Ok(())
    }

    pub fn approve_static_endpoint(&mut self, endpoint: SocketAddr) -> Result<()> {
        if !valid_socket(endpoint) {
            return Err(NetError::Invalid("static endpoint"));
        }
        self.static_endpoints.insert(endpoint);
        Ok(())
    }

    pub fn approve_port(&mut self, protocol: TransportProtocol, port: u16) -> Result<()> {
        if port == 0 {
            return Err(NetError::Invalid("transport port"));
        }
        self.ports.entry(protocol).or_default().insert(port);
        Ok(())
    }

    pub fn allows_interface(&self, interface: IpAddr) -> bool {
        self.interfaces.contains(&interface)
    }

    pub fn allows_listener(&self, local: SocketAddr, protocol: TransportProtocol) -> bool {
        valid_socket(local)
            && self.allows_interface(local.ip())
            && self.allows_port(protocol, local.port())
    }

    pub fn allows_incoming(
        &self,
        local: SocketAddr,
        remote: SocketAddr,
        protocol: TransportProtocol,
    ) -> bool {
        self.allows_listener(local, protocol)
            && valid_socket(remote)
            && local.ip().is_ipv4() == remote.ip().is_ipv4()
            && (self.allows_network(remote.ip())
                || self
                    .static_endpoints
                    .iter()
                    .any(|addr| same_host(*addr, remote)))
    }

    pub fn allows_endpoint(&self, endpoint: &EndpointHint, protocol: TransportProtocol) -> bool {
        if endpoint
            .expires_at
            .is_some_and(|expiry| expiry <= Utc::now())
            || !valid_socket(endpoint.address)
            || !self.allows_interface(endpoint.interface)
            || endpoint.address.is_ipv4() != endpoint.interface.is_ipv4()
            || !self.allows_port(protocol, endpoint.address.port())
        {
            return false;
        }
        match endpoint.source {
            DiscoveryKind::Mdns => {
                endpoint.expires_at.is_some() && self.allows_network(endpoint.address.ip())
            }
            DiscoveryKind::Static => self.static_endpoints.contains(&endpoint.address),
        }
    }

    fn allows_port(&self, protocol: TransportProtocol, port: u16) -> bool {
        self.ports
            .get(&protocol)
            .is_some_and(|ports| ports.contains(&port))
    }

    fn allows_network(&self, address: IpAddr) -> bool {
        self.networks
            .iter()
            .any(|network| network.contains(address))
    }

    fn allows_link(&self, kind: LinkKind, plane: Plane) -> bool {
        match kind {
            LinkKind::Offline => false,
            LinkKind::Overlay => !self.strict_lan,
            LinkKind::Anchor => plane == Plane::Data,
            _ => true,
        }
    }
}

fn unicast(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(address) => {
            !address.is_broadcast() && !address.is_multicast() && address.octets()[0] != 0
        }
        IpAddr::V6(address) => {
            !address.is_unspecified()
                && !address.is_multicast()
                && address.to_ipv4_mapped().is_none()
        }
    }
}

fn valid_socket(addr: SocketAddr) -> bool {
    addr.port() != 0
        && unicast(addr.ip())
        && match addr {
            SocketAddr::V6(addr) => !addr.ip().is_unicast_link_local() || addr.scope_id() != 0,
            _ => true,
        }
}

fn same_host(a: SocketAddr, b: SocketAddr) -> bool {
    match (a, b) {
        (SocketAddr::V4(a), SocketAddr::V4(b)) => a.ip() == b.ip(),
        (SocketAddr::V6(a), SocketAddr::V6(b)) => a.ip() == b.ip() && a.scope_id() == b.scope_id(),
        _ => false,
    }
}

pub trait RouteVerifier: Send + Sync {
    fn permits(&self, local: SocketAddr, destination: SocketAddr) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinkKind {
    LanDirect,
    Thunderbolt,
    Overlay,
    Anchor,
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plane {
    Control,
    Data,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PathObservation {
    pub endpoint: EndpointHint,
    pub kind: LinkKind,
    pub protocol: TransportProtocol,
    pub network_generation: u64,
    pub observed_at: DateTime<Utc>,
    pub route_verified: bool,
    pub rtt: Duration,
    pub jitter: Duration,
    pub loss: f64,
    pub throughput_bytes_per_second: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct PathKey(SocketAddr, IpAddr, LinkKind, TransportProtocol);

struct ScoredPath {
    observation: PathObservation,
    throughput: f64,
}

#[derive(Default)]
pub struct PathSelector {
    generation: u64,
    paths: BTreeMap<PathKey, ScoredPath>,
    control: Option<PathKey>,
    data: Option<PathKey>,
}

impl PathSelector {
    pub fn begin_generation(&mut self, generation: u64) {
        if generation > self.generation {
            self.generation = generation;
            self.paths.clear();
            self.control = None;
            self.data = None;
        }
    }

    pub fn observe(&mut self, observation: PathObservation) -> Result<()> {
        if !((0.0..=1.0).contains(&observation.loss)
            && observation.throughput_bytes_per_second.is_finite()
            && observation.throughput_bytes_per_second >= 0.0)
        {
            return Err(NetError::Invalid("path measurements"));
        }
        if observation.network_generation != self.generation {
            return Err(NetError::Conflict);
        }
        let key = PathKey(
            observation.endpoint.address,
            observation.endpoint.interface,
            observation.kind,
            observation.protocol,
        );
        let mut throughput = observation.throughput_bytes_per_second;
        if let Some(path) = self.paths.get(&key) {
            if path.observation.observed_at > observation.observed_at {
                return Ok(());
            }
            throughput = path.throughput * 0.75 + throughput * 0.25;
        } else if self.paths.len() >= 512 {
            return Err(NetError::RateLimited);
        }
        self.paths.insert(
            key,
            ScoredPath {
                observation,
                throughput,
            },
        );
        Ok(())
    }

    pub fn select(
        &mut self,
        policy: &ConnectivityPolicy,
        plane: Plane,
    ) -> Option<&PathObservation> {
        let now = Utc::now();
        self.paths.retain(|_, path| {
            now.signed_duration_since(path.observation.observed_at)
                .num_seconds()
                <= 90
        });
        let scored = |path: &ScoredPath| {
            let observed = &path.observation;
            if (policy.strict_lan() && !observed.route_verified)
                || observed.observed_at > now
                || observed.loss == 1.0
                || !policy.allows_link(observed.kind, plane)
                || !policy.allows_endpoint(&observed.endpoint, observed.protocol)
                || (plane == Plane::Control) != (observed.protocol == TransportProtocol::ControlTcp)
            {
                return None;
            }
            let rtt = observed.rtt.as_secs_f64() * 1000.0;
            let jitter = observed.jitter.as_secs_f64() * 1000.0;
            let reliable = (1.0 - observed.loss).powi(2);
            Some(match plane {
                Plane::Control => reliable / (1.0 + rtt + 2.0 * jitter),
                Plane::Data => path.throughput * reliable / (1.0 + rtt / 10_000.0),
            })
        };
        let current = match plane {
            Plane::Control => &mut self.control,
            Plane::Data => &mut self.data,
        };
        let best = self
            .paths
            .iter()
            .filter_map(|(key, path)| scored(path).map(|score| (*key, score)))
            .max_by(|left, right| {
                left.1
                    .total_cmp(&right.1)
                    .then_with(|| right.0.cmp(&left.0))
            });
        let former = current
            .and_then(|key| self.paths.get(&key))
            .and_then(scored);
        match (former, best) {
            (_, None) => *current = None,
            (None, Some((key, _))) => *current = Some(key),
            (Some(previous), Some((key, score))) if score > previous * 1.25 => *current = Some(key),
            _ => (),
        }
        current
            .and_then(|key| self.paths.get(&key))
            .map(|path| &path.observation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(address: &str) -> EndpointHint {
        EndpointHint {
            address: address.parse().unwrap(),
            source: DiscoveryKind::Static,
            interface: "192.0.2.8".parse().unwrap(),
            expires_at: None,
            capability_bits: 0,
        }
    }

    fn observation(
        endpoint: EndpointHint,
        protocol: TransportProtocol,
        rtt: u64,
        throughput: f64,
    ) -> PathObservation {
        PathObservation {
            endpoint,
            kind: LinkKind::LanDirect,
            protocol,
            network_generation: 1,
            observed_at: Utc::now(),
            route_verified: true,
            rtt: Duration::from_millis(rtt),
            jitter: Duration::ZERO,
            loss: 0.0,
            throughput_bytes_per_second: throughput,
        }
    }

    fn policy_for(endpoints: &[&EndpointHint]) -> ConnectivityPolicy {
        let mut policy = ConnectivityPolicy::default();
        for endpoint in endpoints {
            policy.approve_interface(endpoint.interface).unwrap();
            policy
                .approve_port(TransportProtocol::ControlTcp, endpoint.address.port())
                .unwrap();
            policy
                .approve_port(TransportProtocol::DataTcp, endpoint.address.port())
                .unwrap();
            policy.approve_static_endpoint(endpoint.address).unwrap();
        }
        policy
    }

    #[test]
    fn control_hysteresis_retains_path_until_improvement_exceeds_threshold() {
        let first = endpoint("192.0.2.10:32101");
        let second = endpoint("192.0.2.11:32101");
        let policy = policy_for(&[&first, &second]);
        let mut paths = PathSelector::default();
        paths.begin_generation(1);
        paths
            .observe(observation(
                first.clone(),
                TransportProtocol::ControlTcp,
                100,
                300.0,
            ))
            .unwrap();
        assert_eq!(
            paths.select(&policy, Plane::Control).unwrap().endpoint,
            first
        );
        paths
            .observe(observation(
                second.clone(),
                TransportProtocol::ControlTcp,
                85,
                500.0,
            ))
            .unwrap();
        assert_eq!(
            paths.select(&policy, Plane::Control).unwrap().endpoint,
            first
        );
        paths
            .observe(observation(
                second.clone(),
                TransportProtocol::ControlTcp,
                50,
                500.0,
            ))
            .unwrap();
        assert_eq!(
            paths.select(&policy, Plane::Control).unwrap().endpoint,
            second
        );
        paths.begin_generation(2);
        assert!(paths.select(&policy, Plane::Control).is_none());
        assert!(matches!(
            paths.observe(observation(first, TransportProtocol::ControlTcp, 5, 0.0)),
            Err(NetError::Conflict)
        ));
    }

    #[test]
    fn data_ewma_resists_spikes_and_rejects_unverified_route() {
        let first = endpoint("192.0.2.10:32101");
        let second = endpoint("192.0.2.11:32101");
        let policy = policy_for(&[&first, &second]);
        let mut paths = PathSelector::default();
        paths.begin_generation(1);
        paths
            .observe(observation(
                first.clone(),
                TransportProtocol::DataTcp,
                30,
                100.0,
            ))
            .unwrap();
        assert_eq!(paths.select(&policy, Plane::Data).unwrap().endpoint, first);
        for sample in [110.0, 160.0] {
            paths
                .observe(observation(
                    second.clone(),
                    TransportProtocol::DataTcp,
                    30,
                    sample,
                ))
                .unwrap();
            assert_eq!(paths.select(&policy, Plane::Data).unwrap().endpoint, first);
        }
        paths
            .observe(observation(
                second.clone(),
                TransportProtocol::DataTcp,
                30,
                160.0,
            ))
            .unwrap();
        assert_eq!(paths.select(&policy, Plane::Data).unwrap().endpoint, second);
        let mut unverified = observation(second, TransportProtocol::DataTcp, 30, 200.0);
        unverified.route_verified = false;
        paths.observe(unverified).unwrap();
        assert_eq!(paths.select(&policy, Plane::Data).unwrap().endpoint, first);
    }

    #[test]
    fn allows_only_approved_protocol_destination_interface_and_valid_fresh_hints() {
        let mut candidate = endpoint("192.0.2.10:32101");
        let mut policy = policy_for(&[&candidate]);
        assert!(policy.allows_endpoint(&candidate, TransportProtocol::ControlTcp));
        assert!(!policy.allows_endpoint(&candidate, TransportProtocol::DataQuic));
        assert!(
            policy
                .approve_network("0.0.0.0/0".parse().unwrap())
                .is_err()
        );
        assert!(!policy.allows_incoming(
            "192.0.2.8:32101".parse().unwrap(),
            "192.0.2.12:30000".parse().unwrap(),
            TransportProtocol::ControlTcp
        ));
        policy
            .approve_network("192.0.2.0/24".parse().unwrap())
            .unwrap();
        assert!(policy.allows_incoming(
            "192.0.2.8:32101".parse().unwrap(),
            "192.0.2.12:30000".parse().unwrap(),
            TransportProtocol::ControlTcp
        ));
        candidate.source = DiscoveryKind::Mdns;
        assert!(!policy.allows_endpoint(&candidate, TransportProtocol::ControlTcp));
        candidate.expires_at = Some(Utc::now() + chrono::TimeDelta::seconds(5));
        assert!(policy.allows_endpoint(&candidate, TransportProtocol::ControlTcp));
        candidate.interface = "192.0.2.18".parse().unwrap();
        assert!(!policy.allows_endpoint(&candidate, TransportProtocol::ControlTcp));
    }
}
