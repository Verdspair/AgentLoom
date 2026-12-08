use std::collections::{BTreeMap, BTreeSet};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::engine::AdapterSyncScope;
use crate::store::sha256_prefixed;

fn default_flow_mode() -> String {
    "all".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LwwStamp {
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub updated_by: String,
    #[serde(default)]
    pub updated_by_name: String,
}

impl LwwStamp {
    pub fn next_after(prev: Option<&Self>, editor_id: &str, editor_name: &str) -> Self {
        let now_ms = Utc::now().timestamp_millis();
        let (updated_at_ms, revision) = match prev {
            Some(old) => (
                now_ms.max(old.updated_at_ms.saturating_add(1)),
                old.revision.saturating_add(1),
            ),
            None => (now_ms.max(1), 1),
        };
        Self {
            updated_at_ms,
            revision,
            updated_by: editor_id.to_string(),
            updated_by_name: if editor_name.trim().is_empty() {
                editor_id.to_string()
            } else {
                editor_name.to_string()
            },
        }
    }

    pub fn wins_over(&self, other: &Self) -> bool {
        (self.updated_at_ms, self.revision, self.updated_by.as_str())
            > (
                other.updated_at_ms,
                other.revision,
                other.updated_by.as_str(),
            )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncDirection {
    Bidirectional,
    ReceiveOnly,
    SendOnly,
    Paused,
}

impl SyncDirection {
    pub fn from_flags(outbound_enabled: bool, inbound_enabled: bool) -> Self {
        match (outbound_enabled, inbound_enabled) {
            (true, true) => Self::Bidirectional,
            (false, true) => Self::ReceiveOnly,
            (true, false) => Self::SendOnly,
            (false, false) => Self::Paused,
        }
    }

    pub fn outbound_enabled(self) -> bool {
        matches!(self, Self::Bidirectional | Self::SendOnly)
    }

    pub fn inbound_enabled(self) -> bool {
        matches!(self, Self::Bidirectional | Self::ReceiveOnly)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectedFlowRule {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_flow_mode")]
    pub mode: String,
    #[serde(default)]
    pub include_adapters: Vec<String>,
    #[serde(default)]
    pub include_workspaces: Vec<String>,
    #[serde(default)]
    pub include_standalone_adapters: Vec<String>,
    #[serde(default)]
    pub include_sessions: Vec<String>,
}

impl Default for DirectedFlowRule {
    fn default() -> Self {
        Self::allow_all()
    }
}

impl DirectedFlowRule {
    pub fn allow_all() -> Self {
        Self {
            enabled: true,
            mode: "all".to_string(),
            include_adapters: Vec::new(),
            include_workspaces: Vec::new(),
            include_standalone_adapters: Vec::new(),
            include_sessions: Vec::new(),
        }
    }

    pub fn normalize(&mut self) {
        if self.mode != "selected" {
            self.mode = "all".to_string();
        }
        dedup_sorted(&mut self.include_adapters);
        dedup_sorted(&mut self.include_workspaces);
        dedup_sorted(&mut self.include_standalone_adapters);
        dedup_sorted(&mut self.include_sessions);
    }

    pub fn is_custom_scope(&self) -> bool {
        self.enabled && self.mode == "selected"
    }

    pub fn allows_record(
        &self,
        adapter_id: &str,
        workspace_id: &str,
        session_ref: Option<&str>,
        is_standalone: bool,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        if self.mode != "selected" {
            return true;
        }
        if self.include_adapters.iter().any(|a| a == adapter_id) {
            return true;
        }
        if let Some(sref) = session_ref {
            let scoped_key = format!("{adapter_id}::{sref}");
            if self
                .include_sessions
                .iter()
                .any(|s| s == &scoped_key || s == sref)
            {
                return true;
            }
        }
        if is_standalone {
            return self
                .include_standalone_adapters
                .iter()
                .any(|a| a == adapter_id);
        }
        let ws_key = format!("{adapter_id}::{workspace_id}");
        self.include_workspaces
            .iter()
            .any(|w| w == &ws_key || w == workspace_id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryMode {
    #[default]
    LibraryOnly,
    NewCopy,
    Overwrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverwriteStrategy {
    #[default]
    BaselineDevice,
    AiConsolidate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiConsolidateMode {
    #[default]
    DiscussFirst,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingWorkspaceAction {
    #[default]
    WaitMapping,
    WriteHandoff,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryPolicy {
    #[serde(default)]
    pub mode: DeliveryMode,
    #[serde(default)]
    pub overwrite_strategy: OverwriteStrategy,
    #[serde(default)]
    pub baseline_device_id: Option<String>,
    #[serde(default)]
    pub ai_consolidate_mode: AiConsolidateMode,
    #[serde(default)]
    pub missing_workspace_action: MissingWorkspaceAction,
    #[serde(default)]
    pub adapter_target_map: BTreeMap<String, String>,
}

fn clean_adapter_target_map(map: &mut BTreeMap<String, String>) {
    let cleaned: BTreeMap<String, String> = map
        .iter()
        .filter_map(|(k, v)| {
            let kt = k.trim();
            let vt = v.trim();
            if kt.is_empty() || vt.is_empty() {
                None
            } else {
                Some((kt.to_string(), vt.to_string()))
            }
        })
        .collect();
    *map = cleaned;
}

impl DeliveryPolicy {
    pub fn normalize(&mut self) {
        self.baseline_device_id = self
            .baseline_device_id
            .take()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        clean_adapter_target_map(&mut self.adapter_target_map);
    }

    pub fn is_default(&self) -> bool {
        self.mode == DeliveryMode::LibraryOnly
            && self.overwrite_strategy == OverwriteStrategy::BaselineDevice
            && self
                .baseline_device_id
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
            && self.ai_consolidate_mode == AiConsolidateMode::DiscussFirst
            && self.missing_workspace_action == MissingWorkspaceAction::WaitMapping
            && self.adapter_target_map.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairSyncPolicy {
    pub pair_key: String,
    pub device_a: String,
    pub device_b: String,
    #[serde(default)]
    pub a_to_b: DirectedFlowRule,
    #[serde(default)]
    pub b_to_a: DirectedFlowRule,
    #[serde(default = "default_true")]
    pub relay_enabled: bool,
    #[serde(default)]
    pub delivery: DeliveryPolicy,
    #[serde(default)]
    pub a_adapter_target_map: BTreeMap<String, String>,
    #[serde(default)]
    pub b_adapter_target_map: BTreeMap<String, String>,
    #[serde(default)]
    pub stamp: LwwStamp,
}

impl PairSyncPolicy {
    pub fn canonical_pair(dev1: &str, dev2: &str) -> (String, String, String) {
        if dev1 <= dev2 {
            (
                format!("{dev1}::{dev2}"),
                dev1.to_string(),
                dev2.to_string(),
            )
        } else {
            (
                format!("{dev2}::{dev1}"),
                dev2.to_string(),
                dev1.to_string(),
            )
        }
    }

    pub fn default_for(dev1: &str, dev2: &str) -> Self {
        let (pair_key, device_a, device_b) = Self::canonical_pair(dev1, dev2);
        Self {
            pair_key,
            device_a,
            device_b,
            a_to_b: DirectedFlowRule::allow_all(),
            b_to_a: DirectedFlowRule::allow_all(),
            relay_enabled: true,
            delivery: DeliveryPolicy::default(),
            a_adapter_target_map: BTreeMap::new(),
            b_adapter_target_map: BTreeMap::new(),
            stamp: LwwStamp::default(),
        }
    }

    pub fn outbound_for(&self, local_id: &str) -> &DirectedFlowRule {
        if local_id == self.device_a {
            &self.a_to_b
        } else {
            &self.b_to_a
        }
    }

    pub fn inbound_for(&self, local_id: &str) -> &DirectedFlowRule {
        if local_id == self.device_a {
            &self.b_to_a
        } else {
            &self.a_to_b
        }
    }

    pub fn adapter_target_map_for(&self, local_id: &str) -> &BTreeMap<String, String> {
        if self.a_adapter_target_map.is_empty() && self.b_adapter_target_map.is_empty() {
            return &self.delivery.adapter_target_map;
        }
        if local_id == self.device_a {
            &self.a_adapter_target_map
        } else {
            &self.b_adapter_target_map
        }
    }

    pub fn view_for(&self, local_id: &str, peer_id: &str) -> PeerPolicyView {
        let outbound = self.outbound_for(local_id).clone();
        let inbound = self.inbound_for(local_id).clone();
        let direction = SyncDirection::from_flags(outbound.enabled, inbound.enabled);
        let mut delivery = self.delivery.clone();
        delivery.adapter_target_map = self.adapter_target_map_for(local_id).clone();
        let is_custom = direction != SyncDirection::Bidirectional
            || outbound.is_custom_scope()
            || inbound.is_custom_scope()
            || !self.relay_enabled
            || !delivery.is_default();
        PeerPolicyView {
            peer_id: peer_id.to_string(),
            pair_key: self.pair_key.clone(),
            direction,
            inbound,
            outbound,
            relay_enabled: self.relay_enabled,
            delivery,
            is_custom,
            stamp: self.stamp.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairPolicyUpdate {
    pub direction: SyncDirection,
    #[serde(default)]
    pub inbound: DirectedFlowRule,
    #[serde(default)]
    pub outbound: DirectedFlowRule,
    #[serde(default = "default_true")]
    pub relay_enabled: bool,
    #[serde(default)]
    pub delivery: DeliveryPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerPolicyView {
    pub peer_id: String,
    pub pair_key: String,
    pub direction: SyncDirection,
    pub inbound: DirectedFlowRule,
    pub outbound: DirectedFlowRule,
    pub relay_enabled: bool,
    #[serde(default)]
    pub delivery: DeliveryPolicy,
    pub is_custom: bool,
    pub stamp: LwwStamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncedAdapterScope {
    pub scope_key: String,
    pub device_id: String,
    pub scope: AdapterSyncScope,
    #[serde(default)]
    pub stamp: LwwStamp,
}

impl SyncedAdapterScope {
    pub fn make_key(device_id: &str, adapter_id: &str) -> String {
        format!("{device_id}::{adapter_id}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshPolicyStore {
    #[serde(default)]
    pub pair_policies: BTreeMap<String, PairSyncPolicy>,
    #[serde(default)]
    pub adapter_scopes: BTreeMap<String, SyncedAdapterScope>,
}

impl MeshPolicyStore {
    pub fn policy_digest(&self) -> String {
        let bytes = serde_jcs::to_vec(self).unwrap_or_default();
        sha256_prefixed(&bytes)
    }

    pub fn effective_pair(&self, dev1: &str, dev2: &str) -> PairSyncPolicy {
        let (pair_key, _, _) = PairSyncPolicy::canonical_pair(dev1, dev2);
        self.pair_policies
            .get(&pair_key)
            .cloned()
            .unwrap_or_else(|| PairSyncPolicy::default_for(dev1, dev2))
    }

    pub fn upsert_pair_from_local_view(
        &mut self,
        local_id: &str,
        local_name: &str,
        peer_id: &str,
        update: PairPolicyUpdate,
    ) -> PairSyncPolicy {
        let mut inbound = update.inbound;
        let mut outbound = update.outbound;
        let mut delivery = update.delivery;
        inbound.enabled = update.direction.inbound_enabled();
        outbound.enabled = update.direction.outbound_enabled();
        inbound.normalize();
        outbound.normalize();
        delivery.normalize();

        let (pair_key, device_a, device_b) = PairSyncPolicy::canonical_pair(local_id, peer_id);
        let prev = self.pair_policies.get(&pair_key);
        let prev_stamp = prev.map(|p| &p.stamp);
        let stamp = LwwStamp::next_after(prev_stamp, local_id, local_name);
        let local_map = std::mem::take(&mut delivery.adapter_target_map);
        let (a_to_b, b_to_a, a_adapter_target_map, b_adapter_target_map) = if local_id == device_a {
            let other_map = prev
                .map(|p| p.adapter_target_map_for(&device_b).clone())
                .unwrap_or_default();
            (outbound, inbound, local_map, other_map)
        } else {
            let other_map = prev
                .map(|p| p.adapter_target_map_for(&device_a).clone())
                .unwrap_or_default();
            (inbound, outbound, other_map, local_map)
        };
        let policy = PairSyncPolicy {
            pair_key: pair_key.clone(),
            device_a,
            device_b,
            a_to_b,
            b_to_a,
            relay_enabled: update.relay_enabled,
            delivery,
            a_adapter_target_map,
            b_adapter_target_map,
            stamp,
        };
        self.pair_policies.insert(pair_key, policy.clone());
        policy
    }

    pub fn upsert_adapter_scope(
        &mut self,
        owner_device_id: &str,
        editor_device_id: &str,
        editor_device_name: &str,
        scope: AdapterSyncScope,
    ) -> SyncedAdapterScope {
        let scope_key = SyncedAdapterScope::make_key(owner_device_id, &scope.adapter_id);
        let prev_stamp = self.adapter_scopes.get(&scope_key).map(|s| &s.stamp);
        let stamp = LwwStamp::next_after(prev_stamp, editor_device_id, editor_device_name);
        let entry = SyncedAdapterScope {
            scope_key: scope_key.clone(),
            device_id: owner_device_id.to_string(),
            scope,
            stamp,
        };
        self.adapter_scopes.insert(scope_key, entry.clone());
        entry
    }

    pub fn adapter_scope_for(
        &self,
        device_id: &str,
        adapter_id: &str,
    ) -> Option<&AdapterSyncScope> {
        let key = SyncedAdapterScope::make_key(device_id, adapter_id);
        self.adapter_scopes.get(&key).map(|s| &s.scope)
    }

    pub fn merge_remote(&mut self, remote: &MeshPolicyStore) -> bool {
        let mut changed = false;
        for (key, incoming) in &remote.pair_policies {
            let should_take = match self.pair_policies.get(key) {
                None => incoming.stamp.revision > 0 || incoming.stamp.updated_at_ms > 0,
                Some(current) => incoming.stamp.wins_over(&current.stamp),
            };
            if should_take {
                let mut normalized = incoming.clone();
                normalized.a_to_b.normalize();
                normalized.b_to_a.normalize();
                normalized.delivery.normalize();
                clean_adapter_target_map(&mut normalized.a_adapter_target_map);
                clean_adapter_target_map(&mut normalized.b_adapter_target_map);
                self.pair_policies.insert(key.clone(), normalized);
                changed = true;
            }
        }
        for (key, incoming) in &remote.adapter_scopes {
            let should_take = match self.adapter_scopes.get(key) {
                None => incoming.stamp.revision > 0 || incoming.stamp.updated_at_ms > 0,
                Some(current) => incoming.stamp.wins_over(&current.stamp),
            };
            if should_take {
                self.adapter_scopes.insert(key.clone(), incoming.clone());
                changed = true;
            }
        }
        changed
    }

    pub fn allows_record_outbound(
        &self,
        local_id: &str,
        target_peer_id: &str,
        origin_device: &str,
        adapter_id: &str,
        workspace_id: &str,
        session_ref: Option<&str>,
    ) -> bool {
        let is_standalone = is_standalone_workspace_id(workspace_id);
        if let Some(origin_scope) = self.adapter_scope_for(origin_device, adapter_id)
            && !origin_scope.allows(workspace_id, session_ref.unwrap_or(""), is_standalone)
        {
            return false;
        }
        let link = self.effective_pair(local_id, target_peer_id);
        let outbound = link.outbound_for(local_id);
        if !outbound.enabled {
            return false;
        }
        if origin_device != local_id {
            if !link.relay_enabled {
                return false;
            }
            let origin_to_target = self.effective_pair(origin_device, target_peer_id);
            if !origin_to_target.outbound_for(origin_device).allows_record(
                adapter_id,
                workspace_id,
                session_ref,
                is_standalone,
            ) {
                return false;
            }
            return true;
        }
        outbound.allows_record(adapter_id, workspace_id, session_ref, is_standalone)
    }

    pub fn allows_record_inbound_for_catalog(
        &self,
        local_id: &str,
        sender_peer_id: &str,
        origin_device: &str,
        adapter_id: &str,
        workspace_id: &str,
        session_ref: Option<&str>,
    ) -> bool {
        let is_standalone = is_standalone_workspace_id(workspace_id);
        if let Some(origin_scope) = self.adapter_scope_for(origin_device, adapter_id)
            && !origin_scope.allows(workspace_id, session_ref.unwrap_or(""), is_standalone)
        {
            return false;
        }
        if origin_device == local_id {
            return true;
        }
        if sender_peer_id != origin_device {
            let hop_link = self.effective_pair(local_id, sender_peer_id);
            if !hop_link.relay_enabled && !hop_link.inbound_for(local_id).enabled {
                return false;
            }
        }
        let origin_link = self.effective_pair(local_id, origin_device);
        origin_link.inbound_for(local_id).allows_record(
            adapter_id,
            workspace_id,
            session_ref,
            is_standalone,
        )
    }
}

pub fn is_standalone_workspace_id(workspace_id: &str) -> bool {
    let lower = workspace_id.trim().to_ascii_lowercase();
    lower.is_empty()
        || matches!(
            lower.as_str(),
            "default-workspace" | "standalone" | "unassigned" | "unknown" | "none"
        )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSummarySession {
    pub session_ref: String,
    pub record_id: String,
    pub title: String,
    pub workspace_id: String,
    pub is_standalone: bool,
    pub updated_at: String,
    pub bundle_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSummaryWorkspace {
    pub workspace_id: String,
    pub workspace_name: String,
    pub session_count: usize,
    pub latest_updated_at: String,
    pub sessions: Vec<CatalogSummarySession>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSummaryApp {
    pub adapter_id: String,
    pub display_name: String,
    pub session_count: usize,
    pub latest_updated_at: String,
    pub workspaces: Vec<CatalogSummaryWorkspace>,
    pub standalone_sessions: Vec<CatalogSummarySession>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSummaryResponse {
    pub device_id: String,
    pub device_name: String,
    pub total_sessions: usize,
    #[serde(default)]
    pub cached_offline: bool,
    pub apps: Vec<CatalogSummaryApp>,
}

fn dedup_sorted(items: &mut Vec<String>) {
    let set: BTreeSet<String> = items
        .drain(..)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    items.extend(set);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_policy_flips_perspective_and_merges_lww_without_resurrection() {
        let mut mac_store = MeshPolicyStore::default();
        let mut win_store = MeshPolicyStore::default();

        let p1 = mac_store.upsert_pair_from_local_view(
            "dev-mac",
            "Mac",
            "dev-win",
            PairPolicyUpdate {
                direction: SyncDirection::SendOnly,
                inbound: DirectedFlowRule::allow_all(),
                outbound: DirectedFlowRule {
                    enabled: true,
                    mode: "selected".into(),
                    include_adapters: vec![],
                    include_workspaces: vec!["tool-a::agentloom".into()],
                    include_standalone_adapters: vec![],
                    include_sessions: vec!["tool-a::sess-solo-1".into()],
                },
                relay_enabled: false,
                delivery: DeliveryPolicy {
                    mode: DeliveryMode::Overwrite,
                    overwrite_strategy: OverwriteStrategy::AiConsolidate,
                    baseline_device_id: Some("dev-mac".into()),
                    ai_consolidate_mode: AiConsolidateMode::Auto,
                    missing_workspace_action: MissingWorkspaceAction::WriteHandoff,
                    adapter_target_map: BTreeMap::from([(
                        "tool-a".to_string(),
                        "tool-b".to_string(),
                    )]),
                },
            },
        );
        assert_eq!(p1.stamp.revision, 1);
        assert!(win_store.merge_remote(&mac_store));

        let win_view = win_store
            .effective_pair("dev-win", "dev-mac")
            .view_for("dev-win", "dev-mac");
        assert_eq!(win_view.direction, SyncDirection::ReceiveOnly);
        assert!(!win_view.relay_enabled);
        assert!(
            win_view
                .inbound
                .allows_record("tool-a", "agentloom", Some("sess-any"), false)
        );
        assert!(
            !win_view
                .inbound
                .allows_record("tool-a", "other-proj", Some("sess-other"), false)
        );
        assert!(win_view.inbound.allows_record(
            "tool-a",
            "default-workspace",
            Some("sess-solo-1"),
            true
        ));
        assert!(!win_view.inbound.allows_record(
            "tool-a",
            "default-workspace",
            Some("sess-solo-2"),
            true
        ));

        assert_eq!(win_view.delivery.mode, DeliveryMode::Overwrite);
        assert_eq!(
            win_view.delivery.overwrite_strategy,
            OverwriteStrategy::AiConsolidate
        );
        assert_eq!(
            win_view.delivery.baseline_device_id.as_deref(),
            Some("dev-mac")
        );
        assert_eq!(
            win_view.delivery.ai_consolidate_mode,
            AiConsolidateMode::Auto
        );
        assert_eq!(
            win_view.delivery.missing_workspace_action,
            MissingWorkspaceAction::WriteHandoff
        );
        assert!(win_view.delivery.adapter_target_map.is_empty());
        assert_eq!(
            win_store
                .effective_pair("dev-mac", "dev-win")
                .adapter_target_map_for("dev-mac")
                .get("tool-a")
                .map(String::as_str),
            Some("tool-b")
        );

        let p2 = win_store.upsert_pair_from_local_view(
            "dev-win",
            "Windows",
            "dev-mac",
            PairPolicyUpdate {
                direction: SyncDirection::Bidirectional,
                inbound: DirectedFlowRule::allow_all(),
                outbound: DirectedFlowRule::allow_all(),
                relay_enabled: true,
                delivery: DeliveryPolicy::default(),
            },
        );
        assert_eq!(p2.stamp.revision, 2);
        assert!(p2.stamp.updated_at_ms > p1.stamp.updated_at_ms);
        assert!(p2.delivery.adapter_target_map.is_empty());

        assert!(mac_store.merge_remote(&win_store));
        let mac_view = mac_store
            .effective_pair("dev-mac", "dev-win")
            .view_for("dev-mac", "dev-win");
        assert_eq!(mac_view.direction, SyncDirection::Bidirectional);
        assert!(mac_view.relay_enabled);
        assert_eq!(
            mac_view
                .delivery
                .adapter_target_map
                .get("tool-a")
                .map(String::as_str),
            Some("tool-b")
        );
        assert!(mac_view.is_custom);

        let win_view_after = win_store
            .effective_pair("dev-win", "dev-mac")
            .view_for("dev-win", "dev-mac");
        assert!(win_view_after.delivery.is_default());
        assert!(!win_view_after.is_custom);

        let stale_mac = MeshPolicyStore {
            pair_policies: BTreeMap::from([(p1.pair_key.clone(), p1)]),
            adapter_scopes: BTreeMap::new(),
        };
        assert!(!win_store.merge_remote(&stale_mac));
        assert!(!mac_store.merge_remote(&stale_mac));
    }

    #[test]
    fn per_direction_adapter_target_maps_coexist_across_lww_merge() {
        let mut mac_store = MeshPolicyStore::default();
        let mut win_store = MeshPolicyStore::default();

        let p1 = mac_store.upsert_pair_from_local_view(
            "dev-mac",
            "Mac",
            "dev-win",
            PairPolicyUpdate {
                direction: SyncDirection::Bidirectional,
                inbound: DirectedFlowRule::allow_all(),
                outbound: DirectedFlowRule::allow_all(),
                relay_enabled: true,
                delivery: DeliveryPolicy {
                    adapter_target_map: BTreeMap::from([(
                        "win-cli".to_string(),
                        "mac-cli".to_string(),
                    )]),
                    ..DeliveryPolicy::default()
                },
            },
        );
        assert!(p1.delivery.adapter_target_map.is_empty());
        assert_eq!(
            p1.adapter_target_map_for("dev-mac")
                .get("win-cli")
                .map(String::as_str),
            Some("mac-cli")
        );
        assert!(p1.adapter_target_map_for("dev-win").is_empty());

        assert!(win_store.merge_remote(&mac_store));
        let p2 = win_store.upsert_pair_from_local_view(
            "dev-win",
            "Windows",
            "dev-mac",
            PairPolicyUpdate {
                direction: SyncDirection::Bidirectional,
                inbound: DirectedFlowRule::allow_all(),
                outbound: DirectedFlowRule::allow_all(),
                relay_enabled: true,
                delivery: DeliveryPolicy {
                    adapter_target_map: BTreeMap::from([(
                        "mac-cli".to_string(),
                        "win-cli".to_string(),
                    )]),
                    ..DeliveryPolicy::default()
                },
            },
        );
        assert!(p2.delivery.adapter_target_map.is_empty());
        assert!(mac_store.merge_remote(&win_store));

        for store in [&mac_store, &win_store] {
            let pair = store.effective_pair("dev-mac", "dev-win");
            assert!(pair.delivery.adapter_target_map.is_empty());
            let mac_view = pair.view_for("dev-mac", "dev-win");
            let win_view = pair.view_for("dev-win", "dev-mac");
            assert_eq!(
                mac_view
                    .delivery
                    .adapter_target_map
                    .get("win-cli")
                    .map(String::as_str),
                Some("mac-cli")
            );
            assert!(!mac_view.delivery.adapter_target_map.contains_key("mac-cli"));
            assert!(mac_view.is_custom);
            assert_eq!(
                win_view
                    .delivery
                    .adapter_target_map
                    .get("mac-cli")
                    .map(String::as_str),
                Some("win-cli")
            );
            assert!(!win_view.delivery.adapter_target_map.contains_key("win-cli"));
            assert!(win_view.is_custom);
        }

        let legacy_map_json = r#"{
            "pairKey": "dev-a::dev-b",
            "deviceA": "dev-a",
            "deviceB": "dev-b",
            "relayEnabled": true,
            "delivery": {
                "adapterTargetMap": {
                    "legacy-src": "legacy-dst"
                }
            }
        }"#;
        let legacy: PairSyncPolicy = serde_json::from_str(legacy_map_json).unwrap();
        assert_eq!(
            legacy
                .view_for("dev-a", "dev-b")
                .delivery
                .adapter_target_map
                .get("legacy-src")
                .map(String::as_str),
            Some("legacy-dst")
        );
        assert_eq!(
            legacy
                .view_for("dev-b", "dev-a")
                .delivery
                .adapter_target_map
                .get("legacy-src")
                .map(String::as_str),
            Some("legacy-dst")
        );
        assert!(legacy.view_for("dev-a", "dev-b").is_custom);
    }

    #[test]
    fn delivery_policy_defaults_cleanly_from_legacy_json_and_marks_custom() {
        let legacy_json = r#"{
            "pairKey": "dev-a::dev-b",
            "deviceA": "dev-a",
            "deviceB": "dev-b",
            "relayEnabled": true
        }"#;
        let parsed: PairSyncPolicy = serde_json::from_str(legacy_json).unwrap();
        assert!(parsed.delivery.is_default());
        assert_eq!(parsed.delivery.mode, DeliveryMode::LibraryOnly);
        assert_eq!(
            parsed.delivery.overwrite_strategy,
            OverwriteStrategy::BaselineDevice
        );
        assert_eq!(
            parsed.delivery.ai_consolidate_mode,
            AiConsolidateMode::DiscussFirst
        );
        assert_eq!(
            parsed.delivery.missing_workspace_action,
            MissingWorkspaceAction::WaitMapping
        );
        assert!(!parsed.view_for("dev-a", "dev-b").is_custom);

        let mut store = MeshPolicyStore::default();
        store.upsert_pair_from_local_view(
            "dev-a",
            "Alpha",
            "dev-b",
            PairPolicyUpdate {
                direction: SyncDirection::Bidirectional,
                inbound: DirectedFlowRule::allow_all(),
                outbound: DirectedFlowRule::allow_all(),
                relay_enabled: true,
                delivery: DeliveryPolicy {
                    mode: DeliveryMode::NewCopy,
                    ..DeliveryPolicy::default()
                },
            },
        );
        let view = store
            .effective_pair("dev-a", "dev-b")
            .view_for("dev-a", "dev-b");
        assert!(view.is_custom);
        assert_eq!(view.delivery.mode, DeliveryMode::NewCopy);
    }
}
