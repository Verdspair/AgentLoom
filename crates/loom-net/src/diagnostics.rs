use crate::error::{NetError, Result};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{
    future::Future,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    pin::Pin,
    str::FromStr,
    time::Duration,
};

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FakeIpCidr {
    address: IpAddr,
    prefix: u8,
}

impl Default for FakeIpCidr {
    fn default() -> Self {
        Self {
            address: Ipv4Addr::new(198, 18, 0, 0).into(),
            prefix: 16,
        }
    }
}

impl FromStr for FakeIpCidr {
    type Err = NetError;

    fn from_str(input: &str) -> Result<Self> {
        let invalid = || NetError::Invalid("FakeIP CIDR");
        let (address, prefix) = input.split_once('/').ok_or_else(invalid)?;
        let address: IpAddr = address.parse().map_err(|_| invalid())?;
        let prefix: u8 = prefix.parse().map_err(|_| invalid())?;
        if prefix > if address.is_ipv4() { 32 } else { 128 } {
            return Err(invalid());
        }
        Ok(Self { address, prefix })
    }
}

impl FakeIpCidr {
    pub fn contains(self, candidate: IpAddr) -> bool {
        match (self.address, candidate) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                self.prefix == 0
                    || (u32::from(net) ^ u32::from(ip)).leading_zeros() >= self.prefix.into()
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                self.prefix == 0
                    || (u128::from(net) ^ u128::from(ip)).leading_zeros() >= self.prefix.into()
            }
            (IpAddr::V4(_), IpAddr::V6(ip)) => ip
                .to_ipv4_mapped()
                .is_some_and(|mapped| self.contains(mapped.into())),
            (IpAddr::V6(_), IpAddr::V4(_)) => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PolicyObservation {
    #[default]
    NotObserved,
    Allowed,
    Denied,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CandidateObservation {
    #[default]
    NotObserved,
    NotFound,
    Discovered(SocketAddr),
    Static(SocketAddr),
}

impl CandidateObservation {
    fn endpoint(self) -> Option<SocketAddr> {
        match self {
            Self::Discovered(address) | Self::Static(address) => Some(address),
            Self::NotObserved | Self::NotFound => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DnsObservation {
    #[default]
    NotObserved,
    LiteralAddress,
    Resolved(Vec<IpAddr>),
    ResolutionFailed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouteObservation {
    #[default]
    NotObserved,
    Permitted {
        destination: SocketAddr,
        source: IpAddr,
    },
    NoRoute,
    NotPermitted,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TcpObservation {
    #[default]
    NotObserved,
    Connected,
    Refused,
    TimedOut,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TlsObservation {
    #[default]
    NotObserved,
    PinnedHandshakeVerified,
    PinMismatch,
    Rejected,
    TimedOut,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DataPlaneObservation {
    #[default]
    NotObserved,
    Acknowledged,
    Rejected,
    TimedOut,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkObservations {
    pub policy: PolicyObservation,
    pub candidate: CandidateObservation,
    pub dns: DnsObservation,
    pub route: RouteObservation,
    pub tcp: TcpObservation,
    pub tls: TlsObservation,
    pub data_plane: DataPlaneObservation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticLayer {
    Policy,
    DiscoveryOrStatic,
    DnsAndFakeip,
    Route,
    TcpReachability,
    TlsSpkiPin,
    DataPlane,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticStatus {
    Observed,
    Failed,
    Suspected,
    Unknown,
    NotApplicable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticEvidence {
    NotObserved,
    PolicyAllowed,
    PolicyDenied,
    DiscoveredCandidate,
    StaticCandidate,
    NoCandidate,
    InvalidCandidate,
    LiteralAddress,
    ResolvedCandidate,
    ResolutionFailed,
    SelectedAddressNotResolved,
    SelectedAddressMatchesFakeIpRange,
    ResolverAnswerMatchesFakeIpRange,
    PermittedRoute,
    RouteCandidateMismatch,
    NoRoute,
    RouteNotPermitted,
    TcpConnected,
    TcpRefused,
    PinnedHandshakeVerified,
    TlsPinMismatch,
    TlsRejected,
    DataPlaneAcknowledged,
    DataPlaneRejected,
    TimedOut,
    ProbeFailed,
    ProbeScopeMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticStep {
    pub layer: DiagnosticLayer,
    pub status: DiagnosticStatus,
    pub evidence: DiagnosticEvidence,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticReport {
    pub evaluated_at: DateTime<Utc>,
    pub layers: [DiagnosticStep; 7],
    pub hints: Vec<DiagnosticHint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticHint {
    pub product: &'static str,
    pub setting: &'static str,
    pub guidance: &'static str,
}

const DNS_HINTS: [DiagnosticHint; 2] = [
    DiagnosticHint {
        product: "Mihomo / FlClash",
        setting: "dns.fake-ip-filter",
        guidance: "Check the filter mode and add only <approved LAN hostname> as an exact FakeIP exclusion, if permitted.",
    },
    DiagnosticHint {
        product: "Surge",
        setting: "always-real-ip",
        guidance: "Use only <approved LAN hostname> if a real-IP exception is permitted.",
    },
];

const ROUTE_HINTS: [DiagnosticHint; 2] = [
    DiagnosticHint {
        product: "Mihomo / FlClash",
        setting: "tun.route-exclude-address",
        guidance: "Check the effective route first. If TUN exclusion is permitted and needed, use only <approved peer IP>/32 or /128. DIRECT alone does not exclude a TUN route.",
    },
    DiagnosticHint {
        product: "Surge",
        setting: "tun-excluded-routes",
        guidance: "In Enhanced Mode, check the effective route first. If exclusion is permitted and needed, use only <approved peer IP>/32 or /128.",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProbeThrough {
    TcpReachability,
    TlsSpkiPin,
    DataPlane,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbeAuthorization {
    source: IpAddr,
    destination: SocketAddr,
    through: ProbeThrough,
}

impl ProbeAuthorization {
    pub fn approved(
        source: IpAddr,
        destination: SocketAddr,
        through: ProbeThrough,
    ) -> Result<Self> {
        if !valid_route(source, destination) {
            return Err(NetError::Invalid("diagnostic probe endpoint"));
        }
        Ok(Self {
            source,
            destination,
            through,
        })
    }

    pub fn source(self) -> IpAddr {
        self.source
    }

    pub fn destination(self) -> SocketAddr {
        self.destination
    }
}

pub type ProbeFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait AuthorizedDiagnosticProbes: Send + Sync {
    fn tcp(&self, scope: ProbeAuthorization) -> ProbeFuture<'_, TcpObservation>;
    fn tls_spki_pin(&self, scope: ProbeAuthorization) -> ProbeFuture<'_, TlsObservation>;
    fn data_plane(&self, scope: ProbeAuthorization) -> ProbeFuture<'_, DataPlaneObservation>;
}

#[derive(Clone, Debug)]
pub struct NetworkDiagnostics {
    fake_ip_ranges: Vec<FakeIpCidr>,
}

impl Default for NetworkDiagnostics {
    fn default() -> Self {
        Self::new([FakeIpCidr::default()])
    }
}

impl NetworkDiagnostics {
    pub fn new(ranges: impl IntoIterator<Item = FakeIpCidr>) -> Self {
        Self {
            fake_ip_ranges: ranges.into_iter().collect(),
        }
    }

    pub fn evaluate(&self, observations: &NetworkObservations) -> DiagnosticReport {
        self.report(observations, None)
    }

    pub async fn run_authorized(
        &self,
        observations: &NetworkObservations,
        scope: ProbeAuthorization,
        probes: &(impl AuthorizedDiagnosticProbes + ?Sized),
    ) -> DiagnosticReport {
        let mut fresh = NetworkObservations {
            tcp: TcpObservation::NotObserved,
            tls: TlsObservation::NotObserved,
            data_plane: DataPlaneObservation::NotObserved,
            ..observations.clone()
        };
        let route = route_evidence(&fresh);
        let candidate = candidate_evidence(fresh.candidate);
        let dns = self.dns_evidence(&fresh);
        if fresh.policy != PolicyObservation::Allowed
            || !matches!(
                candidate,
                DiagnosticEvidence::StaticCandidate | DiagnosticEvidence::DiscoveredCandidate
            )
            || !matches!(
                dns,
                DiagnosticEvidence::LiteralAddress | DiagnosticEvidence::ResolvedCandidate
            )
            || route != DiagnosticEvidence::PermittedRoute
        {
            return self.report(&fresh, None);
        }
        if fresh.route
            != (RouteObservation::Permitted {
                destination: scope.destination,
                source: scope.source,
            })
        {
            return self.report(&fresh, Some(DiagnosticEvidence::ProbeScopeMismatch));
        }
        fresh.tcp = tokio::time::timeout(PROBE_TIMEOUT, probes.tcp(scope))
            .await
            .unwrap_or(TcpObservation::TimedOut);
        if fresh.tcp == TcpObservation::Connected && scope.through >= ProbeThrough::TlsSpkiPin {
            fresh.tls = tokio::time::timeout(PROBE_TIMEOUT, probes.tls_spki_pin(scope))
                .await
                .unwrap_or(TlsObservation::TimedOut);
            if fresh.tls == TlsObservation::PinnedHandshakeVerified
                && scope.through == ProbeThrough::DataPlane
            {
                fresh.data_plane = tokio::time::timeout(PROBE_TIMEOUT, probes.data_plane(scope))
                    .await
                    .unwrap_or(DataPlaneObservation::TimedOut);
            }
        }
        self.report(&fresh, None)
    }

    fn is_fake_ip(&self, address: IpAddr) -> bool {
        self.fake_ip_ranges
            .iter()
            .any(|range| range.contains(address))
    }

    fn dns_evidence(&self, observations: &NetworkObservations) -> DiagnosticEvidence {
        use DiagnosticEvidence::*;
        let endpoint = observations
            .candidate
            .endpoint()
            .map(|endpoint| endpoint.ip());
        if endpoint.is_some_and(|address| self.is_fake_ip(address)) {
            return SelectedAddressMatchesFakeIpRange;
        }
        match &observations.dns {
            DnsObservation::NotObserved => NotObserved,
            DnsObservation::LiteralAddress => LiteralAddress,
            DnsObservation::ResolutionFailed => ResolutionFailed,
            DnsObservation::Resolved(addresses) if addresses.is_empty() => ResolutionFailed,
            DnsObservation::Resolved(addresses)
                if addresses.iter().any(|&ip| self.is_fake_ip(ip)) =>
            {
                ResolverAnswerMatchesFakeIpRange
            }
            DnsObservation::Resolved(addresses) => match endpoint {
                Some(address) if addresses.contains(&address) => ResolvedCandidate,
                Some(_) => SelectedAddressNotResolved,
                None => NotObserved,
            },
        }
    }

    fn report(
        &self,
        observations: &NetworkObservations,
        tcp_override: Option<DiagnosticEvidence>,
    ) -> DiagnosticReport {
        use DiagnosticEvidence::*;
        use DiagnosticLayer::*;
        let policy = match observations.policy {
            PolicyObservation::NotObserved => NotObserved,
            PolicyObservation::Allowed => PolicyAllowed,
            PolicyObservation::Denied => PolicyDenied,
        };
        let dns = self.dns_evidence(observations);
        let route = route_evidence(observations);
        let tcp = tcp_override.unwrap_or(match observations.tcp {
            TcpObservation::NotObserved => NotObserved,
            TcpObservation::Connected => TcpConnected,
            TcpObservation::Refused => TcpRefused,
            TcpObservation::TimedOut => TimedOut,
            TcpObservation::Failed => ProbeFailed,
        });
        let tls = match observations.tls {
            TlsObservation::NotObserved => NotObserved,
            TlsObservation::PinnedHandshakeVerified => PinnedHandshakeVerified,
            TlsObservation::PinMismatch => TlsPinMismatch,
            TlsObservation::Rejected => TlsRejected,
            TlsObservation::TimedOut => TimedOut,
            TlsObservation::Failed => ProbeFailed,
        };
        let data_plane = match observations.data_plane {
            DataPlaneObservation::NotObserved => NotObserved,
            DataPlaneObservation::Acknowledged => DataPlaneAcknowledged,
            DataPlaneObservation::Rejected => DataPlaneRejected,
            DataPlaneObservation::TimedOut => TimedOut,
            DataPlaneObservation::Failed => ProbeFailed,
        };
        let mut hints = Vec::new();
        if matches!(
            dns,
            SelectedAddressMatchesFakeIpRange | ResolverAnswerMatchesFakeIpRange
        ) {
            hints.extend(DNS_HINTS);
        }
        if matches!(route, RouteCandidateMismatch | NoRoute | RouteNotPermitted) {
            hints.extend(ROUTE_HINTS);
        }
        DiagnosticReport {
            evaluated_at: Utc::now(),
            layers: [
                step(Policy, policy),
                step(
                    DiscoveryOrStatic,
                    candidate_evidence(observations.candidate),
                ),
                step(DnsAndFakeip, dns),
                step(Route, route),
                step(TcpReachability, tcp),
                step(TlsSpkiPin, tls),
                step(DataPlane, data_plane),
            ],
            hints,
        }
    }
}

fn valid_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => ip.octets()[0] != 0 && !ip.is_multicast() && !ip.is_broadcast(),
        IpAddr::V6(ip) => {
            !ip.is_unspecified() && !ip.is_multicast() && ip.to_ipv4_mapped().is_none()
        }
    }
}

fn valid_endpoint(destination: SocketAddr) -> bool {
    destination.port() != 0
        && valid_ip(destination.ip())
        && match destination {
            SocketAddr::V4(_) => true,
            SocketAddr::V6(address) => {
                !address.ip().is_unicast_link_local() || address.scope_id() != 0
            }
        }
}

fn valid_route(source: IpAddr, destination: SocketAddr) -> bool {
    valid_endpoint(destination) && valid_ip(source) && source.is_ipv4() == destination.is_ipv4()
}

fn candidate_evidence(candidate: CandidateObservation) -> DiagnosticEvidence {
    use DiagnosticEvidence::*;
    if candidate
        .endpoint()
        .is_some_and(|address| !valid_endpoint(address))
    {
        return InvalidCandidate;
    }
    match candidate {
        CandidateObservation::NotObserved => NotObserved,
        CandidateObservation::NotFound => NoCandidate,
        CandidateObservation::Discovered(_) => DiscoveredCandidate,
        CandidateObservation::Static(_) => StaticCandidate,
    }
}

fn route_evidence(observations: &NetworkObservations) -> DiagnosticEvidence {
    use DiagnosticEvidence::*;
    match observations.route {
        RouteObservation::NotObserved => NotObserved,
        RouteObservation::Permitted {
            destination,
            source,
        } => {
            if Some(destination) != observations.candidate.endpoint()
                || !valid_route(source, destination)
            {
                RouteCandidateMismatch
            } else {
                PermittedRoute
            }
        }
        RouteObservation::NoRoute => NoRoute,
        RouteObservation::NotPermitted => RouteNotPermitted,
    }
}

fn step(layer: DiagnosticLayer, evidence: DiagnosticEvidence) -> DiagnosticStep {
    use DiagnosticEvidence::*;
    let status = match evidence {
        NotObserved => DiagnosticStatus::Unknown,
        LiteralAddress => DiagnosticStatus::NotApplicable,
        SelectedAddressMatchesFakeIpRange | ResolverAnswerMatchesFakeIpRange => {
            DiagnosticStatus::Suspected
        }
        PolicyAllowed
        | DiscoveredCandidate
        | StaticCandidate
        | ResolvedCandidate
        | PermittedRoute
        | TcpConnected
        | PinnedHandshakeVerified
        | DataPlaneAcknowledged => DiagnosticStatus::Observed,
        PolicyDenied
        | NoCandidate
        | InvalidCandidate
        | ResolutionFailed
        | SelectedAddressNotResolved
        | RouteCandidateMismatch
        | NoRoute
        | RouteNotPermitted
        | TcpRefused
        | TlsPinMismatch
        | TlsRejected
        | DataPlaneRejected
        | TimedOut
        | ProbeFailed
        | ProbeScopeMismatch => DiagnosticStatus::Failed,
    };
    DiagnosticStep {
        layer,
        status,
        evidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DiagnosticEvidence::*;
    use std::sync::Mutex;

    fn allowed() -> NetworkObservations {
        let destination: SocketAddr = "192.0.2.34:4585".parse().unwrap();
        NetworkObservations {
            policy: PolicyObservation::Allowed,
            candidate: CandidateObservation::Discovered(destination),
            dns: DnsObservation::Resolved(vec![destination.ip()]),
            route: RouteObservation::Permitted {
                destination,
                source: "192.0.2.12".parse().unwrap(),
            },
            ..NetworkObservations::default()
        }
    }

    fn authorization(through: ProbeThrough) -> ProbeAuthorization {
        let RouteObservation::Permitted {
            destination,
            source,
        } = allowed().route
        else {
            unreachable!()
        };
        ProbeAuthorization::approved(source, destination, through).unwrap()
    }

    #[test]
    fn evaluates_seven_layers_without_inferring_data_plane_from_control() {
        let mut observations = allowed();
        observations.tcp = TcpObservation::Connected;
        observations.tls = TlsObservation::PinnedHandshakeVerified;
        let report = NetworkDiagnostics::default().evaluate(&observations);
        assert_eq!(
            report.layers.clone().map(|step| step.layer),
            [
                DiagnosticLayer::Policy,
                DiagnosticLayer::DiscoveryOrStatic,
                DiagnosticLayer::DnsAndFakeip,
                DiagnosticLayer::Route,
                DiagnosticLayer::TcpReachability,
                DiagnosticLayer::TlsSpkiPin,
                DiagnosticLayer::DataPlane,
            ]
        );
        assert_eq!(
            report.layers.map(|step| step.evidence),
            [
                PolicyAllowed,
                DiscoveredCandidate,
                ResolvedCandidate,
                PermittedRoute,
                TcpConnected,
                PinnedHandshakeVerified,
                NotObserved,
            ]
        );
        assert!(report.hints.is_empty());
    }

    #[test]
    fn flags_fake_ip_as_suspicion_and_only_emits_redacted_precise_hints() {
        let mut observations = allowed();
        let address: SocketAddr = "198.18.42.99:4585".parse().unwrap();
        observations.candidate = CandidateObservation::Discovered(address);
        observations.dns = DnsObservation::Resolved(vec![address.ip()]);
        observations.route = RouteObservation::NoRoute;
        observations.tcp = TcpObservation::TimedOut;
        observations.tls = TlsObservation::PinMismatch;
        let report = NetworkDiagnostics::default().evaluate(&observations);
        assert_eq!(report.layers[2].status, DiagnosticStatus::Suspected);
        assert_eq!(report.layers[2].evidence, SelectedAddressMatchesFakeIpRange);
        assert_eq!(report.layers[3].evidence, NoRoute);
        assert_eq!(report.layers[4].evidence, TimedOut);
        assert_eq!(report.layers[5].evidence, TlsPinMismatch);
        let json = serde_json::to_string(&report).unwrap();
        for required in [
            "dns_and_fakeip",
            "fake-ip-filter",
            "route-exclude-address",
            "always-real-ip",
            "tun-excluded-routes",
            "<approved LAN hostname>",
            "<approved peer IP>",
        ] {
            assert!(json.contains(required));
        }
        for secret in ["198.18.42.99", "192.0.2.12", "4585", "intercepted"] {
            assert!(!json.contains(secret));
            assert!(!format!("{report:?}").contains(secret));
        }
    }

    #[test]
    fn recognizes_default_and_configurable_cidrs_including_ipv6() {
        let default = FakeIpCidr::default();
        for address in ["198.18.0.0", "198.18.255.255", "::ffff:198.18.42.99"] {
            assert!(default.contains(address.parse().unwrap()));
        }
        for address in ["198.17.255.255", "198.19.0.0", "2001:db8::1"] {
            assert!(!default.contains(address.parse().unwrap()));
        }
        for invalid in ["198.18.0.0", "198.18.0.0/33", "2001:db8::/129", "abc/12"] {
            assert!(invalid.parse::<FakeIpCidr>().is_err());
        }
        let mut observations = allowed();
        observations.dns = DnsObservation::Resolved(vec!["2001:db8:1234::42".parse().unwrap()]);
        let custom = NetworkDiagnostics::new(["2001:db8:1234::/48".parse().unwrap()]);
        assert_eq!(
            custom.evaluate(&observations).layers[2].evidence,
            ResolverAnswerMatchesFakeIpRange
        );
        assert_eq!(
            NetworkDiagnostics::default().evaluate(&observations).layers[2].evidence,
            SelectedAddressNotResolved
        );
    }

    struct RecordingProbes {
        calls: Mutex<Vec<(DiagnosticLayer, ProbeAuthorization)>>,
        tcp: TcpObservation,
        tls: TlsObservation,
    }

    impl RecordingProbes {
        fn new(tcp: TcpObservation, tls: TlsObservation) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                tcp,
                tls,
            }
        }

        fn record(&self, layer: DiagnosticLayer, scope: ProbeAuthorization) {
            self.calls.lock().unwrap().push((layer, scope));
        }
    }

    impl AuthorizedDiagnosticProbes for RecordingProbes {
        fn tcp(&self, scope: ProbeAuthorization) -> ProbeFuture<'_, TcpObservation> {
            Box::pin(async move {
                self.record(DiagnosticLayer::TcpReachability, scope);
                self.tcp
            })
        }

        fn tls_spki_pin(&self, scope: ProbeAuthorization) -> ProbeFuture<'_, TlsObservation> {
            Box::pin(async move {
                self.record(DiagnosticLayer::TlsSpkiPin, scope);
                self.tls
            })
        }

        fn data_plane(&self, scope: ProbeAuthorization) -> ProbeFuture<'_, DataPlaneObservation> {
            Box::pin(async move {
                self.record(DiagnosticLayer::DataPlane, scope);
                DataPlaneObservation::Acknowledged
            })
        }
    }

    #[tokio::test]
    async fn probes_only_the_authorized_source_destination_and_layers() {
        let scope = authorization(ProbeThrough::DataPlane);
        let probes = RecordingProbes::new(
            TcpObservation::Connected,
            TlsObservation::PinnedHandshakeVerified,
        );
        let diagnostics = NetworkDiagnostics::default();
        let report = diagnostics.run_authorized(&allowed(), scope, &probes).await;
        assert_eq!(
            *probes.calls.lock().unwrap(),
            [
                (DiagnosticLayer::TcpReachability, scope),
                (DiagnosticLayer::TlsSpkiPin, scope),
                (DiagnosticLayer::DataPlane, scope),
            ]
        );
        assert_eq!(report.layers[6].evidence, DataPlaneAcknowledged);
        probes.calls.lock().unwrap().clear();
        let scope = authorization(ProbeThrough::TcpReachability);
        let report = diagnostics.run_authorized(&allowed(), scope, &probes).await;
        assert_eq!(
            *probes.calls.lock().unwrap(),
            [(DiagnosticLayer::TcpReachability, scope)]
        );
        assert_eq!(report.layers[5].evidence, NotObserved);
        assert_eq!(report.layers[6].evidence, NotObserved);
    }

    #[tokio::test]
    async fn never_calls_probes_when_prerequisites_or_scope_do_not_match() {
        let diagnostics = NetworkDiagnostics::default();
        let probes = RecordingProbes::new(
            TcpObservation::Connected,
            TlsObservation::PinnedHandshakeVerified,
        );
        let scope = authorization(ProbeThrough::DataPlane);
        let mut observations = allowed();
        observations.policy = PolicyObservation::Denied;
        let report = diagnostics
            .run_authorized(&observations, scope, &probes)
            .await;
        assert_eq!(report.layers[0].evidence, PolicyDenied);
        assert_eq!(report.layers[4].evidence, NotObserved);
        observations.policy = PolicyObservation::Allowed;
        observations.route = RouteObservation::Permitted {
            destination: scope.destination(),
            source: "192.0.2.56".parse().unwrap(),
        };
        let report = diagnostics
            .run_authorized(&observations, scope, &probes)
            .await;
        assert_eq!(report.layers[4].evidence, ProbeScopeMismatch);
        observations.route = allowed().route;
        let mut destination = scope.destination();
        destination.set_port(destination.port() + 1);
        let mismatch =
            ProbeAuthorization::approved(scope.source(), destination, ProbeThrough::DataPlane)
                .unwrap();
        let report = diagnostics
            .run_authorized(&observations, mismatch, &probes)
            .await;
        assert_eq!(report.layers[4].evidence, ProbeScopeMismatch);
        observations.dns = DnsObservation::Resolved(vec![
            "198.18.0.1".parse().unwrap(),
            scope.destination().ip(),
        ]);
        let report = diagnostics
            .run_authorized(&observations, scope, &probes)
            .await;
        assert_eq!(report.layers[2].evidence, ResolverAnswerMatchesFakeIpRange);
        assert_eq!(report.layers[4].evidence, NotObserved);
        assert!(probes.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn ipv6_link_local_probes_require_an_explicit_destination_scope() {
        let source = "fe80::10".parse().unwrap();
        let invalid = "[fe80::20]:4585".parse().unwrap();
        let scoped = "[fe80::20%3]:4585".parse().unwrap();
        assert!(
            ProbeAuthorization::approved(source, invalid, ProbeThrough::TcpReachability).is_err()
        );
        let scope =
            ProbeAuthorization::approved(source, scoped, ProbeThrough::TcpReachability).unwrap();
        assert_eq!(scope.destination(), scoped);
    }

    #[tokio::test]
    async fn tcp_and_pin_failures_stop_the_active_chain_and_discard_old_success() {
        let mut observations = allowed();
        observations.data_plane = DataPlaneObservation::Acknowledged;
        let scope = authorization(ProbeThrough::DataPlane);
        let diagnostics = NetworkDiagnostics::default();
        let probes = RecordingProbes::new(TcpObservation::Connected, TlsObservation::PinMismatch);
        let report = diagnostics
            .run_authorized(&observations, scope, &probes)
            .await;
        assert_eq!(report.layers[5].evidence, TlsPinMismatch);
        assert_eq!(report.layers[6].evidence, NotObserved);
        assert_eq!(probes.calls.lock().unwrap().len(), 2);
        let probes = RecordingProbes::new(
            TcpObservation::Refused,
            TlsObservation::PinnedHandshakeVerified,
        );
        let report = diagnostics
            .run_authorized(&observations, scope, &probes)
            .await;
        assert_eq!(report.layers[4].evidence, TcpRefused);
        assert_eq!(report.layers[5].evidence, NotObserved);
        assert_eq!(report.layers[6].evidence, NotObserved);
        assert_eq!(probes.calls.lock().unwrap().len(), 1);
    }
}
