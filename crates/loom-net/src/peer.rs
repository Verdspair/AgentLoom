use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::{NetError, Result};

pub const PROTOCOL_VERSION: u16 = 1;
pub const MIN_COMPATIBLE_PROTOCOL: u16 = 1;
pub const MAX_COMPATIBLE_PROTOCOL: u16 = 1;

pub fn default_capabilities() -> Vec<String> {
    vec![
        "bundles-v1".to_string(),
        "uhl-v1".to_string(),
        "bidirectional-sync-v1".to_string(),
    ]
}

fn default_protocol_version() -> u16 {
    PROTOCOL_VERSION
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPeerIdentity {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub listen_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompatibilityLevel {
    ExactMatch,
    Compatible,
    Incompatible,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityReport {
    pub level: CompatibilityLevel,
    pub negotiated_protocol: Option<u16>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerConfig {
    pub id: String,
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default = "Utc::now")]
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerInfo {
    pub device_id: String,
    pub device_name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub bundle_count: usize,
    #[serde(default = "default_protocol_version")]
    pub protocol_version: u16,
    #[serde(default = "default_protocol_version")]
    pub min_compatible_protocol: u16,
    #[serde(default = "default_protocol_version")]
    pub max_compatible_protocol: u16,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub policy_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerAdapterTemplate {
    pub id: String,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub source_count: usize,
    pub config_yaml: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerSyncStats {
    pub peer_url: String,
    pub online: bool,
    pub latency_ms: Option<u64>,
    pub pulled_bundles: usize,
    pub pushed_bundles: usize,
    pub last_error: Option<String>,
    #[serde(default)]
    pub remote_version: Option<String>,
    #[serde(default)]
    pub protocol_version: Option<u16>,
    #[serde(default)]
    pub compatibility: Option<CompatibilityLevel>,
    #[serde(default)]
    pub compatibility_detail: Option<String>,
}

pub fn evaluate_compatibility(local_version: &str, remote: &PeerInfo) -> CompatibilityReport {
    let remote_min = remote.min_compatible_protocol.max(1);
    let remote_max = remote.max_compatible_protocol.max(remote_min);
    let overlap_low = MIN_COMPATIBLE_PROTOCOL.max(remote_min);
    let overlap_high = MAX_COMPATIBLE_PROTOCOL.min(remote_max);

    if overlap_low > overlap_high {
        return CompatibilityReport {
            level: CompatibilityLevel::Incompatible,
            negotiated_protocol: None,
            detail: format!(
                "Protocol mismatch: local supports v{MIN_COMPATIBLE_PROTOCOL}-v{MAX_COMPATIBLE_PROTOCOL}, remote {} supports v{remote_min}-v{remote_max}",
                remote.version
            ),
        };
    }

    if remote.version == local_version && remote.protocol_version == PROTOCOL_VERSION {
        CompatibilityReport {
            level: CompatibilityLevel::ExactMatch,
            negotiated_protocol: Some(overlap_high),
            detail: format!("Matched v{} (protocol v{overlap_high})", remote.version),
        }
    } else {
        let remote_ver = if remote.version.is_empty() {
            "unknown"
        } else {
            &remote.version
        };
        CompatibilityReport {
            level: CompatibilityLevel::Compatible,
            negotiated_protocol: Some(overlap_high),
            detail: format!(
                "Cross-version compatible: local v{local_version} <-> remote v{remote_ver} via protocol v{overlap_high}"
            ),
        }
    }
}

fn sanitize_header_value(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(120)
        .collect()
}

pub struct PeerClient {
    http: reqwest::Client,
    identity: Option<LocalPeerIdentity>,
}

impl Default for PeerClient {
    fn default() -> Self {
        Self::new(Duration::from_secs(5))
    }
}

impl PeerClient {
    pub fn new(timeout: Duration) -> Self {
        Self::with_identity(timeout, None)
    }

    pub fn with_identity(timeout: Duration, identity: Option<LocalPeerIdentity>) -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(timeout)
            .build()
            .expect("reqwest client builds");
        Self { http, identity }
    }

    fn with_compat_headers(&self, mut builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        builder = builder
            .header("X-AgentLoom-Protocol", PROTOCOL_VERSION.to_string())
            .header("X-AgentLoom-Version", env!("CARGO_PKG_VERSION"));
        if let Some(ref id) = self.identity {
            let dev_id = sanitize_header_value(&id.device_id);
            let dev_name = sanitize_header_value(&id.device_name);
            let platform = sanitize_header_value(&id.platform);
            let listen_url = sanitize_header_value(&id.listen_url);
            if !dev_id.is_empty() {
                builder = builder.header("X-AgentLoom-Device-Id", dev_id);
            }
            if !dev_name.is_empty() {
                builder = builder.header("X-AgentLoom-Device-Name", dev_name);
            }
            if !platform.is_empty() {
                builder = builder.header("X-AgentLoom-Platform", platform);
            }
            if !listen_url.is_empty() {
                builder = builder.header("X-AgentLoom-Listen-Url", listen_url);
            }
        }
        builder
    }

    pub async fn fetch_info(&self, base_url: &str) -> Result<(PeerInfo, u64)> {
        let url = format!("{}/api/v1/peer/info", normalize_url(base_url)?);
        let started = Instant::now();
        let resp = self.with_compat_headers(self.http.get(&url)).send().await?;
        if !resp.status().is_success() {
            return Err(NetError::Unreachable(format!(
                "{url} returned {}",
                resp.status()
            )));
        }
        let info: PeerInfo = resp.json().await?;
        let rtt_ms = started.elapsed().as_millis() as u64;
        Ok((info, rtt_ms))
    }

    pub async fn list_bundle_ids(&self, base_url: &str) -> Result<Vec<String>> {
        let url = format!("{}/api/v1/peer/bundles", normalize_url(base_url)?);
        let resp = self.with_compat_headers(self.http.get(&url)).send().await?;
        if !resp.status().is_success() {
            return Err(NetError::Unreachable(format!(
                "{url} returned {}",
                resp.status()
            )));
        }
        Ok(resp.json().await?)
    }

    pub async fn download_bundle(&self, base_url: &str, bundle_id: &str) -> Result<Vec<u8>> {
        let url = format!(
            "{}/api/v1/peer/bundles/{bundle_id}",
            normalize_url(base_url)?
        );
        let resp = self.with_compat_headers(self.http.get(&url)).send().await?;
        if !resp.status().is_success() {
            return Err(NetError::Unreachable(format!(
                "{url} returned {}",
                resp.status()
            )));
        }
        Ok(resp.bytes().await?.to_vec())
    }

    pub async fn fetch_adapter_templates(
        &self,
        base_url: &str,
    ) -> Result<Vec<PeerAdapterTemplate>> {
        let url = format!("{}/api/v1/peer/adapter-templates", normalize_url(base_url)?);
        let resp = self.with_compat_headers(self.http.get(&url)).send().await?;
        if !resp.status().is_success() {
            return Err(NetError::Unreachable(format!(
                "{url} returned {}",
                resp.status()
            )));
        }
        Ok(resp.json().await?)
    }

    pub async fn push_bundle(&self, base_url: &str, bundle_bytes: &[u8]) -> Result<bool> {
        let url = format!("{}/api/v1/peer/bundles", normalize_url(base_url)?);
        let resp = self
            .with_compat_headers(
                self.http
                    .post(&url)
                    .header("Content-Type", "application/json")
                    .body(bundle_bytes.to_vec()),
            )
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(NetError::Unreachable(format!(
                "{url} returned {}",
                resp.status()
            )));
        }
        Ok(true)
    }

    pub async fn fetch_policies_json(&self, base_url: &str) -> Result<Option<serde_json::Value>> {
        let url = format!("{}/api/v1/peer/policies", normalize_url(base_url)?);
        let resp = self.with_compat_headers(self.http.get(&url)).send().await?;
        if resp.status().as_u16() == 404 || resp.status().as_u16() == 405 {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(NetError::Unreachable(format!(
                "{url} returned {}",
                resp.status()
            )));
        }
        Ok(Some(resp.json::<serde_json::Value>().await?))
    }

    pub async fn push_policies_json(
        &self,
        base_url: &str,
        policies: &serde_json::Value,
    ) -> Result<Option<serde_json::Value>> {
        let url = format!("{}/api/v1/peer/policies", normalize_url(base_url)?);
        let resp = self
            .with_compat_headers(self.http.post(&url).json(policies))
            .send()
            .await?;
        if resp.status().as_u16() == 404 || resp.status().as_u16() == 405 {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(NetError::Unreachable(format!(
                "{url} returned {}",
                resp.status()
            )));
        }
        Ok(resp.json::<serde_json::Value>().await.ok())
    }

    pub async fn fetch_catalog_summary_json(
        &self,
        base_url: &str,
    ) -> Result<Option<serde_json::Value>> {
        let url = format!("{}/api/v1/peer/catalog-summary", normalize_url(base_url)?);
        let resp = self.with_compat_headers(self.http.get(&url)).send().await?;
        if resp.status().as_u16() == 404 || resp.status().as_u16() == 405 {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(NetError::Unreachable(format!(
                "{url} returned {}",
                resp.status()
            )));
        }
        Ok(Some(resp.json::<serde_json::Value>().await?))
    }

    pub async fn push_catalog_summary_json(
        &self,
        base_url: &str,
        summary: &serde_json::Value,
    ) -> Result<bool> {
        let url = format!("{}/api/v1/peer/catalog-summary", normalize_url(base_url)?);
        let resp = self
            .with_compat_headers(self.http.post(&url).json(summary))
            .send()
            .await?;
        if resp.status().as_u16() == 404 || resp.status().as_u16() == 405 {
            return Ok(false);
        }
        if !resp.status().is_success() {
            return Err(NetError::Unreachable(format!(
                "{url} returned {}",
                resp.status()
            )));
        }
        Ok(true)
    }
}

pub fn normalize_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(NetError::Invalid("peer address cannot be empty".into()));
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Ok(trimmed.to_string());
    }
    if trimmed.contains("://") {
        return Err(NetError::Invalid(
            "peer address must start with http:// or https://".into(),
        ));
    }
    Ok(format!("http://{trimmed}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_validates_peer_urls() {
        assert_eq!(
            normalize_url("http://192.0.2.10:18790/").unwrap(),
            "http://192.0.2.10:18790"
        );
        assert_eq!(
            normalize_url("192.0.2.10:18790/").unwrap(),
            "http://192.0.2.10:18790"
        );
        assert!(normalize_url("ftp://192.0.2.10:18790").is_err());
        assert!(normalize_url("   ").is_err());
    }

    #[test]
    fn accepts_legacy_and_future_peer_info_with_cross_version_compatibility() {
        let legacy_json = r#"{
            "deviceId": "dev-legacy",
            "deviceName": "old-node",
            "platform": "linux",
            "version": "0.0.9",
            "bundleCount": 2
        }"#;
        let legacy: PeerInfo = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy.protocol_version, 1);
        let legacy_rep = evaluate_compatibility("0.1.0", &legacy);
        assert_eq!(legacy_rep.level, CompatibilityLevel::Compatible);
        assert_eq!(legacy_rep.negotiated_protocol, Some(1));

        let future_json = r#"{
            "deviceId": "dev-future",
            "deviceName": "new-node",
            "platform": "windows",
            "version": "0.9.0",
            "bundleCount": 14,
            "protocolVersion": 2,
            "minCompatibleProtocol": 1,
            "maxCompatibleProtocol": 3,
            "capabilities": ["bundles-v1", "bundles-v2", "future-feature"],
            "unknownFutureField": {"enabled": true}
        }"#;
        let future: PeerInfo = serde_json::from_str(future_json).unwrap();
        let future_rep = evaluate_compatibility("0.1.0", &future);
        assert_eq!(future_rep.level, CompatibilityLevel::Compatible);
        assert_eq!(future_rep.negotiated_protocol, Some(1));

        let exact_json = r#"{
            "deviceId": "dev-same",
            "deviceName": "same-node",
            "platform": "macos",
            "version": "0.1.0",
            "bundleCount": 0,
            "protocolVersion": 1,
            "minCompatibleProtocol": 1,
            "maxCompatibleProtocol": 1
        }"#;
        let exact: PeerInfo = serde_json::from_str(exact_json).unwrap();
        assert_eq!(
            evaluate_compatibility("0.1.0", &exact).level,
            CompatibilityLevel::ExactMatch
        );

        let breaking_json = r#"{
            "deviceId": "dev-breaking",
            "deviceName": "v99-node",
            "platform": "linux",
            "version": "9.0.0",
            "bundleCount": 0,
            "protocolVersion": 99,
            "minCompatibleProtocol": 99,
            "maxCompatibleProtocol": 100
        }"#;
        let breaking: PeerInfo = serde_json::from_str(breaking_json).unwrap();
        assert_eq!(
            evaluate_compatibility("0.1.0", &breaking).level,
            CompatibilityLevel::Incompatible
        );
    }
}
