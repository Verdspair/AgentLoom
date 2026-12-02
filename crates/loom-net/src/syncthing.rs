use crate::{
    error::{NetError, Result},
    provider::{ConnectivityPolicy, DiscoveryKind, EndpointHint, TransportProtocol},
};
use rand::{RngCore, rngs::OsRng};
use rcgen::{CertificateParams, DnType, ExtendedKeyUsagePurpose, KeyPair};
use reqwest::{Client, Method, redirect::Policy};
use serde::{Deserialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::{self, Write as _},
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write as _},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    time::{Instant, sleep, timeout},
};
use zeroize::Zeroizing;

pub const SYNCTHING_VERSION: &str = "2.1.7";
const CONFIG_VERSION: u8 = 52;
const STATE_MARKER: &str = ".agentloom-syncthing-v1";
const STATE_SIGNATURE: &[u8] = b"agentloom-syncthing-v1\n";
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_PEERS: usize = 64;
const MAX_ADDRESSES: usize = 16;
const MAX_FOLDERS: usize = 128;
const HTTP_TIMEOUT: Duration = Duration::from_secs(2);
const START_TIMEOUT: Duration = Duration::from_secs(15);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct SyncthingDeviceId(String);

impl SyncthingDeviceId {
    pub fn parse(value: &str) -> Result<Self> {
        if value.len() != 63 {
            return Err(NetError::Invalid("Syncthing device ID"));
        }
        let mut plain = Vec::with_capacity(56);
        for (index, ch) in value.bytes().enumerate() {
            if index % 8 == 7 {
                if ch != b'-' {
                    return Err(NetError::Invalid("Syncthing device ID"));
                }
            } else if BASE32.contains(&ch) {
                plain.push(ch);
            } else {
                return Err(NetError::Invalid("Syncthing device ID"));
            }
        }
        if !plain
            .as_chunks::<14>()
            .0
            .iter()
            .all(|part| checksum(&part[..13]) == part[13])
            || !b"AQ".contains(&plain[54])
            || plain
                .iter()
                .enumerate()
                .all(|(i, ch)| i % 14 == 13 || *ch == b'A')
        {
            return Err(NetError::Invalid("Syncthing device ID"));
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn of_certificate(der: &[u8]) -> Self {
        let mut encoded = Vec::with_capacity(52);
        let mut pending = 0u16;
        let mut bits = 0;
        for byte in Sha256::digest(der) {
            pending = (pending << 8) | u16::from(byte);
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                encoded.push(BASE32[usize::from((pending >> bits) & 31)]);
            }
        }
        if bits != 0 {
            encoded.push(BASE32[usize::from((pending << (5 - bits)) & 31)]);
        }
        let mut checked = Vec::with_capacity(56);
        for part in encoded.as_chunks::<13>().0 {
            checked.extend_from_slice(part);
            checked.push(checksum(part));
        }
        let id = checked
            .as_chunks::<7>()
            .0
            .iter()
            .map(|part| std::str::from_utf8(part).expect("base32 ASCII"))
            .collect::<Vec<_>>()
            .join("-");
        Self(id)
    }
}

impl fmt::Debug for SyncthingDeviceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("SyncthingDeviceId")
            .field(&self.0)
            .finish()
    }
}

fn checksum(part: &[u8]) -> u8 {
    let sum: usize = part
        .iter()
        .enumerate()
        .map(|(i, ch)| {
            let digit = BASE32.iter().position(|c| c == ch).expect("base32 ASCII");
            let product = digit * (1 + i % 2);
            product / 32 + product % 32
        })
        .sum();
    BASE32[(32 - sum % 32) % 32]
}

#[derive(Clone, Debug)]
pub struct SyncthingPeer {
    pub id: SyncthingDeviceId,
    pub addresses: Vec<SocketAddr>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FolderDirection {
    Outbox,
    Inbox,
}

impl FolderDirection {
    fn directory(self) -> &'static str {
        match self {
            Self::Outbox => "outbox",
            Self::Inbox => "inbox",
        }
    }

    fn syncthing_type(self) -> &'static str {
        match self {
            Self::Outbox => "sendonly",
            Self::Inbox => "receiveonly",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SyncthingFolder {
    pub id: String,
    pub direction: FolderDirection,
    pub peers: BTreeSet<SyncthingDeviceId>,
}

#[derive(Clone, Debug)]
pub struct SyncthingConfig {
    pub listen: SocketAddr,
    pub peers: Vec<SyncthingPeer>,
    pub folders: Vec<SyncthingFolder>,
}

impl SyncthingConfig {
    pub fn validate(&self) -> Result<()> {
        validate_endpoint(self.listen)?;
        if self.peers.len() > MAX_PEERS || self.folders.len() > MAX_FOLDERS {
            return Err(NetError::RateLimited);
        }
        let mut ids = BTreeSet::new();
        for peer in &self.peers {
            if !ids.insert(&peer.id)
                || peer.addresses.is_empty()
                || peer.addresses.len() > MAX_ADDRESSES
                || peer.addresses.iter().collect::<BTreeSet<_>>().len() != peer.addresses.len()
            {
                return Err(NetError::Invalid("Syncthing peer configuration"));
            }
            for address in &peer.addresses {
                validate_endpoint(*address)?;
                if *address == self.listen {
                    return Err(NetError::Invalid("Syncthing peer equals listener"));
                }
            }
        }
        let mut folders = BTreeSet::new();
        for folder in &self.folders {
            validate_folder_id(&folder.id)?;
            if !folders.insert(&folder.id)
                || folder.peers.is_empty()
                || !folder.peers.iter().all(|peer| ids.contains(peer))
            {
                return Err(NetError::Invalid("Syncthing folder configuration"));
            }
        }
        Ok(())
    }

    pub fn validate_policy(&self, policy: &ConnectivityPolicy) -> Result<()> {
        self.validate()?;
        if !policy.allows_listener(self.listen, TransportProtocol::DataTcp) {
            return Err(NetError::PolicyDenied);
        }
        for peer in &self.peers {
            for address in &peer.addresses {
                let endpoint = EndpointHint {
                    address: *address,
                    source: DiscoveryKind::Static,
                    interface: self.listen.ip(),
                    expires_at: None,
                    capability_bits: 0,
                };
                if !policy.allows_endpoint(&endpoint, TransportProtocol::DataTcp) {
                    return Err(NetError::PolicyDenied);
                }
            }
        }
        Ok(())
    }
}

fn validate_folder_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        || !id
            .bytes()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'-')
    {
        return Err(NetError::Invalid("Syncthing folder ID"));
    }
    Ok(())
}

fn validate_endpoint(addr: SocketAddr) -> Result<()> {
    if addr.port() == 0 {
        return Err(NetError::Invalid("Syncthing TCP port"));
    }
    let allowed = match addr {
        SocketAddr::V4(addr) => {
            let ip = addr.ip();
            !ip.is_unspecified()
                && !ip.is_multicast()
                && !ip.is_broadcast()
                && ip.octets()[0] != 0
                && ip.octets()[0] < 224
        }
        SocketAddr::V6(addr) => {
            let ip = addr.ip();
            !ip.is_unspecified()
                && !ip.is_multicast()
                && ip.to_ipv4_mapped().is_none()
                && addr.flowinfo() == 0
                && addr.scope_id() == 0
                && !ip.is_unicast_link_local()
        }
    };
    if !allowed {
        return Err(NetError::PolicyDenied);
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyncthingStatus {
    pub device_id: SyncthingDeviceId,
    pub listener: SocketAddr,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyncthingConnection {
    pub device_id: SyncthingDeviceId,
    pub connected: bool,
    pub remote_address: Option<SocketAddr>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyncthingDevice {
    pub id: SyncthingDeviceId,
    pub paused: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyncthingFolderStatus {
    pub id: String,
    pub direction: FolderDirection,
    pub paused: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SyncthingCompletion {
    pub completion: f64,
    pub global_bytes: u64,
    pub need_bytes: u64,
    pub global_items: u64,
    pub need_items: u64,
    pub need_deletes: u64,
}

pub struct SyncthingManager {
    binary: PathBuf,
    root: PathBuf,
    home: PathBuf,
    config: SyncthingConfig,
    local_id: SyncthingDeviceId,
    _lock: File,
    instance: Option<Running>,
}

struct Running {
    child: Child,
    rest: Rest,
}

impl SyncthingManager {
    pub fn new(
        binary: impl AsRef<Path>,
        root: impl AsRef<Path>,
        config: SyncthingConfig,
    ) -> Result<Self> {
        config.validate()?;
        let binary = binary.as_ref();
        let root = root.as_ref();
        if !binary.is_absolute()
            || !root.is_absolute()
            || root.file_name().is_none()
            || root
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
        {
            return Err(NetError::Invalid(
                "absolute Syncthing binary and state paths",
            ));
        }
        let binary = fs::canonicalize(binary)?;
        if !binary.is_file() {
            return Err(NetError::Invalid("Syncthing executable"));
        }
        create_private_dir(root)?;
        let root = fs::canonicalize(root)?;
        let lock = open_state_lock(&root)?;
        let home = root.join("sidecar");
        validate_tree(&home)?;
        create_private_dir(&home)?;
        let local_cert = ensure_certificate(&home, "cert.pem", "key.pem", false)?;
        let local_id = SyncthingDeviceId::of_certificate(&local_cert);
        if config.peers.iter().any(|peer| peer.id == local_id) {
            return Err(NetError::Invalid("Syncthing peer equals local identity"));
        }
        for direction in [FolderDirection::Inbox, FolderDirection::Outbox] {
            create_private_dir(&root.join(direction.directory()))?;
        }
        let manager = Self {
            binary,
            root,
            home,
            config,
            local_id,
            _lock: lock,
            instance: None,
        };
        manager.prepare_folders()?;
        Ok(manager)
    }

    pub fn new_with_policy(
        binary: impl AsRef<Path>,
        root: impl AsRef<Path>,
        config: SyncthingConfig,
        policy: &ConnectivityPolicy,
    ) -> Result<Self> {
        config.validate_policy(policy)?;
        Self::new(binary, root, config)
    }

    pub fn device_id(&self) -> &SyncthingDeviceId {
        &self.local_id
    }

    pub fn folder_path(&self, id: &str) -> Result<PathBuf> {
        let folder = self.folder(id)?;
        let base = self.root.join(folder.direction.directory());
        validate_private_dir(&self.root)?;
        validate_private_dir(&base)?;
        let path = base.join(&folder.id);
        validate_private_dir(&path)?;
        Ok(path)
    }

    pub async fn start(&mut self) -> Result<()> {
        if let Some(running) = &mut self.instance {
            if running.child.try_wait()?.is_none() {
                return Err(NetError::Conflict);
            }
            self.instance = None;
        }
        validate_private_dir(&self.root)?;
        validate_private_dir(&self.home)?;
        validate_tree(&self.home)?;
        let cert = ensure_certificate(&self.home, "cert.pem", "key.pem", false)?;
        if SyncthingDeviceId::of_certificate(&cert) != self.local_id {
            return Err(NetError::Authentication);
        }
        self.prepare_folders()?;
        let version = timeout(
            HTTP_TIMEOUT,
            self.command()
                .arg("--version")
                .stdout(Stdio::piped())
                .output(),
        )
        .await
        .map_err(|_| NetError::Timeout)??;
        let text = std::str::from_utf8(&version.stdout).map_err(|_| NetError::Protocol)?;
        let mut words = text.split_whitespace();
        if !version.status.success()
            || words.next() != Some("syncthing")
            || words.next().and_then(|value| value.strip_prefix('v')) != Some(SYNCTHING_VERSION)
        {
            return Err(NetError::Invalid("Syncthing executable version"));
        }
        let cert = ensure_certificate(&self.home, "https-cert.pem", "https-key.pem", true)?;
        let api_key = Zeroizing::new(hex::encode(random_bytes::<32>()?));
        let gui_listener = self.reserve_gui_port()?;
        let gui_address = gui_listener.local_addr()?;
        let xml = Zeroizing::new(render_config(
            &self.config,
            &self.root,
            &self.local_id,
            gui_address,
            &api_key,
        )?);
        replace_config(&self.home, xml.as_bytes())?;
        let rest = Rest::new(gui_address, api_key, &cert)?;
        drop(gui_listener);
        let child = self
            .command()
            .args(["serve", "--home"])
            .arg(&self.home)
            .args([
                "--no-browser",
                "--no-port-probing",
                "--no-restart",
                "--no-upgrade",
                "--log-file=-",
            ])
            .env("STMONITORED", "true")
            .spawn()?;
        let mut running = Running { child, rest };
        match self.wait_for_start(&mut running).await {
            Ok(()) => {
                self.instance = Some(running);
                Ok(())
            }
            Err(error) => {
                let _ = running.child.kill().await;
                Err(error)
            }
        }
    }

    pub async fn stop(&mut self) -> Result<()> {
        let Some(mut running) = self.instance.take() else {
            return Ok(());
        };
        if running.child.try_wait()?.is_some() {
            return Ok(());
        }
        if running.rest.shutdown().await.is_ok()
            && timeout(STOP_TIMEOUT, running.child.wait())
                .await
                .is_ok_and(|result| result.is_ok())
        {
            return Ok(());
        }
        running.child.kill().await?;
        Ok(())
    }

    pub async fn health(&mut self) -> Result<()> {
        if self
            .instance
            .as_mut()
            .ok_or(NetError::Unavailable)?
            .child
            .try_wait()?
            .is_some()
        {
            return Err(NetError::Unavailable);
        }
        self.status().await.map(|_| ())
    }

    pub async fn status(&self) -> Result<SyncthingStatus> {
        let rest = self.rest()?;
        self.read_status(rest).await
    }

    pub async fn connections(&self) -> Result<Vec<SyncthingConnection>> {
        let raw: RawConnections = self.rest()?.get("/rest/system/connections", &[]).await?;
        if raw.connections.iter().any(|(id, state)| {
            state.connected && !self.config.peers.iter().any(|peer| peer.id.as_str() == id)
        }) {
            return Err(NetError::PolicyDenied);
        }
        self.config
            .peers
            .iter()
            .map(|peer| {
                let state = raw.connections.get(peer.id.as_str());
                let connected = state.is_some_and(|state| state.connected);
                let remote_address = if let Some(state) = state.filter(|state| state.connected) {
                    let address: SocketAddr =
                        state.address.parse().map_err(|_| NetError::Protocol)?;
                    let allowed = match state.kind.as_str() {
                        "tcp-client" => peer.addresses.contains(&address),
                        "tcp-server" => peer
                            .addresses
                            .iter()
                            .any(|approved| approved.ip() == address.ip()),
                        _ => false,
                    };
                    if !allowed {
                        return Err(NetError::PolicyDenied);
                    }
                    Some(address)
                } else {
                    None
                };
                Ok(SyncthingConnection {
                    device_id: peer.id.clone(),
                    connected,
                    remote_address,
                })
            })
            .collect()
    }

    pub async fn devices(&self) -> Result<Vec<SyncthingDevice>> {
        let raw: Vec<RawDevice> = self.rest()?.get("/rest/config/devices", &[]).await?;
        self.check_devices(raw)
    }

    pub async fn folders(&self) -> Result<Vec<SyncthingFolderStatus>> {
        let raw: Vec<RawFolder> = self.rest()?.get("/rest/config/folders", &[]).await?;
        self.check_folders(raw)
    }

    pub async fn completion(
        &self,
        folder: &str,
        peer: &SyncthingDeviceId,
    ) -> Result<SyncthingCompletion> {
        if !self.folder(folder)?.peers.contains(peer) {
            return Err(NetError::PolicyDenied);
        }
        let result: SyncthingCompletion = self
            .rest()?
            .get(
                "/rest/db/completion",
                &[("folder", folder), ("device", peer.as_str())],
            )
            .await?;
        if !(0.0..=100.0).contains(&result.completion) {
            return Err(NetError::Protocol);
        }
        Ok(result)
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.binary);
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("XDG_CONFIG_HOME", &self.home)
            .env("XDG_STATE_HOME", &self.home)
            .env("XDG_DATA_HOME", &self.home)
            .env("XDG_CACHE_HOME", &self.home)
            .env("TMPDIR", &self.home)
            .env("TEMP", &self.home)
            .env("TMP", &self.home)
            .current_dir(&self.home)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn folder(&self, id: &str) -> Result<&SyncthingFolder> {
        validate_folder_id(id)?;
        self.config
            .folders
            .iter()
            .find(|folder| folder.id == id)
            .ok_or(NetError::PolicyDenied)
    }

    fn prepare_folders(&self) -> Result<()> {
        for folder in &self.config.folders {
            let base = self.root.join(folder.direction.directory());
            validate_private_dir(&base)?;
            let path = base.join(&folder.id);
            validate_tree(&path)?;
            create_private_dir(&path)?;
        }
        Ok(())
    }

    fn rest(&self) -> Result<&Rest> {
        Ok(&self.instance.as_ref().ok_or(NetError::Unavailable)?.rest)
    }

    fn reserve_gui_port(&self) -> Result<TcpListener> {
        for _ in 0..16 {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
            let port = listener.local_addr()?.port();
            if port != self.config.listen.port()
                && !self.config.peers.iter().any(|peer| {
                    peer.addresses
                        .iter()
                        .any(|address| address.ip().is_loopback() && address.port() == port)
                })
            {
                return Ok(listener);
            }
        }
        Err(NetError::Unavailable)
    }

    async fn wait_for_start(&self, running: &mut Running) -> Result<()> {
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if running.child.try_wait()?.is_some() {
                return Err(NetError::Unavailable);
            }
            match self.read_status(&running.rest).await {
                Ok(_) => {
                    let devices = running.rest.get("/rest/config/devices", &[]).await?;
                    let folders = running.rest.get("/rest/config/folders", &[]).await?;
                    self.check_devices(devices)?;
                    self.check_folders(folders)?;
                    return Ok(());
                }
                Err(NetError::Unavailable | NetError::Timeout | NetError::Http(_))
                    if Instant::now() < deadline =>
                {
                    sleep(Duration::from_millis(100)).await
                }
                Err(NetError::Unavailable | NetError::Timeout | NetError::Http(_)) => {
                    return Err(NetError::Timeout);
                }
                Err(error) => return Err(error),
            }
        }
    }

    async fn read_status(&self, rest: &Rest) -> Result<SyncthingStatus> {
        let raw: RawStatus = rest.get("/rest/system/status", &[]).await?;
        let my_id = SyncthingDeviceId::parse(&raw.my_id).map_err(|_| NetError::Protocol)?;
        if my_id != self.local_id {
            return Err(NetError::Authentication);
        }
        let expected = tcp_address(self.config.listen);
        if raw.discovery_enabled
            || raw.gui_address_used != rest.address
            || raw.listeners.len() > 1
            || raw.listeners.keys().any(|address| address != &expected)
        {
            return Err(NetError::PolicyDenied);
        }
        let listener = raw.listeners.get(&expected).ok_or(NetError::Unavailable)?;
        if listener
            .lan_addresses
            .iter()
            .chain(&listener.wan_addresses)
            .any(|address| address != &expected)
        {
            return Err(NetError::PolicyDenied);
        }
        if listener
            .error
            .as_ref()
            .is_some_and(|error| !error.is_empty())
            || !listener
                .lan_addresses
                .iter()
                .any(|address| address == &expected)
        {
            return Err(NetError::Unavailable);
        }
        Ok(SyncthingStatus {
            device_id: my_id,
            listener: self.config.listen,
        })
    }

    fn check_devices(&self, devices: Vec<RawDevice>) -> Result<Vec<SyncthingDevice>> {
        if devices.len() != self.config.peers.len() + 1 {
            return Err(NetError::PolicyDenied);
        }
        let mut ids = BTreeSet::new();
        let mut result = Vec::new();
        for device in devices {
            let id = SyncthingDeviceId::parse(&device.id).map_err(|_| NetError::Protocol)?;
            if device.introducer
                || device.auto_accept_folders
                || device.remote_gui_port != 0
                || !ids.insert(id.clone())
            {
                return Err(NetError::PolicyDenied);
            }
            if id == self.local_id {
                continue;
            }
            let peer = self
                .config
                .peers
                .iter()
                .find(|peer| peer.id == id)
                .ok_or(NetError::PolicyDenied)?;
            if device.addresses.into_iter().collect::<BTreeSet<_>>()
                != peer
                    .addresses
                    .iter()
                    .map(|address| tcp_address(*address))
                    .collect()
                || device
                    .allowed_networks
                    .into_iter()
                    .flatten()
                    .collect::<BTreeSet<_>>()
                    != approved_networks(peer)
            {
                return Err(NetError::PolicyDenied);
            }
            result.push(SyncthingDevice {
                id,
                paused: device.paused,
            });
        }
        if !ids.contains(&self.local_id) {
            return Err(NetError::PolicyDenied);
        }
        Ok(result)
    }

    fn check_folders(&self, folders: Vec<RawFolder>) -> Result<Vec<SyncthingFolderStatus>> {
        if folders.len() != self.config.folders.len() {
            return Err(NetError::PolicyDenied);
        }
        let mut ids = BTreeSet::new();
        folders
            .into_iter()
            .map(|raw| {
                let folder = self.folder(&raw.id)?;
                let members: BTreeSet<_> =
                    raw.devices.into_iter().map(|device| device.id).collect();
                let expected_members: BTreeSet<_> = folder
                    .peers
                    .iter()
                    .chain([&self.local_id])
                    .map(|peer| peer.as_str().to_owned())
                    .collect();
                if !ids.insert(folder.id.clone())
                    || raw.kind != folder.direction.syncthing_type()
                    || raw.path != path_text(&self.folder_path(&folder.id)?)?
                    || raw.rescan_interval_s != 0
                    || raw.fs_watcher_enabled != (folder.direction == FolderDirection::Outbox)
                    || members != expected_members
                {
                    return Err(NetError::PolicyDenied);
                }
                Ok(SyncthingFolderStatus {
                    id: raw.id,
                    direction: folder.direction,
                    paused: raw.paused,
                })
            })
            .collect()
    }
}

struct Rest {
    client: Client,
    origin: String,
    api_key: reqwest::header::HeaderValue,
    address: SocketAddr,
}

impl Rest {
    fn new(address: SocketAddr, api_key: Zeroizing<String>, cert: &[u8]) -> Result<Self> {
        if address.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) || address.port() == 0 {
            return Err(NetError::PolicyDenied);
        }
        let cert = reqwest::Certificate::from_der(cert).map_err(|_| NetError::Authentication)?;
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .https_only(true)
            .tls_built_in_root_certs(false)
            .add_root_certificate(cert)
            .connect_timeout(HTTP_TIMEOUT)
            .timeout(HTTP_TIMEOUT)
            .build()?;
        let mut api_key =
            reqwest::header::HeaderValue::from_str(&api_key).map_err(|_| NetError::Protocol)?;
        api_key.set_sensitive(true);
        Ok(Self {
            client,
            origin: format!("https://{address}"),
            api_key,
            address,
        })
    }

    async fn request(
        &self,
        method: Method,
        path: &'static str,
        query: &[(&str, &str)],
    ) -> Result<reqwest::Response> {
        let response = self
            .client
            .request(method, format!("{}{path}", self.origin))
            .header("X-API-Key", self.api_key.clone())
            .query(query)
            .send()
            .await?;
        match response.status().as_u16() {
            200..=299 => Ok(response),
            401 | 403 => Err(NetError::Authentication),
            404 | 409 | 500..=599 => Err(NetError::Unavailable),
            _ => Err(NetError::Protocol),
        }
    }

    async fn get<T: DeserializeOwned>(
        &self,
        path: &'static str,
        query: &[(&str, &str)],
    ) -> Result<T> {
        let mut response = self.request(Method::GET, path, query).await?;
        if response
            .content_length()
            .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
        {
            return Err(NetError::RateLimited);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(NetError::RateLimited);
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&body).map_err(|_| NetError::Protocol)
    }

    async fn shutdown(&self) -> Result<()> {
        self.request(Method::POST, "/rest/system/shutdown", &[])
            .await
            .map(|_| ())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawStatus {
    #[serde(rename = "myID")]
    my_id: String,
    #[serde(rename = "connectionServiceStatus")]
    listeners: BTreeMap<String, RawListener>,
    gui_address_used: SocketAddr,
    #[serde(default)]
    discovery_enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawListener {
    error: Option<String>,
    lan_addresses: Vec<String>,
    wan_addresses: Vec<String>,
}

#[derive(Deserialize)]
struct RawConnections {
    connections: BTreeMap<String, RawConnection>,
}

#[derive(Deserialize)]
struct RawConnection {
    connected: bool,
    address: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDevice {
    #[serde(rename = "deviceID")]
    id: String,
    addresses: Vec<String>,
    allowed_networks: Option<Vec<String>>,
    introducer: bool,
    auto_accept_folders: bool,
    paused: bool,
    #[serde(rename = "remoteGUIPort")]
    remote_gui_port: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFolder {
    id: String,
    path: String,
    #[serde(rename = "type")]
    kind: String,
    rescan_interval_s: u32,
    fs_watcher_enabled: bool,
    paused: bool,
    devices: Vec<RawFolderDevice>,
}

#[derive(Deserialize)]
struct RawFolderDevice {
    #[serde(rename = "deviceID")]
    id: String,
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| NetError::Unavailable)?;
    Ok(bytes)
}

fn tcp_address(address: SocketAddr) -> String {
    format!("tcp://{address}")
}

fn approved_networks(peer: &SyncthingPeer) -> BTreeSet<String> {
    peer.addresses
        .iter()
        .map(|address| {
            format!(
                "{}/{}",
                address.ip(),
                if address.is_ipv4() { 32 } else { 128 }
            )
        })
        .collect()
}

fn path_text(path: &Path) -> Result<&str> {
    let text = path
        .to_str()
        .ok_or(NetError::Invalid("Syncthing state path encoding"))?;
    if text.chars().any(char::is_control) {
        return Err(NetError::Invalid("Syncthing state path characters"));
    }
    Ok(text)
}

fn xml_path(path: &Path) -> Result<String> {
    let text = path_text(path)?;
    Ok(text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;"))
}

fn render_config(
    config: &SyncthingConfig,
    root: &Path,
    local_id: &SyncthingDeviceId,
    gui: SocketAddr,
    key: &str,
) -> Result<String> {
    let mut xml = format!("<configuration version=\"{CONFIG_VERSION}\">\n");
    let local = local_id.as_str();
    writeln!(xml, "  <device id=\"{local}\" name=\"AgentLoom\" introducer=\"false\"><address>{}</address><autoAcceptFolders>false</autoAcceptFolders><remoteGUIPort>0</remoteGUIPort></device>", tcp_address(config.listen)).unwrap();
    for peer in &config.peers {
        writeln!(
            xml,
            "  <device id=\"{}\" introducer=\"false\">",
            peer.id.as_str()
        )
        .unwrap();
        for address in &peer.addresses {
            writeln!(xml, "    <address>{}</address>", tcp_address(*address)).unwrap();
        }
        for network in approved_networks(peer) {
            writeln!(xml, "    <allowedNetwork>{network}</allowedNetwork>").unwrap();
        }
        xml.push_str("    <autoAcceptFolders>false</autoAcceptFolders><remoteGUIPort>0</remoteGUIPort>\n  </device>\n");
    }
    for folder in &config.folders {
        let path = xml_path(&root.join(folder.direction.directory()).join(&folder.id))?;
        let watcher = folder.direction == FolderDirection::Outbox;
        writeln!(xml, "  <folder id=\"{}\" path=\"{path}\" type=\"{}\" rescanIntervalS=\"0\" fsWatcherEnabled=\"{watcher}\" ignorePerms=\"true\">", folder.id, folder.direction.syncthing_type()).unwrap();
        writeln!(xml, "    <device id=\"{local}\"/>").unwrap();
        for peer in &folder.peers {
            writeln!(xml, "    <device id=\"{}\"/>", peer.as_str()).unwrap();
        }
        xml.push_str("  </folder>\n");
    }
    let unreachable_password = format!(
        "$2a$10${}.{}.",
        hex::encode(random_bytes::<10>()?) + "A",
        hex::encode(random_bytes::<15>()?)
    );
    writeln!(xml, "  <gui enabled=\"true\" tls=\"true\"><address>{gui}</address><user>agentloom-sidecar</user><password>{unreachable_password}</password><apikey>{key}</apikey><insecureAdminAccess>false</insecureAdminAccess><insecureSkipHostcheck>false</insecureSkipHostcheck><insecureAllowFrameLoading>false</insecureAllowFrameLoading><metricsWithoutAuth>false</metricsWithoutAuth></gui>").unwrap();
    writeln!(
        xml,
        "  <options><listenAddress>{}</listenAddress>",
        tcp_address(config.listen)
    )
    .unwrap();
    xml.push_str("    <globalAnnounceEnabled>false</globalAnnounceEnabled><globalAnnounceServer></globalAnnounceServer><localAnnounceEnabled>false</localAnnounceEnabled><announceLANAddresses>false</announceLANAddresses><relaysEnabled>false</relaysEnabled><natEnabled>false</natEnabled><natLeaseMinutes>0</natLeaseMinutes><natRenewalMinutes>0</natRenewalMinutes><natTimeoutSeconds>0</natTimeoutSeconds><stunKeepaliveStartS>0</stunKeepaliveStartS><stunKeepaliveMinS>0</stunKeepaliveMinS><stunServer></stunServer><urAccepted>-1</urAccepted><urURL></urURL><crashReportingEnabled>false</crashReportingEnabled><crashReportingURL></crashReportingURL><autoUpgradeIntervalH>0</autoUpgradeIntervalH><upgradeToPreReleases>false</upgradeToPreReleases><releasesURL></releasesURL><startBrowser>false</startBrowser><overwriteRemoteDeviceNamesOnConnect>false</overwriteRemoteDeviceNamesOnConnect></options>\n");
    xml.push_str("  <defaults><folder type=\"receiveonly\" rescanIntervalS=\"0\" fsWatcherEnabled=\"false\"/><device introducer=\"false\"><autoAcceptFolders>false</autoAcceptFolders><remoteGUIPort>0</remoteGUIPort></device></defaults>\n</configuration>\n");
    Ok(xml)
}

fn ensure_certificate(dir: &Path, cert_name: &str, key_name: &str, gui: bool) -> Result<Vec<u8>> {
    use rustls::pki_types::{CertificateDer, pem::PemObject};
    let cert_path = dir.join(cert_name);
    let key_path = dir.join(key_name);
    match (existing_regular(&cert_path)?, existing_regular(&key_path)?) {
        (Some(_), Some(key_meta)) => {
            ensure_private_file(&key_meta)?;
            let pem = read_small(&cert_path, 32 * 1024)?;
            let cert =
                CertificateDer::from_pem_slice(&pem).map_err(|_| NetError::Authentication)?;
            Ok(cert.to_vec())
        }
        (None, None) => {
            let key = KeyPair::generate().map_err(|_| NetError::Unavailable)?;
            let mut params = CertificateParams::new(if gui {
                vec!["127.0.0.1".to_owned()]
            } else {
                Vec::new()
            })
            .map_err(|_| NetError::Unavailable)?;
            params
                .distinguished_name
                .push(DnType::CommonName, "syncthing");
            params
                .extended_key_usages
                .push(ExtendedKeyUsagePurpose::ServerAuth);
            if !gui {
                params
                    .extended_key_usages
                    .push(ExtendedKeyUsagePurpose::ClientAuth);
            }
            let cert = params
                .self_signed(&key)
                .map_err(|_| NetError::Unavailable)?;
            write_new_file(&key_path, Zeroizing::new(key.serialize_pem()).as_bytes())?;
            if let Err(error) = write_new_file(&cert_path, cert.pem().as_bytes()) {
                let _ = fs::remove_file(&key_path);
                return Err(error);
            }
            Ok(cert.der().to_vec())
        }
        _ => Err(NetError::Authentication),
    }
}

fn replace_config(home: &Path, data: &[u8]) -> Result<()> {
    let path = home.join("config.xml");
    if let Some(meta) = existing_regular(&path)? {
        ensure_private_file(&meta)?;
    }
    let staging = home.join(format!(
        ".config-{}.tmp",
        hex::encode(random_bytes::<16>()?)
    ));
    write_new_file(&staging, data)?;
    if let Err(error) = fs::rename(&staging, &path) {
        let _ = fs::remove_file(&staging);
        return Err(error.into());
    }
    Ok(())
}

fn validate_tree(root: &Path) -> Result<()> {
    let mut stack = vec![root.to_owned()];
    while let Some(path) = stack.pop() {
        let Some(metadata) = optional_meta(&path)? else {
            continue;
        };
        if is_link(&metadata) {
            return Err(NetError::PolicyDenied);
        }
        if metadata.is_dir() {
            for entry in fs::read_dir(path)? {
                stack.push(entry?.path());
            }
        } else if !metadata.is_file() || is_hard_link(&metadata) {
            return Err(NetError::PolicyDenied);
        }
    }
    Ok(())
}

fn create_private_dir(path: &Path) -> Result<()> {
    if optional_meta(path)?.is_none() {
        let mut builder = DirBuilder::new();
        make_private_dir(&mut builder, path)?;
    }
    validate_private_dir(path)
}

fn validate_private_dir(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err(NetError::PolicyDenied);
    }
    ensure_private_dir(path, &metadata)
}

fn existing_regular(path: &Path) -> Result<Option<fs::Metadata>> {
    match optional_meta(path)? {
        Some(meta) if !meta.is_file() || is_link(&meta) || is_hard_link(&meta) => {
            Err(NetError::PolicyDenied)
        }
        metadata => Ok(metadata),
    }
}

fn optional_meta(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn open_state_lock(root: &Path) -> Result<File> {
    const LOCK: &str = ".manager.lock";
    let marker_path = root.join(STATE_MARKER);
    let lock_path = root.join(LOCK);
    let existing_marker = existing_regular(&marker_path)?;
    if existing_marker.is_none() {
        for entry in fs::read_dir(root)? {
            if entry?.file_name() != LOCK {
                return Err(NetError::PolicyDenied);
            }
        }
    }
    let lock = if let Some(meta) = existing_regular(&lock_path)? {
        ensure_private_file(&meta)?;
        OpenOptions::new().read(true).write(true).open(&lock_path)?
    } else {
        new_file(&lock_path)?
    };
    lock.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => NetError::Conflict,
        fs::TryLockError::Error(error) => error.into(),
    })?;
    if let Some(meta) = existing_marker {
        ensure_private_file(&meta)?;
        if read_small(&marker_path, 128)? != STATE_SIGNATURE {
            return Err(NetError::PolicyDenied);
        }
    } else {
        write_new_file(&marker_path, STATE_SIGNATURE)?;
    }
    Ok(lock)
}

fn read_small(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut contents = Vec::new();
    File::open(path)?
        .take((limit + 1) as u64)
        .read_to_end(&mut contents)?;
    if contents.len() > limit {
        return Err(NetError::RateLimited);
    }
    Ok(contents)
}

fn new_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

fn write_new_file(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = new_file(path)?;
    if let Err(error) = file.write_all(data).and_then(|_| file.sync_all()) {
        let _ = fs::remove_file(path);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(unix)]
fn make_private_dir(builder: &mut DirBuilder, path: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    match builder.mode(0o700).create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
fn ensure_private_dir(_: &Path, meta: &fs::Metadata) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(NetError::PolicyDenied);
    }
    Ok(())
}

#[cfg(unix)]
fn ensure_private_file(meta: &fs::Metadata) -> Result<()> {
    ensure_private_dir(Path::new(""), meta)
}

#[cfg(unix)]
fn is_hard_link(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.nlink() != 1
}

#[cfg(not(unix))]
fn make_private_dir(_: &mut DirBuilder, _: &Path) -> Result<()> {
    Err(NetError::Unavailable)
}

#[cfg(not(unix))]
fn ensure_private_dir(_: &Path, _: &fs::Metadata) -> Result<()> {
    Err(NetError::Unavailable)
}

#[cfg(not(unix))]
fn ensure_private_file(_: &fs::Metadata) -> Result<()> {
    Err(NetError::Unavailable)
}

#[cfg(not(unix))]
fn is_hard_link(_: &fs::Metadata) -> bool {
    true
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn minimal() -> SyncthingConfig {
        SyncthingConfig {
            listen: "127.0.0.1:40210".parse().unwrap(),
            peers: Vec::new(),
            folders: Vec::new(),
        }
    }

    fn configured(
        listen: SocketAddr,
        peer_address: SocketAddr,
        peer: SyncthingDeviceId,
        direction: FolderDirection,
    ) -> SyncthingConfig {
        SyncthingConfig {
            listen,
            peers: vec![SyncthingPeer {
                id: peer.clone(),
                addresses: vec![peer_address],
            }],
            folders: vec![SyncthingFolder {
                id: "opaque-copy".to_owned(),
                direction,
                peers: BTreeSet::from([peer]),
            }],
        }
    }

    #[test]
    fn exact_tcp_and_folder_scope() {
        let mut config = configured(
            "127.0.0.1:40210".parse().unwrap(),
            "127.0.0.1:40211".parse().unwrap(),
            SyncthingDeviceId::of_certificate(b"device"),
            FolderDirection::Outbox,
        );
        assert!(config.validate().is_ok());
        for value in [
            "0.0.0.0:40210",
            "127.0.0.1:0",
            "224.0.0.1:40210",
            "255.255.255.255:40210",
            "[::]:40210",
            "[::ffff:127.0.0.1]:40210",
            "[fe80::10%3]:40210",
        ] {
            assert!(
                validate_endpoint(value.parse().unwrap()).is_err(),
                "{value}"
            );
        }
        for value in ["localhost:40210", "tcp://127.0.0.1:40210", "dynamic"] {
            assert!(value.parse::<SocketAddr>().is_err());
        }
        let mut policy = ConnectivityPolicy::default();
        policy.approve_interface(config.listen.ip()).unwrap();
        policy
            .approve_port(TransportProtocol::DataTcp, config.listen.port())
            .unwrap();
        policy
            .approve_port(
                TransportProtocol::DataTcp,
                config.peers[0].addresses[0].port(),
            )
            .unwrap();
        assert!(matches!(
            config.validate_policy(&policy),
            Err(NetError::PolicyDenied)
        ));
        policy
            .approve_static_endpoint(config.peers[0].addresses[0])
            .unwrap();
        assert!(config.validate_policy(&policy).is_ok());
        config.folders[0].id = "../../private".to_owned();
        assert!(config.validate().is_err());
    }

    #[test]
    fn canonical_device_id_checksums() {
        let id = SyncthingDeviceId::of_certificate(b"device");
        assert_eq!(SyncthingDeviceId::parse(id.as_str()).unwrap(), id);
        let mut changed = id.as_str().as_bytes().to_vec();
        changed[14] = if changed[14] == b'Z' { b'Y' } else { b'Z' };
        assert!(SyncthingDeviceId::parse(std::str::from_utf8(&changed).unwrap()).is_err());
        assert!(SyncthingDeviceId::parse(&id.as_str().to_ascii_lowercase()).is_err());
    }

    #[test]
    fn config_pins_safe_services_and_escapes_paths() {
        let peer = SyncthingDeviceId::of_certificate(b"remote");
        let local = SyncthingDeviceId::of_certificate(b"local");
        let mut config = configured(
            "127.0.0.1:40210".parse().unwrap(),
            "127.0.0.1:40211".parse().unwrap(),
            peer.clone(),
            FolderDirection::Outbox,
        );
        config.folders.push(SyncthingFolder {
            id: "inward".to_owned(),
            direction: FolderDirection::Inbox,
            peers: BTreeSet::from([peer]),
        });
        let root = Path::new("/isolated/a&b");
        let xml = render_config(
            &config,
            root,
            &local,
            "127.0.0.1:40212".parse().unwrap(),
            "synthetic-test-key",
        )
        .unwrap();
        for expected in [
            "<listenAddress>tcp://127.0.0.1:40210</listenAddress>",
            "<allowedNetwork>127.0.0.1/32</allowedNetwork>",
            "<globalAnnounceEnabled>false</globalAnnounceEnabled>",
            "<localAnnounceEnabled>false</localAnnounceEnabled>",
            "<natEnabled>false</natEnabled>",
            "<relaysEnabled>false</relaysEnabled>",
            "<stunKeepaliveStartS>0</stunKeepaliveStartS>",
            "<urAccepted>-1</urAccepted>",
            "<crashReportingEnabled>false</crashReportingEnabled>",
            "<autoUpgradeIntervalH>0</autoUpgradeIntervalH>",
            "<autoAcceptFolders>false</autoAcceptFolders>",
            "introducer=\"false\"",
            "<gui enabled=\"true\" tls=\"true\"><address>127.0.0.1:40212</address>",
            "path=\"/isolated/a&amp;b/outbox/opaque-copy\" type=\"sendonly\" rescanIntervalS=\"0\"",
            "path=\"/isolated/a&amp;b/inbox/inward\" type=\"receiveonly\" rescanIntervalS=\"0\"",
        ] {
            assert!(xml.contains(expected), "{expected}");
        }
        for forbidden in [
            "quic://",
            "relay://",
            "<address>dynamic</address>",
            "0.0.0.0",
            "id=\"default\"",
        ] {
            assert!(!xml.contains(forbidden), "{forbidden}");
        }
    }

    #[test]
    fn refuses_foreign_writable_and_linked_state() {
        let tmp = tempfile::tempdir().unwrap();
        let binary = std::env::current_exe().unwrap();
        let foreign = tmp.path().join("foreign");
        create_private_dir(&foreign).unwrap();
        fs::write(foreign.join("foreign.txt"), "untouched").unwrap();
        assert!(matches!(
            SyncthingManager::new(&binary, &foreign, minimal()),
            Err(NetError::PolicyDenied)
        ));
        assert_eq!(fs::read(foreign.join("foreign.txt")).unwrap(), b"untouched");
        let link = tmp.path().join("symlink");
        symlink(&foreign, &link).unwrap();
        assert!(matches!(
            SyncthingManager::new(&binary, &link, minimal()),
            Err(NetError::PolicyDenied)
        ));
        let open = tmp.path().join("open");
        fs::create_dir(&open).unwrap();
        fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            SyncthingManager::new(&binary, &open, minimal()),
            Err(NetError::PolicyDenied)
        ));
        let state = tmp.path().join("managed");
        let first = SyncthingManager::new(&binary, &state, minimal()).unwrap();
        let id = first.device_id().clone();
        assert!(matches!(
            SyncthingManager::new(&binary, &state, minimal()),
            Err(NetError::Conflict)
        ));
        drop(first);
        let second = SyncthingManager::new(&binary, &state, minimal()).unwrap();
        assert_eq!(&id, second.device_id());
        drop(second);
        fs::hard_link(
            foreign.join("foreign.txt"),
            state.join("sidecar").join("config.xml"),
        )
        .unwrap();
        assert!(matches!(
            SyncthingManager::new(&binary, &state, minimal()),
            Err(NetError::PolicyDenied)
        ));
    }

    #[tokio::test]
    #[ignore = "set AGENTLOOM_TEST_SYNCTHING to an absolute trusted v2.1.7 binary"]
    async fn supervises_real_syncthing_and_replicates_opaque_objects() {
        let binary =
            std::env::var_os("AGENTLOOM_TEST_SYNCTHING").expect("AGENTLOOM_TEST_SYNCTHING");
        let tmp = tempfile::tempdir().unwrap();
        let a_root = tmp.path().join("a");
        let b_root = tmp.path().join("b");
        let a_held = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let b_held = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let a_addr = a_held.local_addr().unwrap();
        let b_addr = b_held.local_addr().unwrap();
        let a_id = SyncthingManager::new(&binary, &a_root, minimal())
            .unwrap()
            .device_id()
            .clone();
        let b_id = SyncthingManager::new(&binary, &b_root, minimal())
            .unwrap()
            .device_id()
            .clone();
        let mut a = SyncthingManager::new(
            &binary,
            &a_root,
            configured(a_addr, b_addr, b_id.clone(), FolderDirection::Outbox),
        )
        .unwrap();
        let mut b = SyncthingManager::new(
            &binary,
            &b_root,
            configured(b_addr, a_addr, a_id.clone(), FolderDirection::Inbox),
        )
        .unwrap();
        let object = [0xdf, 0x01, 0x92, 0xa3, 0x7d];
        fs::write(
            a.folder_path("opaque-copy").unwrap().join("opaque-object"),
            object,
        )
        .unwrap();
        drop(a_held);
        drop(b_held);
        a.start().await.expect("start A");
        b.start().await.expect("start B");
        a.health().await.unwrap();
        assert_eq!(b.status().await.unwrap().device_id, b_id);
        assert_eq!(a.devices().await.unwrap()[0].id, b_id);
        assert_eq!(
            b.folders().await.unwrap()[0].direction,
            FolderDirection::Inbox
        );
        let rest = &a.instance.as_ref().unwrap().rest;
        let response = rest
            .client
            .get(format!("{}/rest/system/status", rest.origin))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 403);
        let output = b.folder_path("opaque-copy").unwrap().join("opaque-object");
        timeout(Duration::from_secs(30), async {
            loop {
                if fs::read(&output).is_ok_and(|contents| contents == object) {
                    break;
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("opaque object replicated");
        assert!(a.connections().await.unwrap()[0].connected);
        assert!(b.connections().await.unwrap()[0].connected);
        let _completion = a.completion("opaque-copy", &b_id).await.unwrap();
        a.stop().await.unwrap();
        assert!(matches!(a.health().await, Err(NetError::Unavailable)));
        a.start().await.expect("restart A");
        assert_eq!(a.status().await.unwrap().device_id, a_id);
        a.stop().await.unwrap();
        b.stop().await.unwrap();
    }
}
