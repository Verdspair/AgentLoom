export type ConsoleModuleId =
  | "overview"
  | "adapters"
  | "workspaces"
  | "conflicts"
  | "network"
  | "settings";

export type ConnectionMode = "tauri-ipc" | "daemon-http" | "demo-offline";

export type SyncStage =
  | "received"
  | "encrypted_durable"
  | "authorized_closure_ready"
  | "verified_applied";

export type CaptureQuality = "sealed" | "observed" | "partial";

export type SessionStatus = "ready" | "queued_apply" | "forked" | "blocked";

export type DevicePlatform =
  | "macos"
  | "windows"
  | "linux"
  | "wsl2"
  | "android-apk"
  | "android-termux";

export type WorkspaceRole = "Owner" | "Member" | "Viewer" | "BlindVault" | "None";

export type OrthogonalBlockId =
  | "TextLogBlock"
  | "SqliteSliceBlock"
  | "WorkspaceAssetBlock"
  | "AgentGraphBlock"
  | "UhlHandoffBlock";

export type ConfigLayer = "default" | "global" | "device" | "adapter" | "workspace";

export type RestrictionKind = "hard_deny" | "policy_cap" | "unsupported";

export interface ResourceBreakdown {
  coreDaemonMiB: number;
  coreDaemonCpuPct: number;
  sidecarRunning: boolean;
  sidecarMiB: number;
  sidecarCpuPct: number;
  webviewTransientMiB: number;
  catalogState: "ready" | "rebuilding" | "degraded";
  observedAt: string;
}

export interface HealthResponse {
  status: "ok" | "degraded";
  daemonVersion: string;
  deviceId: string;
  deviceName: string;
  transportKind: "tauri-ipc" | "http-loopback";
  adminUnlocked: boolean;
  adminTrustedKeychain: boolean;
  policyFrozen: boolean;
  resources: ResourceBreakdown;
}

export interface PendingApplyItem {
  queueId: string;
  workspaceId: string;
  workspaceName: string;
  adapterId: string;
  agentLabel: string;
  sessionId: string;
  blockingProcess: string;
  blockingPid: number;
  reasonCode: string;
  queuedAt: string;
}

export interface SessionRecord {
  id: string;
  title: string;
  workspaceId: string;
  workspaceName: string;
  deviceId: string;
  deviceName: string;
  adapterId: string;
  agentLabel: string;
  branch: string;
  syncStage: SyncStage;
  quality: CaptureQuality;
  status: SessionStatus;
  turnCount: number;
  summary: string;
  updatedAt: string;
  canResumeLocally: boolean;
  resumeBlockedReason?: string;
  latestSnapshotId?: string;
  forkConflictId?: string;
  checkpointRef: string;
}

export interface OverviewResponse {
  localDeviceId: string;
  localDeviceName: string;
  onlineDevices: number;
  totalDevices: number;
  activeForkCount: number;
  pendingDraftCount: number;
  pendingApplyQueue: PendingApplyItem[];
  todayActiveSessions: number;
  todayTurns: number;
  resources: ResourceBreakdown;
  sessions: SessionRecord[];
}

export interface UhlHandoffResponse {
  sessionId: string;
  workspaceId: string;
  checkpointRef: string;
  mcpResourceUri: string;
  completeness: "complete" | "partial" | "unknown";
  quality: CaptureQuality;
  markdown: string;
  jsonPayload: {
    version: "1.0";
    kind: "SessionDigest";
    workspaceId: string;
    checkpointRef: string;
    sessionId: string;
    branch: string;
    highlights: string[];
    openTasks: string[];
    referencedPathRefs: Array<{ rootId: string; segments: string[] }>;
    redactedSecretsNote: string;
  };
  outboundProjectionPreview: string;
}

export interface RefineSessionRequest {
  destinationAlias: string;
  approvedOutboundPreview: boolean;
  previewText: string;
}

export interface RefineSessionResponse {
  sessionId: string;
  destinationAlias: string;
  model: string;
  refinedSummary: string;
  bulletHighlights: string[];
  isAdvisoryOverlay: true;
  fallbackUsed: boolean;
  generatedAt: string;
}

export interface AdapterIssue {
  code: string;
  severity: "info" | "warning" | "error";
  message: string;
  pointer?: string;
  sourceId?: string;
}

export interface AdapterSummary {
  id: string;
  displayName: string;
  revision: string;
  blocks: OrthogonalBlockId[];
  sourceCount: number;
  state: "active" | "degraded" | "isolated";
  fingerprint: string;
  updatedAt: string;
  configYaml: string;
}

export interface AdapterDraft {
  draftId: string;
  adapterId: string;
  planId: string;
  configDigest: string;
  baseRevision: string | null;
  proposedBy: "mcp-propose" | "inspect-wizard" | "external-recipe";
  blocks: OrthogonalBlockId[];
  allowedSelectors: string[];
  deniedCategories: string[];
  expiresAt: string;
  configYaml: string;
  changes: DryRunChange[];
}

export interface AdaptersResponse {
  mcpStatus: {
    ready: boolean;
    transport: "stdio";
    commandTemplate: string;
    enabledTools: string[];
    lastToolCallSummary: string | null;
  };
  adapters: AdapterSummary[];
  drafts: AdapterDraft[];
}

export interface InspectFinding {
  findingId: string;
  kind: "textLog" | "sqliteSlice" | "workspaceAssets" | "unknown";
  confidence: "low" | "medium" | "high";
  capabilities: Array<"inspect" | "capture" | "uhl" | "stage" | "native">;
  signals: Array<{ code: string; count?: number }>;
  fingerprint?: string;
  safeSelectors: string[];
  recommendedBlock: OrthogonalBlockId;
}

export interface InspectResponse {
  inspectionId: string;
  expiresAt: string;
  rootLabels: string[];
  completeness: "complete" | "partial";
  findings: InspectFinding[];
  deniedCategories: Array<{
    category: string;
    reason: string;
    hardDeny: true;
  }>;
  suggestedYaml: string;
}

export interface ValidateAdapterResponse {
  valid: boolean;
  configDigest: string | null;
  baseRevision: string | null;
  issues: AdapterIssue[];
}

export interface DryRunCheck {
  sourceId: string;
  outcome: "pass" | "degraded" | "blocked";
  capabilities: Array<"inspect" | "capture" | "uhl" | "stage" | "native">;
  fingerprint?: string;
  evidenceChanged: boolean;
}

export interface DryRunChange {
  pointer: string;
  action: "add" | "change" | "remove" | "unchanged";
  risk: "ordinary" | "capture_scope" | "write_boundary";
}

export interface ProvenanceEntry {
  pointer: string;
  effective: string | number | boolean;
  winner: ConfigLayer;
  chain: Array<{ layer: ConfigLayer; value: string | number | boolean }>;
  restriction?: RestrictionKind;
  description?: string;
}

export interface DryRunResponse {
  adapterId: string;
  baseRevision: string | null;
  configDigest: string;
  planId: string | null;
  expiresAt: string;
  checks: DryRunCheck[];
  changes: DryRunChange[];
  provenance: ProvenanceEntry[];
  approvalRequired: true;
  issues: AdapterIssue[];
}

export interface ApplyAdapterRequest {
  planId: string;
  configDigest: string;
  baseRevision: string | null;
  configYaml: string;
  humanConfirmed: boolean;
  operationId: string;
}

export interface ApplyAdapterResponse {
  operationId: string;
  adapterId: string;
  revision: string;
  previousRevision: string | null;
  state: "active";
  replayed: boolean;
}

export interface WorkspacePathMapping {
  deviceId: string;
  deviceName: string;
  platform: DevicePlatform;
  physicalRoot: string;
  verified: boolean;
  wslBridgeHint?: string;
}

export interface DeclarativeEnvItem {
  id: string;
  toolchain: string;
  manifestPath: string;
  expectedFingerprint: string;
  localStatus: "matched" | "drifted" | "missing" | "optional";
  commandPreview: string;
}

export interface GlobalAssetPack {
  id: string;
  name: string;
  category: "Skills" | "Rules" | "Prompt";
  version: string;
  syncScope: string;
  rolePermission: WorkspaceRole;
  status: "synced" | "pending" | "restricted";
  itemCount: number;
  containsScripts: boolean;
}

export interface TimelineEntry {
  id: string;
  workspaceId: string;
  workspaceName: string;
  deviceId: string;
  deviceName: string;
  agentLabel: string;
  dateKey: string;
  displayTime: string;
  summary: string;
  turnCount: number;
  syncGapNote?: string;
}

export interface WorkspaceRecord {
  id: string;
  name: string;
  rootId: string;
  defaultBranch: string;
  mappings: WorkspacePathMapping[];
  environments: DeclarativeEnvItem[];
  lastCheckpointAt: string;
}

export interface WorkspacesResponse {
  workspaces: WorkspaceRecord[];
  globalAssets: GlobalAssetPack[];
  dailyTimeline: TimelineEntry[];
  unsyncedGaps: Array<{
    workspaceId: string;
    deviceName: string;
    detail: string;
  }>;
  nonCausalTimeNotice: string;
}

export interface EnvPrepareResponse {
  workspaceId: string;
  envId: string;
  status: "completed" | "failed";
  logs: string[];
  updatedStatus: "matched" | "drifted";
}

export interface TurnDiffNode {
  turnNumber: number;
  turnId: string;
  promptSummary: string;
  toolsUsed: string[];
  artifactDelta: string;
  observedAt: string;
}

export interface ConflictRecord {
  id: string;
  kind: "session_fork" | "file_conflict" | "config_conflict";
  workspaceId: string;
  workspaceName: string;
  agentLabel: string;
  branch: string;
  status: "open" | "resolved";
  resolvedStrategy?: "keep_both" | "select_baseline_a" | "select_baseline_b" | "generate_fused_uhl";
  commonAncestor: {
    turnNumber: number;
    summary: string;
    checkpointRef: string;
  };
  branchA: {
    deviceId: string;
    deviceName: string;
    label: string;
    turns: TurnDiffNode[];
  };
  branchB: {
    deviceId: string;
    deviceName: string;
    label: string;
    turns: TurnDiffNode[];
  };
  fileDiff?: {
    pathRef: string;
    caseCollision: boolean;
    leftCode: string;
    rightCode: string;
  };
  configConflict?: {
    leftYaml: string;
    rightYaml: string;
  };
}

export interface RollbackSnapshot {
  snapshotId: string;
  workspaceId: string;
  workspaceName: string;
  adapterId: string;
  agentLabel: string;
  triggerReason: string;
  sizeBytes: number;
  createdAt: string;
  epoch: number;
  restorable: boolean;
}

export interface DeviceDiskUsage {
  deviceId: string;
  deviceName: string;
  sessionsMB: number;
  attachmentsMB: number;
  snapshotsMB: number;
  cacheMB: number;
}

export interface CleanupCandidate {
  id: string;
  workspaceId: string;
  workspaceName: string;
  deviceId: string;
  deviceName: string;
  category: "old_sessions" | "large_attachments" | "expired_snapshots" | "local_cache";
  title: string;
  itemCount: number;
  sizeMB: number;
  inactiveDays: number;
  soleUnsyncedCopy: boolean;
  canArchiveToUhl: boolean;
}

export interface ConflictsResponse {
  conflicts: ConflictRecord[];
  rollbackRetention: {
    keepLatestSnapshots: number;
    minAllowed: number;
    maxAllowed: number;
  };
  snapshots: RollbackSnapshot[];
  diskUsageByDevice: DeviceDiskUsage[];
  cleanupCandidates: CleanupCandidate[];
}

export interface MeshDevice {
  deviceId: string;
  deviceName: string;
  platform: DevicePlatform;
  parentDeviceId?: string;
  online: boolean;
  isLocal: boolean;
  isAdminDevice: boolean;
  keychainTrusted: boolean;
  spkiFingerprint: string;
  endpointHint: string;
  latencyMs: number | null;
  transportMode: "direct-lan-quic" | "anchor-relay" | "sidecar-ciphertext" | "local-sandbox" | "offline";
  workspaceRoles: Record<string, WorkspaceRole>;
  envSecretAccess: Record<string, {
    enabled: boolean;
    allowedKeys: string[];
    purpose: string;
  }>;
  revoked: boolean;
}

export interface MeshEdge {
  id: string;
  source: string;
  target: string;
  protocolLabel: string;
  state: "direct" | "sidecar" | "anchor" | "offline";
  latencyMs: number | null;
}

export interface DiagnosticLayerResult {
  step: number;
  layerName: string;
  plane: "control" | "data" | "both";
  verdict: "detected_ok" | "suspected_blocked" | "unknown";
  evidence: string;
  observedAt: string;
  bypassSuggestion?: string;
}

export interface PairingSessionResponse {
  pairingId: string;
  shortCode: string;
  qrPayload: string;
  adminRootFingerprint: string;
  localDeviceFingerprint: string;
  policyHeadDigest: string;
  expiresInSeconds: number;
}

export interface NetworkAdminResponse {
  trustDomainId: string;
  adminRootFingerprint: string;
  policyHeadDigest: string;
  policyEpoch: number;
  policyFrozen: boolean;
  adminVaultState: "uninitialized" | "locked" | "unlocked_session" | "unlocked_keychain";
  keychainBackendLabel: string;
  envSecretChannelEnabled: boolean;
  devices: MeshDevice[];
  edges: MeshEdge[];
  workspaces: Array<{ id: string; name: string }>;
  diagnosticTargetDeviceId: string;
  diagnosticSteps: DiagnosticLayerResult[];
  termuxNode: {
    status: "unpaired" | "pending_pair" | "paired_online" | "revoked";
    deviceId: string;
    fingerprint: string;
    abiLabel: string;
    sandboxIsolationNotice: string;
    authorizedWorkspaces: Record<string, WorkspaceRole>;
  };
}

export interface EventBusTriggerRule {
  id: string;
  enabled: boolean;
  eventTopic: string;
  allowedAction:
    | "refresh_catalog_projection"
    | "show_local_notification"
    | "queue_local_daily_report"
    | "request_local_sync";
  description: string;
  throttleSeconds: number;
}

export interface NotificationTierPolicy {
  routineSyncAndQueue: "silent_log" | "tray_badge";
  forkAndValidation: "tray_badge" | "system_alert";
  policyFreezeAndRevoke: "system_alert";
}

export interface OptionalRefinerSettings {
  enabled: boolean;
  baseUrl: string;
  model: string;
  destinationAlias: string;
  isLoopback: boolean;
  apiKeyStoredInKeychain: boolean;
  approvedWorkspaceIds: string[];
  requirePreviewBeforeSend: true;
}

export interface SettingsResponse {
  configFingerprint: string;
  inspectContext: {
    deviceId: string;
    adapterId: string;
    workspaceId: string;
  };
  provenance: ProvenanceEntry[];
  notificationTiers: NotificationTierPolicy;
  triggers: EventBusTriggerRule[];
  refiner: OptionalRefinerSettings;
  appearance: {
    theme: "system" | "dark" | "light";
    closeWindowBehavior: "destroy_webview_keep_tray" | "minimize_to_tray";
    linuxBrowserFallback: boolean;
  };
  resources: ResourceBreakdown;
}

export interface LoomEventFrame {
  seq: number;
  eventId: string;
  category:
    | "sync.progress"
    | "apply.queue"
    | "conflict.events"
    | "adapter.drafts"
    | "admin.policy"
    | "catalog.status"
    | "system.resources";
  scope: {
    workspaceId?: string;
    deviceId?: string;
  };
  reasonCode: string;
  observedAt: string;
}
