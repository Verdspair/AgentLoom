import {
  ChevronDown,
  ChevronRight,
  Lock,
  RotateCcw,
  Save,
  Trash2
} from "lucide-react";
import { useEffect, useState } from "react";
import { DiskUsageChart } from "../components/DiskUsageChart";
import {
  ActionButton,
  EmptyState,
  ModalDialog,
  SegmentedControl,
  StatusDot,
  ToggleSwitch
} from "../components/StatusPrimitives";
import { YamlMergeViewer } from "../components/YamlCodeEditor";
import {
  useConflictsQuery,
  useExecuteCleanupMutation,
  useResolveConflictMutation,
  useRestoreSnapshotMutation,
  useSettingsQuery,
  useUpdateRollbackRetentionMutation,
  useUpdateSettingsMutation
} from "../hooks/useLoomApi";
import { formatBytes, formatMegabytes, formatRelativeIso } from "../lib/format";
import {
  useConsoleStore,
  type SettingsTab,
  type StorageSubTab
} from "../store/consoleStore";
import type {
  ConfigLayer,
  EventBusTriggerRule,
  NotificationTierPolicy,
  OptionalRefinerSettings
} from "../types/loom";

const LAYER_TEXT: Record<ConfigLayer, string> = {
  default: "默认",
  global: "全局",
  device: "设备",
  adapter: "Agent",
  workspace: "项目"
};

export function SettingsModule() {
  const pushToast = useConsoleStore((s) => s.pushToast);
  const themePreference = useConsoleStore((s) => s.themePreference);
  const setThemePreference = useConsoleStore((s) => s.setThemePreference);
  const initialTab = useConsoleStore((s) => s.settingsInitialTab);
  const initialStorageSub = useConsoleStore((s) => s.storageInitialSubTab);

  const [activeTab, setActiveTab] = useState<SettingsTab>(initialTab);
  const [storageSubTab, setStorageSubTab] = useState<StorageSubTab>(initialStorageSub);
  const [provenanceOpen, setProvenanceOpen] = useState(false);

  const [ancestorExpanded, setAncestorExpanded] = useState(false);
  const [diffViewMode, setDiffViewMode] = useState<"turns" | "file" | "config">("turns");
  const [selectedCleanupIds, setSelectedCleanupIds] = useState<string[]>(["clean_01"]);
  const [archiveToUhl, setArchiveToUhl] = useState(true);
  const [cleanupConfirmOpen, setCleanupConfirmOpen] = useState(false);
  const [retentionInput, setRetentionInput] = useState<number | null>(null);

  const { data: settings } = useSettingsQuery();
  const { data: conflictsData } = useConflictsQuery();

  const updateSettingsMutation = useUpdateSettingsMutation();
  const resolveConflictMutation = useResolveConflictMutation();
  const restoreSnapshotMutation = useRestoreSnapshotMutation();
  const updateRetentionMutation = useUpdateRollbackRetentionMutation();
  const executeCleanupMutation = useExecuteCleanupMutation();

  const [refiner, setRefiner] = useState<OptionalRefinerSettings | null>(null);

  useEffect(() => {
    setActiveTab(initialTab);
  }, [initialTab]);

  useEffect(() => {
    setStorageSubTab(initialStorageSub);
  }, [initialStorageSub]);

  useEffect(() => {
    if (settings) {
      setRefiner(settings.refiner);
    }
  }, [settings]);

  const effectiveRefiner = refiner ?? settings?.refiner;
  const conflicts = conflictsData?.conflicts ?? [];
  const openConflictCount = conflicts.filter((c) => c.status === "open").length;
  const snapshots = conflictsData?.snapshots ?? [];
  const retention = conflictsData?.rollbackRetention ?? {
    keepLatestSnapshots: 10,
    minAllowed: 1,
    maxAllowed: 100
  };
  const effectiveRetention = retentionInput ?? retention.keepLatestSnapshots;
  const diskUsage = conflictsData?.diskUsageByDevice ?? [];
  const candidates = conflictsData?.cleanupCandidates ?? [];

  const selectedCandidates = candidates.filter(
    (item) => selectedCleanupIds.includes(item.id) && !item.soleUnsyncedCopy
  );
  const selectedTotalMB = selectedCandidates.reduce((acc, item) => acc + item.sizeMB, 0);

  const handleAppearancePatch = async (
    patch: Partial<NonNullable<typeof settings>["appearance"]>
  ) => {
    if (!settings) {
      return;
    }
    if (patch.theme) {
      setThemePreference(patch.theme);
    }
    await updateSettingsMutation.mutateAsync({
      appearance: { ...settings.appearance, ...patch }
    });
    pushToast({ tone: "success", title: "设置已保存" });
  };

  const handleNotificationPatch = async (patch: Partial<NotificationTierPolicy>) => {
    if (!settings) {
      return;
    }
    await updateSettingsMutation.mutateAsync({
      notificationTiers: { ...settings.notificationTiers, ...patch }
    });
    pushToast({ tone: "success", title: "通知设置已保存" });
  };

  const handleToggleTrigger = async (rule: EventBusTriggerRule, enabled: boolean) => {
    if (!settings) {
      return;
    }
    const nextTriggers = settings.triggers.map((item) =>
      item.id === rule.id ? { ...item, enabled } : item
    );
    await updateSettingsMutation.mutateAsync({ triggers: nextTriggers });
    pushToast({ tone: "success", title: "设置已保存" });
  };

  const handleToggleRefinerEnabled = async (enabled: boolean) => {
    if (!effectiveRefiner) {
      return;
    }
    const next = { ...effectiveRefiner, enabled };
    setRefiner(next);
    await updateSettingsMutation.mutateAsync({ refiner: next });
    pushToast({
      tone: "success",
      title: enabled ? "已开启摘要模型" : "已关闭摘要模型"
    });
  };

  const handleSaveRefiner = async () => {
    if (!effectiveRefiner) {
      return;
    }
    await updateSettingsMutation.mutateAsync({ refiner: effectiveRefiner });
    pushToast({ tone: "success", title: "模型配置已保存" });
  };

  const handleResolveConflict = async (
    conflictId: string,
    strategy: "keep_both" | "select_baseline_a" | "select_baseline_b" | "generate_fused_uhl"
  ) => {
    await resolveConflictMutation.mutateAsync({ conflictId, strategy });
    pushToast({ tone: "success", title: "分叉已处理" });
  };

  const handleRestoreSnapshot = async (snapshotId: string) => {
    await restoreSnapshotMutation.mutateAsync(snapshotId);
    pushToast({ tone: "success", title: "已恢复快照" });
  };

  const handleSaveRetention = async (nextCount: number) => {
    const clamped = Math.max(retention.minAllowed, Math.min(retention.maxAllowed, nextCount));
    setRetentionInput(clamped);
    await updateRetentionMutation.mutateAsync(clamped);
    setRetentionInput(null);
    pushToast({ tone: "success", title: `已设为保留最近 ${clamped} 份快照` });
  };

  const handleExecuteCleanup = async () => {
    const res = await executeCleanupMutation.mutateAsync({
      candidateIds: selectedCandidates.map((item) => item.id),
      archiveToUhl
    });
    setCleanupConfirmOpen(false);
    setSelectedCleanupIds([]);
    pushToast({
      tone: "success",
      title: `已释放 ${formatMegabytes(res.freedMB)}`
    });
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-5 py-2 lg:px-6">
        <div className="flex items-center gap-4">
          <h1 className="text-[18px] font-semibold tracking-tight">设置</h1>
          <SegmentedControl
            size="sm"
            value={activeTab}
            onChange={setActiveTab}
            options={[
              { value: "general", label: "常规" },
              { value: "storage", label: "快照与清理", count: openConflictCount },
              { value: "model", label: "摘要模型" },
              { value: "advanced", label: "高级" }
            ]}
          />
        </div>
      </div>

      <div className="loom-scrollbar flex-1 overflow-y-auto">
        {activeTab === "general" && settings && (
          <div className="mx-auto w-full max-w-2xl space-y-6 px-5 py-7 lg:px-6">
            <section className="space-y-2.5">
              <h2 className="text-xs font-medium text-[var(--loom-text-muted)]">外观与窗口</h2>
              <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                  <span className="text-[13.5px] text-[var(--loom-text)]">外观主题</span>
                  <SegmentedControl
                    size="sm"
                    value={themePreference}
                    onChange={(theme) => void handleAppearancePatch({ theme })}
                    options={[
                      { value: "light", label: "浅色" },
                      { value: "dark", label: "深色" },
                      { value: "system", label: "跟随系统" }
                    ]}
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                  <span className="text-[13.5px] text-[var(--loom-text)]">关闭主窗口时</span>
                  <select
                    aria-label="关闭主窗口行为"
                    value={settings.appearance.closeWindowBehavior}
                    onChange={(e) =>
                      void handleAppearancePatch({
                        closeWindowBehavior: e.target.value as
                          | "destroy_webview_keep_tray"
                          | "minimize_to_tray"
                      })
                    }
                    className="h-8 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                  >
                    <option value="destroy_webview_keep_tray">关闭界面仅留托盘</option>
                    <option value="minimize_to_tray">最小化到托盘</option>
                  </select>
                </div>

                <div className="flex items-center justify-between gap-3 px-4 py-3.5">
                  <span className="text-[13.5px] text-[var(--loom-text)]">
                    Linux 使用系统浏览器打开
                  </span>
                  <ToggleSwitch
                    ariaLabel="Linux 使用系统浏览器打开"
                    checked={settings.appearance.linuxBrowserFallback}
                    onChange={(checked) =>
                      void handleAppearancePatch({ linuxBrowserFallback: checked })
                    }
                  />
                </div>
              </div>
            </section>

            <section className="space-y-2.5">
              <h2 className="text-xs font-medium text-[var(--loom-text-muted)]">通知与自动刷新</h2>
              <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                  <span className="text-[13.5px] text-[var(--loom-text)]">常规同步</span>
                  <select
                    aria-label="常规同步通知"
                    value={settings.notificationTiers.routineSyncAndQueue}
                    onChange={(e) =>
                      void handleNotificationPatch({
                        routineSyncAndQueue: e.target.value as "silent_log" | "tray_badge"
                      })
                    }
                    className="h-8 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                  >
                    <option value="silent_log">静默</option>
                    <option value="tray_badge">托盘提示</option>
                  </select>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                  <span className="text-[13.5px] text-[var(--loom-text)]">分叉与异常</span>
                  <select
                    aria-label="分叉与异常提醒"
                    value={settings.notificationTiers.forkAndValidation}
                    onChange={(e) =>
                      void handleNotificationPatch({
                        forkAndValidation: e.target.value as "tray_badge" | "system_alert"
                      })
                    }
                    className="h-8 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                  >
                    <option value="tray_badge">托盘提示</option>
                    <option value="system_alert">系统通知</option>
                  </select>
                </div>

                {settings.triggers.map((rule) => (
                  <div
                    key={rule.id}
                    className="flex items-center justify-between gap-3 px-4 py-3.5"
                  >
                    <span className="text-[13.5px] text-[var(--loom-text)]">
                      {rule.description}
                    </span>
                    <ToggleSwitch
                      ariaLabel={rule.description}
                      checked={rule.enabled}
                      onChange={(checked) => void handleToggleTrigger(rule, checked)}
                    />
                  </div>
                ))}
              </div>
            </section>
          </div>
        )}

        {activeTab === "storage" && (
          <div className="mx-auto w-full max-w-4xl space-y-6 px-5 py-6 lg:px-6">
            <div className="flex items-center justify-between border-b border-[var(--loom-border)] pb-3">
              <div className="flex items-center gap-5">
                {[
                  { id: "conflicts" as const, label: "冲突处理", count: openConflictCount },
                  { id: "snapshots" as const, label: "历史快照", count: snapshots.length },
                  { id: "cleanup" as const, label: "空间清理" }
                ].map((item) => {
                  const active = storageSubTab === item.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      onClick={() => setStorageSubTab(item.id)}
                      className={`relative cursor-pointer pb-1 text-[13.5px] font-medium transition-colors ${
                        active
                          ? "text-[var(--loom-text)]"
                          : "text-[var(--loom-text-muted)] hover:text-[var(--loom-text-secondary)]"
                      }`}
                    >
                      <span>{item.label}</span>
                      {item.count !== undefined && item.count > 0 && (
                        <span className="ml-1.5 text-xs text-[var(--loom-text-muted)]">
                          {item.count}
                        </span>
                      )}
                      {active && (
                        <span className="absolute right-0 -bottom-[13px] left-0 h-0.5 bg-[var(--loom-text)]" />
                      )}
                    </button>
                  );
                })}
              </div>
            </div>

            {storageSubTab === "conflicts" && (
              <div className="space-y-5">
                {conflicts.length === 0 ? (
                  <EmptyState message="当前没有待处理的分叉冲突" />
                ) : (
                  conflicts.map((conflict) => (
                    <section
                      key={conflict.id}
                      className="space-y-4 rounded-xl border border-[var(--loom-border)] p-5"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-3">
                        <div className="flex flex-wrap items-center gap-2.5">
                          <StatusDot
                            tone={conflict.status === "open" ? "warn" : "success"}
                            label={conflict.status === "open" ? "有分叉" : "已处理"}
                          />
                          <span className="text-[15px] font-semibold text-[var(--loom-text)]">
                            {conflict.workspaceName}
                          </span>
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {conflict.agentLabel} · {conflict.branch}
                          </span>
                        </div>

                        <SegmentedControl
                          size="sm"
                          value={diffViewMode}
                          onChange={setDiffViewMode}
                          options={[
                            { value: "turns", label: "对话" },
                            ...(conflict.fileDiff ? [{ value: "file" as const, label: "文件" }] : []),
                            ...(conflict.configConflict
                              ? [{ value: "config" as const, label: "配置" }]
                              : [])
                          ]}
                        />
                      </div>

                      <button
                        type="button"
                        onClick={() => setAncestorExpanded(!ancestorExpanded)}
                        className="flex w-full cursor-pointer items-center justify-between rounded-lg bg-[var(--loom-surface-subtle)] px-3.5 py-2.5 text-left text-xs text-[var(--loom-text-secondary)]"
                      >
                        <span>
                          分叉起点：第 {conflict.commonAncestor.turnNumber} 轮 ·{" "}
                          {conflict.commonAncestor.summary}
                        </span>
                        {ancestorExpanded ? (
                          <ChevronDown className="h-4 w-4 text-[var(--loom-text-muted)]" />
                        ) : (
                          <ChevronRight className="h-4 w-4 text-[var(--loom-text-muted)]" />
                        )}
                      </button>

                      {ancestorExpanded && (
                        <div className="px-1 font-mono text-xs text-[var(--loom-text-muted)]">
                          基线：{conflict.commonAncestor.checkpointRef}
                        </div>
                      )}

                      {diffViewMode === "turns" && (
                        <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
                          {[conflict.branchA, conflict.branchB].map((branch, idx) => (
                            <div
                              key={branch.deviceId}
                              className="space-y-3 rounded-xl border border-[var(--loom-border)] p-4"
                            >
                              <div className="text-[13.5px] font-medium text-[var(--loom-text)]">
                                {idx === 0 ? "分支 A" : "分支 B"} · {branch.label}
                              </div>
                              <div className="space-y-3">
                                {branch.turns.map((turn) => (
                                  <div
                                    key={turn.turnId}
                                    className="space-y-1 rounded-lg bg-[var(--loom-surface-subtle)] p-3 text-xs"
                                  >
                                    <div className="flex items-center justify-between text-[var(--loom-text-muted)]">
                                      <span>第 {turn.turnNumber} 轮</span>
                                      <span>{formatRelativeIso(turn.observedAt)}</span>
                                    </div>
                                    <p className="text-[13px] text-[var(--loom-text)]">
                                      {turn.promptSummary}
                                    </p>
                                    <div className="font-mono text-xs text-[var(--loom-text-muted)]">
                                      {turn.artifactDelta}
                                    </div>
                                  </div>
                                ))}
                              </div>
                            </div>
                          ))}
                        </div>
                      )}

                      {diffViewMode === "file" && conflict.fileDiff && (
                        <div className="space-y-2">
                          <div className="font-mono text-xs text-[var(--loom-text-muted)]">
                            {conflict.fileDiff.pathRef}
                          </div>
                          <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
                            <pre className="overflow-auto rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 font-mono text-xs">
                              {conflict.fileDiff.leftCode}
                            </pre>
                            <pre className="overflow-auto rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 font-mono text-xs">
                              {conflict.fileDiff.rightCode}
                            </pre>
                          </div>
                        </div>
                      )}

                      {diffViewMode === "config" && conflict.configConflict && (
                        <YamlMergeViewer
                          leftDoc={conflict.configConflict.leftYaml}
                          rightDoc={conflict.configConflict.rightYaml}
                          heightClass="h-60"
                        />
                      )}

                      <div className="flex flex-wrap items-center justify-end gap-2 border-t border-[var(--loom-border)] pt-4">
                        <ActionButton
                          size="sm"
                          variant="ghost"
                          disabled={resolveConflictMutation.isPending}
                          onClick={() => void handleResolveConflict(conflict.id, "keep_both")}
                        >
                          <span>保留两者</span>
                        </ActionButton>
                        <ActionButton
                          size="sm"
                          variant="secondary"
                          disabled={resolveConflictMutation.isPending}
                          onClick={() =>
                            void handleResolveConflict(conflict.id, "select_baseline_a")
                          }
                        >
                          <span>使用分支 A</span>
                        </ActionButton>
                        <ActionButton
                          size="sm"
                          variant="secondary"
                          disabled={resolveConflictMutation.isPending}
                          onClick={() =>
                            void handleResolveConflict(conflict.id, "select_baseline_b")
                          }
                        >
                          <span>使用分支 B</span>
                        </ActionButton>
                        <ActionButton
                          size="sm"
                          variant="primary"
                          disabled={resolveConflictMutation.isPending}
                          onClick={() =>
                            void handleResolveConflict(conflict.id, "generate_fused_uhl")
                          }
                        >
                          <span>合并接力内容</span>
                        </ActionButton>
                      </div>
                    </section>
                  ))
                )}
              </div>
            )}

            {storageSubTab === "snapshots" && (
              <div className="space-y-5">
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[var(--loom-border)] px-4 py-3 text-[13.5px]">
                  <div className="flex items-center gap-2.5 text-[var(--loom-text)]">
                    <span>保留最近</span>
                    <input
                      type="number"
                      aria-label="保留快照份数"
                      min={retention.minAllowed}
                      max={retention.maxAllowed}
                      value={effectiveRetention}
                      onChange={(e) => {
                        const val = Number(e.target.value);
                        if (Number.isFinite(val) && val >= 1) {
                          void handleSaveRetention(val);
                        }
                      }}
                      className="h-8 w-16 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2 text-center font-mono text-[13px]"
                    />
                    <span>份快照</span>
                  </div>
                </div>

                {snapshots.length === 0 ? (
                  <EmptyState message="还没有历史快照" />
                ) : (
                  <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                    {snapshots.map((snap) => (
                      <div
                        key={snap.snapshotId}
                        className="flex flex-wrap items-center justify-between gap-4 px-4 py-3.5"
                      >
                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-2 text-[13.5px] font-medium text-[var(--loom-text)]">
                            <span>{snap.workspaceName}</span>
                            <span className="text-[var(--loom-text-muted)]">·</span>
                            <span className="font-normal text-[var(--loom-text-secondary)]">
                              {snap.triggerReason}
                            </span>
                          </div>
                          <div className="mt-1 flex flex-wrap items-center gap-2 text-xs text-[var(--loom-text-muted)]">
                            <span className="font-mono">{snap.snapshotId}</span>
                            <span>·</span>
                            <span>{snap.agentLabel}</span>
                            <span>·</span>
                            <span>{formatBytes(snap.sizeBytes)}</span>
                            <span>·</span>
                            <span>{formatRelativeIso(snap.createdAt)}</span>
                          </div>
                        </div>

                        <ActionButton
                          size="sm"
                          variant="secondary"
                          disabled={!snap.restorable || restoreSnapshotMutation.isPending}
                          onClick={() => void handleRestoreSnapshot(snap.snapshotId)}
                        >
                          <RotateCcw className="h-3.5 w-3.5" />
                          <span>恢复</span>
                        </ActionButton>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}

            {storageSubTab === "cleanup" && (
              <div className="space-y-6">
                <div className="rounded-xl border border-[var(--loom-border)] p-5">
                  <div className="mb-3 text-xs font-medium text-[var(--loom-text-muted)]">
                    各设备空间占用
                  </div>
                  <DiskUsageChart data={diskUsage} />
                </div>

                <div className="space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <label className="flex cursor-pointer items-center gap-2 text-[13px] text-[var(--loom-text-secondary)]">
                      <input
                        type="checkbox"
                        checked={archiveToUhl}
                        onChange={(e) => setArchiveToUhl(e.target.checked)}
                        className="accent-[var(--loom-accent)]"
                      />
                      <span>清理前保留精简摘要</span>
                    </label>

                    <ActionButton
                      size="sm"
                      variant="primary"
                      disabled={selectedCandidates.length === 0}
                      onClick={() => setCleanupConfirmOpen(true)}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                      <span>
                        清理选中项
                        {selectedCandidates.length > 0
                          ? ` (${formatMegabytes(selectedTotalMB)})`
                          : ""}
                      </span>
                    </ActionButton>
                  </div>

                  {candidates.length === 0 ? (
                    <EmptyState message="当前没有可清理的数据" />
                  ) : (
                    <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                      {candidates.map((item) => {
                        const checked =
                          selectedCleanupIds.includes(item.id) && !item.soleUnsyncedCopy;
                        return (
                          <label
                            key={item.id}
                            className={`flex flex-wrap items-center justify-between gap-4 px-4 py-3.5 ${
                              item.soleUnsyncedCopy ? "opacity-65" : "cursor-pointer"
                            }`}
                          >
                            <div className="flex items-start gap-3">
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
                                  className="mt-1 accent-[var(--loom-accent)]"
                                />
                              )}
                              <div>
                                <div className="text-[13.5px] font-medium text-[var(--loom-text)]">
                                  {item.title}
                                </div>
                                <div className="mt-0.5 text-xs text-[var(--loom-text-muted)]">
                                  {item.workspaceName} · {item.deviceName} · {item.inactiveDays}{" "}
                                  天未活跃
                                  {item.soleUnsyncedCopy ? " · 未同步，已保护" : ""}
                                </div>
                              </div>
                            </div>

                            <span className="font-mono text-[13px] font-medium text-[var(--loom-text)]">
                              {formatMegabytes(item.sizeMB)}
                            </span>
                          </label>
                        );
                      })}
                    </div>
                  )}
                </div>
              </div>
            )}
          </div>
        )}

        {activeTab === "model" && effectiveRefiner && (
          <div className="mx-auto w-full max-w-2xl space-y-5 px-5 py-7 lg:px-6">
            <div className="rounded-xl border border-[var(--loom-border)]">
              <div className="flex items-center justify-between gap-4 px-5 py-4">
                <div>
                  <div className="text-[14px] font-medium text-[var(--loom-text)]">
                    启用摘要模型
                  </div>
                  <div className="mt-0.5 text-xs text-[var(--loom-text-muted)]">
                    关闭时直接使用本地摘要，开启后可在会话详情中提炼内容
                  </div>
                </div>
                <ToggleSwitch
                  ariaLabel="启用摘要模型"
                  checked={effectiveRefiner.enabled}
                  onChange={(enabled) => void handleToggleRefinerEnabled(enabled)}
                />
              </div>

              {effectiveRefiner.enabled && (
                <div className="space-y-4 border-t border-[var(--loom-border)] px-5 py-5">
                  <label className="block space-y-1.5">
                    <span className="text-xs text-[var(--loom-text-muted)]">Base URL</span>
                    <input
                      value={effectiveRefiner.baseUrl}
                      onChange={(e) =>
                        setRefiner({ ...effectiveRefiner, baseUrl: e.target.value })
                      }
                      placeholder="http://127.0.0.1:11434/v1"
                      className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                    />
                  </label>

                  <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                    <label className="block space-y-1.5">
                      <span className="text-xs text-[var(--loom-text-muted)]">模型名称</span>
                      <input
                        value={effectiveRefiner.model}
                        onChange={(e) =>
                          setRefiner({ ...effectiveRefiner, model: e.target.value })
                        }
                        placeholder="local-summary-8b"
                        className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                      />
                    </label>

                    <label className="block space-y-1.5">
                      <span className="text-xs text-[var(--loom-text-muted)]">名称备注</span>
                      <input
                        value={effectiveRefiner.destinationAlias}
                        onChange={(e) =>
                          setRefiner({ ...effectiveRefiner, destinationAlias: e.target.value })
                        }
                        placeholder="local-ollama"
                        className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                      />
                    </label>
                  </div>

                  <div className="flex justify-end pt-1">
                    <ActionButton
                      variant="primary"
                      disabled={updateSettingsMutation.isPending}
                      onClick={() => void handleSaveRefiner()}
                    >
                      <Save className="h-3.5 w-3.5" />
                      <span>保存</span>
                    </ActionButton>
                  </div>
                </div>
              )}
            </div>
          </div>
        )}

        {activeTab === "advanced" && settings && (
          <div className="mx-auto w-full max-w-3xl space-y-5 px-5 py-7 lg:px-6">
            <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)] text-[13.5px]">
              <div className="flex items-center justify-between px-4 py-3.5">
                <span className="text-[var(--loom-text-secondary)]">后台服务内存</span>
                <span className="font-mono text-[13px]">
                  {settings.resources.coreDaemonMiB.toFixed(1)} MB ·{" "}
                  {settings.resources.coreDaemonCpuPct.toFixed(1)}% CPU
                </span>
              </div>
              <div className="flex items-center justify-between px-4 py-3.5">
                <span className="text-[var(--loom-text-secondary)]">当前设备标识</span>
                <span className="font-mono text-xs text-[var(--loom-text-muted)]">
                  {settings.inspectContext.deviceId}
                </span>
              </div>
            </div>

            <div className="overflow-hidden rounded-xl border border-[var(--loom-border)]">
              <button
                type="button"
                onClick={() => setProvenanceOpen(!provenanceOpen)}
                className="flex w-full cursor-pointer items-center justify-between px-4 py-3.5 text-left text-[13.5px] font-medium text-[var(--loom-text)] hover:bg-[var(--loom-surface-subtle)]"
              >
                <span>查看配置来源（四级继承）</span>
                {provenanceOpen ? (
                  <ChevronDown className="h-4 w-4 text-[var(--loom-text-muted)]" />
                ) : (
                  <ChevronRight className="h-4 w-4 text-[var(--loom-text-muted)]" />
                )}
              </button>

              {provenanceOpen && (
                <div className="overflow-x-auto border-t border-[var(--loom-border)]">
                  <table className="w-full text-left text-xs">
                    <thead>
                      <tr className="border-b border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 text-[var(--loom-text-muted)]">
                        <th className="px-4 py-2.5 font-medium">配置项</th>
                        <th className="px-4 py-2.5 font-medium">生效值</th>
                        <th className="px-4 py-2.5 font-medium">来源</th>
                        <th className="px-4 py-2.5 font-medium">说明</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-[var(--loom-border)]">
                      {settings.provenance.map((entry) => (
                        <tr key={entry.pointer}>
                          <td className="px-4 py-2.5 font-mono text-[var(--loom-text)]">
                            {entry.pointer}
                          </td>
                          <td className="px-4 py-2.5 font-mono font-medium text-[var(--loom-text)]">
                            {String(entry.effective)}
                          </td>
                          <td className="px-4 py-2.5 text-[var(--loom-text-secondary)]">
                            {LAYER_TEXT[entry.winner]}
                          </td>
                          <td className="px-4 py-2.5 text-[var(--loom-text-muted)]">
                            {entry.description ?? "--"}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          </div>
        )}
      </div>

      <ModalDialog
        open={cleanupConfirmOpen}
        title="确认清理"
        onClose={() => setCleanupConfirmOpen(false)}
        maxWidthClass="max-w-md"
      >
        <div className="space-y-4 text-[13.5px]">
          <div className="divide-y divide-[var(--loom-border)] rounded-lg border border-[var(--loom-border)] text-xs">
            {selectedCandidates.map((item) => (
              <div key={item.id} className="flex items-center justify-between px-3 py-2.5">
                <span className="truncate pr-3 text-[var(--loom-text-secondary)]">
                  {item.title}
                </span>
                <span className="shrink-0 font-mono font-medium">
                  {formatMegabytes(item.sizeMB)}
                </span>
              </div>
            ))}
          </div>
          <div className="flex items-center justify-between text-[13px]">
            <span className="text-[var(--loom-text-muted)]">预计释放</span>
            <span className="font-mono font-semibold text-[var(--loom-text)]">
              {formatMegabytes(selectedTotalMB)}
            </span>
          </div>
          <div className="flex justify-end gap-2 pt-1">
            <ActionButton variant="ghost" onClick={() => setCleanupConfirmOpen(false)}>
              <span>取消</span>
            </ActionButton>
            <ActionButton
              variant="danger"
              disabled={executeCleanupMutation.isPending}
              onClick={() => void handleExecuteCleanup()}
            >
              <span>确认清理</span>
            </ActionButton>
          </div>
        </div>
      </ModalDialog>
    </div>
  );
}
