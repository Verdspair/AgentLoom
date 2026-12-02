import {
  AlertCircle,
  BookMarked,
  CalendarClock,
  Check,
  FileDiff,
  FolderGit2,
  PackageCheck,
  Play,
  Save,
  TerminalSquare
} from "lucide-react";
import { useState } from "react";
import {
  ActionButton,
  ModalDialog,
  PanelCard,
  ToneBadge
} from "../components/StatusPrimitives";
import {
  usePrepareWorkspaceEnvMutation,
  useUpdateWorkspaceMappingMutation,
  useUpdateWorkspaceSyncModeMutation,
  useWorkspaceEnvDiffMutation,
  useWorkspacesQuery
} from "../hooks/useLoomApi";
import { formatBytes, shortDigest } from "../lib/format";
import { useConsoleStore } from "../store/consoleStore";
import type { WorkspaceEnvDiffResponse, WorkspaceSyncMode } from "../types/loom";

type WorkspaceTab = "mappings" | "assets" | "env" | "timeline";

const SYNC_MODE_OPTIONS: Array<{
  mode: WorkspaceSyncMode;
  label: string;
  shortDesc: string;
}> = [
  {
    mode: "history_only",
    label: "仅同步历史进度（默认）",
    shortDesc: "只同步 Agent 会话历史与进度摘要，不触碰本机依赖环境"
  },
  {
    mode: "diff_aware",
    label: "差异感知",
    shortDesc: "同步历史进度并比对锁文件指纹，展示跨机环境差异提示"
  },
  {
    mode: "local_prepare",
    label: "本机准备",
    shortDesc: "允许按锁文件清单在本机触发声明式依赖重建与环境准备"
  }
];

function syncModeLabel(mode: WorkspaceSyncMode): string {
  return SYNC_MODE_OPTIONS.find((item) => item.mode === mode)?.label ?? "仅同步历史进度（默认）";
}

export function WorkspacesModule() {
  const pushToast = useConsoleStore((s) => s.pushToast);
  const [activeTab, setActiveTab] = useState<WorkspaceTab>("mappings");
  const [editingKey, setEditingKey] = useState<string | null>(null);
  const [editingValue, setEditingValue] = useState("");
  const [envLogs, setEnvLogs] = useState<Record<string, string[]>>({});
  const [envDiffModal, setEnvDiffModal] = useState<WorkspaceEnvDiffResponse | null>(null);
  const [dayFilter, setDayFilter] = useState<"all" | "today" | "yesterday">("all");
  const [workspaceFilter, setWorkspaceFilter] = useState<string>("all");

  const { data } = useWorkspacesQuery();
  const updateMappingMutation = useUpdateWorkspaceMappingMutation();
  const updateSyncModeMutation = useUpdateWorkspaceSyncModeMutation();
  const envDiffMutation = useWorkspaceEnvDiffMutation();
  const prepareEnvMutation = usePrepareWorkspaceEnvMutation();

  const workspaces = data?.workspaces ?? [];
  const globalAssets = data?.globalAssets ?? [];
  const timeline = (data?.dailyTimeline ?? []).filter((entry) => {
    if (dayFilter !== "all" && entry.dateKey !== dayFilter) {
      return false;
    }
    if (workspaceFilter !== "all" && entry.workspaceId !== workspaceFilter) {
      return false;
    }
    return true;
  });

  const handleSaveMapping = async (workspaceId: string, deviceId: string) => {
    await updateMappingMutation.mutateAsync({
      workspaceId,
      deviceId,
      physicalRoot: editingValue
    });
    setEditingKey(null);
    pushToast({
      tone: "success",
      title: "本地路径映射已更新",
      detail: "物理根路径仅留存在本机配置，不写入跨设备 UHL 接力包。"
    });
  };

  const handleChangeSyncMode = async (workspaceId: string, syncMode: WorkspaceSyncMode) => {
    try {
      await updateSyncModeMutation.mutateAsync({ workspaceId, syncMode });
      pushToast({
        tone: "success",
        title: `工作区 ${workspaceId} 已切换同步模式`,
        detail: `当前模式：${syncModeLabel(syncMode)} (${syncMode})`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "切换同步模式失败",
        detail: err instanceof Error ? err.message : "请重试"
      });
    }
  };

  const handleOpenEnvDiff = async (workspaceId: string) => {
    try {
      const res = await envDiffMutation.mutateAsync(workspaceId);
      setEnvDiffModal(res);
    } catch (err) {
      pushToast({
        tone: "warn",
        title: "无法获取环境差异",
        detail:
          err instanceof Error
            ? err.message
            : "请先为该工作区保存本机路径映射后再检测锁文件差异。"
      });
    }
  };

  const handlePreheatEnv = async (workspaceId: string, envId: string, toolchain: string) => {
    const res = await prepareEnvMutation.mutateAsync({ workspaceId, envId });
    setEnvLogs((prev) => ({ ...prev, [`${workspaceId}:${envId}`]: res.logs }));
    pushToast({
      tone: "success",
      title: `${toolchain} 声明式本地准备完成`,
      detail: `工作区 ${workspaceId} 环境指纹已重新对齐。`
    });
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight sm:text-xl">项目、全局资产与环境同步</h1>
          <p className="text-xs text-[var(--loom-text-muted)]">
            默认采用「仅同步历史进度（history_only）」，按需切换差异感知或本机环境准备。
          </p>
        </div>

        <div className="flex flex-wrap gap-1.5 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-1">
          {[
            { id: "mappings" as const, label: "工作区与路径映射", icon: <FolderGit2 className="h-3.5 w-3.5" /> },
            { id: "assets" as const, label: "全局 Skills/Rules/Prompt", icon: <BookMarked className="h-3.5 w-3.5" /> },
            { id: "env" as const, label: "环境差异与准备", icon: <PackageCheck className="h-3.5 w-3.5" /> },
            { id: "timeline" as const, label: "本地日报与时间线", icon: <CalendarClock className="h-3.5 w-3.5" /> }
          ].map((tab) => (
            <button
              key={tab.id}
              type="button"
              onClick={() => setActiveTab(tab.id)}
              className={`flex cursor-pointer items-center gap-1.5 rounded-xl px-3 py-1.5 text-xs font-medium transition-colors ${
                activeTab === tab.id
                  ? "bg-[var(--loom-accent)] text-white"
                  : "text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-subtle)]"
              }`}
            >
              {tab.icon}
              <span>{tab.label}</span>
            </button>
          ))}
        </div>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-[var(--loom-accent)]/25 bg-[var(--loom-accent-soft)]/55 px-4 py-3 text-xs">
        <div className="flex flex-wrap items-center gap-2">
          <ToneBadge tone="accent" dot>
            默认同步策略：仅同步历史进度 (history_only)
          </ToneBadge>
          <span className="text-[var(--loom-text-secondary)]">
            不主动改动你的本机依赖环境；如需对比跨设备锁文件或本地重建依赖，可对单个工作区切换至{" "}
            <code className="font-mono">diff_aware</code> 或{" "}
            <code className="font-mono">local_prepare</code>。
          </span>
        </div>
      </div>

      {activeTab === "mappings" && (
        <div className="space-y-4">
          {workspaces.map((ws) => {
            const currentMode: WorkspaceSyncMode = ws.syncMode ?? "history_only";
            return (
              <PanelCard
                key={ws.id}
                title={`工作区：${ws.name}`}
                subtitle={`逻辑根 rootId: ${ws.rootId} · 默认分支: ${ws.defaultBranch} · 物理路径仅本机保存`}
                actions={
                  <ActionButton
                    size="sm"
                    variant="secondary"
                    disabled={envDiffMutation.isPending}
                    onClick={() => void handleOpenEnvDiff(ws.id)}
                  >
                    <FileDiff className="h-3.5 w-3.5" />
                    <span>查看环境差异</span>
                  </ActionButton>
                }
              >
                <div className="mb-4 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/65 p-3">
                  <div className="mb-2 flex flex-wrap items-center justify-between gap-2 text-xs">
                    <span className="font-semibold text-[var(--loom-text)]">工作区同步模式</span>
                    <ToneBadge tone={currentMode === "history_only" ? "accent" : "info"} className="font-mono text-[11px]">
                      {currentMode}
                    </ToneBadge>
                  </div>
                  <div className="grid grid-cols-1 gap-2 md:grid-cols-3">
                    {SYNC_MODE_OPTIONS.map((option) => {
                      const selected = currentMode === option.mode;
                      return (
                        <button
                          key={option.mode}
                          type="button"
                          disabled={updateSyncModeMutation.isPending}
                          onClick={() => void handleChangeSyncMode(ws.id, option.mode)}
                          className={`cursor-pointer rounded-xl border p-2.5 text-left transition-all ${
                            selected
                              ? "border-[var(--loom-accent)] bg-[var(--loom-surface)] ring-1 ring-[var(--loom-accent)]"
                              : "border-[var(--loom-border)] bg-[var(--loom-surface)]/55 hover:border-[var(--loom-border-strong)]"
                          }`}
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-xs font-semibold text-[var(--loom-text)]">
                              {option.label}
                            </span>
                            <span className="font-mono text-[10px] text-[var(--loom-text-muted)]">
                              {option.mode}
                            </span>
                          </div>
                          <p className="mt-1 text-[11px] text-[var(--loom-text-muted)]">
                            {option.shortDesc}
                          </p>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="overflow-x-auto">
                  <table className="w-full text-left text-xs">
                    <thead>
                      <tr className="border-b border-[var(--loom-border)] text-[var(--loom-text-muted)]">
                        <th className="py-2 pr-3 font-medium">设备</th>
                        <th className="py-2 pr-3 font-medium">平台</th>
                        <th className="py-2 pr-3 font-medium">本机根路径</th>
                        <th className="py-2 pr-3 font-medium">状态</th>
                        <th className="py-2 text-right font-medium">操作</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-[var(--loom-border)]">
                      {ws.mappings.map((mapping) => {
                        const rowKey = `${ws.id}:${mapping.deviceId}`;
                        const isEditing = editingKey === rowKey;
                        return (
                          <tr key={rowKey}>
                            <td className="py-2.5 pr-3 font-medium">{mapping.deviceName}</td>
                            <td className="py-2.5 pr-3">
                              <ToneBadge tone="neutral" className="font-mono text-[10px]">
                                {mapping.platform}
                              </ToneBadge>
                            </td>
                            <td className="py-2.5 pr-3">
                              {isEditing ? (
                                <input
                                  value={editingValue}
                                  onChange={(e) => setEditingValue(e.target.value)}
                                  className="w-full min-w-[240px] rounded-lg border border-[var(--loom-accent)] bg-[var(--loom-surface-subtle)] px-2.5 py-1 font-mono text-xs focus:outline-none"
                                />
                              ) : (
                                <div>
                                  <div className="font-mono text-[11px] text-[var(--loom-text)]">
                                    {mapping.physicalRoot}
                                  </div>
                                  {mapping.wslBridgeHint && (
                                    <div className="mt-0.5 text-[11px] text-[var(--loom-info)]">
                                      {mapping.wslBridgeHint}
                                    </div>
                                  )}
                                </div>
                              )}
                            </td>
                            <td className="py-2.5 pr-3">
                              <ToneBadge tone={mapping.verified ? "success" : "warn"} dot>
                                {mapping.verified ? "已验证" : "待验证"}
                              </ToneBadge>
                            </td>
                            <td className="py-2.5 text-right">
                              {isEditing ? (
                                <div className="flex justify-end gap-1.5">
                                  <ActionButton
                                    size="sm"
                                    variant="primary"
                                    disabled={updateMappingMutation.isPending}
                                    onClick={() => void handleSaveMapping(ws.id, mapping.deviceId)}
                                  >
                                    <Save className="h-3 w-3" />
                                    <span>保存</span>
                                  </ActionButton>
                                  <ActionButton
                                    size="sm"
                                    variant="ghost"
                                    onClick={() => setEditingKey(null)}
                                  >
                                    <span>取消</span>
                                  </ActionButton>
                                </div>
                              ) : (
                                <div className="flex justify-end gap-1.5">
                                  {mapping.platform === "wsl2" && (
                                    <ActionButton
                                      size="sm"
                                      variant="ghost"
                                      onClick={() => {
                                        setEditingKey(rowKey);
                                        setEditingValue(`/home/alice/projects/${ws.id}`);
                                      }}
                                    >
                                      <span>套用 WSL 模板</span>
                                    </ActionButton>
                                  )}
                                  <ActionButton
                                    size="sm"
                                    variant="secondary"
                                    onClick={() => {
                                      setEditingKey(rowKey);
                                      setEditingValue(mapping.physicalRoot);
                                    }}
                                  >
                                    <span>编辑映射</span>
                                  </ActionButton>
                                </div>
                              )}
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              </PanelCard>
            );
          })}
        </div>
      )}

      {activeTab === "assets" && (
        <PanelCard
          title="全局 Skills / Rules / Prompt 资产同步库"
          subtitle="复用 WorkspaceAssetBlock 跨设备同步提示词与规则文件；含脚本资产仅受管落盘，不自动静默执行。"
        >
          <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
            {globalAssets.map((pack) => (
              <div
                key={pack.id}
                className="loom-surface-subtle flex flex-col justify-between gap-3 rounded-2xl p-4 text-xs"
              >
                <div>
                  <div className="flex items-center justify-between gap-2">
                    <ToneBadge tone="accent">{pack.category}</ToneBadge>
                    <ToneBadge tone={pack.status === "synced" ? "success" : "warn"} dot>
                      {pack.status === "synced" ? `已同步 · ${pack.version}` : pack.status}
                    </ToneBadge>
                  </div>
                  <div className="mt-2.5 font-mono text-sm font-semibold">{pack.name}</div>
                  <div className="mt-1 text-[11px] text-[var(--loom-text-muted)]">
                    同步范围：{pack.syncScope}
                  </div>
                  <div className="mt-1 text-[11px] text-[var(--loom-text-muted)]">
                    条目数：{pack.itemCount}
                  </div>
                </div>
                <div className="border-t border-[var(--loom-border)] pt-2.5 text-[11px]">
                  {pack.containsScripts ? (
                    <span className="text-[var(--loom-warn)]">
                      含受管脚本文件：目标端只读落盘，不自动执行。
                    </span>
                  ) : (
                    <span className="text-[var(--loom-success)]">
                      纯声明式文本规则/提示词模板，已过滤敏感凭据。
                    </span>
                  )}
                </div>
              </div>
            ))}
          </div>
        </PanelCard>
      )}

      {activeTab === "env" && (
        <div className="space-y-4">
          {workspaces.map((ws) => {
            const currentMode: WorkspaceSyncMode = ws.syncMode ?? "history_only";
            return (
              <PanelCard
                key={ws.id}
                title={`环境差异与本地准备 · ${ws.name}`}
                subtitle={`当前同步模式：${syncModeLabel(currentMode)} (${currentMode}) · 仅按需比对锁文件并在本机执行声明式依赖重建`}
                actions={
                  <div className="flex flex-wrap items-center gap-2">
                    <select
                      aria-label={`工作区 ${ws.name} 同步模式`}
                      value={currentMode}
                      onChange={(e) =>
                        void handleChangeSyncMode(ws.id, e.target.value as WorkspaceSyncMode)
                      }
                      className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1.5 text-xs"
                    >
                      {SYNC_MODE_OPTIONS.map((opt) => (
                        <option key={opt.mode} value={opt.mode}>
                          {opt.label}
                        </option>
                      ))}
                    </select>
                    <ActionButton
                      size="sm"
                      variant="primary"
                      disabled={envDiffMutation.isPending}
                      onClick={() => void handleOpenEnvDiff(ws.id)}
                    >
                      <FileDiff className="h-3.5 w-3.5" />
                      <span>查看环境差异</span>
                    </ActionButton>
                  </div>
                }
              >
                <div className="space-y-3">
                  {ws.environments.map((env) => {
                    const logKey = `${ws.id}:${env.id}`;
                    const logs = envLogs[logKey];
                    return (
                      <div
                        key={env.id}
                        className="rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/60 p-3.5 text-xs"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div>
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="font-semibold">{env.toolchain}</span>
                              <span className="font-mono text-[11px] text-[var(--loom-text-muted)]">
                                {env.manifestPath}
                              </span>
                              <ToneBadge
                                tone={
                                  env.localStatus === "matched"
                                    ? "success"
                                    : env.localStatus === "optional"
                                      ? "neutral"
                                      : "warn"
                                }
                                dot
                              >
                                {env.localStatus === "matched"
                                  ? "指纹一致"
                                  : env.localStatus === "drifted"
                                    ? "版本漂移"
                                    : env.localStatus === "missing"
                                      ? "缺少本地依赖"
                                      : "可选未构建"}
                              </ToneBadge>
                            </div>
                            <div className="mt-1 font-mono text-[11px] text-[var(--loom-text-muted)]">
                              期望指纹：{shortDigest(env.expectedFingerprint)} · 命令预览：
                              <code className="text-[var(--loom-text-secondary)]">
                                {env.commandPreview}
                              </code>
                            </div>
                          </div>

                          <ActionButton
                            size="sm"
                            variant={env.localStatus === "matched" ? "secondary" : "primary"}
                            disabled={prepareEnvMutation.isPending}
                            onClick={() => void handlePreheatEnv(ws.id, env.id, env.toolchain)}
                          >
                            {env.localStatus === "matched" ? (
                              <>
                                <Check className="h-3.5 w-3.5" />
                                <span>重新校验</span>
                              </>
                            ) : (
                              <>
                                <Play className="h-3.5 w-3.5" />
                                <span>本机执行准备</span>
                              </>
                            )}
                          </ActionButton>
                        </div>

                        {logs && logs.length > 0 && (
                          <div className="mt-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-3 font-mono text-[11px]">
                            <div className="mb-1.5 flex items-center gap-1.5 font-sans text-[11px] font-semibold text-[var(--loom-text-muted)]">
                              <TerminalSquare className="h-3.5 w-3.5" />
                              <span>本地准备输出日志</span>
                            </div>
                            {logs.map((line, i) => (
                              <div key={i} className="leading-relaxed text-[var(--loom-text-secondary)]">
                                {line}
                              </div>
                            ))}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              </PanelCard>
            );
          })}
        </div>
      )}

      {activeTab === "timeline" && (
        <div className="space-y-4">
          {(data?.unsyncedGaps.length ?? 0) > 0 && (
            <div className="rounded-2xl border border-[var(--loom-warn)]/35 bg-[var(--loom-warn-soft)] p-3.5 text-xs">
              <div className="flex items-center gap-1.5 font-semibold text-[var(--loom-warn)]">
                <AlertCircle className="h-4 w-4" />
                <span>已识别的未同步或待裁决缺口</span>
              </div>
              <ul className="mt-1.5 space-y-1 text-[var(--loom-text-secondary)]">
                {data?.unsyncedGaps.map((gap, idx) => (
                  <li key={idx}>
                    • <strong className="font-mono">{gap.workspaceId}</strong> ({gap.deviceName})：
                    {gap.detail}
                  </li>
                ))}
              </ul>
            </div>
          )}

          <PanelCard
            title="本地工作进度日报与活跃时间线"
            subtitle="源自本机 catalog.sqlite 确定性聚合，零 LLM 即可完整生成。"
            actions={
              <div className="flex flex-wrap items-center gap-2">
                <select
                  aria-label="按日期切换"
                  value={dayFilter}
                  onChange={(e) => setDayFilter(e.target.value as "all" | "today" | "yesterday")}
                  className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1.5 text-xs"
                >
                  <option value="all">全部日期</option>
                  <option value="today">今日</option>
                  <option value="yesterday">昨日</option>
                </select>
                <select
                  aria-label="按工作区切换"
                  value={workspaceFilter}
                  onChange={(e) => setWorkspaceFilter(e.target.value)}
                  className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1.5 text-xs"
                >
                  <option value="all">全部工作区</option>
                  {workspaces.map((ws) => (
                    <option key={ws.id} value={ws.id}>
                      {ws.name}
                    </option>
                  ))}
                </select>
              </div>
            }
          >
            <div className="space-y-3">
              {timeline.map((entry) => (
                <div
                  key={entry.id}
                  className="flex gap-3 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55 p-3.5 text-xs"
                >
                  <div className="w-16 shrink-0 font-mono text-[11px] font-semibold text-[var(--loom-text-muted)]">
                    <div>{entry.dateKey === "today" ? "今日" : "昨日"}</div>
                    <div className="text-[var(--loom-text)]">{entry.displayTime}</div>
                  </div>
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-mono font-semibold text-[var(--loom-accent-text)]">
                        {entry.workspaceName}
                      </span>
                      <ToneBadge tone="neutral">{entry.deviceName}</ToneBadge>
                      <ToneBadge tone="info">{entry.agentLabel}</ToneBadge>
                      <span className="text-[11px] text-[var(--loom-text-muted)]">
                        {entry.turnCount} 轮
                      </span>
                    </div>
                    <p className="mt-1.5 leading-relaxed text-[var(--loom-text-secondary)]">
                      {entry.summary}
                    </p>
                    {entry.syncGapNote && (
                      <div className="mt-1.5 text-[11px] font-medium text-[var(--loom-warn)]">
                        ⚠ {entry.syncGapNote}
                      </div>
                    )}
                  </div>
                </div>
              ))}
            </div>

            {data?.nonCausalTimeNotice && (
              <p className="mt-4 border-t border-[var(--loom-border)] pt-3 text-[11px] text-[var(--loom-text-muted)]">
                {data.nonCausalTimeNotice}
              </p>
            )}
          </PanelCard>
        </div>
      )}

      <ModalDialog
        open={Boolean(envDiffModal)}
        title={`工作区环境差异检测 · ${envDiffModal?.workspaceId ?? ""}`}
        subtitle="基于本机锁文件指纹与声明式重建计划，绝不跨设备搬运二进制。"
        onClose={() => setEnvDiffModal(null)}
        maxWidthClass="max-w-3xl"
      >
        {envDiffModal && (
          <div className="space-y-4 text-xs">
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
              <div className="loom-surface-subtle rounded-xl p-3">
                <div className="text-[11px] text-[var(--loom-text-muted)]">同步模式</div>
                <div className="mt-1 font-mono font-semibold">{envDiffModal.syncMode}</div>
              </div>
              <div className="loom-surface-subtle rounded-xl p-3">
                <div className="text-[11px] text-[var(--loom-text-muted)]">本机平台</div>
                <div className="mt-1 font-mono font-semibold">
                  {envDiffModal.localFingerprint.os} / {envDiffModal.localFingerprint.arch}
                </div>
              </div>
              <div className="loom-surface-subtle rounded-xl p-3">
                <div className="text-[11px] text-[var(--loom-text-muted)]">组合指纹</div>
                <div className="mt-1 font-mono font-semibold">
                  {shortDigest(envDiffModal.localFingerprint.combinedDigest)}
                </div>
              </div>
            </div>

            <div>
              <div className="mb-2 font-semibold">已识别的锁文件 ({envDiffModal.localFingerprint.lockfiles.length})</div>
              {envDiffModal.localFingerprint.lockfiles.length === 0 ? (
                <div className="rounded-xl border border-dashed border-[var(--loom-border)] p-4 text-center text-[var(--loom-text-muted)]">
                  当前工作区未检测到受支持的锁文件（如 Cargo.lock / pnpm-lock.yaml / uv.lock）。
                </div>
              ) : (
                <div className="space-y-1.5">
                  {envDiffModal.localFingerprint.lockfiles.map((lf) => (
                    <div
                      key={`${lf.ecosystem}-${lf.relativePath}`}
                      className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2"
                    >
                      <div className="flex items-center gap-2">
                        <ToneBadge tone="accent" className="font-mono text-[10px]">
                          {lf.ecosystem}
                        </ToneBadge>
                        <span className="font-mono font-medium">{lf.relativePath}</span>
                      </div>
                      <div className="font-mono text-[11px] text-[var(--loom-text-muted)]">
                        {shortDigest(lf.digest)} · {formatBytes(lf.bytes)}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>

            <div>
              <div className="mb-2 flex items-center justify-between">
                <span className="font-semibold">建议本机准备命令</span>
                <ToneBadge tone={envDiffModal.plan.state === "verified" ? "success" : "info"}>
                  状态：{envDiffModal.plan.state}
                </ToneBadge>
              </div>
              {envDiffModal.plan.steps.length === 0 ? (
                <div className="rounded-xl bg-[var(--loom-surface-subtle)] p-3 text-[var(--loom-text-muted)]">
                  无需额外环境重建步骤。
                </div>
              ) : (
                <div className="space-y-2">
                  {envDiffModal.plan.steps.map((step, idx) => (
                    <div
                      key={`${step.ecosystem}-${idx}`}
                      className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2"
                    >
                      <div>
                        <span className="font-semibold">{step.ecosystem}</span>
                        <div className="mt-0.5 font-mono text-[11px] text-[var(--loom-text-secondary)]">
                          {step.commandPreview}
                        </div>
                      </div>
                      <div className="flex items-center gap-1.5">
                        <ToneBadge tone={step.required ? "warn" : "neutral"}>
                          {step.required ? "建议执行" : "可选"}
                        </ToneBadge>
                        {step.requiresNetwork && <ToneBadge tone="info">需联网</ToneBadge>}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}
      </ModalDialog>
    </div>
  );
}
