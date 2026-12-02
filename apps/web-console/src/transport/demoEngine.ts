import {
  deriveBlocksFromYaml,
  validateAdapterYamlLocal
} from "../lib/yamlBridge";
import type {
  AdapterSummary,
  AdaptersResponse,
  ApplyAdapterRequest,
  ApplyAdapterResponse,
  ConflictsResponse,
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
import { createInitialDemoState, type DemoStoreSnapshot } from "./demoDataset";

function syntheticDigest(seed: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b1;
  for (let i = 0; i < seed.length; i += 1) {
    const ch = seed.charCodeAt(i);
    h1 = Math.imul(h1 ^ ch, 0x01000193);
    h2 = Math.imul(h2 ^ (ch + i), 0x85ebca6b);
  }
  const block = ((h1 >>> 0).toString(16).padStart(8, "0") + (h2 >>> 0).toString(16).padStart(8, "0")).repeat(4);
  return `sha256:${block.slice(0, 64)}`;
}

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

const SYNTHETIC_DEMO_MNEMONIC_WORDS = [
  "amber",
  "bridge",
  "cedar",
  "delta",
  "ember",
  "frost",
  "glade",
  "harbor",
  "ivory",
  "jasper",
  "kelp",
  "lantern",
  "meadow",
  "nebula",
  "olive",
  "prism",
  "quartz",
  "ridge",
  "solstice",
  "timber",
  "umbra",
  "velvet",
  "willow",
  "zenith"
];

export class DemoLoomEngine {
  private state: DemoStoreSnapshot;
  private seq = 48210;
  private listeners = new Set<(frame: LoomEventFrame) => void>();
  private plans = new Map<string, { adapterId: string; configDigest: string; configYaml: string }>();
  private appliedOperations = new Map<string, ApplyAdapterResponse>();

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

  getHealth(): HealthResponse {
    return {
      status: "ok",
      daemonVersion: "0.1.0-demo",
      deviceId: this.state.overview.localDeviceId,
      deviceName: this.state.overview.localDeviceName,
      transportKind: "http-loopback",
      adminUnlocked:
        this.state.network.adminVaultState === "unlocked_keychain" ||
        this.state.network.adminVaultState === "unlocked_session",
      adminTrustedKeychain: this.state.network.adminVaultState === "unlocked_keychain",
      policyFrozen: this.state.network.policyFrozen,
      resources: clone(this.state.overview.resources)
    };
  }

  getOverview(): OverviewResponse {
    const openForks = this.state.conflicts.conflicts.filter((c) => c.status === "open").length;
    const onlineCount = this.state.network.devices.filter((d) => d.online && !d.revoked).length;
    this.state.overview.activeForkCount = openForks;
    this.state.overview.pendingDraftCount = this.state.adapters.drafts.length;
    this.state.overview.onlineDevices = onlineCount;
    this.state.overview.totalDevices = this.state.network.devices.filter((d) => !d.revoked).length;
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
      `最新检查点：${session.checkpointRef}（分支 ${session.branch}，共 ${session.turnCount} 轮）`,
      `采集质量：${session.quality}；同步阶段：${session.syncStage}`
    ];
    const openTasks = [
      "复核已通过的合成单元测试与边界条件",
      "确认目标设备工作区路径映射后继续后续开发"
    ];
    const pathRefs = [
      { rootId: session.workspaceId, segments: ["src", "auth_guard.ts"] },
      { rootId: session.workspaceId, segments: ["tests", "auth_guard.test.ts"] }
    ];
    const markdown = [
      `# UHL 通用接力包 · ${session.workspaceName}`,
      "",
      `- 会话：${session.title} (\`${session.id}\`)`,
      `- 来源设备 / Agent：${session.deviceName} / ${session.agentLabel}`,
      `- 分支：\`${session.branch}\` · 检查点：\`${session.checkpointRef}\``,
      `- 质量标记：\`${session.quality}\` · 完整度：\`${session.quality === "partial" ? "partial" : "complete"}\``,
      "",
      "## 确定性进度摘要（零 LLM）",
      ...highlights.map((line) => `- ${line}`),
      "",
      "## 待继续事项",
      ...openTasks.map((line) => `- [ ] ${line}`),
      "",
      "## 引用 PathRef（不含物理绝对路径与任何凭据）",
      ...pathRefs.map((ref) => `- \`${ref.rootId}/${ref.segments.join("/")}\``)
    ].join("\n");

    return {
      sessionId: session.id,
      workspaceId: session.workspaceId,
      checkpointRef: session.checkpointRef,
      mcpResourceUri: `agentloom://workspace/${session.workspaceId}/handoff/${session.checkpointRef}/session-digest/${session.id}`,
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
        redactedSecretsNote: "已按硬策略剥离平台登录态、Cookie、Token 与未授权项目秘密。"
      },
      outboundProjectionPreview: [
        `[workspace=${session.workspaceId}] [branch=${session.branch}] [quality=${session.quality}]`,
        `summary: ${session.summary}`,
        "pathRefs: src/auth_guard.ts, tests/auth_guard.test.ts",
        "redacted: auth_state=blocked, env_secrets=excluded, physical_paths=stripped"
      ].join("\n")
    };
  }

  refineSession(sessionId: string, req: RefineSessionRequest): RefineSessionResponse {
    if (!req.approvedOutboundPreview) {
      throw new Error("必须先人工预览并确认脱敏投影后才能调用模型润色");
    }
    const session =
      this.state.overview.sessions.find((item) => item.id === sessionId) ??
      this.state.overview.sessions[0];
    const cfg = this.state.settings.refiner;
    return {
      sessionId: session.id,
      destinationAlias: req.destinationAlias || cfg.destinationAlias,
      model: cfg.model,
      refinedSummary: `【润色附加注解】${session.workspaceName} 在 ${session.branch} 分支已完成阶段性核心改造：${session.summary} 建议接手后直接运行验证套件并核查待办项。`,
      bulletHighlights: [
        `核心进展：${session.title}`,
        `可信基线：检查点 ${session.checkpointRef}（只读注解，不改写原始 UHL ID）`,
        `出站目的地：${req.destinationAlias || cfg.destinationAlias}（已脱敏）`
      ],
      isAdvisoryOverlay: true,
      fallbackUsed: !cfg.enabled,
      generatedAt: new Date().toISOString()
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
          reason: "命中平台登录态与 OAuth/Cookie 凭据结构，核心硬拒绝离机且不可解除。",
          hardDeny: true
        },
        {
          category: "sqlite_live_wal",
          reason: "检测到实时 -wal/-shm 或锁文件，禁止直接复制，仅允许经 Online Backup 安全切片。",
          hardDeny: true
        },
        {
          category: "private_key_material",
          reason: "疑似设备或 SSH 私钥材料，已自动从候选范围剥离。",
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

    if (planId) {
      this.plans.set(planId, { adapterId, configDigest, configYaml });
    }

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
        },
        {
          pointer: "/security/blockPlatformAuthState",
          effective: true,
          winner: "default",
          chain: [{ layer: "default", value: true }],
          restriction: "hard_deny"
        }
      ],
      approvalRequired: true,
      issues: check.issues
    };
  }

  applyAdapter(req: ApplyAdapterRequest): ApplyAdapterResponse {
    if (!req.humanConfirmed) {
      throw new Error("需要本机人类确认批准票据后才能激活 Adapter");
    }
    const existingOp = this.appliedOperations.get(req.operationId);
    if (existingOp) {
      return { ...existingOp, replayed: true };
    }
    const check = validateAdapterYamlLocal(req.configYaml);
    if (!check.valid || !check.adapterId) {
      throw new Error("Adapter 配置校验未通过，拒绝激活");
    }
    const plan = this.plans.get(req.planId);
    if (!plan && !this.state.adapters.drafts.some((d) => d.planId === req.planId)) {
      throw new Error("PLAN_STALE: 未找到有效的 Dry-Run 计划，请重新执行预演");
    }
    const adapterId = check.adapterId;
    const prev = this.state.adapters.adapters.find((a) => a.id === adapterId);
    const revision = syntheticDigest(`${adapterId}:${req.configYaml}:${Date.now()}`);
    const blocks = deriveBlocksFromYaml(req.configYaml);
    const summary: AdapterSummary = {
      id: adapterId,
      displayName: adapterId,
      revision,
      blocks: blocks.length > 0 ? blocks : ["TextLogBlock", "UhlHandoffBlock"],
      sourceCount: 1,
      state: "active",
      fingerprint: syntheticDigest(req.configYaml),
      updatedAt: new Date().toISOString(),
      configYaml: req.configYaml
    };
    this.state.adapters.adapters = [
      summary,
      ...this.state.adapters.adapters.filter((a) => a.id !== adapterId)
    ];
    this.state.adapters.drafts = this.state.adapters.drafts.filter((d) => d.planId !== req.planId);

    const response: ApplyAdapterResponse = {
      operationId: req.operationId,
      adapterId,
      revision,
      previousRevision: prev?.revision ?? null,
      state: "active",
      replayed: false
    };
    this.appliedOperations.set(req.operationId, response);
    this.emit("adapter.drafts", "ADAPTER_APPLIED");
    return response;
  }

  approveDraft(draftId: string, operationId: string): ApplyAdapterResponse {
    const draft = this.state.adapters.drafts.find((item) => item.draftId === draftId);
    if (!draft) {
      throw new Error("待审草案不存在或已处理");
    }
    return this.applyAdapter({
      planId: draft.planId,
      configDigest: draft.configDigest,
      baseRevision: draft.baseRevision,
      configYaml: draft.configYaml,
      humanConfirmed: true,
      operationId
    });
  }

  deleteAdapter(adapterId: string): { deleted: boolean; adapterId: string } {
    const before = this.state.adapters.adapters.length;
    this.state.adapters.adapters = this.state.adapters.adapters.filter((a) => a.id !== adapterId);
    this.state.adapters.drafts = this.state.adapters.drafts.filter((d) => d.draftId !== adapterId);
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
        `[authorized] 工作区 ${workspaceId} 已确认本地预热授权`,
        `[exec] 运行本机声明式重建命令：${cmd}`,
        "[verify] 锁文件依赖解析完成，无跨机二进制搬运",
        "[done] 声明式环境指纹已与清单一致"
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
        epoch: this.state.network.policyEpoch,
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
      epoch: this.state.network.policyEpoch,
      restorable: true
    });
    this.trimSnapshotsToRetention();
    this.emit("apply.queue", "ROLLBACK_RESTORED", { workspaceId: snap.workspaceId });
    return { restored: true, safetySnapshotId };
  }

  updateRollbackRetention(keepLatestSnapshots: number): ConflictsResponse {
    const clamped = Math.max(1, Math.min(50, Math.round(keepLatestSnapshots)));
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

  getNetworkAdmin(): NetworkAdminResponse {
    return clone(this.state.network);
  }

  runNetworkDiagnostics(targetDeviceId: string): NetworkAdminResponse {
    this.state.network.diagnosticTargetDeviceId = targetDeviceId;
    const nowIso = new Date().toISOString();
    const target = this.state.network.devices.find((d) => d.deviceId === targetDeviceId);
    const isNas = target?.deviceId === "dev_alice_nas";
    const isOffline = !target?.online;

    this.state.network.diagnosticSteps = [
      {
        step: 1,
        layerName: "L1 · 本机授权策略与接口边界",
        plane: "both",
        verdict: "detected_ok",
        evidence: `仅探测已登记目标 ${target?.deviceName ?? targetDeviceId}，未扫描局域网子网。`,
        observedAt: nowIso
      },
      {
        step: 2,
        layerName: "L2 · 发现与静态地址候选",
        plane: "control",
        verdict: isOffline ? "suspected_blocked" : "detected_ok",
        evidence: isOffline
          ? "未发现当前在线的局域网候选地址，目标可能尚未启动或处于休眠。"
          : `命中静态与 mDNS 候选端点 ${target?.endpointHint ?? "198.51.100.22:18791"}。`,
        observedAt: nowIso
      },
      {
        step: 3,
        layerName: "L3 · DNS 与代理 FakeIP/TUN 识别",
        plane: "control",
        verdict: isNas ? "detected_ok" : "suspected_blocked",
        evidence: isNas
          ? "直连已批准静态 IP，未经过 FakeIP 解析接管。"
          : "发现代理 TUN 网卡 utun4 与 FakeIP（198.18.0.0/15）解析冲突：目标域名被返回 FakeIP。",
        observedAt: nowIso,
        bypassSuggestion: isNas
          ? undefined
          : `建议在代理客户端配置中仅为 ${target?.deviceName ?? "目标"}.local 加入 fake-ip-filter / always-real-ip，并仅对 ${target?.endpointHint.split(":")[0] ?? "198.51.100.22"}/32 配置 route-exclude-address；切勿新建第二张 TUN 或放开整段私网。`
      },
      {
        step: 4,
        layerName: "L4 · 有效路由与出口接口",
        plane: "both",
        verdict: isOffline ? "unknown" : "detected_ok",
        evidence: isOffline
          ? "目标未达，无法确认有效回程路由。"
          : "出站路由命中局域网接口 en0，无公网中继外泄。",
        observedAt: nowIso
      },
      {
        step: 5,
        layerName: "L5 · 传输层 TCP / 可选 UDP 连通性",
        plane: "control",
        verdict: isOffline ? "suspected_blocked" : "detected_ok",
        evidence: isOffline
          ? "TCP 握手超时（不将超时推断为写权已释放）。"
          : `TCP/QUIC 连通正常，往返延迟 ${target?.latencyMs ?? 1.4}ms。`,
        observedAt: nowIso
      },
      {
        step: 6,
        layerName: "L6 · TLS 1.3 与 SPKI 公钥固定验证",
        plane: "control",
        verdict: isOffline ? "unknown" : "detected_ok",
        evidence: isOffline
          ? "等待传输层恢复后再核验双向 SPKI 指纹。"
          : `双向 TLS 1.3 通过，匹配已固定指纹 ${target?.spkiFingerprint ?? "SPKI-DEMO"}。`,
        observedAt: nowIso
      },
      {
        step: 7,
        layerName: "L7 · 工作区 RBAC 授权与 Sidecar 业务签收",
        plane: "data",
        verdict: isOffline ? "unknown" : "detected_ok",
        evidence: isOffline
          ? "控制面未连通，数据面状态保持未知。"
          : "工作区角色校验与 Syncthing Sidecar 密文签收均已独立核验通过。",
        observedAt: nowIso
      }
    ];

    this.emit("system.resources", "NETWORK_DIAGNOSTIC_COMPLETED", { deviceId: targetDeviceId });
    return clone(this.state.network);
  }

  startPairing(): PairingSessionResponse {
    const rand = Math.random().toString(16).slice(2, 6).toUpperCase();
    return {
      pairingId: `pair_${Date.now().toString(36)}`,
      shortCode: `AL-${rand}-${Math.floor(1000 + Math.random() * 9000)}`,
      qrPayload: `agentloom-pair://v1?domain=${this.state.network.trustDomainId}&pin=${this.state.network.adminRootFingerprint}&challenge=${rand}`,
      adminRootFingerprint: this.state.network.adminRootFingerprint,
      localDeviceFingerprint: "SPKI-4A12-90FE-33BC-81D0",
      policyHeadDigest: this.state.network.policyHeadDigest,
      expiresInSeconds: 30
    };
  }

  completePairing(req: {
    pairingCode: string;
    deviceName: string;
    platform: "macos" | "windows" | "linux" | "android-apk" | "android-termux";
    workspaceId: string;
    role: WorkspaceRole;
  }): NetworkAdminResponse {
    if (req.platform === "android-termux") {
      this.state.network.termuxNode.status = "paired_online";
      this.state.network.termuxNode.authorizedWorkspaces[req.workspaceId] = req.role;
      const existing = this.state.network.devices.find((d) => d.deviceId === "dev_alice_termux");
      if (existing) {
        existing.online = true;
        existing.endpointHint = "本机独立 Termux 沙箱（已配对）";
        existing.workspaceRoles[req.workspaceId] = req.role;
      }
    } else {
      const id = `dev_${req.deviceName.toLowerCase().replace(/[^a-z0-9]+/g, "_")}_${Date.now().toString(36).slice(-3)}`;
      this.state.network.devices.push({
        deviceId: id,
        deviceName: req.deviceName || "alice-new-node",
        platform: req.platform,
        online: true,
        isLocal: false,
        isAdminDevice: false,
        keychainTrusted: false,
        spkiFingerprint: `SPKI-${Math.random().toString(16).slice(2, 6).toUpperCase()}-44A1-88E0`,
        endpointHint: "198.51.100.77:18791",
        latencyMs: 1.9,
        transportMode: "direct-lan-quic",
        workspaceRoles: {
          "demo-app": req.workspaceId === "demo-app" ? req.role : "None",
          "pinecone-docs": req.workspaceId === "pinecone-docs" ? req.role : "None"
        },
        envSecretAccess: {
          "demo-app": { enabled: false, allowedKeys: [], purpose: "" },
          "pinecone-docs": { enabled: false, allowedKeys: [], purpose: "" }
        },
        revoked: false
      });
      this.state.network.edges.push({
        id: `e_mac_${id}`,
        source: "dev_alice_mac",
        target: id,
        protocolLabel: "LAN QUIC · 1.9ms",
        state: "direct",
        latencyMs: 1.9
      });
    }
    this.state.network.policyEpoch += 1;
    this.emit("admin.policy", "DEVICE_PAIRED");
    return clone(this.state.network);
  }

  initAdminVault(passphrase: string, trustLocalDevice: boolean): {
    mnemonicWords: string[];
    adminRootFingerprint: string;
    keychainTrusted: boolean;
  } {
    if (passphrase.trim().length < 8) {
      throw new Error("主口令长度至少需要 8 个字符");
    }
    this.state.network.adminVaultState = trustLocalDevice
      ? "unlocked_keychain"
      : "unlocked_session";
    const local = this.state.network.devices.find((d) => d.isLocal);
    if (local) {
      local.isAdminDevice = true;
      local.keychainTrusted = trustLocalDevice;
    }
    this.emit("admin.policy", "ADMIN_VAULT_INITIALIZED");
    return {
      mnemonicWords: [...SYNTHETIC_DEMO_MNEMONIC_WORDS],
      adminRootFingerprint: this.state.network.adminRootFingerprint,
      keychainTrusted: trustLocalDevice
    };
  }

  unlockAdminVault(passphrase: string, trustLocalDevice: boolean): NetworkAdminResponse {
    if (passphrase.trim().length < 4) {
      throw new Error("请输入管理员口令以解锁密库");
    }
    this.state.network.adminVaultState = trustLocalDevice
      ? "unlocked_keychain"
      : "unlocked_session";
    const local = this.state.network.devices.find((d) => d.isLocal);
    if (local) {
      local.keychainTrusted = trustLocalDevice;
    }
    this.emit("admin.policy", "ADMIN_VAULT_UNLOCKED");
    return clone(this.state.network);
  }

  lockAdminVault(): NetworkAdminResponse {
    this.state.network.adminVaultState = "locked";
    const local = this.state.network.devices.find((d) => d.isLocal);
    if (local) {
      local.keychainTrusted = false;
    }
    this.emit("admin.policy", "ADMIN_VAULT_LOCKED");
    return clone(this.state.network);
  }

  updateDeviceRole(deviceId: string, workspaceId: string, role: WorkspaceRole): NetworkAdminResponse {
    if (this.state.network.adminVaultState === "locked") {
      throw new Error("管理员密库当前已锁定，请先解锁后再签署角色变更");
    }
    const dev = this.state.network.devices.find((d) => d.deviceId === deviceId);
    if (dev) {
      dev.workspaceRoles[workspaceId] = role;
      if (role === "BlindVault" || role === "None") {
        dev.envSecretAccess[workspaceId] = {
          enabled: false,
          allowedKeys: [],
          purpose: role === "BlindVault" ? "BlindVault 永不接收明文秘密" : ""
        };
      }
      if (deviceId === "dev_alice_termux") {
        this.state.network.termuxNode.authorizedWorkspaces[workspaceId] = role;
      }
    }
    this.state.network.policyEpoch += 1;
    this.emit("admin.policy", "RBAC_ROLE_UPDATED", { deviceId, workspaceId });
    return clone(this.state.network);
  }

  revokeDevice(deviceId: string): NetworkAdminResponse {
    if (this.state.network.adminVaultState === "locked") {
      throw new Error("管理员密库当前已锁定，请先解锁后再执行吊销");
    }
    const dev = this.state.network.devices.find((d) => d.deviceId === deviceId);
    if (dev && !dev.isLocal) {
      dev.revoked = true;
      dev.online = false;
      dev.transportMode = "offline";
      for (const wsId of Object.keys(dev.workspaceRoles)) {
        dev.workspaceRoles[wsId] = "None";
      }
      for (const wsId of Object.keys(dev.envSecretAccess)) {
        dev.envSecretAccess[wsId] = { enabled: false, allowedKeys: [], purpose: "" };
      }
      if (deviceId === "dev_alice_termux") {
        this.state.network.termuxNode.status = "revoked";
      }
      this.state.network.policyEpoch += 1;
      this.state.network.policyHeadDigest = syntheticDigest(
        `revoke:${deviceId}:${this.state.network.policyEpoch}`
      );
      this.emit("admin.policy", "DEVICE_REVOKED_EPOCH_ROTATED", { deviceId });
    }
    return clone(this.state.network);
  }

  updateEnvSecretAccess(
    deviceId: string,
    workspaceId: string,
    enabled: boolean,
    allowedKeys: string[],
    purpose: string
  ): NetworkAdminResponse {
    if (this.state.network.adminVaultState === "locked") {
      throw new Error("请先解锁管理员模式再授权项目 .env 加密通道");
    }
    const dev = this.state.network.devices.find((d) => d.deviceId === deviceId);
    if (dev) {
      if (dev.workspaceRoles[workspaceId] === "BlindVault") {
        throw new Error("BlindVault 设备禁止接收明文 .env / MCP 秘密");
      }
      if (enabled) {
        this.state.network.envSecretChannelEnabled = true;
      }
      dev.envSecretAccess[workspaceId] = {
        enabled,
        allowedKeys,
        purpose
      };
    }
    this.state.network.policyEpoch += 1;
    this.emit("admin.policy", "ENV_SECRET_ACCESS_UPDATED", { deviceId, workspaceId });
    return clone(this.state.network);
  }

  getSettings(): SettingsResponse {
    return clone(this.state.settings);
  }

  updateSettings(patch: Partial<SettingsResponse>): SettingsResponse {
    if (patch.notificationTiers) {
      this.state.settings.notificationTiers = {
        ...this.state.settings.notificationTiers,
        ...patch.notificationTiers,
        policyFreezeAndRevoke: "system_alert"
      };
    }
    if (patch.triggers) {
      this.state.settings.triggers = clone(patch.triggers);
    }
    if (patch.refiner) {
      const nextUrl = patch.refiner.baseUrl ?? this.state.settings.refiner.baseUrl;
      const isLoopback =
        nextUrl.startsWith("http://127.0.0.1") ||
        nextUrl.startsWith("http://localhost") ||
        nextUrl.startsWith("http://[::1]");
      this.state.settings.refiner = {
        ...this.state.settings.refiner,
        ...patch.refiner,
        isLoopback,
        requirePreviewBeforeSend: true
      };
      const refineProv = this.state.settings.provenance.find(
        (entry) => entry.pointer === "/handoff/refine/enabled"
      );
      if (refineProv) {
        refineProv.effective = this.state.settings.refiner.enabled;
        refineProv.winner = "workspace";
      }
    }
    if (patch.appearance) {
      this.state.settings.appearance = {
        ...this.state.settings.appearance,
        ...patch.appearance
      };
    }
    if (patch.inspectContext) {
      this.state.settings.inspectContext = { ...patch.inspectContext };
    }
    this.state.settings.configFingerprint = `cfg_${Date.now().toString(16).slice(-8)}`;
    return clone(this.state.settings);
  }
}
