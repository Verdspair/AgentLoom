import {
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  GitFork,
  HardDrive,
  History,
  Lock,
  RotateCcw,
  Trash2
} from "lucide-react";
import { useState } from "react";
import { DiskUsageChart } from "../components/DiskUsageChart";
import {
  ActionButton,
  ModalDialog,
  PanelCard,
  ToneBadge
} from "../components/StatusPrimitives";
import { YamlMergeViewer } from "../components/YamlCodeEditor";
import {
  useConflictsQuery,
  useExecuteCleanupMutation,
  useResolveConflictMutation,
  useRestoreSnapshotMutation,
  useUpdateRollbackRetentionMutation
} from "../hooks/useLoomApi";
import { formatBytes, formatMegabytes, formatRelativeIso } from "../lib/format";
import { useConsoleStore } from "../store/consoleStore";

type ConflictCenterTab = "forks" | "rollback" | "cleanup";

export function ConflictsModule() {
  const pushToast = useConsoleStore((s) => s.pushToast);

  const [activeTab, setActiveTab] = useState<ConflictCenterTab>("forks");
  const [ancestorExpanded, setAncestorExpanded] = useState(false);
  const [diffViewMode, setDiffViewMode] = useState<"turns" | "file" | "config">("turns");
  const [selectedCleanupIds, setSelectedCleanupIds] = useState<string[]>(["clean_01"]);
  const [archiveToUhl, setArchiveToUhl] = useState(true);
  const [cleanupConfirmOpen, setCleanupConfirmOpen] = useState(false);

  const { data } = useConflictsQuery();
  const resolveMutation = useResolveConflictMutation();
  const restoreMutation = useRestoreSnapshotMutation();
  const retentionMutation = useUpdateRollbackRetentionMutation();
  const cleanupMutation = useExecuteCleanupMutation();

  const conflicts = data?.conflicts ?? [];
  const snapshots = data?.snapshots ?? [];
  const retention = data?.rollbackRetention ?? {
    keepLatestSnapshots: 10,
    minAllowed: 1,
    maxAllowed: 100
  };
  const diskUsage = data?.diskUsageByDevice ?? [];
  const candidates = data?.cleanupCandidates ?? [];

  const [retentionInput, setRetentionInput] = useState<number | null>(null);
  const effectiveRetention = retentionInput ?? retention.keepLatestSnapshots;

  const handleResolve = async (
    conflictId: string,
    strategy: "keep_both" | "select_baseline_a" | "select_baseline_b" | "generate_fused_uhl"
  ) => {
    await resolveMutation.mutateAsync({ conflictId, strategy });
    const labelMap: Record<typeof strategy, string> = {
      keep_both: "已保留两条独立并行分叉",
      select_baseline_a: "已选定分支 A 作为新基线（分支 B 保留只读归档）",
      select_baseline_b: "已选定分支 B 作为新基线（分支 A 保留只读归档）",
      generate_fused_uhl: "已生成融合 UHL 接力包供下一次会话消费"
    };
    pushToast({
      tone: "success",
      title: "分叉裁决已完成",
      detail: `${labelMap[strategy]}，并已自动生成裁决前快照。`
    });
  };

  const handleRestore = async (snapshotId: string) => {
    const res = await restoreMutation.mutateAsync(snapshotId);
    pushToast({
      tone: "success",
      title: `已恢复至快照 ${snapshotId}`,
      detail: `已自动留存防误操作快照 ${res.safetySnapshotId}。`
    });
  };

  const handleSaveRetention = async (nextCount: number) => {
    setRetentionInput(nextCount);
    await retentionMutation.mutateAsync(nextCount);
    setRetentionInput(null);
    pushToast({
      tone: "success",
      title: `本地快照保留份数已更新为最近 ${nextCount} 份`
    });
  };

  const selectedCandidates = candidates.filter(
    (item) => selectedCleanupIds.includes(item.id) && !item.soleUnsyncedCopy
  );
  const selectedTotalMB = selectedCandidates.reduce((acc, item) => acc + item.sizeMB, 0);

  const handleExecuteCleanup = async () => {
    const res = await cleanupMutation.mutateAsync({
      candidateIds: selectedCandidates.map((item) => item.id),
      archiveToUhl
    });
    setCleanupConfirmOpen(false);
    setSelectedCleanupIds([]);
    pushToast({
      tone: "success",
      title: `已释放 ${formatMegabytes(res.freedMB)} 空间`,
      detail:
        res.archivedCount > 0
          ? `其中 ${res.archivedCount} 组已先转为精简 UHL 归档保留。`
          : "已按确认清单清理冗余缓存。"
    });
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight sm:text-xl">冲突、回滚与磁盘清理中心</h1>
          <p className="text-xs text-[var(--loom-text-muted)]">
            双轨语义化会话分叉对比、Rollback Vault 时光机（保留最近 N 份）与跨机磁盘清理。
          </p>
        </div>

        <div className="flex flex-wrap gap-1.5 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-1">
          {[
            {
              id: "forks" as const,
              label: `并发分叉对比 (${conflicts.filter((c) => c.status === "open").length})`,
              icon: <GitFork className="h-3.5 w-3.5" />
            },
            {
              id: "rollback" as const,
              label: `时光机回滚 (${snapshots.length})`,
              icon: <History className="h-3.5 w-3.5" />
            },
            {
              id: "cleanup" as const,
              label: "跨机磁盘与旧会话清理",
              icon: <HardDrive className="h-3.5 w-3.5" />
            }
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

      {activeTab === "forks" && (
        <div className="space-y-4">
          {conflicts.length === 0 ? (
            <PanelCard
              title="当前无离线并发分叉"
              subtitle="局域网设备同步状态一致，无需人工合并。"
            >
              <div className="rounded-2xl border border-dashed border-[var(--loom-border)] p-8 text-center text-xs text-[var(--loom-text-muted)]">
                暂无冲突分叉记录。
              </div>
            </PanelCard>
          ) : (
            conflicts.map((conflict) => (
              <PanelCard
                key={conflict.id}
                title={`${conflict.workspaceName} · ${conflict.agentLabel} (${conflict.branch})`}
                subtitle="离线并发修改已完整保留双分叉，绝不按墙钟时间覆盖；替换侧仍保留只读快照。"
                actions={
                  <div className="flex flex-wrap items-center gap-1.5">
                    <ToneBadge tone={conflict.status === "open" ? "warn" : "success"} dot>
                      {conflict.status === "open"
                        ? "FORKED · 待裁决"
                        : `已处置 (${conflict.resolvedStrategy ?? "done"})`}
                    </ToneBadge>
                    <ActionButton
                      size="sm"
                      variant={diffViewMode === "turns" ? "primary" : "secondary"}
                      onClick={() => setDiffViewMode("turns")}
                    >
                      <span>语义 Turn Diff</span>
                    </ActionButton>
                    {conflict.fileDiff && (
                      <ActionButton
                        size="sm"
                        variant={diffViewMode === "file" ? "primary" : "secondary"}
                        onClick={() => setDiffViewMode("file")}
                      >
                        <span>代码文件 Diff</span>
                      </ActionButton>
                    )}
                    {conflict.configConflict && (
                      <ActionButton
                        size="sm"
                        variant={diffViewMode === "config" ? "primary" : "secondary"}
                        onClick={() => setDiffViewMode("config")}
                      >
                        <span>YAML 配置 Merge</span>
                      </ActionButton>
                    )}
                  </div>
                }
              >
                <div className="mb-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2 text-xs">
                  <button
                    type="button"
                    onClick={() => setAncestorExpanded(!ancestorExpanded)}
                    className="flex w-full cursor-pointer items-center justify-between text-left"
                  >
                    <span>
                      公共因果祖先：<strong>Turn #{conflict.commonAncestor.turnNumber}</strong> ·{" "}
                      {conflict.commonAncestor.summary}
                    </span>
                    {ancestorExpanded ? (
                      <ChevronUp className="h-4 w-4 text-[var(--loom-text-muted)]" />
                    ) : (
                      <ChevronDown className="h-4 w-4 text-[var(--loom-text-muted)]" />
                    )}
                  </button>
                  {ancestorExpanded && (
                    <div className="mt-2 border-t border-[var(--loom-border)] pt-2 font-mono text-[11px] text-[var(--loom-text-muted)]">
                      CheckpointRef: {conflict.commonAncestor.checkpointRef} · 两个离线分支从此因果节点分岔。
                    </div>
                  )}
                </div>

                {diffViewMode === "turns" && (
                  <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
                    {[
                      { key: "A", branch: conflict.branchA, accent: "border-[var(--loom-accent)]/35" },
                      { key: "B", branch: conflict.branchB, accent: "border-[var(--loom-info)]/35" }
                    ].map(({ key, branch, accent }) => (
                      <div
                        key={key}
                        className={`rounded-2xl border ${accent} bg-[var(--loom-surface-subtle)]/55 p-3.5 text-xs`}
                      >
                        <div className="mb-2.5 flex items-center justify-between">
                          <span className="font-semibold">{branch.label}</span>
                          <ToneBadge tone={key === "A" ? "accent" : "info"}>
                            {branch.deviceName}
                          </ToneBadge>
                        </div>
                        <div className="space-y-2.5">
                          {branch.turns.map((turn) => (
                            <div
                              key={turn.turnId}
                              className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-3"
                            >
                              <div className="flex items-center justify-between text-[11px] text-[var(--loom-text-muted)]">
                                <span className="font-mono font-semibold text-[var(--loom-text)]">
                                  Turn #{turn.turnNumber}
                                </span>
                                <span>{formatRelativeIso(turn.observedAt)}</span>
                              </div>
                              <p className="mt-1 font-medium text-[var(--loom-text)]">
                                {turn.promptSummary}
                              </p>
                              <div className="mt-2 flex flex-wrap gap-1">
                                {turn.toolsUsed.map((tool) => (
                                  <span
                                    key={tool}
                                    className="rounded bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--loom-text-secondary)]"
                                  >
                                    {tool}
                                  </span>
                                ))}
                              </div>
                              <div className="mt-1.5 font-mono text-[11px] text-[var(--loom-success)]">
                                产物变更：{turn.artifactDelta}
                              </div>
                            </div>
                          ))}
                        </div>
                      </div>
                    ))}
                  </div>
                )}

                {diffViewMode === "file" && conflict.fileDiff && (
                  <div className="space-y-2 text-xs">
                    <div className="flex items-center justify-between">
                      <span className="font-mono font-semibold">{conflict.fileDiff.pathRef}</span>
                      <ToneBadge tone="info">双轨并排代码对比</ToneBadge>
                    </div>
                    <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
                      <pre className="overflow-auto rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 font-mono text-[11px] leading-relaxed">
                        {conflict.fileDiff.leftCode}
                      </pre>
                      <pre className="overflow-auto rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 font-mono text-[11px] leading-relaxed">
                        {conflict.fileDiff.rightCode}
                      </pre>
                    </div>
                  </div>
                )}

                {diffViewMode === "config" && conflict.configConflict && (
                  <div className="space-y-2 text-xs">
                    <div className="text-[var(--loom-text-muted)]">
                      CodeMirror 6 MergeView 配置差异对比
                    </div>
                    <YamlMergeViewer
                      leftDoc={conflict.configConflict.leftYaml}
                      rightDoc={conflict.configConflict.rightYaml}
                      heightClass="h-60"
                    />
                  </div>
                )}

                <div className="mt-4 flex flex-wrap items-center justify-end gap-2 border-t border-[var(--loom-border)] pt-3">
                  <ActionButton
                    size="sm"
                    variant="secondary"
                    disabled={resolveMutation.isPending}
                    onClick={() => void handleResolve(conflict.id, "keep_both")}
                  >
                    <span>保留双分叉并行</span>
                  </ActionButton>
                  <ActionButton
                    size="sm"
                    variant="secondary"
                    disabled={resolveMutation.isPending}
                    onClick={() => void handleResolve(conflict.id, "select_baseline_a")}
                  >
                    <span>选分支 A 为基线</span>
                  </ActionButton>
                  <ActionButton
                    size="sm"
                    variant="secondary"
                    disabled={resolveMutation.isPending}
                    onClick={() => void handleResolve(conflict.id, "select_baseline_b")}
                  >
                    <span>选分支 B 为基线</span>
                  </ActionButton>
                  <ActionButton
                    size="sm"
                    variant="primary"
                    disabled={resolveMutation.isPending}
                    onClick={() => void handleResolve(conflict.id, "generate_fused_uhl")}
                  >
                    <CheckCircle2 className="h-3.5 w-3.5" />
                    <span>生成融合 UHL 接力包</span>
                  </ActionButton>
                </div>
              </PanelCard>
            ))
          )}
        </div>
      )}

      {activeTab === "rollback" && (
        <PanelCard
          title="Rollback Vault 时光机回滚"
          subtitle="每次自动应用或人工回滚前均自动留存写前快照，可按需调整本地保留最近 N 份。"
          actions={
            <div className="flex flex-wrap items-center gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-1.5 text-xs">
              <span className="text-[var(--loom-text-secondary)]">本地快照保留最近</span>
              <input
                type="range"
                min={retention.minAllowed}
                max={retention.maxAllowed}
                value={effectiveRetention}
                onChange={(e) => setRetentionInput(Number(e.target.value))}
                onMouseUp={() => void handleSaveRetention(effectiveRetention)}
                onTouchEnd={() => void handleSaveRetention(effectiveRetention)}
                className="w-24 accent-[var(--loom-accent)]"
              />
              <input
                type="number"
                aria-label="本地快照保留份数"
                min={retention.minAllowed}
                max={retention.maxAllowed}
                value={effectiveRetention}
                onChange={(e) => {
                  const val = Math.max(
                    retention.minAllowed,
                    Math.min(retention.maxAllowed, Number(e.target.value) || 10)
                  );
                  void handleSaveRetention(val);
                }}
                className="w-14 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2 py-0.5 text-center font-mono text-xs"
              />
              <span className="text-[var(--loom-text-secondary)]">份（默认 10）</span>
            </div>
          }
        >
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead>
                <tr className="border-b border-[var(--loom-border)] text-[var(--loom-text-muted)]">
                  <th className="py-2 pr-3 font-medium">快照 ID</th>
                  <th className="py-2 pr-3 font-medium">触发原因</th>
                  <th className="py-2 pr-3 font-medium">工作区 / Agent</th>
                  <th className="py-2 pr-3 font-medium">序号</th>
                  <th className="py-2 pr-3 font-medium">体积</th>
                  <th className="py-2 pr-3 font-medium">时间</th>
                  <th className="py-2 text-right font-medium">操作</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--loom-border)]">
                {snapshots.map((snap) => (
                  <tr key={snap.snapshotId}>
                    <td className="py-2.5 pr-3 font-mono font-semibold">{snap.snapshotId}</td>
                    <td className="py-2.5 pr-3 text-[var(--loom-text-secondary)]">
                      {snap.triggerReason}
                    </td>
                    <td className="py-2.5 pr-3">
                      <span className="font-mono font-medium">{snap.workspaceName}</span> ·{" "}
                      {snap.agentLabel}
                    </td>
                    <td className="py-2.5 pr-3 font-mono">#{snap.epoch}</td>
                    <td className="py-2.5 pr-3 font-mono">{formatBytes(snap.sizeBytes)}</td>
                    <td className="py-2.5 pr-3 text-[var(--loom-text-muted)]">
                      {formatRelativeIso(snap.createdAt)}
                    </td>
                    <td className="py-2.5 text-right">
                      <ActionButton
                        size="sm"
                        variant="secondary"
                        disabled={!snap.restorable || restoreMutation.isPending}
                        onClick={() => void handleRestore(snap.snapshotId)}
                      >
                        <RotateCcw className="h-3.5 w-3.5" />
                        <span>一键回滚</span>
                      </ActionButton>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </PanelCard>
      )}

      {activeTab === "cleanup" && (
        <div className="space-y-4">
          <PanelCard
            title="跨机磁盘体积分布（源自 catalog.sqlite）"
            subtitle="按设备聚合会话日志、大附件、回滚快照与索引缓存占用。"
          >
            <DiskUsageChart data={diskUsage} />
          </PanelCard>

          <PanelCard
            title="旧会话与冗余缓存按需清理"
            subtitle="对未同步完成或全网仅存唯一本地副本的对象自动标红加锁保护，防止误删唯一成果。"
            actions={
              <div className="flex flex-wrap items-center gap-3">
                <label className="flex cursor-pointer items-center gap-1.5 text-xs text-[var(--loom-text-secondary)]">
                  <input
                    type="checkbox"
                    checked={archiveToUhl}
                    onChange={(e) => setArchiveToUhl(e.target.checked)}
                    className="accent-[var(--loom-accent)]"
                  />
                  <span>清理前先保留精简 UHL 归档</span>
                </label>
                <ActionButton
                  size="sm"
                  variant="danger"
                  disabled={selectedCandidates.length === 0}
                  onClick={() => setCleanupConfirmOpen(true)}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  <span>
                    预览清理 ({selectedCandidates.length} 项 · {formatMegabytes(selectedTotalMB)})
                  </span>
                </ActionButton>
              </div>
            }
          >
            <div className="space-y-2.5">
              {candidates.length === 0 ? (
                <div className="rounded-2xl border border-dashed border-[var(--loom-border)] p-8 text-center text-xs text-[var(--loom-text-muted)]">
                  当前没有可清理的冗余会话或过期缓存。
                </div>
              ) : (
                candidates.map((item) => {
                  const checked = selectedCleanupIds.includes(item.id) && !item.soleUnsyncedCopy;
                  return (
                    <label
                      key={item.id}
                      className={`flex flex-wrap items-center justify-between gap-3 rounded-2xl border p-3.5 text-xs ${
                        item.soleUnsyncedCopy
                          ? "cursor-not-allowed border-[var(--loom-danger)]/35 bg-[var(--loom-danger-soft)]/50"
                          : "cursor-pointer border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55"
                      }`}
                    >
                      <div className="flex items-start gap-2.5">
                        {item.soleUnsyncedCopy ? (
                          <Lock className="mt-0.5 h-4 w-4 shrink-0 text-[var(--loom-danger)]" />
                        ) : (
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={(e) => {
                              if (e.target.checked) {
                                setSelectedCleanupIds([...selectedCleanupIds, item.id]);
                              } else {
                                setSelectedCleanupIds(
                                  selectedCleanupIds.filter((id) => id !== item.id)
                                );
                              }
                            }}
                            className="mt-0.5 accent-[var(--loom-accent)]"
                          />
                        )}
                        <div>
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="font-mono font-semibold">{item.workspaceName}</span>
                            <ToneBadge tone="neutral">{item.deviceName}</ToneBadge>
                            {item.soleUnsyncedCopy && (
                              <ToneBadge tone="danger">唯一未同步副本 · 禁止清理</ToneBadge>
                            )}
                            {item.canArchiveToUhl && !item.soleUnsyncedCopy && (
                              <ToneBadge tone="info">支持转 UHL 归档</ToneBadge>
                            )}
                          </div>
                          <div className="mt-1 text-[var(--loom-text-secondary)]">{item.title}</div>
                        </div>
                      </div>

                      <div className="text-right font-mono">
                        <div className="text-sm font-semibold">{formatMegabytes(item.sizeMB)}</div>
                        <div className="text-[11px] text-[var(--loom-text-muted)]">
                          {item.inactiveDays} 天未活跃
                        </div>
                      </div>
                    </label>
                  );
                })
              )}
            </div>
          </PanelCard>
        </div>
      )}

      <ModalDialog
        open={cleanupConfirmOpen}
        title="确认执行跨机磁盘清理"
        subtitle="清理操作不可撤销；受保护的唯一未同步副本已被自动排除。"
        onClose={() => setCleanupConfirmOpen(false)}
        maxWidthClass="max-w-lg"
      >
        <div className="space-y-3 text-xs">
          <div className="space-y-1.5 rounded-xl bg-[var(--loom-surface-subtle)] p-3">
            {selectedCandidates.map((item) => (
              <div key={item.id} className="flex items-center justify-between">
                <span>
                  {item.workspaceName} · {item.deviceName} · {item.title}
                </span>
                <span className="font-mono font-semibold">{formatMegabytes(item.sizeMB)}</span>
              </div>
            ))}
          </div>
          <div className="flex items-center justify-between font-medium">
            <span>预计释放总空间</span>
            <span className="font-mono text-sm text-[var(--loom-success)]">
              {formatMegabytes(selectedTotalMB)}
            </span>
          </div>
          <div className="text-[11px] text-[var(--loom-text-muted)]">
            {archiveToUhl
              ? "已勾选「先保留精简 UHL 归档」：原始大附件/日志清理后，摘要与任务脉络仍可在目录中查阅。"
              : "未勾选 UHL 归档：将直接移除选中项。"}
          </div>
          <div className="flex justify-end gap-2">
            <ActionButton variant="ghost" onClick={() => setCleanupConfirmOpen(false)}>
              <span>取消</span>
            </ActionButton>
            <ActionButton
              variant="danger"
              disabled={cleanupMutation.isPending}
              onClick={() => void handleExecuteCleanup()}
            >
              <Trash2 className="h-3.5 w-3.5" />
              <span>确认执行清理</span>
            </ActionButton>
          </div>
        </div>
      </ModalDialog>
    </div>
  );
}
