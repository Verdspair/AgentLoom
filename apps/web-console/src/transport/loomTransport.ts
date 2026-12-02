import { invoke, isTauri } from "@tauri-apps/api/core";
import { createOperationId } from "../lib/format";
import type {
  AdaptersResponse,
  ApplyAdapterRequest,
  ApplyAdapterResponse,
  ConflictsResponse,
  ConnectionMode,
  DryRunResponse,
  EnvPrepareResponse,
  HealthResponse,
  InspectResponse,
  LoomEventFrame,
  NetworkAdminResponse,
  OverviewResponse,
  PairingSessionResponse,
  RefineSessionRequest,
  RefineSessionResponse,
  SessionRecord,
  SettingsResponse,
  UhlHandoffResponse,
  ValidateAdapterResponse,
  WorkspaceRole,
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

export const DAEMON_API_PATHS = {
  health: "/api/v1/health",
  overview: "/api/v1/overview",
  sessions: "/api/v1/sessions",
  sessionHandoff: (id: string) => `/api/v1/sessions/${encodeURIComponent(id)}/handoff`,
  sessionRefine: (id: string) => `/api/v1/sessions/${encodeURIComponent(id)}/refine`,
  adapters: "/api/v1/adapters",
  adaptersInspect: "/api/v1/adapters/inspect",
  adaptersValidate: "/api/v1/adapters/validate",
  adaptersDryRun: "/api/v1/adapters/dry-run",
  adaptersApply: "/api/v1/adapters/apply",
  adaptersApproveDraft: "/api/v1/adapters/approve-draft",
  adapterDelete: (id: string) => `/api/v1/adapters/${encodeURIComponent(id)}`,
  workspaces: "/api/v1/workspaces",
  workspaceMapping: (id: string) => `/api/v1/workspaces/${encodeURIComponent(id)}/mapping`,
  workspaceEnvPrepare: (id: string) => `/api/v1/workspaces/${encodeURIComponent(id)}/env-prepare`,
  conflicts: "/api/v1/conflicts",
  conflictResolve: (id: string) => `/api/v1/conflicts/${encodeURIComponent(id)}/resolve`,
  rollbackRestore: (snapshotId: string) => `/api/v1/rollback/${encodeURIComponent(snapshotId)}/restore`,
  rollbackRetention: "/api/v1/rollback/retention",
  cleanupExecute: "/api/v1/cleanup/execute",
  network: "/api/v1/network",
  networkDiagnose: "/api/v1/network/diagnose",
  pairingStart: "/api/v1/network/pairing/start",
  pairingComplete: "/api/v1/network/pairing/complete",
  adminInit: "/api/v1/admin/init",
  adminUnlock: "/api/v1/admin/unlock",
  adminLock: "/api/v1/admin/lock",
  adminDeviceRole: (deviceId: string) => `/api/v1/admin/devices/${encodeURIComponent(deviceId)}/role`,
  adminDeviceRevoke: (deviceId: string) => `/api/v1/admin/devices/${encodeURIComponent(deviceId)}/revoke`,
  adminDeviceEnvSecret: (deviceId: string) =>
    `/api/v1/admin/devices/${encodeURIComponent(deviceId)}/env-secret-access`,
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
  private sessionBearerToken: string | null = null;
  private lastEventSeq = 0;

  constructor(options: LoomTransportOptions = {}) {
    this.baseUrl = (options.baseUrl ?? "").replace(/\/+$/, "");
    this.fetchFn = options.fetchFn ?? ((input, init) => globalThis.fetch(input, init));
    if (options.onModeChange) {
      this.modeListeners.add(options.onModeChange);
    }
    if (options.forceDemo) {
      this.mode = "demo-offline";
      this.modeDetail = "本地演示模式（未连接 loom daemon）";
    } else if (this.detectTauriRuntime()) {
      this.mode = "tauri-ipc";
      this.modeDetail = "Tauri 2 原生 IPC 通道";
    } else {
      this.mode = "daemon-http";
      this.modeDetail = "尝试连接本机 loom daemon";
    }
  }

  private detectTauriRuntime(): boolean {
    try {
      return typeof window !== "undefined" && isTauri();
    } catch {
      return false;
    }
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

  setSessionBearerToken(token: string | null): void {
    this.sessionBearerToken = token;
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
    if (this.detectTauriRuntime()) {
      try {
        const res = await invoke<HealthResponse>("loom_rpc", {
          method: "GET",
          path: DAEMON_API_PATHS.health
        });
        this.updateMode("tauri-ipc", `已连接本机 loom daemon (${res.daemonVersion}) · Tauri IPC`);
        return res;
      } catch {
        this.updateMode("demo-offline", "本地演示模式（未连接 loom daemon）");
        return this.demo.getHealth();
      }
    }

    try {
      const res = await this.rawHttpRequest<HealthResponse>("GET", DAEMON_API_PATHS.health, undefined, undefined, 2500);
      this.updateMode("daemon-http", `已连接本机 loom daemon (${res.daemonVersion})`);
      return res;
    } catch {
      this.updateMode("demo-offline", "本地演示模式（未连接 loom daemon）");
      return this.demo.getHealth();
    }
  }

  async retryDaemonConnection(): Promise<HealthResponse> {
    if (this.detectTauriRuntime()) {
      this.updateMode("tauri-ipc", "正在重新连接 Tauri IPC");
    } else {
      this.updateMode("daemon-http", "正在重新连接本机 loom daemon");
    }
    return this.probeDaemon();
  }

  private buildHeaders(method: HttpMethod, operationId?: string): Record<string, string> {
    const headers: Record<string, string> = {
      Accept: "application/json"
    };
    if (method !== "GET" && method !== "DELETE") {
      headers["Content-Type"] = "application/json";
    }
    if (this.sessionBearerToken) {
      headers.Authorization = `Bearer ${this.sessionBearerToken}`;
    }
    if (operationId) {
      headers["X-Operation-Id"] = operationId;
    }
    return headers;
  }

  private async rawHttpRequest<T>(
    method: HttpMethod,
    path: string,
    body?: unknown,
    operationId?: string,
    timeoutMs?: number
  ): Promise<T> {
    const url = `${this.baseUrl}${path}`;
    const controller = timeoutMs ? new AbortController() : null;
    const timer = controller && timeoutMs ? setTimeout(() => controller.abort(), timeoutMs) : null;
    try {
      const response = await this.fetchFn(url, {
        method,
        headers: this.buildHeaders(method, operationId),
        credentials: "same-origin",
        signal: controller?.signal,
        body: body !== undefined ? JSON.stringify(body) : undefined
      });
      if (!response.ok) {
        const errorText = await response.text().catch(() => "");
        throw new Error(errorText || `Daemon 请求失败 (${response.status})`);
      }
      const contentType = response.headers.get("content-type") ?? "";
      if (!contentType.includes("application/json")) {
        throw new Error("非 JSON 响应，目标服务不是有效的 loom daemon");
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

    const operationId = method === "GET" ? undefined : createOperationId("op");

    if (this.mode === "tauri-ipc") {
      try {
        return await invoke<T>("loom_rpc", {
          method,
          path,
          body,
          operationId
        });
      } catch {
        this.updateMode("demo-offline", "本地演示模式（未连接 loom daemon）");
        return demoHandler();
      }
    }

    try {
      const result = await this.rawHttpRequest<T>(method, path, body, operationId);
      if (this.mode !== "daemon-http") {
        this.updateMode("daemon-http", "已连接本机 loom daemon");
      }
      return result;
    } catch {
      this.updateMode("demo-offline", "本地演示模式（未连接 loom daemon）");
      return demoHandler();
    }
  }

  subscribeEvents(onFrame: (frame: LoomEventFrame) => void): () => void {
    const unsubDemo = this.demo.subscribe(onFrame);
    if (this.mode === "demo-offline" || typeof WebSocket === "undefined") {
      return unsubDemo;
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
      socket.onopen = () => {
        if (!socket || socket.readyState !== WebSocket.OPEN) {
          return;
        }
        socket.send(
          JSON.stringify({
            type: "subscribe",
            authorization: this.sessionBearerToken ? `Bearer ${this.sessionBearerToken}` : undefined,
            topics: [
              "sync.progress",
              "apply.queue",
              "conflict.events",
              "adapter.drafts",
              "admin.policy",
              "catalog.status",
              "system.resources"
            ],
            resumeFromSeq: this.lastEventSeq
          })
        );
      };
      socket.onmessage = (event) => {
        try {
          const parsed = JSON.parse(String(event.data)) as LoomEventFrame;
          if (typeof parsed.seq === "number") {
            this.lastEventSeq = Math.max(this.lastEventSeq, parsed.seq);
            onFrame(parsed);
          }
        } catch {
          return;
        }
      };
      socket.onclose = () => {
        if (!closed && this.mode === "daemon-http") {
          reconnectTimer = setTimeout(connect, 4000);
        }
      };
    };

    connect();

    return () => {
      closed = true;
      unsubDemo();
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
    if (typeof window !== "undefined" && window.location) {
      const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
      return `${protocol}//${window.location.host}${DAEMON_API_PATHS.eventsWs}`;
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
    return this.requestWithFallback("POST", DAEMON_API_PATHS.sessionRefine(sessionId), req, () =>
      this.demo.refineSession(sessionId, req)
    );
  }

  getAdapters(): Promise<AdaptersResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.adapters, undefined, () =>
      this.demo.getAdapters()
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

  applyAdapter(req: ApplyAdapterRequest): Promise<ApplyAdapterResponse> {
    return this.requestWithFallback("POST", DAEMON_API_PATHS.adaptersApply, req, () =>
      this.demo.applyAdapter(req)
    );
  }

  approveAdapterDraft(draftId: string): Promise<ApplyAdapterResponse> {
    const operationId = createOperationId("approve");
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.adaptersApproveDraft,
      { draftId, humanConfirmed: true, operationId },
      () => this.demo.approveDraft(draftId, operationId)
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

  prepareWorkspaceEnv(workspaceId: string, envId: string): Promise<EnvPrepareResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.workspaceEnvPrepare(workspaceId),
      { envId, humanAuthorized: true },
      () => this.demo.prepareWorkspaceEnv(workspaceId, envId)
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
      { confirm: true },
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

  getNetworkAdmin(): Promise<NetworkAdminResponse> {
    return this.requestWithFallback("GET", DAEMON_API_PATHS.network, undefined, () =>
      this.demo.getNetworkAdmin()
    );
  }

  diagnoseNetwork(targetDeviceId: string): Promise<NetworkAdminResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.networkDiagnose,
      { targetDeviceId },
      () => this.demo.runNetworkDiagnostics(targetDeviceId)
    );
  }

  startPairing(): Promise<PairingSessionResponse> {
    return this.requestWithFallback("POST", DAEMON_API_PATHS.pairingStart, {}, () =>
      this.demo.startPairing()
    );
  }

  completePairing(req: {
    pairingCode: string;
    deviceName: string;
    platform: "macos" | "windows" | "linux" | "android-apk" | "android-termux";
    workspaceId: string;
    role: WorkspaceRole;
  }): Promise<NetworkAdminResponse> {
    return this.requestWithFallback("POST", DAEMON_API_PATHS.pairingComplete, req, () =>
      this.demo.completePairing(req)
    );
  }

  initAdminVault(
    passphrase: string,
    trustLocalDevice: boolean
  ): Promise<{
    mnemonicWords: string[];
    adminRootFingerprint: string;
    keychainTrusted: boolean;
  }> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.adminInit,
      { passphrase, trustLocalDevice },
      () => this.demo.initAdminVault(passphrase, trustLocalDevice)
    );
  }

  unlockAdminVault(passphrase: string, trustLocalDevice: boolean): Promise<NetworkAdminResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.adminUnlock,
      { passphrase, trustLocalDevice },
      () => this.demo.unlockAdminVault(passphrase, trustLocalDevice)
    );
  }

  lockAdminVault(): Promise<NetworkAdminResponse> {
    return this.requestWithFallback("POST", DAEMON_API_PATHS.adminLock, {}, () =>
      this.demo.lockAdminVault()
    );
  }

  updateDeviceRole(
    deviceId: string,
    workspaceId: string,
    role: WorkspaceRole
  ): Promise<NetworkAdminResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.adminDeviceRole(deviceId),
      { workspaceId, role },
      () => this.demo.updateDeviceRole(deviceId, workspaceId, role)
    );
  }

  revokeDevice(deviceId: string): Promise<NetworkAdminResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.adminDeviceRevoke(deviceId),
      { confirmPermanentRevoke: true },
      () => this.demo.revokeDevice(deviceId)
    );
  }

  updateDeviceEnvSecretAccess(
    deviceId: string,
    workspaceId: string,
    enabled: boolean,
    allowedKeys: string[],
    purpose: string
  ): Promise<NetworkAdminResponse> {
    return this.requestWithFallback(
      "POST",
      DAEMON_API_PATHS.adminDeviceEnvSecret(deviceId),
      { workspaceId, enabled, allowedKeys, purpose },
      () => this.demo.updateEnvSecretAccess(deviceId, workspaceId, enabled, allowedKeys, purpose)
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
