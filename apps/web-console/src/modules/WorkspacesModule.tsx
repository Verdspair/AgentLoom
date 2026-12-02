import {
  AlertCircle,
  BookMarked,
  CalendarClock,
  Check,
  FolderGit2,
  PackageCheck,
  Play,
  Save,
  TerminalSquare
} from "lucide-react";
import { useState } from "react";
import { ActionButton, PanelCard, ToneBadge } from "../components/StatusPrimitives";
import {
  usePrepareWorkspaceEnvMutation,
  useUpdateWorkspaceMappingMutation,
  useWorkspacesQuery
} from "../hooks/useLoomApi";
import { shortDigest } from "../lib/format";
import { useConsoleStore } from "../store/consoleStore";

type WorkspaceTab = "mappings" | "assets" | "env" | "timeline";

export function WorkspacesModule() {
  const pushToast = useConsoleStore((s) => s.pushToast);
  const [activeTab, setActiveTab] = useState<WorkspaceTab>("mappings");
  const [editingKey, setEditingKey] = useState<string | null>(null);
  const [editingValue, setEditingValue] = useState("");
  const [envLogs, setEnvLogs] = useState<Record<string, string[]>>({});
  const [dayFilter, setDayFilter] = useState<"all" | "today" | "yesterday">("all");
  const [workspaceFilter, setWorkspaceFilter] = useState<string>("all");

  const { data } = useWorkspacesQuery();
  const updateMappingMutation = useUpdateWorkspaceMappingMutation();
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
      detail: "物理根路径仅留存在本机配置，不会写入 UHL 或跨设备明文事件流。"
    });
  };

  const handlePreheatEnv = async (workspaceId: string, envId: string, toolchain: string) => {
    const res = await prepareEnvMutation.mutateAsync({ workspaceId, envId });
    setEnvLogs((prev) => ({ ...prev, [`${workspaceId}:${envId}`]: res.logs }));
    pushToast({
      tone: "success",
      title: `${toolchain} 声明式本地预热完成`,
      detail: `工作区 ${workspaceId} 环境指纹已重新对齐。`
    });
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight sm:text-xl">项目、全局资产与环境中心</h1>
          <p className="text-xs text-[var(--loom-text-muted)]">
            跨 OS PathRef 路径映射、全局 Skills/Rules/Prompt 同步库、声明式环境本地重建与纯本地工作日报。
          </p>
        </div>

        <div className="flex flex-wrap gap-1.5 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-1">
          {[
            { id: "mappings" as const, label: "工作区路径映射", icon: <FolderGit2 className="h-3.5 w-3.5" /> },
            { id: "assets" as const, label: "全局 Skills/Rules/Prompt", icon: <BookMarked className="h-3.5 w-3.5" /> },
            { id: "env" as const, label: "声明式运行环境", icon: <PackageCheck className="h-3.5 w-3.5" /> },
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

      {activeTab === "mappings" && (
        <div className="space-y-4">
          {workspaces.map((ws) => (
            <PanelCard
              key={ws.id}
              title={`工作区：${ws.name}`}
              subtitle={`逻辑根 rootId: ${ws.rootId} · 默认分支: ${ws.defaultBranch} · 物理路径仅本机解释，不写入跨端明文`}
            >
              <div className="overflow-x-auto">
                <table className="w-full text-left text-xs">
                  <thead>
                    <tr className="border-b border-[var(--loom-border)] text-[var(--loom-text-muted)]">
                      <th className="py-2 pr-3 font-medium">设备</th>
                      <th className="py-2 pr-3 font-medium">平台</th>
                      <th className="py-2 pr-3 font-medium">本机规范根路径（虚构示例）</th>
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
          ))}
        </div>
      )}

      {activeTab === "assets" && (
        <PanelCard
          title="全局 Skills / Rules / Prompt 资产同步库"
          subtitle="复用 WorkspaceAssetBlock 与工作区 RBAC 签名原语；含脚本资产在目标端仅透明受管放置，绝不自动静默执行。"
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
                    条目数：{pack.itemCount} · 当前角色：{pack.rolePermission}
                  </div>
                </div>
                <div className="border-t border-[var(--loom-border)] pt-2.5 text-[11px]">
                  {pack.containsScripts ? (
                    <span className="text-[var(--loom-warn)]">
                      含受管脚本文件：目标端只读落盘，不自动执行。
                    </span>
                  ) : (
                    <span className="text-[var(--loom-success)]">
                      纯声明式文本规则/提示词模板，已过登录态硬过滤。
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
          {workspaces.map((ws) => (
            <PanelCard
              key={ws.id}
              title={`声明式运行环境看板 · ${ws.name}`}
              subtitle="仅比对清单指纹并在人类点击授权后触发本机包管理器重建，绝不跨设备搬运二进制或活体进程。"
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
                              <span>重新校验预热</span>
                            </>
                          ) : (
                            <>
                              <Play className="h-3.5 w-3.5" />
                              <span>授权本机预热</span>
                            </>
                          )}
                        </ActionButton>
                      </div>

                      {logs && logs.length > 0 && (
                        <div className="mt-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-3 font-mono text-[11px]">
                          <div className="mb-1.5 flex items-center gap-1.5 font-sans text-[11px] font-semibold text-[var(--loom-text-muted)]">
                            <TerminalSquare className="h-3.5 w-3.5" />
                            <span>脱敏预热输出日志</span>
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
          ))}
        </div>
      )}

      {activeTab === "timeline" && (
        <div className="space-y-4">
          {(data?.unsyncedGaps.length ?? 0) > 0 && (
            <div className="rounded-2xl border border-[var(--loom-warn)]/35 bg-[var(--loom-warn-soft)] p-3.5 text-xs">
              <div className="flex items-center gap-1.5 font-semibold text-[var(--loom-warn)]">
                <AlertCircle className="h-4 w-4" />
                <span>已识别的未同步或待裁决缺口（诚实标明）</span>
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
    </div>
  );
}
