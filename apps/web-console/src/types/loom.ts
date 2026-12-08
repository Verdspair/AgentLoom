export type ConsoleModuleId =
  | "sessions"
  | "devices"
  | "sources"
  | "settings";

export type ConnectionMode = "tauri-ipc" | "daemon-http" | "disconnected" | "demo-offline";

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
  | "android-termux"
  | "unknown";

export type WorkspaceSyncMode = "history_only" | "diff_aware" | "local_prepare";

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
  platform?: string;
  transportKind: "tauri-ipc" | "http-lan" | "http-loopback";
  resources: ResourceBreakdown;
}

export interface SyncNowResponse {
  status: string;
  capturedRecords: number;
  pushedBundles: number;
  pulledBundles: number;
  observedAt: string;
}

export type CompatibilityLevel = "exact_match" | "compatible" | "incompatible";

export type SyncDirection = "bidirectional" | "receive_only" | "send_only" | "paused";

export interface LwwStamp {
  updatedAtMs: number;
  revision: number;
  updatedBy: string;
  updatedByName: string;
}

export interface DirectedFlowRule {
  enabled: boolean;
  mode: "all" | "selected";
  includeAdapters: string[];
  includeWorkspaces: string[];
  includeStandaloneAdapters: string[];
  includeSessions: string[];
}

export type DeliveryMode = "library_only" | "new_copy" | "overwrite";
export type OverwriteStrategy = "baseline_device" | "ai_consolidate";
export type AiConsolidateMode = "discuss_first" | "auto";
export type MissingWorkspaceAction = "wait_mapping" | "write_handoff";
export type DeliveryStatus =
  | "library_only"
  | "written_native"
  | "written_handoff"
  | "waiting_mapping"
  | "waiting_ai_review"
  | "queued_running";

export interface DeliveryPolicy {
  mode: DeliveryMode;
  overwriteStrategy: OverwriteStrategy;
  baselineDeviceId?: string | null;
  aiConsolidateMode: AiConsolidateMode;
  missingWorkspaceAction: MissingWorkspaceAction;
  adapterTargetMap: Record<string, string>;
}

export interface PeerPolicyView {
  peerId: string;
  pairKey: string;
  direction: SyncDirection;
  inbound: DirectedFlowRule;
  outbound: DirectedFlowRule;
  relayEnabled: boolean;
  delivery?: DeliveryPolicy;
  isCustom: boolean;
  stamp: LwwStamp;
}

export interface PeerPolicyUpdateRequest {
  direction: SyncDirection;
  inbound: DirectedFlowRule;
  outbound: DirectedFlowRule;
  relayEnabled: boolean;
  delivery?: DeliveryPolicy;
}

export interface CatalogSummarySession {
  sessionRef: string;
  recordId: string;
  title: string;
  workspaceId: string;
  isStandalone: boolean;
  updatedAt: string;
  bundleId?: string | null;
}

export interface CatalogSummaryWorkspace {
  workspaceId: string;
  workspaceName: string;
  sessionCount: number;
  latestUpdatedAt: string;
  sessions: CatalogSummarySession[];
}

export interface CatalogSummaryApp {
  adapterId: string;
  displayName: string;
  sessionCount: number;
  latestUpdatedAt: string;
  workspaces: CatalogSummaryWorkspace[];
  standaloneSessions: CatalogSummarySession[];
}

export interface CatalogSummaryResponse {
  deviceId: string;
  deviceName: string;
  totalSessions: number;
  cachedOffline?: boolean;
  apps: CatalogSummaryApp[];
}

export type RouteScopeMode = "all" | "selected";
export type RouteTargetKind = "library" | "adapter";
export type WorkspaceTargetMode = "auto_match" | "specific_dir" | "new_dir" | "standalone";
export type RouteDirection = "one_way" | "bidirectional" | "paused";

export interface RouteSource {
  deviceId: string;
  adapterId: string;
  scopeMode: RouteScopeMode;
  includeWorkspaces: string[];
  includeStandalone: boolean;
  includeSessions: string[];
}

export interface RouteTarget {
  deviceId: string;
  targetKind: RouteTargetKind;
  targetAdapterId?: string | null;
  workspaceMode: WorkspaceTargetMode;
  targetWorkspaceId?: string | null;
  targetWorkspacePath?: string | null;
  newWorkspaceName?: string | null;
}

export interface SyncRoute {
  routeId: string;
  name?: string | null;
  deleted?: boolean;
  source: RouteSource;
  target: RouteTarget;
  direction: RouteDirection;
  writeMode: DeliveryMode;
  overwriteStrategy: OverwriteStrategy;
  baselineDeviceId?: string | null;
  aiConsolidateMode: AiConsolidateMode;
  missingWorkspaceAction: MissingWorkspaceAction;
  stamp: LwwStamp;
}

export interface SyncRouteUpsert {
  name?: string | null;
  source: RouteSource;
  target: RouteTarget;
  direction: RouteDirection;
  writeMode: DeliveryMode;
  overwriteStrategy: OverwriteStrategy;
  baselineDeviceId?: string | null;
  aiConsolidateMode: AiConsolidateMode;
  missingWorkspaceAction: MissingWorkspaceAction;
}

export interface DeviceAppCatalog {
  deviceId: string;
  deviceName: string;
  isLocal: boolean;
  online: boolean;
  platform: string;
  totalSessions: number;
  cachedOffline: boolean;
  apps: CatalogSummaryApp[];
}

export interface RoutesOverviewResponse {
  routes: SyncRoute[];
  catalogs: DeviceAppCatalog[];
}

export interface RouteMutationResponse {
  route: SyncRoute;
  routes: SyncRoute[];
}

export interface RouteDeleteResponse {
  deleted: boolean;
  routeId: string;
  routes: SyncRoute[];
}

export interface PeerSummary {
  id: string;
  name: string;
  baseUrl: string;
  platform: string;
  online: boolean;
  latencyMs: number | null;
  pulledBundles: number;
  pushedBundles: number;
  lastError: string | null;
  remoteVersion?: string | null;
  protocolVersion?: number | null;
  compatibility?: CompatibilityLevel | null;
  compatibilityDetail?: string | null;
  addedAt: string;
  policy?: PeerPolicyView;
  routeCount?: number;
}

export interface PeersResponse {
  peers: PeerSummary[];
}

export interface DiscoveredLanPeer {
  instanceName: string;
  host: string;
  port: number;
  baseUrl: string;
  deviceId?: string | null;
  version?: string | null;
  platform?: string | null;
  discoverySource?: string | null;
}

export interface DiscoverPeersResponse {
  discovered: DiscoveredLanPeer[];
}

export interface SharedAdapterTemplate {
  id: string;
  revision: string;
  sourceCount: number;
  configYaml: string;
  fromPeerId: string;
  fromPeerName: string;
  fromPlatform: string;
}

export interface PeerAdapterTemplatesResponse {
  templates: SharedAdapterTemplate[];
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
  isStandalone?: boolean;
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
  sessionRef?: string;
  hasRawNative?: boolean;
  sourceWorkspacePath?: string | null;
  repoFingerprint?: string | null;
  deliveryStatus?: DeliveryStatus;
  deliveryTargetPath?: string | null;
  multiDeviceCount?: number;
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

export interface MaterializeSessionRequest {
  targetDir?: string;
  filename?: string;
  rewriteFromPrefix?: string;
  rewriteToPrefix?: string;
  format?: "uhl_handoff" | "native_jsonl";
  overwriteMode?: "overwrite" | "new_copy";
  targetAdapterId?: string;
  preferredOriginDevice?: string;
  customJsonl?: string;
}

export interface MultiDeviceSessionEntry {
  deviceId: string;
  deviceName: string;
  adapterId: string;
  agentLabel: string;
  sessionRef: string;
  recordId: string;
  title: string;
  summary: string;
  highlights: string[];
  updatedAt: string;
  hasRawNative: boolean;
  sourceWorkspacePath?: string | null;
}

export interface MultiDeviceContextResponse {
  workspaceId: string;
  workspaceName: string;
  repoFingerprint?: string | null;
  localDeviceId: string;
  localDeviceName: string;
  localWorkspacePath?: string | null;
  devices: Array<{
    deviceId: string;
    deviceName: string;
    workspacePath?: string | null;
    sessionCount: number;
    latestUpdatedAt: string;
  }>;
  entries: MultiDeviceSessionEntry[];
  aiDiscussPromptZh: string;
  aiDiscussPromptEn: string;
}

export interface ConsolidateWorkspaceRequest {
  strategy: OverwriteStrategy;
  baselineDeviceId?: string;
  aiMode?: AiConsolidateMode;
  targetDir?: string;
  targetAdapterId?: string;
  format?: "uhl_handoff" | "native_jsonl";
  overwriteMode?: "overwrite" | "new_copy";
  customMarkdown?: string;
  customJsonl?: string;
  sessionRef?: string;
}

export interface ConsolidateWorkspaceResponse {
  status: string;
  strategy: OverwriteStrategy;
  usedModel?: string | null;
  fallbackUsed: boolean;
  summaryMarkdown?: string | null;
  writtenPaths: string[];
  snapshotIds: string[];
  rewrittenPaths: number;
  message?: string | null;
}

export interface MaterializeSessionResponse {
  outcome: unknown;
  snapshotId: string | null;
  writtenPath: string | null;
  recordCount: number;
  rewrittenPaths: number;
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

export interface AdapterSyncScope {
  mode: "all" | "selected";
  includeWorkspaces: string[];
  includeSessions: string[];
  includeStandalone: boolean;
  displayName?: string;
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
  dataDir?: string | null;
  syncScope?: AdapterSyncScope;
}

export interface DiscoveredLocalApp {
  appId: string;
  displayName: string;
  dataDir: string;
  workspaceCount: number;
  sessionCount: number;
  standaloneCount: number;
  latestUpdatedAt: string;
  sampleWorkspaces: string[];
}

export interface DiscoverLocalAppsResponse {
  apps: DiscoveredLocalApp[];
}

export interface PreviewSessionItem {
  sessionId: string;
  title: string;
  workspaceId: string;
  workspaceName: string;
  isStandalone: boolean;
  turnCount: number;
  updatedAt: string;
}

export interface PreviewWorkspaceGroup {
  workspaceId: string;
  workspaceName: string;
  workspacePath?: string | null;
  sessionCount: number;
  latestUpdatedAt: string;
  sessions: PreviewSessionItem[];
}

export interface AppScopePreviewResponse {
  dataDir: string;
  suggestedAdapterId: string;
  suggestedDisplayName: string;
  suggestedYaml: string;
  totalSessions: number;
  workspaces: PreviewWorkspaceGroup[];
  standaloneSessions: PreviewSessionItem[];
  deniedCategories: string[];
  partial: boolean;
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
}

export interface InspectFinding {
  findingId: string;
  kind: "textLog" | "sqliteSlice" | "workspaceAssets" | "unknown";
  confidence: "low" | "medium" | "high";
  capabilities: Array<"inspect" | "capture" | "uhl" | "stage" | "native">;
  signals: Array<{ code: string; count?: number }>;
  fingerprint?: string;
  safeSelectors?: string[] | null;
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
    hardDeny: boolean;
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
  approvalRequired: boolean;
  issues: AdapterIssue[];
}

export interface SaveAdapterResponse {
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
  status: "synced" | "pending";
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
  syncMode?: WorkspaceSyncMode;
  repoFingerprint?: string | null;
  missingLocalMapping?: boolean;
  originDevices?: string[];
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

export interface WorkspaceSyncModeResponse {
  workspaceId: string;
  syncMode: WorkspaceSyncMode;
}

export interface LockfileRecord {
  relativePath: string;
  ecosystem: string;
  digest: string;
  bytes: number;
}

export interface WorkspaceEnvFingerprint {
  workspaceId: string;
  os: string;
  arch: string;
  lockfiles: LockfileRecord[];
  combinedDigest: string;
  observedAt: string;
}

export interface EnvPlanStep {
  ecosystem: string;
  commandPreview: string;
  required: boolean;
  requiresNetwork: boolean;
}

export interface WorkspaceEnvPlan {
  workspaceId: string;
  fingerprintDigest: string;
  targetOs: string;
  targetArch: string;
  state: string;
  steps: EnvPlanStep[];
  createdAt: string;
}

export interface WorkspaceEnvDiffResponse {
  workspaceId: string;
  syncMode: WorkspaceSyncMode;
  localFingerprint: WorkspaceEnvFingerprint;
  plan: WorkspaceEnvPlan;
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
  platform: DevicePlatform | string;
  online: boolean;
  isLocal: boolean;
  endpointHint: string;
  latencyMs: number | null;
  transportMode: "direct-lan-http" | "offline" | string;
}

export interface MeshEdge {
  id: string;
  source: string;
  target: string;
  protocolLabel: string;
  state: "direct" | "offline";
  latencyMs: number | null;
  direction?: SyncDirection;
  isCustom?: boolean;
  relayEnabled?: boolean;
}

export interface DiagnosticStepResult {
  step: number;
  layerName: string;
  status: "ok" | "blocked" | "unknown" | string;
  detail: string;
  suggestion?: string | null;
  observedAt: string;
}

export interface NetworkResponse {
  localDeviceId: string;
  localDeviceName: string;
  localListenAddr: string;
  localLanUrls?: string[];
  devices: MeshDevice[];
  edges: MeshEdge[];
  diagnosticTarget: string;
  diagnosticSteps: DiagnosticStepResult[];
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
}

export interface OptionalRefinerSettings {
  enabled: boolean;
  baseUrl: string;
  model: string;
  destinationAlias: string;
  isLoopback: boolean;
  approvedWorkspaceIds: string[];
  requirePreviewBeforeSend: boolean;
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
  syncIntervalSecs?: number;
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
    | "catalog.status"
    | "system.resources";
  scope: {
    workspaceId?: string;
    deviceId?: string;
  };
  reasonCode: string;
  observedAt: string;
}
