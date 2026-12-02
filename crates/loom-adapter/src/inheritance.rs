use crate::{
    AdapterDoc, AdapterError, ConfigLayer, IssueCode, OptionValue, OptionsSpec, ProvenanceEntry,
    ProvenanceStep, Restriction, Scope, SettingsDoc, SettingsScope, is_slug,
};
use std::collections::BTreeSet;

pub const DEFAULT_MAX_RECORD_BYTES: u32 = 65_536;
pub const DEFAULT_MAX_SCAN_FILES: u32 = 10_000;
pub const DEFAULT_ROLLBACK_SNAPSHOTS: u32 = 10;
pub const DEFAULT_GRAPH_ENABLED: bool = true;
pub const DEFAULT_HANDOFF_ENABLED: bool = true;

pub const POINTER_MAX_RECORD_BYTES: &str = "/options/capture/maxRecordBytes";
pub const POINTER_MAX_SCAN_FILES: &str = "/options/capture/maxScanFiles";
pub const POINTER_ROLLBACK_SNAPSHOTS: &str = "/options/retain/rollbackSnapshots";
pub const POINTER_GRAPH_ENABLED: &str = "/options/graphEnabled";
pub const POINTER_HANDOFF_ENABLED: &str = "/options/handoffEnabled";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PolicyCaps {
    pub max_record_bytes: Option<u32>,
    pub max_scan_files: Option<u32>,
    pub rollback_snapshots: Option<u32>,
    pub graph_restriction: Option<Restriction>,
    pub handoff_restriction: Option<Restriction>,
}

impl PolicyCaps {
    pub fn with_max_record_bytes(mut self, cap: u32) -> Self {
        self.max_record_bytes = Some(cap);
        self
    }

    pub fn with_max_scan_files(mut self, cap: u32) -> Self {
        self.max_scan_files = Some(cap);
        self
    }

    pub fn with_rollback_snapshots(mut self, cap: u32) -> Self {
        self.rollback_snapshots = Some(cap);
        self
    }

    pub fn with_graph_restriction(mut self, restriction: Restriction) -> Self {
        self.graph_restriction = Some(restriction);
        self
    }

    pub fn with_handoff_restriction(mut self, restriction: Restriction) -> Self {
        self.handoff_restriction = Some(restriction);
        self
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedOptions {
    pub max_record_bytes: u32,
    pub max_scan_files: u32,
    pub rollback_snapshots: u32,
    pub graph_enabled: bool,
    pub handoff_enabled: bool,
    pub provenance: Vec<ProvenanceEntry>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MatchedSettings<'a> {
    pub global: Option<&'a OptionsSpec>,
    pub device: Option<&'a OptionsSpec>,
    pub workspace: Option<&'a OptionsSpec>,
}

pub fn resolve_effective_options(
    global: Option<&OptionsSpec>,
    device: Option<&OptionsSpec>,
    adapter: Option<&OptionsSpec>,
    workspace: Option<&OptionsSpec>,
    caps: &PolicyCaps,
) -> ResolvedOptions {
    let (max_record_bytes, max_record_bytes_entry) = resolve_u32(
        POINTER_MAX_RECORD_BYTES,
        DEFAULT_MAX_RECORD_BYTES,
        [
            (
                ConfigLayer::Global,
                global
                    .and_then(|spec| spec.capture.as_ref())
                    .and_then(|capture| capture.max_record_bytes),
            ),
            (
                ConfigLayer::Device,
                device
                    .and_then(|spec| spec.capture.as_ref())
                    .and_then(|capture| capture.max_record_bytes),
            ),
            (
                ConfigLayer::Adapter,
                adapter
                    .and_then(|spec| spec.capture.as_ref())
                    .and_then(|capture| capture.max_record_bytes),
            ),
            (
                ConfigLayer::Workspace,
                workspace
                    .and_then(|spec| spec.capture.as_ref())
                    .and_then(|capture| capture.max_record_bytes),
            ),
        ],
        caps.max_record_bytes,
    );

    let (max_scan_files, max_scan_files_entry) = resolve_u32(
        POINTER_MAX_SCAN_FILES,
        DEFAULT_MAX_SCAN_FILES,
        [
            (
                ConfigLayer::Global,
                global
                    .and_then(|spec| spec.capture.as_ref())
                    .and_then(|capture| capture.max_scan_files),
            ),
            (
                ConfigLayer::Device,
                device
                    .and_then(|spec| spec.capture.as_ref())
                    .and_then(|capture| capture.max_scan_files),
            ),
            (
                ConfigLayer::Adapter,
                adapter
                    .and_then(|spec| spec.capture.as_ref())
                    .and_then(|capture| capture.max_scan_files),
            ),
            (
                ConfigLayer::Workspace,
                workspace
                    .and_then(|spec| spec.capture.as_ref())
                    .and_then(|capture| capture.max_scan_files),
            ),
        ],
        caps.max_scan_files,
    );

    let (rollback_snapshots, rollback_snapshots_entry) = resolve_u32(
        POINTER_ROLLBACK_SNAPSHOTS,
        DEFAULT_ROLLBACK_SNAPSHOTS,
        [
            (
                ConfigLayer::Global,
                global
                    .and_then(|spec| spec.retain.as_ref())
                    .and_then(|retain| retain.rollback_snapshots),
            ),
            (
                ConfigLayer::Device,
                device
                    .and_then(|spec| spec.retain.as_ref())
                    .and_then(|retain| retain.rollback_snapshots),
            ),
            (
                ConfigLayer::Adapter,
                adapter
                    .and_then(|spec| spec.retain.as_ref())
                    .and_then(|retain| retain.rollback_snapshots),
            ),
            (
                ConfigLayer::Workspace,
                workspace
                    .and_then(|spec| spec.retain.as_ref())
                    .and_then(|retain| retain.rollback_snapshots),
            ),
        ],
        caps.rollback_snapshots,
    );

    let (graph_enabled, graph_enabled_entry) = resolve_bool(
        POINTER_GRAPH_ENABLED,
        DEFAULT_GRAPH_ENABLED,
        [
            (
                ConfigLayer::Global,
                global.and_then(|spec| spec.graph_enabled),
            ),
            (
                ConfigLayer::Device,
                device.and_then(|spec| spec.graph_enabled),
            ),
            (
                ConfigLayer::Adapter,
                adapter.and_then(|spec| spec.graph_enabled),
            ),
            (
                ConfigLayer::Workspace,
                workspace.and_then(|spec| spec.graph_enabled),
            ),
        ],
        caps.graph_restriction,
    );

    let (handoff_enabled, handoff_enabled_entry) = resolve_bool(
        POINTER_HANDOFF_ENABLED,
        DEFAULT_HANDOFF_ENABLED,
        [
            (
                ConfigLayer::Global,
                global.and_then(|spec| spec.handoff_enabled),
            ),
            (
                ConfigLayer::Device,
                device.and_then(|spec| spec.handoff_enabled),
            ),
            (
                ConfigLayer::Adapter,
                adapter.and_then(|spec| spec.handoff_enabled),
            ),
            (
                ConfigLayer::Workspace,
                workspace.and_then(|spec| spec.handoff_enabled),
            ),
        ],
        caps.handoff_restriction,
    );

    ResolvedOptions {
        max_record_bytes,
        max_scan_files,
        rollback_snapshots,
        graph_enabled,
        handoff_enabled,
        provenance: vec![
            max_record_bytes_entry,
            max_scan_files_entry,
            rollback_snapshots_entry,
            graph_enabled_entry,
            handoff_enabled_entry,
        ],
    }
}

pub fn ensure_unique_layer<T>(
    matches: &[T],
    layer: ConfigLayer,
) -> Result<Option<&T>, AdapterError> {
    match matches {
        [] => Ok(None),
        [single] => Ok(Some(single)),
        _ => {
            let message = match layer {
                ConfigLayer::Default => "Duplicate default configuration layer",
                ConfigLayer::Global => "Duplicate global settings document for the same scope",
                ConfigLayer::Device => "Duplicate device settings document for the same deviceId",
                ConfigLayer::Adapter => "Duplicate adapter document for the same adapterId",
                ConfigLayer::Workspace => {
                    "Duplicate workspace settings document for the same workspaceId and adapterId"
                }
            };
            Err(AdapterError::new(IssueCode::Conflict, message))
        }
    }
}

pub fn validate_no_duplicate_settings(docs: &[SettingsDoc]) -> Result<(), AdapterError> {
    let mut seen_global = false;
    let mut seen_devices = BTreeSet::new();
    let mut seen_workspaces = BTreeSet::new();

    for doc in docs {
        match &doc.scope {
            SettingsScope::Global => {
                if seen_global {
                    return Err(AdapterError::new(
                        IssueCode::Conflict,
                        "Duplicate global settings document for the same scope",
                    ));
                }
                seen_global = true;
            }
            SettingsScope::Device { device_id } => {
                if !seen_devices.insert(device_id.as_str()) {
                    return Err(AdapterError::new(
                        IssueCode::Conflict,
                        "Duplicate device settings document for the same deviceId",
                    ));
                }
            }
            SettingsScope::Workspace {
                workspace_id,
                adapter_id,
            } => {
                if !seen_workspaces.insert((workspace_id.as_str(), adapter_id.as_str())) {
                    return Err(AdapterError::new(
                        IssueCode::Conflict,
                        "Duplicate workspace settings document for the same workspaceId and adapterId",
                    ));
                }
            }
        }
    }

    Ok(())
}

pub fn select_unique_settings<'a>(
    docs: &'a [SettingsDoc],
    device_id: &str,
    workspace_id: &str,
    adapter_id: &str,
) -> Result<MatchedSettings<'a>, AdapterError> {
    if !is_slug(device_id) || !is_slug(workspace_id) || !is_slug(adapter_id) {
        return Err(AdapterError::new(
            IssueCode::Scope,
            "Settings resolution scope identifiers must be valid slugs",
        ));
    }

    let mut global_matches = Vec::new();
    let mut device_matches = Vec::new();
    let mut workspace_matches = Vec::new();

    for doc in docs {
        match &doc.scope {
            SettingsScope::Global => global_matches.push(&doc.options),
            SettingsScope::Device { device_id: current } if current == device_id => {
                device_matches.push(&doc.options);
            }
            SettingsScope::Workspace {
                workspace_id: current_workspace,
                adapter_id: current_adapter,
            } if current_workspace == workspace_id && current_adapter == adapter_id => {
                workspace_matches.push(&doc.options);
            }
            _ => {}
        }
    }

    Ok(MatchedSettings {
        global: ensure_unique_layer(&global_matches, ConfigLayer::Global)?.copied(),
        device: ensure_unique_layer(&device_matches, ConfigLayer::Device)?.copied(),
        workspace: ensure_unique_layer(&workspace_matches, ConfigLayer::Workspace)?.copied(),
    })
}

pub fn resolve_options_for_context(
    settings: &[SettingsDoc],
    adapter: &AdapterDoc,
    scope: &Scope,
    caps: &PolicyCaps,
) -> Result<ResolvedOptions, AdapterError> {
    scope.validate()?;
    let matched =
        select_unique_settings(settings, &scope.device_id, &scope.workspace_id, &adapter.id)?;
    Ok(resolve_effective_options(
        matched.global,
        matched.device,
        Some(&adapter.options),
        matched.workspace,
        caps,
    ))
}

fn resolve_u32(
    pointer: &str,
    default: u32,
    layers: [(ConfigLayer, Option<u32>); 4],
    cap: Option<u32>,
) -> (u32, ProvenanceEntry) {
    let mut chain = Vec::new();
    let mut winner = ConfigLayer::Default;
    let mut inherited = default;

    for (layer, value) in layers {
        if let Some(value) = value {
            chain.push(ProvenanceStep {
                layer,
                value: OptionValue::U32(value),
            });
            winner = layer;
            inherited = value;
        }
    }

    let (effective, restriction) = match cap {
        Some(limit) if inherited > limit => (limit, Some(Restriction::PolicyCap)),
        _ => (inherited, None),
    };

    (
        effective,
        ProvenanceEntry {
            pointer: pointer.to_owned(),
            effective: OptionValue::U32(effective),
            winner,
            chain,
            restriction,
        },
    )
}

fn resolve_bool(
    pointer: &str,
    default: bool,
    layers: [(ConfigLayer, Option<bool>); 4],
    restriction: Option<Restriction>,
) -> (bool, ProvenanceEntry) {
    let mut chain = Vec::new();
    let mut winner = ConfigLayer::Default;
    let mut inherited = default;

    for (layer, value) in layers {
        if let Some(value) = value {
            chain.push(ProvenanceStep {
                layer,
                value: OptionValue::Bool(value),
            });
            winner = layer;
            inherited = value;
        }
    }

    let effective = if restriction.is_some() {
        false
    } else {
        inherited
    };

    (
        effective,
        ProvenanceEntry {
            pointer: pointer.to_owned(),
            effective: OptionValue::Bool(effective),
            winner,
            chain,
            restriction,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CaptureOptions, RetainOptions};
    use std::collections::BTreeMap;

    fn options(
        max_record_bytes: Option<u32>,
        max_scan_files: Option<u32>,
        rollback_snapshots: Option<u32>,
        graph_enabled: Option<bool>,
        handoff_enabled: Option<bool>,
    ) -> OptionsSpec {
        let capture = if max_record_bytes.is_some() || max_scan_files.is_some() {
            Some(CaptureOptions {
                max_record_bytes,
                max_scan_files,
            })
        } else {
            None
        };
        let retain = rollback_snapshots.map(|value| RetainOptions {
            rollback_snapshots: Some(value),
        });
        OptionsSpec {
            capture,
            retain,
            graph_enabled,
            handoff_enabled,
        }
    }

    #[test]
    fn resolves_spec_defaults_when_all_layers_absent() {
        let resolved = resolve_effective_options(None, None, None, None, &PolicyCaps::default());
        assert_eq!(resolved.max_record_bytes, DEFAULT_MAX_RECORD_BYTES);
        assert_eq!(resolved.max_scan_files, DEFAULT_MAX_SCAN_FILES);
        assert_eq!(resolved.rollback_snapshots, DEFAULT_ROLLBACK_SNAPSHOTS);
        assert!(resolved.graph_enabled);
        assert!(resolved.handoff_enabled);
        assert_eq!(resolved.provenance.len(), 5);
        for entry in &resolved.provenance {
            assert_eq!(entry.winner, ConfigLayer::Default);
            assert!(entry.chain.is_empty());
            assert_eq!(entry.restriction, None);
        }
    }

    #[test]
    fn merges_four_layers_at_leaf_level_in_strict_priority_order() {
        let global = options(
            Some(131_072),
            Some(20_000),
            Some(15),
            Some(false),
            Some(true),
        );
        let device = options(None, Some(8_000), None, Some(true), None);
        let adapter = options(Some(32_768), None, Some(12), None, Some(false));
        let workspace = options(None, Some(4_000), None, None, Some(true));

        let resolved = resolve_effective_options(
            Some(&global),
            Some(&device),
            Some(&adapter),
            Some(&workspace),
            &PolicyCaps::default(),
        );

        assert_eq!(resolved.max_record_bytes, 32_768);
        assert_eq!(resolved.max_scan_files, 4_000);
        assert_eq!(resolved.rollback_snapshots, 12);
        assert!(resolved.graph_enabled);
        assert!(resolved.handoff_enabled);

        assert_eq!(resolved.provenance[0].pointer, POINTER_MAX_RECORD_BYTES);
        assert_eq!(resolved.provenance[0].winner, ConfigLayer::Adapter);
        assert_eq!(
            resolved.provenance[0].chain,
            vec![
                ProvenanceStep {
                    layer: ConfigLayer::Global,
                    value: OptionValue::U32(131_072),
                },
                ProvenanceStep {
                    layer: ConfigLayer::Adapter,
                    value: OptionValue::U32(32_768),
                },
            ]
        );

        assert_eq!(resolved.provenance[1].pointer, POINTER_MAX_SCAN_FILES);
        assert_eq!(resolved.provenance[1].winner, ConfigLayer::Workspace);
        assert_eq!(
            resolved.provenance[1].chain,
            vec![
                ProvenanceStep {
                    layer: ConfigLayer::Global,
                    value: OptionValue::U32(20_000),
                },
                ProvenanceStep {
                    layer: ConfigLayer::Device,
                    value: OptionValue::U32(8_000),
                },
                ProvenanceStep {
                    layer: ConfigLayer::Workspace,
                    value: OptionValue::U32(4_000),
                },
            ]
        );

        assert_eq!(resolved.provenance[2].winner, ConfigLayer::Adapter);
        assert_eq!(resolved.provenance[3].winner, ConfigLayer::Device);
        assert_eq!(resolved.provenance[4].winner, ConfigLayer::Workspace);
    }

    #[test]
    fn post_inheritance_restrictions_cannot_be_relaxed_by_higher_layers() {
        let workspace = options(Some(524_288), Some(500), Some(50), Some(true), Some(true));
        let caps = PolicyCaps::default()
            .with_max_record_bytes(16_384)
            .with_max_scan_files(5_000)
            .with_rollback_snapshots(10)
            .with_graph_restriction(Restriction::HardDeny)
            .with_handoff_restriction(Restriction::Unsupported);

        let resolved = resolve_effective_options(None, None, None, Some(&workspace), &caps);

        assert_eq!(resolved.max_record_bytes, 16_384);
        assert_eq!(resolved.provenance[0].effective, OptionValue::U32(16_384));
        assert_eq!(resolved.provenance[0].winner, ConfigLayer::Workspace);
        assert_eq!(
            resolved.provenance[0].restriction,
            Some(Restriction::PolicyCap)
        );

        assert_eq!(resolved.max_scan_files, 500);
        assert_eq!(resolved.provenance[1].effective, OptionValue::U32(500));
        assert_eq!(resolved.provenance[1].restriction, None);

        assert_eq!(resolved.rollback_snapshots, 10);
        assert_eq!(resolved.provenance[2].effective, OptionValue::U32(10));
        assert_eq!(
            resolved.provenance[2].restriction,
            Some(Restriction::PolicyCap)
        );

        assert!(!resolved.graph_enabled);
        assert_eq!(resolved.provenance[3].effective, OptionValue::Bool(false));
        assert_eq!(resolved.provenance[3].winner, ConfigLayer::Workspace);
        assert_eq!(
            resolved.provenance[3].restriction,
            Some(Restriction::HardDeny)
        );

        assert!(!resolved.handoff_enabled);
        assert_eq!(resolved.provenance[4].effective, OptionValue::Bool(false));
        assert_eq!(resolved.provenance[4].winner, ConfigLayer::Workspace);
        assert_eq!(
            resolved.provenance[4].restriction,
            Some(Restriction::Unsupported)
        );
    }

    #[test]
    fn duplicate_scope_matching_is_rejected_without_order_preference() {
        let global_a = SettingsDoc {
            version: 1,
            scope: SettingsScope::Global,
            options: options(Some(32_768), None, None, None, None),
        };
        let global_b = SettingsDoc {
            version: 1,
            scope: SettingsScope::Global,
            options: options(Some(16_384), None, None, None, None),
        };
        let device_a = SettingsDoc {
            version: 1,
            scope: SettingsScope::Device {
                device_id: "dev-demo".to_owned(),
            },
            options: options(None, Some(3_000), None, None, None),
        };
        let device_other = SettingsDoc {
            version: 1,
            scope: SettingsScope::Device {
                device_id: "dev-other".to_owned(),
            },
            options: options(None, Some(9_000), None, None, None),
        };
        let ws_a = SettingsDoc {
            version: 1,
            scope: SettingsScope::Workspace {
                workspace_id: "ws-demo".to_owned(),
                adapter_id: "demo-cli".to_owned(),
            },
            options: options(None, None, Some(5), None, None),
        };

        assert_eq!(
            select_unique_settings(
                &[global_a.clone(), global_b],
                "dev-demo",
                "ws-demo",
                "demo-cli"
            )
            .unwrap_err()
            .code,
            IssueCode::Conflict
        );
        assert_eq!(
            select_unique_settings(
                &[device_a.clone(), device_a.clone()],
                "dev-demo",
                "ws-demo",
                "demo-cli"
            )
            .unwrap_err()
            .code,
            IssueCode::Conflict
        );
        assert_eq!(
            select_unique_settings(
                &[ws_a.clone(), ws_a.clone()],
                "dev-demo",
                "ws-demo",
                "demo-cli"
            )
            .unwrap_err()
            .code,
            IssueCode::Conflict
        );
        assert_eq!(
            validate_no_duplicate_settings(&[device_other.clone(), device_other.clone()])
                .unwrap_err()
                .code,
            IssueCode::Conflict
        );

        let all_unique = vec![global_a, device_a, device_other, ws_a];
        assert!(validate_no_duplicate_settings(&all_unique).is_ok());

        let adapter = AdapterDoc {
            version: 1,
            id: "demo-cli".to_owned(),
            roots: BTreeMap::new(),
            sources: BTreeMap::new(),
            options: options(Some(24_576), None, None, Some(false), None),
        };
        let scope = Scope {
            workspace_id: "ws-demo".to_owned(),
            device_id: "dev-demo".to_owned(),
        };
        let resolved =
            resolve_options_for_context(&all_unique, &adapter, &scope, &PolicyCaps::default())
                .unwrap();
        assert_eq!(resolved.max_record_bytes, 24_576);
        assert_eq!(resolved.max_scan_files, 3_000);
        assert_eq!(resolved.rollback_snapshots, 5);
        assert!(!resolved.graph_enabled);
        assert!(resolved.handoff_enabled);
    }

    #[test]
    fn ensure_unique_layer_handles_empty_single_and_duplicate() {
        assert_eq!(
            ensure_unique_layer::<u32>(&[], ConfigLayer::Global).unwrap(),
            None
        );
        assert_eq!(
            ensure_unique_layer(&[42_u32], ConfigLayer::Device).unwrap(),
            Some(&42_u32)
        );
        assert_eq!(
            ensure_unique_layer(&[1_u32, 2_u32], ConfigLayer::Workspace)
                .unwrap_err()
                .code,
            IssueCode::Conflict
        );
    }

    #[test]
    fn provenance_serializes_closed_wire_schema_and_hashes_deterministically() {
        let global = options(Some(131_072), None, None, Some(true), None);
        let workspace = options(Some(262_144), None, None, Some(true), Some(false));
        let caps = PolicyCaps::default()
            .with_max_record_bytes(65_536)
            .with_graph_restriction(Restriction::HardDeny);

        let first = resolve_effective_options(Some(&global), None, None, Some(&workspace), &caps);
        let second = resolve_effective_options(Some(&global), None, None, Some(&workspace), &caps);
        assert_eq!(
            crate::digest_json(&first.provenance).unwrap(),
            crate::digest_json(&second.provenance).unwrap()
        );

        let encoded = serde_json::to_value(&first.provenance).unwrap();
        assert_eq!(encoded[0]["pointer"], POINTER_MAX_RECORD_BYTES);
        assert_eq!(encoded[0]["effective"], 65_536);
        assert_eq!(encoded[0]["winner"], "workspace");
        assert_eq!(encoded[0]["restriction"], "policy_cap");
        assert_eq!(encoded[0]["chain"][0]["layer"], "global");
        assert_eq!(encoded[0]["chain"][0]["value"], 131_072);
        assert_eq!(encoded[0]["chain"][1]["layer"], "workspace");
        assert_eq!(encoded[0]["chain"][1]["value"], 262_144);

        assert_eq!(encoded[3]["pointer"], POINTER_GRAPH_ENABLED);
        assert_eq!(encoded[3]["effective"], false);
        assert_eq!(encoded[3]["winner"], "workspace");
        assert_eq!(encoded[3]["restriction"], "hard_deny");

        assert_eq!(encoded[4]["pointer"], POINTER_HANDOFF_ENABLED);
        assert_eq!(encoded[4]["effective"], false);
        assert_eq!(encoded[4]["winner"], "workspace");
        assert!(encoded[4].get("restriction").is_none());
    }
}
