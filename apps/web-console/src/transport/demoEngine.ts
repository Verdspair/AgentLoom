import { createAllFlowRule } from "../lib/routeHelpers";
import {
  deriveBlocksFromYaml,
  validateAdapterYamlLocal
} from "../lib/yamlBridge";
import type {
  AdapterSummary,
  AdapterSyncScope,
  AdaptersResponse,
  AppScopePreviewResponse,
  CatalogSummaryApp,
  CatalogSummaryResponse,
  ConflictsResponse,
  ConsolidateWorkspaceRequest,
  ConsolidateWorkspaceResponse,
  DeliveryPolicy,
  DirectedFlowRule,
  DiscoverLocalAppsResponse,
  DiscoverPeersResponse,
  DryRunResponse,
  EnvPrepareResponse,
  HealthResponse,
  InspectResponse,
  LoomEventFrame,
  NetworkResponse,
  OverviewResponse,
  PeerSummary,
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
  SyncRoute,
  SyncRouteUpsert,
  DeviceAppCatalog,
  UhlHandoffResponse,
  ValidateAdapterResponse,
  WorkspaceEnvDiffResponse,
  WorkspaceSyncMode,
  WorkspaceSyncModeResponse,
  WorkspacesResponse
} from "../types/loom";
import { createInitialDemoState, type DemoStoreSnapshot } from "./demoDataset";

function syntheticDigest(seed: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b1;
  for (let i = 0; i < seed.length; i += 1) {
    const ch = seed.charCodeAt(i);
    h1 = Math.imul(h1 ^ ch, 0x01000193);
    h2 = Math.imul(h2 ^ (ch + i), 0x85ebca6b);
  }
  const block = (
    (h1 >>> 0).toString(16).padStart(8, "0") + (h2 >>> 0).toString(16).padStart(8, "0")
  ).repeat(4);
  return `sha256:${block.slice(0, 64)}`;
}

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function normalizePeerUrl(raw: string): string {
  const trimmed = raw.trim().replace(/\/+$/, "");
  if (!trimmed) {
    throw new Error("请输入有效的局域网设备地址，例如 http://198.51.100.22:18790");
  }
  if (trimmed.startsWith("http://") || trimmed.startsWith("https://")) {
    return trimmed;
  }
  return `http://${trimmed}`;
}

function defaultDeliveryPolicy(): DeliveryPolicy {
  return {
    mode: "library_only",
    overwriteStrategy: "baseline_device",
    baselineDeviceId: null,
    aiConsolidateMode: "discuss_first",
    missingWorkspaceAction: "wait_mapping",
    adapterTargetMap: {}
  };
}

export class DemoLoomEngine {
  private state: DemoStoreSnapshot;
  private peerPolicies = new Map<string, PeerPolicyView>();
  private seq = 48210;
  private listeners = new Set<(frame: LoomEventFrame) => void>();

  constructor() {
    this.state = createInitialDemoState();
  }

  subscribe(listener: (frame: LoomEventFrame) => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  private emit(
    category: LoomEventFrame["category"],
    reasonCode: string,
    scope: LoomEventFrame["scope"] = {}
  ): void {
    this.seq += 1;
    const frame: LoomEventFrame = {
      seq: this.seq,
      eventId: `evt_demo_${this.seq}`,
      category,
      scope,
      reasonCode,
      observedAt: new Date().toISOString()
    };
    for (const listener of this.listeners) {
      listener(frame);
    }
  }

  private rebuildNetworkFromPeers(): void {
    const localDevice = {
      deviceId: this.state.network.localDeviceId,
      deviceName: this.state.network.localDeviceName,
      platform: "macos",
      online: true,
      isLocal: true,
      endpointHint: this.state.network.localListenAddr,
      latencyMs: 0,
      transportMode: "direct-lan-http"
    };
    const peerDevices = this.state.peers.map((peer) => ({
      deviceId: peer.id,
      deviceName: peer.name,
      platform: peer.platform,
      online: peer.online,
      isLocal: false,
      endpointHint: peer.baseUrl,
      latencyMs: peer.latencyMs,
      transportMode: peer.online ? "direct-lan-http" : "offline"
    }));
    const edges = this.state.peers.map((peer) => ({
      id: `edge-${peer.id}`,
      source: this.state.network.localDeviceId,
      target: peer.id,
      protocolLabel: "LAN HTTP Sync",
      state: peer.online ? ("direct" as const) : ("offline" as const),
      latencyMs: peer.latencyMs
    }));
    this.state.network.devices = [localDevice, ...peerDevices];
    this.state.network.edges = edges;
  }

  getHealth(): HealthResponse {
    return {
      status: "ok",
      daemonVersion: "0.1.0-demo",
      deviceId: this.state.overview.localDeviceId,
      deviceName: this.state.overview.localDeviceName,
      platform: "macos",
      transportKind: "http-lan",
      resources: clone(this.state.overview.resources)
    };
  }

  syncNow(): SyncNowResponse {
    const onlinePeers = this.state.peers.filter((p) => p.online);
    const capturedRecords = Math.max(1, this.state.adapters.adapters.length * 2);
    let pushedBundles = 0;
    let pulledBundles = 0;
    for (const peer of onlinePeers) {
      peer.pushedBundles += 1;
      peer.pulledBundles += 1;
      pushedBundles += 1;
      pulledBundles += 1;
    }
    this.emit("sync.progress", "SYNC_CYCLE_COMPLETED");
    return {
      status: "ok",
      capturedRecords,
      pushedBundles,
      pulledBundles,
      observedAt: new Date().toISOString()
    };
  }

  private defaultPolicyFor(peerId: string): PeerPolicyView {
    const localId = this.state.overview.localDeviceId;
    const [a, b] = localId <= peerId ? [localId, peerId] : [peerId, localId];
    return {
      peerId,
      pairKey: `${a}::${b}`,
      direction: "bidirectional",
      inbound: createAllFlowRule(),
      outbound: createAllFlowRule(),
      relayEnabled: true,
      delivery: defaultDeliveryPolicy(),
      isCustom: false,
      stamp: {
        updatedAtMs: 0,
        revision: 0,
        updatedBy: "",
        updatedByName: ""
      }
    };
  }

  getPeers(): PeersResponse {
    const activeRoutes = this.state.routes.filter((r) => !r.deleted);
    return {
      peers: clone(this.state.peers).map((p) => ({
        ...p,
        policy: clone(this.peerPolicies.get(p.id) ?? this.defaultPolicyFor(p.id)),
        routeCount: activeRoutes.filter(
          (r) => r.source.deviceId === p.id || r.target.deviceId === p.id
        ).length
      }))
    };
  }

  private buildDeviceAppCatalogs(): DeviceAppCatalog[] {
    const localSummary = this.buildDemoSummaryForDevice(
      this.state.overview.localDeviceId,
      this.state.overview.localDeviceName
    );
    const localApps = [...localSummary.apps];
    for (const adapter of this.state.adapters.adapters) {
      if (!localApps.some((app) => app.adapterId === adapter.id)) {
        localApps.push({
          adapterId: adapter.id,
          displayName: adapter.displayName || adapter.id,
          sessionCount: 0,
          latestUpdatedAt: adapter.updatedAt,
          workspaces: [],
          standaloneSessions: []
        });
      }
    }
    const localCatalog: DeviceAppCatalog = {
      deviceId: this.state.overview.localDeviceId,
      deviceName: this.state.overview.localDeviceName,
      isLocal: true,
      online: true,
      platform: "macos",
      totalSessions: localSummary.totalSessions,
      cachedOffline: false,
      apps: localApps
    };
    const peerCatalogs: DeviceAppCatalog[] = this.state.peers.map((peer) => {
      const summary = this.buildDemoSummaryForDevice(peer.id, peer.name);
      return {
        deviceId: peer.id,
        deviceName: peer.name,
        isLocal: false,
        online: peer.online,
        platform: peer.platform,
        totalSessions: summary.totalSessions,
        cachedOffline: !peer.online,
        apps: summary.apps
      };
    });
    return [localCatalog, ...peerCatalogs];
  }

  getRoutes(_refresh?: boolean): RoutesOverviewResponse {
    return {
      routes: clone(this.state.routes.filter((r) => !r.deleted)),
      catalogs: clone(this.buildDeviceAppCatalogs())
    };
  }

  createRoute(payload: SyncRouteUpsert): RouteMutationResponse {
    const routeId = `route_${Date.now().toString(36)}_${Math.random().toString(16).slice(2, 6)}`;
    const next: SyncRoute = {
      routeId,
      name: payload.name ?? null,
      deleted: false,
      source: clone(payload.source),
      target: clone(payload.target),
      direction: payload.direction,
      writeMode: payload.writeMode,
      overwriteStrategy: payload.overwriteStrategy,
      baselineDeviceId: payload.baselineDeviceId ?? null,
      aiConsolidateMode: payload.aiConsolidateMode,
      missingWorkspaceAction: payload.missingWorkspaceAction,
      stamp: {
        updatedAtMs: Date.now(),
        revision: 1,
        updatedBy: this.state.overview.localDeviceId,
        updatedByName: this.state.overview.localDeviceName
      }
    };
    this.state.routes = [...this.state.routes, next];
    this.emit("sync.progress", "SYNC_ROUTE_CREATED", { deviceId: next.target.deviceId });
    return {
      route: clone(next),
      routes: clone(this.state.routes.filter((r) => !r.deleted))
    };
  }

  updateRoute(routeId: string, payload: SyncRouteUpsert): RouteMutationResponse {
    const existing = this.state.routes.find((r) => r.routeId === routeId);
    const prevRev = existing?.stamp.revision ?? 0;
    const prevTs = existing?.stamp.updatedAtMs ?? 0;
    const next: SyncRoute = {
      routeId,
      name: payload.name ?? null,
      deleted: false,
      source: clone(payload.source),
      target: clone(payload.target),
      direction: payload.direction,
      writeMode: payload.writeMode,
      overwriteStrategy: payload.overwriteStrategy,
      baselineDeviceId: payload.baselineDeviceId ?? null,
      aiConsolidateMode: payload.aiConsolidateMode,
      missingWorkspaceAction: payload.missingWorkspaceAction,
      stamp: {
        updatedAtMs: Math.max(Date.now(), prevTs + 1),
        revision: prevRev + 1,
        updatedBy: this.state.overview.localDeviceId,
        updatedByName: this.state.overview.localDeviceName
      }
    };
    if (existing) {
      this.state.routes = this.state.routes.map((r) => (r.routeId === routeId ? next : r));
    } else {
      this.state.routes = [...this.state.routes, next];
    }
    this.emit("sync.progress", "SYNC_ROUTE_UPDATED", { deviceId: next.target.deviceId });
    return {
      route: clone(next),
      routes: clone(this.state.routes.filter((r) => !r.deleted))
    };
  }

  deleteRoute(routeId: string): RouteDeleteResponse {
    const exists = this.state.routes.some((r) => r.routeId === routeId && !r.deleted);
    this.state.routes = this.state.routes.filter((r) => r.routeId !== routeId);
    this.emit("sync.progress", "SYNC_ROUTE_DELETED");
    return {
      deleted: exists,
      routeId,
      routes: clone(this.state.routes.filter((r) => !r.deleted))
    };
  }

  getPeerPolicy(peerId: string): PeerPolicyView {
    return clone(this.peerPolicies.get(peerId) ?? this.defaultPolicyFor(peerId));
  }

  updatePeerPolicy(peerId: string, req: PeerPolicyUpdateRequest): PeerPolicyView {
    const prev = this.peerPolicies.get(peerId) ?? this.defaultPolicyFor(peerId);
    const inbound: DirectedFlowRule = {
      ...req.inbound,
      enabled: req.direction === "bidirectional" || req.direction === "receive_only"
    };
    const outbound: DirectedFlowRule = {
      ...req.outbound,
      enabled: req.direction === "bidirectional" || req.direction === "send_only"
    };
    const delivery = req.delivery ?? prev.delivery ?? defaultDeliveryPolicy();
    const deliveryIsCustom =
      delivery.mode !== "library_only" ||
      delivery.overwriteStrategy !== "baseline_device" ||
      Boolean(delivery.baselineDeviceId) ||
      delivery.aiConsolidateMode !== "discuss_first" ||
      delivery.missingWorkspaceAction !== "wait_mapping" ||
      Object.keys(delivery.adapterTargetMap ?? {}).length > 0;
    const isCustom =
      req.direction !== "bidirectional" ||
      (inbound.enabled && inbound.mode === "selected") ||
      (outbound.enabled && outbound.mode === "selected") ||
      !req.relayEnabled ||
      deliveryIsCustom;
    const next: PeerPolicyView = {
      peerId,
      pairKey: prev.pairKey,
      direction: req.direction,
      inbound,
      outbound,
      relayEnabled: req.relayEnabled,
      delivery,
      isCustom,
      stamp: {
        updatedAtMs: Math.max(Date.now(), prev.stamp.updatedAtMs + 1),
        revision: prev.stamp.revision + 1,
        updatedBy: this.state.overview.localDeviceId,
        updatedByName: this.state.overview.localDeviceName
      }
    };
    this.peerPolicies.set(peerId, next);
    this.emit("sync.progress", "PEER_POLICY_UPDATED", { deviceId: peerId });
    return clone(next);
  }

  private buildDemoSummaryForDevice(
    deviceId: string,
    deviceName: string
  ): CatalogSummaryResponse {
    const sessions = this.state.overview.sessions.filter((s) => s.deviceId === deviceId);
    const byApp = new Map<string, CatalogSummaryApp>();
    for (const s of sessions) {
      let app = byApp.get(s.adapterId);
      if (!app) {
        app = {
          adapterId: s.adapterId,
          displayName: s.agentLabel,
          sessionCount: 0,
          latestUpdatedAt: s.updatedAt,
          workspaces: [],
          standaloneSessions: []
        };
        byApp.set(s.adapterId, app);
      }
      if (s.updatedAt > app.latestUpdatedAt) {
        app.latestUpdatedAt = s.updatedAt;
      }
      const isStandalone = Boolean(s.isStandalone) || !s.workspaceName;
      const item = {
        sessionRef: s.id,
        recordId: s.id,
        title: s.title,
        workspaceId: s.workspaceId,
        isStandalone,
        updatedAt: s.updatedAt,
        bundleId: null
      };
      if (isStandalone) {
        app.standaloneSessions.push(item);
      } else {
        let ws = app.workspaces.find((w) => w.workspaceId === s.workspaceId);
        if (!ws) {
          ws = {
            workspaceId: s.workspaceId,
            workspaceName: s.workspaceName,
            sessionCount: 0,
            latestUpdatedAt: s.updatedAt,
            sessions: []
          };
          app.workspaces.push(ws);
        }
        ws.sessions.push(item);
        ws.sessionCount = ws.sessions.length;
        if (s.updatedAt > ws.latestUpdatedAt) {
          ws.latestUpdatedAt = s.updatedAt;
        }
      }
      app.sessionCount += 1;
    }
    return {
      deviceId,
      deviceName,
      totalSessions: sessions.length,
      cachedOffline: false,
      apps: Array.from(byApp.values())
    };
  }

  getPeerCatalogSummary(peerId: string): CatalogSummaryResponse {
    const peer = this.state.peers.find((p) => p.id === peerId);
    return this.buildDemoSummaryForDevice(peerId, peer?.name ?? peerId);
  }

  getLocalCatalogSummary(): CatalogSummaryResponse {
    return this.buildDemoSummaryForDevice(
      this.state.overview.localDeviceId,
      this.state.overview.localDeviceName
    );
  }

  addPeer(baseUrl: string, name?: string): PeersResponse {
    const normalized = normalizePeerUrl(baseUrl);
    const existing = this.state.peers.find((p) => p.baseUrl === normalized);
    const hostLabel = normalized.replace(/^https?:\/\//, "").split(":")[0] || "lan-peer";
    const resolvedName = name?.trim() || existing?.name || `peer-${hostLabel.replace(/\./g, "-")}`;
    const peerId = existing?.id ?? `peer_${Date.now().toString(36)}_${Math.random().toString(16).slice(2, 6)}`;
    const nextPeer: PeerSummary = {
      id: peerId,
      name: resolvedName,
      baseUrl: normalized,
      platform: existing?.platform ?? "linux",
      online: true,
      latencyMs: 2,
      pulledBundles: existing?.pulledBundles ?? 1,
      pushedBundles: existing?.pushedBundles ?? 1,
      lastError: null,
      addedAt: existing?.addedAt ?? new Date().toISOString()
    };
    this.state.peers = [
      ...this.state.peers.filter((p) => p.baseUrl !== normalized && p.id !== peerId),
      nextPeer
    ];
    this.rebuildNetworkFromPeers();
    this.emit("sync.progress", "PEER_ADDED", { deviceId: peerId });
    return { peers: clone(this.state.peers) };
  }

  removePeer(peerId: string): PeersResponse {
    this.state.peers = this.state.peers.filter((p) => p.id !== peerId);
    this.rebuildNetworkFromPeers();
    this.emit("sync.progress", "PEER_REMOVED", { deviceId: peerId });
    return { peers: clone(this.state.peers) };
  }

  getPeerAdapterTemplates(): PeerAdapterTemplatesResponse {
    return { templates: [] };
  }

  discoverLanPeers(): DiscoverPeersResponse {
    return {
      discovered: [
        {
          instanceName: "alice-linux._agentloom._tcp.local.",
          host: "198.51.100.41",
          port: 18790,
          baseUrl: "http://198.51.100.41:18790"
        },
        {
          instanceName: "alice-win._agentloom._tcp.local.",
          host: "198.51.100.22",
          port: 18790,
          baseUrl: "http://198.51.100.22:18790"
        }
      ]
    };
  }

  getOverview(): OverviewResponse {
    const openForks = this.state.conflicts.conflicts.filter((c) => c.status === "open").length;
    const onlinePeers = this.state.peers.filter((p) => p.online).length;
    this.state.overview.activeForkCount = openForks;
    this.state.overview.pendingDraftCount = 0;
    this.state.overview.onlineDevices = 1 + onlinePeers;
    this.state.overview.totalDevices = 1 + this.state.peers.length;
    return clone(this.state.overview);
  }

  getSessions(filters?: { deviceId?: string; adapterId?: string; query?: string }): SessionRecord[] {
    const query = filters?.query?.trim().toLowerCase() ?? "";
    return clone(
      this.state.overview.sessions.filter((session) => {
        if (filters?.deviceId && filters.deviceId !== "all" && session.deviceId !== filters.deviceId) {
          return false;
        }
        if (filters?.adapterId && filters.adapterId !== "all" && session.adapterId !== filters.adapterId) {
          return false;
        }
        if (query.length > 0) {
          const hay = [
            session.title,
            session.workspaceName,
            session.deviceName,
            session.agentLabel,
            session.branch,
            session.summary
          ]
            .join(" ")
            .toLowerCase();
          if (!hay.includes(query)) {
            return false;
          }
        }
        return true;
      })
    );
  }

  getSessionHandoff(sessionId: string): UhlHandoffResponse {
    const session =
      this.state.overview.sessions.find((item) => item.id === sessionId) ??
      this.state.overview.sessions[0];
    const highlights = [
      session.summary,
      `当前分支：${session.branch}，已完成 ${session.turnCount} 轮对话`,
      `来源：${session.deviceName} · ${session.agentLabel}`
    ];
    const openTasks = [
      "复核单元测试与边界条件",
      "确认目标设备的项目路径后继续开发"
    ];
    const pathRefs = [
      { rootId: session.workspaceId, segments: ["src", "route_guard.ts"] },
      { rootId: session.workspaceId, segments: ["tests", "route_guard.test.ts"] }
    ];
    const markdown = [
      `# 会话接力 · ${session.workspaceName}`,
      "",
      `- 标题：${session.title}`,
      `- 来源：${session.deviceName} / ${session.agentLabel}`,
      `- 分支：\`${session.branch}\``,
      "",
      "## 当前进展",
      ...highlights.map((line) => `- ${line}`),
      "",
      "## 待继续事项",
      ...openTasks.map((line) => `- [ ] ${line}`),
      "",
      "## 相关文件",
      ...pathRefs.map((ref) => `- \`${ref.rootId}/${ref.segments.join("/")}\``)
    ].join("\n");

    return {
      sessionId: session.id,
      workspaceId: session.workspaceId,
      checkpointRef: session.checkpointRef,
      mcpResourceUri: `agentloom://workspace/${session.workspaceId}/handoff/${session.checkpointRef}/SessionDigest/${session.id}`,
      completeness: session.quality === "partial" ? "partial" : "complete",
      quality: session.quality,
      markdown,
      jsonPayload: {
        version: "1.0",
        kind: "SessionDigest",
        workspaceId: session.workspaceId,
        checkpointRef: session.checkpointRef,
        sessionId: session.id,
        branch: session.branch,
        highlights,
        openTasks,
        referencedPathRefs: pathRefs,
        redactedSecretsNote: "已自动过滤登录凭据与本地绝对路径。"
      },
      outboundProjectionPreview: [
        `项目：${session.workspaceId} (${session.branch})`,
        `摘要：${session.summary}`,
        "相关文件：src/route_guard.ts, tests/route_guard.test.ts"
      ].join("\n")
    };
  }

  refineSession(sessionId: string, req: RefineSessionRequest): RefineSessionResponse {
    if (!req.approvedOutboundPreview) {
      throw new Error("请先勾选确认内容无敏感信息");
    }
    const session =
      this.state.overview.sessions.find((item) => item.id === sessionId) ??
      this.state.overview.sessions[0];
    const cfg = this.state.settings.refiner;
    return {
      sessionId: session.id,
      destinationAlias: req.destinationAlias || cfg.destinationAlias,
      model: cfg.enabled ? cfg.model : "local-summary",
      refinedSummary: `${session.workspaceName}（${session.branch}）：${session.summary} 建议接手后直接运行测试并继续未完成事项。`,
      bulletHighlights: [
        `主题：${session.title}`,
        `来源：${session.deviceName} · ${session.agentLabel}`
      ],
      isAdvisoryOverlay: true,
      fallbackUsed: !cfg.enabled,
      generatedAt: new Date().toISOString()
    };
  }

  materializeSession(
    sessionId: string,
    req: MaterializeSessionRequest
  ): MaterializeSessionResponse {
    const dir = req.targetDir?.trim() || ".agentloom/handoffs";
    const file = req.filename?.trim() || `agentloom-handoff-${sessionId}.jsonl`;
    return {
      outcome: { applied: { snapshot_id: "snap-demo-0001", target_revision: "demo" } },
      snapshotId: "snap-demo-0001",
      writtenPath: `${dir}/${file}`,
      recordCount: 1,
      rewrittenPaths: req.rewriteFromPrefix && req.rewriteToPrefix ? 1 : 0
    };
  }

  getAdapters(): AdaptersResponse {
    return clone(this.state.adapters);
  }

  inspectDirectory(directoryHint: string): InspectResponse {
    const cleanHint = directoryHint.trim() || "/Users/alice/.demo-agent";
    const looksSqlite = cleanHint.toLowerCase().includes("ide") || cleanHint.toLowerCase().includes("db");
    const suggestedYaml = looksSqlite
      ? [
          "version: 1",
          "kind: Adapter",
          "id: inspected-ide-agent",
          "roots:",
          "  agentdata: agentData",
          "sources:",
          "  transcript:",
          "    kind: sqliteSlice",
          "    path:",
          "      rootId: agentdata",
          "      segments:",
          "        - storage",
          "        - demo-chat.sqlite",
          "    tables:",
          "      - name: chat_event",
          "        key:",
          "          - event_id",
          "        columns:",
          "          id: event_id",
          "          sessionId: thread_id",
          "          text: body_text",
          "          timestamp: recorded_at",
          "options:",
          "  retain:",
          "    rollbackSnapshots: 10",
          "  graphEnabled: true",
          "  handoffEnabled: true"
        ].join("\n")
      : [
          "version: 1",
          "kind: Adapter",
          "id: inspected-cli-agent",
          "roots:",
          "  agentdata: agentData",
          "sources:",
          "  session-log:",
          "    kind: textLog",
          "    encoding: jsonl",
          "    rootId: agentdata",
          "    glob:",
          "      - sessions",
          "      - '*.jsonl'",
          "    fields:",
          "      id: /record_id",
          "      sessionId: /session_id",
          "      role: /role",
          "      text: /message/text",
          "      timestamp: /observed_at",
          "options:",
          "  capture:",
          "    maxRecordBytes: 32768",
          "  retain:",
          "    rollbackSnapshots: 10",
          "  graphEnabled: true",
          "  handoffEnabled: true"
        ].join("\n");

    return {
      inspectionId: `insp_${Date.now().toString(36)}`,
      expiresAt: new Date(Date.now() + 20 * 60_000).toISOString(),
      rootLabels: ["agentdata"],
      completeness: "complete",
      findings: looksSqlite
        ? [
            {
              findingId: "find_sqlite_01",
              kind: "sqliteSlice",
              confidence: "high",
              capabilities: ["inspect", "capture", "uhl"],
              signals: [
                { code: "ordinary_table", count: 1 },
                { code: "safe_columns", count: 4 }
              ],
              fingerprint: syntheticDigest(cleanHint + ":sqlite"),
              safeSelectors: ["storage/demo-chat.sqlite :: chat_event(event_id, thread_id, body_text, recorded_at)"],
              recommendedBlock: "SqliteSliceBlock"
            }
          ]
        : [
            {
              findingId: "find_jsonl_01",
              kind: "textLog",
              confidence: "high",
              capabilities: ["inspect", "capture", "uhl", "stage"],
              signals: [{ code: "complete_records", count: 128 }],
              fingerprint: syntheticDigest(cleanHint + ":jsonl"),
              safeSelectors: ["sessions/*.jsonl (/session_id, /role, /message/text, /observed_at)"],
              recommendedBlock: "TextLogBlock"
            },
            {
              findingId: "find_assets_02",
              kind: "workspaceAssets",
              confidence: "medium",
              capabilities: ["inspect", "capture"],
              signals: [{ code: "local_worktree", count: 1 }],
              safeSelectors: ["skills/**/*.md", "rules/**/*.md"],
              recommendedBlock: "WorkspaceAssetBlock"
            }
          ],
      deniedCategories: [
        {
          category: "platform_login",
          reason: "命中平台登录态与 OAuth/Cookie 凭据结构，默认排除不离机。",
          hardDeny: true
        },
        {
          category: "sqlite_live_wal",
          reason: "检测到实时 -wal/-shm 或锁文件，自动跳过以避免数据库损坏。",
          hardDeny: true
        }
      ],
      suggestedYaml
    };
  }

  validateAdapter(configYaml: string, baseRevision: string | null): ValidateAdapterResponse {
    const check = validateAdapterYamlLocal(configYaml);
    return {
      valid: check.valid,
      configDigest: check.valid ? syntheticDigest(configYaml) : null,
      baseRevision,
      issues: check.issues
    };
  }

  dryRunAdapter(configYaml: string, baseRevision: string | null): DryRunResponse {
    const check = validateAdapterYamlLocal(configYaml);
    const configDigest = syntheticDigest(configYaml);
    const adapterId = check.adapterId ?? "invalid-adapter";
    const planId = check.valid ? `plan_${Date.now().toString(36)}` : null;
    const existing = this.state.adapters.adapters.find((a) => a.id === adapterId);

    return {
      adapterId,
      baseRevision: baseRevision ?? existing?.revision ?? null,
      configDigest,
      planId,
      expiresAt: new Date(Date.now() + 15 * 60_000).toISOString(),
      checks: check.valid
        ? [
            {
              sourceId: "primary-source",
              outcome: "pass",
              capabilities: ["inspect", "capture", "uhl", "stage"],
              fingerprint: syntheticDigest(`${adapterId}:${configDigest}`),
              evidenceChanged: !existing
            }
          ]
        : [
            {
              sourceId: "primary-source",
              outcome: "blocked",
              capabilities: ["inspect"],
              evidenceChanged: false
            }
          ],
      changes: check.valid
        ? [
            {
              pointer: `/adapters/${adapterId}`,
              action: existing ? "change" : "add",
              risk: "capture_scope"
            },
            {
              pointer: "/options/retain/rollbackSnapshots",
              action: "change",
              risk: "ordinary"
            }
          ]
        : [],
      provenance: [
        {
          pointer: "/capture/maxRecordBytes",
          effective: 32768,
          winner: "adapter",
          chain: [
            { layer: "default", value: 65536 },
            { layer: "adapter", value: 32768 }
          ]
        }
      ],
      approvalRequired: false,
      issues: check.issues
    };
  }

  discoverLocalApps(): DiscoverLocalAppsResponse {
    return {
      apps: [
        {
          appId: "demo-cli",
          displayName: "CodeAgent-A",
          dataDir: "/Users/alice/.demo-cli/sessions",
          workspaceCount: 2,
          sessionCount: 3,
          standaloneCount: 1,
          latestUpdatedAt: new Date(Date.now() - 2 * 60_000).toISOString(),
          sampleWorkspaces: ["demo-app", "pinecone-docs"]
        },
        {
          appId: "demo-ide",
          displayName: "IdeAgent-B",
          dataDir: "/Users/alice/.demo-ide/sessions",
          workspaceCount: 1,
          sessionCount: 2,
          standaloneCount: 0,
          latestUpdatedAt: new Date(Date.now() - 18 * 60_000).toISOString(),
          sampleWorkspaces: ["demo-app"]
        }
      ]
    };
  }

  previewAppScope(directoryPath: string): AppScopePreviewResponse {
    const cleaned = directoryPath.trim() || "/Users/alice/.demo-cli/sessions";
    const isIde = cleaned.toLowerCase().includes("ide");
    return {
      dataDir: cleaned,
      suggestedAdapterId: isIde ? "demo-ide" : "demo-cli",
      suggestedDisplayName: isIde ? "IdeAgent-B" : "CodeAgent-A",
      suggestedYaml:
        this.state.adapters.adapters[0]?.configYaml ??
        "version: 1\nkind: Adapter\nid: demo-cli\nroots:\n  data-demo-cli: agentData\nsources:\n  session-log:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: data-demo-cli\n    glob:\n      - '**'\n      - '*.jsonl'\n",
      totalSessions: isIde ? 2 : 3,
      workspaces: [
        {
          workspaceId: "demo-app",
          workspaceName: "demo-app",
          workspacePath: "/Users/alice/projects/demo-app",
          sessionCount: isIde ? 2 : 1,
          latestUpdatedAt: new Date(Date.now() - 2 * 60_000).toISOString(),
          sessions: [
            {
              sessionId: "sess_demo_01",
              title: "拆分 API 路由边界并补充单元测试",
              workspaceId: "demo-app",
              workspaceName: "demo-app",
              isStandalone: false,
              turnCount: 14,
              updatedAt: new Date(Date.now() - 2 * 60_000).toISOString()
            }
          ]
        }
      ],
      standaloneSessions: isIde
        ? []
        : [
            {
              sessionId: "sess_demo_standalone",
              title: "排查局域网端口与防火墙策略",
              workspaceId: "default-workspace",
              workspaceName: "",
              isStandalone: true,
              turnCount: 6,
              updatedAt: new Date(Date.now() - 9 * 60_000).toISOString()
            }
          ],
      deniedCategories: ["platform_login"],
      partial: false
    };
  }

  updateAdapterScope(
    adapterId: string,
    scope: AdapterSyncScope
  ): AdapterSyncScope & { adapterId: string } {
    this.state.adapters.adapters = this.state.adapters.adapters.map((a) =>
      a.id === adapterId
        ? {
            ...a,
            displayName: scope.displayName?.trim() || a.displayName,
            syncScope: scope
          }
        : a
    );
    this.emit("adapter.drafts", "ADAPTER_SCOPE_UPDATED");
    return { adapterId, ...scope };
  }

  saveAdapter(
    configYaml: string,
    agentDataDir?: string,
    displayName?: string,
    syncScope?: AdapterSyncScope
  ): SaveAdapterResponse {
    const check = validateAdapterYamlLocal(configYaml);
    if (!check.valid || !check.adapterId) {
      const firstMsg = check.issues[0]?.message ?? "Adapter 配置校验未通过";
      throw new Error(firstMsg);
    }
    const adapterId = check.adapterId;
    const prev = this.state.adapters.adapters.find((a) => a.id === adapterId);
    const revision = syntheticDigest(`${adapterId}:${configYaml}:${Date.now()}`);
    const blocks = deriveBlocksFromYaml(configYaml);
    const summary: AdapterSummary = {
      id: adapterId,
      displayName: displayName?.trim() || prev?.displayName || adapterId,
      revision,
      blocks: blocks.length > 0 ? blocks : ["TextLogBlock", "UhlHandoffBlock"],
      sourceCount: 1,
      state: "active",
      fingerprint: syntheticDigest(configYaml),
      updatedAt: new Date().toISOString(),
      configYaml,
      dataDir: agentDataDir?.trim() || prev?.dataDir || null,
      syncScope: syncScope ?? prev?.syncScope ?? {
        mode: "all",
        includeWorkspaces: [],
        includeSessions: [],
        includeStandalone: true
      }
    };
    this.state.adapters.adapters = [
      summary,
      ...this.state.adapters.adapters.filter((a) => a.id !== adapterId)
    ];
    this.emit("adapter.drafts", "ADAPTER_SAVED");
    return {
      operationId: `save_${Date.now().toString(36)}`,
      adapterId,
      revision,
      previousRevision: prev?.revision ?? null,
      state: "active",
      replayed: false
    };
  }

  deleteAdapter(adapterId: string): { deleted: boolean; adapterId: string } {
    const before = this.state.adapters.adapters.length;
    this.state.adapters.adapters = this.state.adapters.adapters.filter((a) => a.id !== adapterId);
    this.emit("adapter.drafts", "ADAPTER_REMOVED");
    return {
      deleted: this.state.adapters.adapters.length < before,
      adapterId
    };
  }

  getWorkspaces(): WorkspacesResponse {
    return clone(this.state.workspaces);
  }

  updateWorkspaceMapping(
    workspaceId: string,
    deviceId: string,
    physicalRoot: string
  ): WorkspacesResponse {
    const ws = this.state.workspaces.workspaces.find((item) => item.id === workspaceId);
    if (ws) {
      const mapping = ws.mappings.find((m) => m.deviceId === deviceId);
      if (mapping) {
        mapping.physicalRoot = physicalRoot;
        mapping.verified = physicalRoot.trim().length > 0;
      } else {
        ws.mappings.push({
          deviceId,
          deviceName: deviceId,
          platform: "linux",
          physicalRoot,
          verified: true
        });
      }
    }
    this.emit("catalog.status", "WORKSPACE_MAPPING_UPDATED", { workspaceId, deviceId });
    return clone(this.state.workspaces);
  }

  updateWorkspaceSyncMode(
    workspaceId: string,
    syncMode: WorkspaceSyncMode
  ): WorkspaceSyncModeResponse {
    const ws = this.state.workspaces.workspaces.find((item) => item.id === workspaceId);
    if (ws) {
      ws.syncMode = syncMode;
    }
    this.emit("catalog.status", "WORKSPACE_SYNC_MODE_UPDATED", { workspaceId });
    return { workspaceId, syncMode };
  }

  getWorkspaceEnvDiff(workspaceId: string): WorkspaceEnvDiffResponse {
    const ws = this.state.workspaces.workspaces.find((item) => item.id === workspaceId);
    const syncMode = ws?.syncMode ?? "history_only";
    const envs = ws?.environments ?? [];
    const nowIso = new Date().toISOString();
    const lockfiles = envs.map((env) => ({
      relativePath: env.manifestPath.split(" ")[0] ?? env.manifestPath,
      ecosystem: env.toolchain,
      digest: env.expectedFingerprint,
      bytes: 4096
    }));
    const combinedDigest = syntheticDigest(`${workspaceId}:${lockfiles.map((l) => l.digest).join(",")}`);
    return {
      workspaceId,
      syncMode,
      localFingerprint: {
        workspaceId,
        os: "macos",
        arch: "aarch64",
        lockfiles,
        combinedDigest,
        observedAt: nowIso
      },
      plan: {
        workspaceId,
        fingerprintDigest: combinedDigest,
        targetOs: "macos",
        targetArch: "aarch64",
        state: envs.some((e) => e.localStatus !== "matched") ? "plan_ready" : "verified",
        steps: envs.map((env) => ({
          ecosystem: env.toolchain,
          commandPreview: env.commandPreview,
          required: env.localStatus !== "optional",
          requiresNetwork: env.localStatus !== "matched"
        })),
        createdAt: nowIso
      }
    };
  }

  getWorkspaceMultiDeviceContext(workspaceId: string): MultiDeviceContextResponse {
    const ws = this.state.workspaces.workspaces.find((w) => w.id === workspaceId);
    const matching = this.state.overview.sessions.filter((s) => s.workspaceId === workspaceId);
    const byDevice = new Map<
      string,
      { deviceId: string; deviceName: string; workspacePath?: string | null; sessionCount: number; latestUpdatedAt: string }
    >();
    for (const s of matching) {
      const mapping = ws?.mappings.find((m) => m.deviceId === s.deviceId);
      const prev = byDevice.get(s.deviceId);
      if (!prev) {
        byDevice.set(s.deviceId, {
          deviceId: s.deviceId,
          deviceName: s.deviceName,
          workspacePath: mapping?.physicalRoot ?? null,
          sessionCount: 1,
          latestUpdatedAt: s.updatedAt
        });
      } else {
        prev.sessionCount += 1;
        if (s.updatedAt > prev.latestUpdatedAt) {
          prev.latestUpdatedAt = s.updatedAt;
        }
      }
    }
    const localMapping = ws?.mappings.find(
      (m) => m.deviceId === this.state.overview.localDeviceId
    );
    const wsName = ws?.name ?? workspaceId;
    return {
      workspaceId,
      workspaceName: wsName,
      repoFingerprint: null,
      localDeviceId: this.state.overview.localDeviceId,
      localDeviceName: this.state.overview.localDeviceName,
      localWorkspacePath: localMapping?.physicalRoot ?? null,
      devices: Array.from(byDevice.values()),
      entries: matching.map((s) => ({
        deviceId: s.deviceId,
        deviceName: s.deviceName,
        adapterId: s.adapterId,
        agentLabel: s.agentLabel,
        sessionRef: s.id,
        recordId: s.id,
        title: s.title,
        summary: s.summary,
        highlights: [s.summary],
        updatedAt: s.updatedAt,
        hasRawNative: true,
        sourceWorkspacePath:
          ws?.mappings.find((m) => m.deviceId === s.deviceId)?.physicalRoot ?? null
      })),
      aiDiscussPromptZh: `请调用 GET http://127.0.0.1:18790/api/v1/workspaces/${workspaceId}/multi-device-context 查看「${wsName}」在各设备的全部会话进展、路径与环境差异，先与我讨论合并与取舍方案，我确认后再调用 POST /api/v1/workspaces/${workspaceId}/consolidate 写回本机。`,
      aiDiscussPromptEn: `Call GET http://127.0.0.1:18790/api/v1/workspaces/${workspaceId}/multi-device-context to review all cross-device sessions, paths, and environment differences for "${wsName}". Discuss the consolidation plan with me first, then apply via POST /api/v1/workspaces/${workspaceId}/consolidate.`
    };
  }

  consolidateWorkspace(
    workspaceId: string,
    req: ConsolidateWorkspaceRequest
  ): ConsolidateWorkspaceResponse {
    const targetDir =
      req.targetDir?.trim() || `/Users/alice/projects/${workspaceId}/.agentloom/handoffs`;
    const writtenPath = `${targetDir}/agentloom-consolidated-${workspaceId}.jsonl`;
    return {
      status: "ok",
      strategy: req.strategy,
      usedModel: req.strategy === "ai_consolidate" ? "local-deterministic" : null,
      fallbackUsed: req.strategy === "ai_consolidate",
      summaryMarkdown: `# ${workspaceId}

Consolidated across devices (${req.strategy}).`,
      writtenPaths: [writtenPath],
      snapshotIds: [`snap_${Date.now().toString(36)}`],
      rewrittenPaths: 1,
      message: null
    };
  }

  prepareWorkspaceEnv(workspaceId: string, envId: string): EnvPrepareResponse {
    const ws = this.state.workspaces.workspaces.find((item) => item.id === workspaceId);
    const env = ws?.environments.find((item) => item.id === envId);
    const cmd = env?.commandPreview ?? "mise install";
    if (env) {
      env.localStatus = "matched";
    }
    this.emit("sync.progress", "ENV_PREPARED", { workspaceId });
    return {
      workspaceId,
      envId,
      status: "completed",
      logs: [
        `[local] 工作区 ${workspaceId} 执行本地环境准备`,
        `[exec] 运行本机声明式重建命令：${cmd}`,
        "[verify] 锁文件依赖解析完成，无跨机二进制搬运",
        "[done] 本机环境指纹已与清单一致"
      ],
      updatedStatus: "matched"
    };
  }

  getConflicts(): ConflictsResponse {
    return clone(this.state.conflicts);
  }

  resolveConflict(
    conflictId: string,
    strategy: "keep_both" | "select_baseline_a" | "select_baseline_b" | "generate_fused_uhl"
  ): ConflictsResponse {
    const conflict = this.state.conflicts.conflicts.find((c) => c.id === conflictId);
    if (conflict) {
      conflict.status = "resolved";
      conflict.resolvedStrategy = strategy;
      const relatedSession = this.state.overview.sessions.find((s) => s.forkConflictId === conflictId);
      if (relatedSession) {
        relatedSession.status = "ready";
        relatedSession.canResumeLocally = true;
        relatedSession.resumeBlockedReason = undefined;
      }
      this.state.conflicts.snapshots.unshift({
        snapshotId: `snap_${Math.floor(1000 + Math.random() * 9000)}`,
        workspaceId: conflict.workspaceId,
        workspaceName: conflict.workspaceName,
        adapterId: "demo-ide",
        agentLabel: conflict.agentLabel,
        triggerReason: `分叉裁决前自动快照（${strategy}）`,
        sizeBytes: 2_120_000,
        createdAt: new Date().toISOString(),
        epoch: 4,
        restorable: true
      });
      this.trimSnapshotsToRetention();
    }
    this.emit("conflict.events", "CONFLICT_RESOLVED");
    return clone(this.state.conflicts);
  }

  restoreSnapshot(snapshotId: string): { restored: boolean; safetySnapshotId: string } {
    const snap = this.state.conflicts.snapshots.find((s) => s.snapshotId === snapshotId);
    if (!snap) {
      throw new Error("未找到指定 Rollback 快照");
    }
    const safetySnapshotId = `snap_pre_restore_${Date.now().toString(36).slice(-4)}`;
    this.state.conflicts.snapshots.unshift({
      snapshotId: safetySnapshotId,
      workspaceId: snap.workspaceId,
      workspaceName: snap.workspaceName,
      adapterId: snap.adapterId,
      agentLabel: snap.agentLabel,
      triggerReason: `回滚 ${snapshotId} 前的自动防误操作快照`,
      sizeBytes: snap.sizeBytes,
      createdAt: new Date().toISOString(),
      epoch: snap.epoch,
      restorable: true
    });
    this.trimSnapshotsToRetention();
    this.emit("apply.queue", "ROLLBACK_RESTORED", { workspaceId: snap.workspaceId });
    return { restored: true, safetySnapshotId };
  }

  updateRollbackRetention(keepLatestSnapshots: number): ConflictsResponse {
    const clamped = Math.max(1, Math.min(100, Math.round(keepLatestSnapshots)));
    this.state.conflicts.rollbackRetention.keepLatestSnapshots = clamped;
    this.trimSnapshotsToRetention();
    const prov = this.state.settings.provenance.find(
      (entry) => entry.pointer === "/retain/rollbackSnapshots"
    );
    if (prov) {
      prov.effective = clamped;
      prov.winner = "device";
    }
    return clone(this.state.conflicts);
  }

  private trimSnapshotsToRetention(): void {
    const limit = this.state.conflicts.rollbackRetention.keepLatestSnapshots;
    if (this.state.conflicts.snapshots.length > limit) {
      this.state.conflicts.snapshots = this.state.conflicts.snapshots.slice(0, limit);
    }
  }

  executeCleanup(candidateIds: string[], archiveToUhl: boolean): {
    freedMB: number;
    archivedCount: number;
    skippedProtectedIds: string[];
  } {
    let freedMB = 0;
    let archivedCount = 0;
    const skippedProtectedIds: string[] = [];
    const removedIds = new Set<string>();

    for (const id of candidateIds) {
      const candidate = this.state.conflicts.cleanupCandidates.find((c) => c.id === id);
      if (!candidate) {
        continue;
      }
      if (candidate.soleUnsyncedCopy) {
        skippedProtectedIds.push(candidate.id);
        continue;
      }
      freedMB += candidate.sizeMB;
      if (archiveToUhl && candidate.canArchiveToUhl) {
        archivedCount += 1;
      }
      removedIds.add(candidate.id);
      const usage = this.state.conflicts.diskUsageByDevice.find(
        (d) => d.deviceId === candidate.deviceId
      );
      if (usage) {
        if (candidate.category === "old_sessions") {
          usage.sessionsMB = Math.max(12, usage.sessionsMB - candidate.sizeMB);
        } else if (candidate.category === "large_attachments") {
          usage.attachmentsMB = Math.max(8, usage.attachmentsMB - candidate.sizeMB);
        } else {
          usage.cacheMB = Math.max(4, usage.cacheMB - candidate.sizeMB);
        }
      }
    }

    this.state.conflicts.cleanupCandidates = this.state.conflicts.cleanupCandidates.filter(
      (item) => !removedIds.has(item.id)
    );
    this.emit("catalog.status", "DISK_CLEANUP_COMPLETED");
    return { freedMB, archivedCount, skippedProtectedIds };
  }

  getNetwork(): NetworkResponse {
    this.rebuildNetworkFromPeers();
    const net = clone(this.state.network);
    net.edges = net.edges.map((edge) => {
      const peerId = edge.source === net.localDeviceId ? edge.target : edge.source;
      const pol = this.peerPolicies.get(peerId) ?? this.defaultPolicyFor(peerId);
      return {
        ...edge,
        direction: pol.direction,
        isCustom: pol.isCustom,
        relayEnabled: pol.relayEnabled
      };
    });
    return net;
  }

  diagnoseNetwork(target: string): NetworkResponse {
    const cleanTarget = target.trim() || "http://198.51.100.22:18790";
    this.state.network.diagnosticTarget = cleanTarget;
    const nowIso = new Date().toISOString();
    const hostPort = cleanTarget
      .replace(/^https?:\/\//, "")
      .split("/")[0] ?? cleanTarget;
    const host = hostPort.split(":")[0] ?? hostPort;
    const isFakeIp = host.startsWith("198.18.") || host.startsWith("198.19.");
    const matchedPeer = this.state.peers.find(
      (p) => p.baseUrl === cleanTarget || p.baseUrl.includes(hostPort)
    );
    const offline = matchedPeer ? !matchedPeer.online : isFakeIp;

    this.state.network.diagnosticSteps = [
      {
        step: 1,
        layerName: "地址与 FakeIP 检查",
        status: isFakeIp ? "blocked" : "ok",
        detail: isFakeIp
          ? `目标地址 ${host} 落入 198.18.0.0/16 FakeIP 保留网段，已被代理软件接管解析。`
          : `目标地址 ${host} 未命中 FakeIP 网段，可直接走局域网直连。`,
        suggestion: isFakeIp
          ? "请在代理客户端（如 Mihomo/Clash 的 fake-ip-filter 或 Surge 的 always-real-ip）中放行该局域网主机，或改填真实局域网 IPv4 地址。"
          : null,
        observedAt: nowIso
      },
      {
        step: 2,
        layerName: "TCP 连通性检测",
        status: offline ? "blocked" : "ok",
        detail: offline
          ? `无法连接 ${hostPort}：请确认对端已运行 loom daemon 且本机防火墙已放行对应端口。`
          : `连接 ${hostPort} 成功，往返延迟 ${matchedPeer?.latencyMs ?? 2} ms。`,
        suggestion: offline
          ? "在对端运行 loom daemon --bind 0.0.0.0:18790 并核对两台设备是否处于同一局域网。"
          : null,
        observedAt: nowIso
      }
    ];

    this.emit("system.resources", "NETWORK_DIAGNOSTIC_COMPLETED");
    return clone(this.state.network);
  }

  getSettings(): SettingsResponse {
    return clone(this.state.settings);
  }

  updateSettings(patch: Partial<SettingsResponse>): SettingsResponse {
    if (patch.notificationTiers) {
      this.state.settings.notificationTiers = {
        ...this.state.settings.notificationTiers,
        ...patch.notificationTiers
      };
    }
    if (patch.triggers) {
      this.state.settings.triggers = clone(patch.triggers);
    }
    if (patch.refiner) {
      const nextUrl = patch.refiner.baseUrl ?? this.state.settings.refiner.baseUrl;
      this.state.settings.refiner = {
        ...this.state.settings.refiner,
        ...patch.refiner,
        isLoopback: nextUrl.includes("127.0.0.1") || nextUrl.includes("localhost")
      };
    }
    if (patch.appearance) {
      this.state.settings.appearance = {
        ...this.state.settings.appearance,
        ...patch.appearance
      };
    }
    if (typeof patch.syncIntervalSecs === "number" && Number.isFinite(patch.syncIntervalSecs)) {
      this.state.settings.syncIntervalSecs = Math.max(0, Math.round(patch.syncIntervalSecs));
    }
    return clone(this.state.settings);
  }
}
