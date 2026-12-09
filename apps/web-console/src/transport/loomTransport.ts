import { invoke, isTauri } from "@tauri-apps/api/core";
import type {
  AdapterSyncScope,
  AdaptersResponse,
  AppScopePreviewResponse,
  CatalogSummaryResponse,
  ConflictsResponse,
  ConsolidateWorkspaceRequest,
  ConsolidateWorkspaceResponse,
  ConnectionMode,
  DiscoverLocalAppsResponse,
  DiscoverPeersResponse,
  DryRunResponse,
  EnvPrepareResponse,
  HealthResponse,
  InspectResponse,
  LoomEventFrame,
  NetworkResponse,
  OverviewResponse,
  PeerAdapterTemplatesResponse,
  PeerPolicyUpdateRequest,
  PeerPolicyView,
  PeersResponse,
  MaterializeSessionRequest,
  MaterializeSessionResponse,
  MultiDeviceContextResponse,
  RefineSessionRequest,
  RefineSessionResponse,
  RouteDeleteResponse,
  RouteMutationResponse,
  RoutesOverviewResponse,
  SaveAdapterResponse,
  SessionRecord,
  SettingsResponse,
  SyncNowResponse,
  SyncRouteUpsert,
  UhlHandoffResponse,
  ValidateAdapterResponse,
  WorkspaceEnvDiffResponse,
  WorkspaceSyncMode,
  WorkspaceSyncModeResponse,
  WorkspacesResponse
} from "../types/loom";
import { DemoLoomEngine } from "./demoEngine";

export interface LoomTransportOptions {
  baseUrl?: string;
  fetchFn?: typeof fetch;
  forceDemo?: boolean;
  onModeChange?: (mode: ConnectionMode, detail: string) => void;
}

type HttpMethod = "GET" | "POST" | "PUT" | "DELETE";

class DaemonRequestError extends Error {
  readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = "DaemonRequestError";
    this.status = status;
  }
}

export const DAEMON_API_PATHS = {
  health: "/api/v1/health",
  overview: "/api/v1/overview",
  syncNow: "/api/v1/sync/now",
  sessions: "/api/v1/sessions",
  sessionHandoff: (id: string) => `/api/v1/sessions/${encodeURIComponent(id)}/handoff`,
  sessionRefine: (id: string) => `/api/v1/sessions/${encodeURIComponent(id)}/refine`,
  sessionMaterialize: (id: string) => `/api/v1/sessions/${encodeURIComponent(id)}/materialize`,
  routes: "/api/v1/routes",
  routeItem: (id: string) => `/api/v1/routes/${encodeURIComponent(id)}`,
  catalogSummary: "/api/v1/catalog/summary",
  peers: "/api/v1/peers",
  peerDelete: (id: string) => `/api/v1/peers/${encodeURIComponent(id)}`,
  peerPolicy: (id: string) => `/api/v1/peers/${encodeURIComponent(id)}/policy`,
  peerCatalogSummary: (id: string) => `/api/v1/peers/${encodeURIComponent(id)}/catalog-summary`,
  peersDiscover: "/api/v1/peers/discover",
  peersAdapterTemplates: "/api/v1/peers/adapter-templates",
  adapters: "/api/v1/adapters",
  adaptersDiscoverApps: "/api/v1/adapters/discover-apps",
  adaptersPreviewScope: "/api/v1/adapters/preview-scope",
  adaptersSave: "/api/v1/adapters/save",
  adapterScope: (id: string) => `/api/v1/adapters/${encodeURIComponent(id)}/scope`,
  adaptersInspect: "/api/v1/adapters/inspect",
  adaptersValidate: "/api/v1/adapters/validate",
  adaptersDryRun: "/api/v1/adapters/dry-run",
  adapterDelete: (id: string) => `/api/v1/adapters/${encodeURIComponent(id)}`,
  workspaces: "/api/v1/workspaces",
  workspaceMapping: (id: string) => `/api/v1/workspaces/${encodeURIComponent(id)}/mapping`,
  workspaceSyncMode: (id: string) => `/api/v1/workspaces/${encodeURIComponent(id)}/sync-mode`,
  workspaceEnvDiff: (id: string) => `/api/v1/workspaces/${encodeURIComponent(id)}/env-diff`,
  workspaceEnvPrepare: (id: string) => `/api/v1/workspaces/${encodeURIComponent(id)}/env-prepare`,
  workspaceMultiDeviceContext: (id: string) => `/api/v1/workspaces/${encodeURIComponent(id)}/multi-device-context`,
  workspaceConsolidate: (id: string) => `/api/v1/workspaces/${encodeURIComponent(id)}/consolidate`,
  conflicts: "/api/v1/conflicts",
  conflictResolve: (id: string) => `/api/v1/conflicts/${encodeURIComponent(id)}/resolve`,
  rollbackRestore: (snapshotId: string) => `/api/v1/rollback/${encodeURIComponent(snapshotId)}/restore`,
  rollbackRetention: "/api/v1/rollback/retention",
  cleanupExecute: "/api/v1/cleanup/execute",
  network: "/api/v1/network",
  networkDiagnose: "/api/v1/network/diagnose",
  settings: "/api/v1/settings",
  eventsWs: "/api/v1/events/ws"
} as const;

export class LoomTransport {
  private readonly baseUrl: string;
  private readonly fetchFn: typeof fetch;
  private readonly demo = new DemoLoomEngine();
  private readonly modeListeners = new Set<(mode: ConnectionMode, detail: string) => void>();
  private mode: ConnectionMode;
  private modeDetail: string;

  constructor(options: LoomTransportOptions = {}) {
    this.baseUrl = (options.baseUrl ?? "").replace(/\/+$/, "");
    this.fetchFn = options.fetchFn ?? ((input, init) => globalThis.fetch(input, init));
    if (options.onModeChange) {
      this.modeListeners.add(options.onModeChange);
    }
    const explicitDemo = Boolean(options.forceDemo) || this.detectDemoQueryParam();
    if (explicitDemo) {
      this.mode = "demo-offline";
      this.modeDetail = "demo-offline";
    } else if (this.detectTauriRuntime()) {
      this.mode = "tauri-ipc";
      this.modeDetail = "tauri-ipc";
    } else {
      this.mode = "daemon-http";
      this.modeDetail = "daemon-http";
    }
  }

  private detectDemoQueryParam(): boolean {
    try {
      if (typeof window === "undefined" || !window.location?.search) {
        return false;
      }
      return new URLSearchParams(window.location.search).get("demo") === "1";
    } catch {
      return false;
    }
  }

  private detectTauriRuntime(): boolean {
    try {
      return typeof window !== "undefined" && isTauri();
    } catch {
      return false;
    }
  }

  private preferredLiveMode(): "tauri-ipc" | "daemon-http" {
    return this.detectTauriRuntime() ? "tauri-ipc" : "daemon-http";
  }

  getConnectionMode(): ConnectionMode {
    return this.mode;
  }

  getModeDetail(): string {
    return this.modeDetail;
  }

  isDemoMode(): boolean {
    return this.mode === "demo-offline";
  }

  isDisconnected(): boolean {
    return this.mode === "disconnected";
  }

  onModeChange(listener: (mode: ConnectionMode, detail: string) => void): () => void {
    this.modeListeners.add(listener);
    return () => {
      this.modeListeners.delete(listener);
    };
  }

  private updateMode(next: ConnectionMode, detail: string): void {
    if (this.mode === next && this.modeDetail === detail) {
      return;
    }
    this.mode = next;
    this.modeDetail = detail;
    for (const listener of this.modeListeners) {
      listener(next, detail);
    }
  }

  async probeDaemon(): Promise<HealthResponse> {
    if (this.mode === "demo-offline") {
      return this.demo.getHealth();
    }
    if (this.detectTauriRuntime()) {
      try {
        const res = await invoke<HealthResponse>("loom_rpc", {
          method: "GET",
          path: DAEMON_API_PATHS.health
        });
        this.updateMode("tauri-ipc", `tauri-ipc (${res.daemonVersion})`);
        return res;
      } catch (err) {
        const detail = err instanceof Error ? err.message : String(err);
        this.updateMode("disconnected", detail);
        throw new Error(detail);
      }
    }

    try {
      const res = await this.rawHttpRequest<HealthResponse>("GET", DAEMON_API_PATHS.health, undefined, 3000);
      this.updateMode("daemon-http", `daemon-http (${res.daemonVersion})`);
      return res;
    } catch (err) {
      const detail = err instanceof Error ? err.message : String(err);
      this.updateMode("disconnected", detail);
      throw new Error(detail);
    }
  }

  async retryDaemonConnection(): Promise<HealthResponse> {
    const targetMode = this.preferredLiveMode();
    this.updateMode(
      targetMode,
      targetMode
    );
    return this.probeDaemon();
  }

  private buildHeaders(method: HttpMethod): Record<string, string> {
    const headers: Record<string, string> = {
      Accept: "application/json"
    };
    if (method !== "GET" && method !== "DELETE") {
      headers["Content-Type"] = "application/json";
    }
    return headers;
  }

  private async rawHttpRequest<T>(
    method: HttpMethod,
    path: string,
    body?: unknown,
    timeoutMs?: number
  ): Promise<T> {
    const url = `${this.baseUrl}${path}`;
    const controller = timeoutMs ? new AbortController() : null;
    const timer = controller && timeoutMs ? setTimeout(() => controller.abort(), timeoutMs) : null;
    try {
      const response = await this.fetchFn(url, {
        method,
        headers: this.buildHeaders(method),
        signal: controller?.signal,
        body: body !== undefined ? JSON.stringify(body) : undefined
      });
      const contentType = response.headers.get("content-type") ?? "";
      if (!response.ok) {
        if (contentType.includes("application/json")) {
          const payload = (await response.json().catch(() => null)) as { error?: string } | null;
          throw new DaemonRequestError(
            payload?.error || `Service request failed (${response.status})`,
            response.status
          );
        }
        throw new Error(`Service request failed (${response.status})`);
      }
      if (!contentType.includes("application/json")) {
        throw new Error("Target did not return a valid AgentLoom JSON response");
      }
      return (await response.json()) as T;
    } finally {
      if (timer) {
        clearTimeout(timer);
      }
    }
  }

  private async requestWithFallback<T>(
    method: HttpMethod,
    path: string,
    body: unknown | undefined,
    demoHandler: () => T
  ): Promise<T> {
    if (this.mode === "demo-offline") {
      return demoHandler();
    }

    const liveMode = this.preferredLiveMode();
    if (liveMode === "tauri-ipc") {
      try {
        const result = await invoke<T>("loom_rpc", {
          method,
          path,
          body
        });
        if (this.mode !== "tauri-ipc") {
          this.updateMode("tauri-ipc", "tauri-ipc");
        }
        return result;
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        const httpMatch = /^DAEMON_HTTP:(\d+):(.*)$/.exec(message);
        if (httpMatch) {
          const status = Number(httpMatch[1]);
          const detail = httpMatch[2] || `Request failed (${status})`;
          throw new DaemonRequestError(detail, status);
        }
        const unreachableMatch = /^DAEMON_UNREACHABLE:(.*)$/.exec(message);
        if (unreachableMatch) {
          const detail = unreachableMatch[1] || "Local service unreachable";
          if (path === DAEMON_API_PATHS.health) {
            this.updateMode("disconnected", detail);
          }
          throw new Error(detail);
        }
        throw err instanceof Error ? err : new Error(message);
      }
    }

    try {
      const result = await this.rawHttpRequest<T>(method, path, body);
      if (this.mode !== "daemon-http") {
        this.updateMode("daemon-http", "daemon-http");
      }
      return result;
    } catch (err) {
      if (err instanceof DaemonRequestError) {
        throw err;
      }
      const detail = err instanceof Error ? err.message : String(err);
      if (path === DAEMON_API_PATHS.health) {
        this.updateMode("disconnected", detail);
      }
      throw new Error(detail);
    }
  }

  subscribeEvents(onFrame: (frame: LoomEventFrame) => void): () => void {
    if (this.mode === "demo-offline") {
      return this.demo.subscribe(onFrame);
    }
    if (this.mode === "disconnected" || typeof WebSocket === "undefined") {
      return () => {};
    }

    let closed = false;
    let socket: WebSocket | null = null;
    let reconnectTimer: ReturnType<typeof setTimeout> | null = null;

    const connect = () => {
      if (closed || this.mode === "demo-offline") {
        return;
      }
      const wsUrl = this.buildWebSocketUrl();
      try {
        socket = new WebSocket(wsUrl);
      } catch {
        return;
      }
      socket.onmessage = (event) => {
        try {
          const parsed = JSON.parse(String(event.data)) as LoomEventFrame;
          if (typeof parsed.seq === "number") {
            onFrame(parsed);
          }
        } catch {
          return;
        }
      };
      socket.onclose = () => {
        if (!closed && (this.mode === "daemon-http" || this.mode === "tauri-ipc")) {
          reconnectTimer = setTimeout(connect, 4000);
        }
      };
    };

    connect();

    return () => {
      closed = true;
      if (reconnectTimer) {
        clearTimeout(reconnectTimer);
      }
      if (socket) {
        socket.close();
      }
    };
  }

  private buildWebSocketUrl(): string {
    if (this.baseUrl.startsWith("http://") || this.baseUrl.startsWith("https://")) {
      return `${this.baseUrl.replace(/^http/, "ws")}${DAEMON_API_PATHS.eventsWs}`;
    }
    if (this.mode === "tauri-ipc") {
      return `ws://127.0.0.1:18790${DAEMON_API_PATHS.eventsWs}`;
    }
    if (typeof window !== "undefined" && window.location) {
      const { protocol, host, hostname } = window.location;
      if (protocol === "tauri:" || hostname === "tauri.localhost" || !host) {
        return `ws://127.0.0.1:18790${DAEMON_API_PATHS.eventsWs}`;
      }
      const wsProto = protocol === "https:" ? "wss:" : "ws:";
      return `${wsProto}//${host}${DAEMON_API_PATHS.eventsWs}`;
    }
    return `ws://127.0.0.1:18790${DAEMON_API_PATHS.eventsWs}`;
  }

  getHealth(): Promise<HealthResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.health, undefined, () =>
      this.demo.getHealth()
    );
  }

  getOverview(): Promise<OverviewResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.overview, undefined, () =>
      this.demo.getOverview()
    );
  }

  syncNow(): Promise<SyncNowResponse> {
    return this.requestWithFallback("POST", DAEMON_API_PATHS.syncNow, {}, () =>
      this.demo.syncNow()
    );
  }

  getPeers(): Promise<PeersResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.peers, undefined, () =>
      this.demo.getPeers()
    );
  }

  addPeer(baseUrl: string, name?: string): Promise<PeersResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.peers,
      name && name.trim().length > 0 ? { baseUrl, name: name.trim() } : { baseUrl },
      () => this.demo.addPeer(baseUrl, name)
    );
  }

  removePeer(id: string): Promise<PeersResponse> {
    return this.requestWithFallback("DELETE", DAEMON_API_PATHS.peerDelete(id), undefined, () =>
      this.demo.removePeer(id)
    );
  }

  getPeerPolicy(peerId: string): Promise<PeerPolicyView> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.peerPolicy(peerId), undefined, () =>
      this.demo.getPeerPolicy(peerId)
    );
  }

  updatePeerPolicy(peerId: string, req: PeerPolicyUpdateRequest): Promise<PeerPolicyView> {
    return this.requestWithFallback("PUT", DAEMON_API_PATHS.peerPolicy(peerId), req, () =>
      this.demo.updatePeerPolicy(peerId, req)
    );
  }

  getPeerCatalogSummary(peerId: string): Promise<CatalogSummaryResponse> {
    return this.requestWithFallback(
      "GET",
      DAEMON_API_PATHS.peerCatalogSummary(peerId),
      undefined,
      () => this.demo.getPeerCatalogSummary(peerId)
    );
  }

  getLocalCatalogSummary(): Promise<CatalogSummaryResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.catalogSummary, undefined, () =>
      this.demo.getLocalCatalogSummary()
    );
  }

  getRoutes(refresh?: boolean): Promise<RoutesOverviewResponse> {
    const path = refresh ? `${DAEMON_API_PATHS.routes}?refresh=true` : DAEMON_API_PATHS.routes;
    return this.requestWithFallback("GET", path, undefined, () =>
      this.demo.getRoutes(refresh)
    );
  }

  createRoute(payload: SyncRouteUpsert): Promise<RouteMutationResponse> {
    return this.requestWithFallback("POST", DAEMON_API_PATHS.routes, payload, () =>
      this.demo.createRoute(payload)
    );
  }

  updateRoute(routeId: string, payload: SyncRouteUpsert): Promise<RouteMutationResponse> {
    return this.requestWithFallback("PUT", DAEMON_API_PATHS.routeItem(routeId), payload, () =>
      this.demo.updateRoute(routeId, payload)
    );
  }

  deleteRoute(routeId: string): Promise<RouteDeleteResponse> {
    return this.requestWithFallback("DELETE", DAEMON_API_PATHS.routeItem(routeId), undefined, () =>
      this.demo.deleteRoute(routeId)
    );
  }

  discoverLanPeers(): Promise<DiscoverPeersResponse> {
    return this.requestWithFallback("POST", DAEMON_API_PATHS.peersDiscover, {}, () =>
      this.demo.discoverLanPeers()
    );
  }

  getPeerAdapterTemplates(): Promise<PeerAdapterTemplatesResponse> {
    return this.requestWithFallback(
      "GET",
      DAEMON_API_PATHS.peersAdapterTemplates,
      undefined,
      () => this.demo.getPeerAdapterTemplates()
    );
  }

  getSessions(filters?: {
    deviceId?: string;
    adapterId?: string;
    query?: string;
  }): Promise<SessionRecord[]> {
    const params = new URLSearchParams();
    if (filters?.deviceId && filters.deviceId !== "all") {
      params.set("deviceId", filters.deviceId);
    }
    if (filters?.adapterId && filters.adapterId !== "all") {
      params.set("adapterId", filters.adapterId);
    }
    if (filters?.query && filters.query.trim().length > 0) {
      params.set("q", filters.query.trim());
    }
    const qs = params.toString();
    const path = qs ? `${DAEMON_API_PATHS.sessions}?${qs}` : DAEMON_API_PATHS.sessions;
    return this.requestWithFallback("GET", path, undefined, () => this.demo.getSessions(filters));
  }

  getSessionHandoff(sessionId: string): Promise<UhlHandoffResponse> {
    return this.requestWithFallback(
      "GET",
      DAEMON_API_PATHS.sessionHandoff(sessionId),
      undefined,
      () => this.demo.getSessionHandoff(sessionId)
    );
  }

  refineSession(sessionId: string, req: RefineSessionRequest): Promise<RefineSessionResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.sessionRefine(sessionId),
      {
        destinationAlias: req.destinationAlias,
        previewText: req.previewText
      },
      () => this.demo.refineSession(sessionId, req)
    );
  }

  materializeSession(
    sessionId: string,
    req: MaterializeSessionRequest
  ): Promise<MaterializeSessionResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.sessionMaterialize(sessionId),
      req,
      () => this.demo.materializeSession(sessionId, req)
    );
  }

  getAdapters(): Promise<AdaptersResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.adapters, undefined, () =>
      this.demo.getAdapters()
    );
  }

  discoverLocalApps(): Promise<DiscoverLocalAppsResponse> {
    return this.requestWithFallback("POST", DAEMON_API_PATHS.adaptersDiscoverApps, {}, () =>
      this.demo.discoverLocalApps()
    );
  }

  previewAppScope(directoryPath: string): Promise<AppScopePreviewResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.adaptersPreviewScope,
      { directoryPath },
      () => this.demo.previewAppScope(directoryPath)
    );
  }

  updateAdapterScope(
    adapterId: string,
    scope: AdapterSyncScope
  ): Promise<AdapterSyncScope & { adapterId: string }> {
    return this.requestWithFallback("PUT", DAEMON_API_PATHS.adapterScope(adapterId), scope, () =>
      this.demo.updateAdapterScope(adapterId, scope)
    );
  }

  saveAdapter(
    configYaml: string,
    agentDataDir?: string,
    displayName?: string,
    syncScope?: AdapterSyncScope
  ): Promise<SaveAdapterResponse> {
    const payload: Record<string, unknown> = { configYaml };
    if (agentDataDir && agentDataDir.trim().length > 0) {
      payload.agentDataDir = agentDataDir.trim();
    }
    if (displayName && displayName.trim().length > 0) {
      payload.displayName = displayName.trim();
    }
    if (syncScope) {
      payload.syncScope = syncScope;
    }
    return this.requestWithFallback("POST", DAEMON_API_PATHS.adaptersSave, payload, () =>
      this.demo.saveAdapter(configYaml, agentDataDir, displayName, syncScope)
    );
  }

  inspectAdapterDir(directoryPath: string): Promise<InspectResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.adaptersInspect,
      { directoryPath },
      () => this.demo.inspectDirectory(directoryPath)
    );
  }

  validateAdapter(configYaml: string, baseRevision: string | null): Promise<ValidateAdapterResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.adaptersValidate,
      { configYaml, baseRevision },
      () => this.demo.validateAdapter(configYaml, baseRevision)
    );
  }

  dryRunAdapter(configYaml: string, baseRevision: string | null): Promise<DryRunResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.adaptersDryRun,
      { configYaml, baseRevision },
      () => this.demo.dryRunAdapter(configYaml, baseRevision)
    );
  }

  deleteAdapter(adapterId: string): Promise<{ deleted: boolean; adapterId: string }> {
    return this.requestWithFallback(
      "DELETE",
      DAEMON_API_PATHS.adapterDelete(adapterId),
      undefined,
      () => this.demo.deleteAdapter(adapterId)
    );
  }

  getWorkspaces(): Promise<WorkspacesResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.workspaces, undefined, () =>
      this.demo.getWorkspaces()
    );
  }

  updateWorkspaceMapping(
    workspaceId: string,
    deviceId: string,
    physicalRoot: string
  ): Promise<WorkspacesResponse> {
    return this.requestWithFallback(
      "PUT",
      DAEMON_API_PATHS.workspaceMapping(workspaceId),
      { deviceId, physicalRoot },
      () => this.demo.updateWorkspaceMapping(workspaceId, deviceId, physicalRoot)
    );
  }

  updateWorkspaceSyncMode(
    workspaceId: string,
    syncMode: WorkspaceSyncMode
  ): Promise<WorkspaceSyncModeResponse> {
    return this.requestWithFallback(
      "PUT",
      DAEMON_API_PATHS.workspaceSyncMode(workspaceId),
      { syncMode },
      () => this.demo.updateWorkspaceSyncMode(workspaceId, syncMode)
    );
  }

  getWorkspaceEnvDiff(workspaceId: string): Promise<WorkspaceEnvDiffResponse> {
    return this.requestWithFallback(
      "GET",
      DAEMON_API_PATHS.workspaceEnvDiff(workspaceId),
      undefined,
      () => this.demo.getWorkspaceEnvDiff(workspaceId)
    );
  }

  prepareWorkspaceEnv(workspaceId: string, envId: string): Promise<EnvPrepareResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.workspaceEnvPrepare(workspaceId),
      { envId },
      () => this.demo.prepareWorkspaceEnv(workspaceId, envId)
    );
  }

  getWorkspaceMultiDeviceContext(workspaceId: string): Promise<MultiDeviceContextResponse> {
    return this.requestWithFallback(
      "GET",
      DAEMON_API_PATHS.workspaceMultiDeviceContext(workspaceId),
      undefined,
      () => this.demo.getWorkspaceMultiDeviceContext(workspaceId)
    );
  }

  consolidateWorkspace(
    workspaceId: string,
    req: ConsolidateWorkspaceRequest
  ): Promise<ConsolidateWorkspaceResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.workspaceConsolidate(workspaceId),
      req,
      () => this.demo.consolidateWorkspace(workspaceId, req)
    );
  }

  getConflicts(): Promise<ConflictsResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.conflicts, undefined, () =>
      this.demo.getConflicts()
    );
  }

  resolveConflict(
    conflictId: string,
    strategy: "keep_both" | "select_baseline_a" | "select_baseline_b" | "generate_fused_uhl"
  ): Promise<ConflictsResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.conflictResolve(conflictId),
      { strategy },
      () => this.demo.resolveConflict(conflictId, strategy)
    );
  }

  restoreSnapshot(snapshotId: string): Promise<{ restored: boolean; safetySnapshotId: string }> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.rollbackRestore(snapshotId),
      {},
      () => this.demo.restoreSnapshot(snapshotId)
    );
  }

  updateRollbackRetention(keepLatestSnapshots: number): Promise<ConflictsResponse> {
    return this.requestWithFallback(
      "PUT",
      DAEMON_API_PATHS.rollbackRetention,
      { keepLatestSnapshots },
      () => this.demo.updateRollbackRetention(keepLatestSnapshots)
    );
  }

  executeCleanup(
    candidateIds: string[],
    archiveToUhl: boolean
  ): Promise<{ freedMB: number; archivedCount: number; skippedProtectedIds: string[] }> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.cleanupExecute,
      { candidateIds, archiveToUhl },
      () => this.demo.executeCleanup(candidateIds, archiveToUhl)
    );
  }

  getNetwork(): Promise<NetworkResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.network, undefined, () =>
      this.demo.getNetwork()
    );
  }

  diagnoseNetwork(target: string): Promise<NetworkResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.networkDiagnose,
      { target },
      () => this.demo.diagnoseNetwork(target)
    );
  }

  getSettings(): Promise<SettingsResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.settings, undefined, () =>
      this.demo.getSettings()
    );
  }

  updateSettings(patch: Partial<SettingsResponse>): Promise<SettingsResponse> {
    return this.requestWithFallback("PUT", DAEMON_API_PATHS.settings, patch, () =>
      this.demo.updateSettings(patch)
    );
  }
}

export const loomTransport = new LoomTransport();
