use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::{NetError, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerConfig {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub platform: String,
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerInfo {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub version: String,
    pub bundle_count: usize,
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
}

pub struct PeerClient {
    http: reqwest::Client,
}

impl Default for PeerClient {
    fn default() -> Self {
        Self::new(Duration::from_secs(5))
    }
}

impl PeerClient {
    pub fn new(timeout: Duration) -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(timeout)
            .build()
            .expect("reqwest client builds");
        Self { http }
    }

    pub async fn fetch_info(&self, base_url: &str) -> Result<(PeerInfo, u64)> {
        let url = format!("{}/api/v1/peer/info", normalize_url(base_url)?);
        let started = Instant::now();
        let resp = self.http.get(&url).send().await?;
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
        let resp = self.http.get(&url).send().await?;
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
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            return Err(NetError::Unreachable(format!(
                "{url} returned {}",
                resp.status()
            )));
        }
        Ok(resp.bytes().await?.to_vec())
    }

    pub async fn push_bundle(&self, base_url: &str, bundle_bytes: &[u8]) -> Result<bool> {
        let url = format!("{}/api/v1/peer/bundles", normalize_url(base_url)?);
        let resp = self
            .http
            .post(&url)
            .header("Content-Type", "application/json")
            .body(bundle_bytes.to_vec())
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
}

pub fn normalize_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(NetError::Invalid(
            "peer address must start with http:// or https://".into(),
        ));
    }
    Ok(trimmed.to_string())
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
        assert!(normalize_url("ftp://192.0.2.10:18790").is_err());
    }
}
