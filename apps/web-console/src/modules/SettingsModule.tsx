import {
  ChevronDown,
  ChevronRight,
  Lock,
  RefreshCw,
  RotateCcw,
  Save,
  Trash2
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { DiskUsageChart } from "../components/DiskUsageChart";
import {
  ActionButton,
  EmptyState,
  InfoTooltip,
  ModalDialog,
  SegmentedControl,
  StatusDot,
  ToggleSwitch
} from "../components/StatusPrimitives";
import { YamlMergeViewer } from "../components/YamlCodeEditor";
import {
  useConflictsQuery,
  useExecuteCleanupMutation,
  useHealthQuery,
  useResolveConflictMutation,
  useRestoreSnapshotMutation,
  useSettingsQuery,
  useUpdateRollbackRetentionMutation,
  useUpdateSettingsMutation
} from "../hooks/useLoomApi";
import { detectClientRuntime, type ClientRuntimeInfo } from "../lib/clientEnv";
import { formatBytes, formatMegabytes, formatRelativeIso } from "../lib/format";
import { useI18n, type MessageKey } from "../lib/i18n";
import {
  useConsoleStore,
  type LocalePreference,
  type SettingsTab,
  type StorageSubTab
} from "../store/consoleStore";
import { loomTransport } from "../transport/loomTransport";
import type { OptionalRefinerSettings } from "../types/loom";

function resolveClientTypeKey(runtime: ClientRuntimeInfo): MessageKey {
  if (runtime.isDesktopApp) {
    if (runtime.clientOs === "macos") {
      return "settings.clientDesktopMac";
    }
    if (runtime.clientOs === "windows") {
      return "settings.clientDesktopWin";
    }
    return "settings.clientDesktopLinux";
  }
  if (runtime.isMobileClient) {
    return "settings.clientBrowserMobile";
  }
  return "settings.clientBrowserDesktop";
}

export function SettingsModule() {
  const { locale, localePreference, setLocalePreference, t } = useI18n();
  const runtime = useMemo(() => detectClientRuntime(), []);

  const pushToast = useConsoleStore((s) => s.pushToast);
  const themePreference = useConsoleStore((s) => s.themePreference);
  const setThemePreference = useConsoleStore((s) => s.setThemePreference);
  const connectionMode = useConsoleStore((s) => s.connectionMode);
  const setConnectionState = useConsoleStore((s) => s.setConnectionState);
  const initialTab = useConsoleStore((s) => s.settingsInitialTab);
  const initialStorageSub = useConsoleStore((s) => s.storageInitialSubTab);

  const [activeTab, setActiveTab] = useState<SettingsTab>(initialTab);
  const [storageSubTab, setStorageSubTab] = useState<StorageSubTab>(initialStorageSub);

  const [ancestorExpanded, setAncestorExpanded] = useState(false);
  const [diffViewMode, setDiffViewMode] = useState<"turns" | "file" | "config">("turns");
  const [selectedCleanupIds, setSelectedCleanupIds] = useState<string[]>([]);
  const [archiveToUhl, setArchiveToUhl] = useState(true);
  const [cleanupConfirmOpen, setCleanupConfirmOpen] = useState(false);
  const [retentionInput, setRetentionInput] = useState<number | null>(null);

  const { data: settings } = useSettingsQuery();
  const { data: conflictsData } = useConflictsQuery();
  const { data: health, refetch: refetchHealth } = useHealthQuery();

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

  const isMac = runtime.clientOs === "macos";
  const isDemo = connectionMode === "demo-offline" || loomTransport.isDemoMode();
  const daemonResources = settings?.resources ?? health?.resources;
  const daemonVersionDisplay = health?.daemonVersion
    ? health.daemonVersion.startsWith("v")
      ? health.daemonVersion
      : `v${health.daemonVersion}`
    : "--";
  const deviceIdDisplay = settings?.inspectContext.deviceId ?? health?.deviceId ?? "--";

  const handleAppearancePatch = async (
    patch: Partial<NonNullable<typeof settings>["appearance"]>
  ) => {
    if (patch.theme) {
      setThemePreference(patch.theme);
    }
    if (!settings) {
      return;
    }
    try {
      await updateSettingsMutation.mutateAsync({
        appearance: { ...settings.appearance, ...patch }
      });
      pushToast({ tone: "success", title: t("settings.savedSuccess") });
    } catch {
      pushToast({ tone: "danger", title: t("settings.saveFailed") });
    }
  };

  const handleToggleRefinerEnabled = async (enabled: boolean) => {
    if (!effectiveRefiner) {
      return;
    }
    const next = { ...effectiveRefiner, enabled };
    setRefiner(next);
    try {
      await updateSettingsMutation.mutateAsync({ refiner: next });
      pushToast({ tone: "success", title: t("settings.savedModel") });
    } catch {
      pushToast({ tone: "danger", title: t("settings.saveFailed") });
    }
  };

  const handleSaveRefiner = async () => {
    if (!effectiveRefiner) {
      return;
    }
    try {
      await updateSettingsMutation.mutateAsync({ refiner: effectiveRefiner });
      pushToast({ tone: "success", title: t("settings.savedModel") });
    } catch {
      pushToast({ tone: "danger", title: t("settings.saveFailed") });
    }
  };

  const handleResolveConflict = async (
    conflictId: string,
    strategy: "keep_both" | "select_baseline_a" | "select_baseline_b" | "generate_fused_uhl"
  ) => {
    try {
      await resolveConflictMutation.mutateAsync({ conflictId, strategy });
      pushToast({ tone: "success", title: t("settings.conflictResolved") });
    } catch {
      pushToast({ tone: "danger", title: t("settings.saveFailed") });
    }
  };

  const handleRestoreSnapshot = async (snapshotId: string) => {
    try {
      await restoreSnapshotMutation.mutateAsync(snapshotId);
      pushToast({ tone: "success", title: t("settings.restoredToast") });
    } catch {
      pushToast({ tone: "danger", title: t("settings.saveFailed") });
    }
  };

  const handleSaveRetention = async (nextCount: number) => {
    const clamped = Math.max(retention.minAllowed, Math.min(retention.maxAllowed, nextCount));
    setRetentionInput(clamped);
    try {
      await updateRetentionMutation.mutateAsync(clamped);
      setRetentionInput(null);
      pushToast({ tone: "success", title: t("settings.savedSuccess") });
    } catch {
      setRetentionInput(null);
      pushToast({ tone: "danger", title: t("settings.saveFailed") });
    }
  };

  const handlePruneExpiredSnapshots = async () => {
    try {
      const res = await executeCleanupMutation.mutateAsync({
        candidateIds: [],
        archiveToUhl: false
      });
      pushToast({
        tone: "success",
        title: t("settings.pruneDone", { size: formatMegabytes(res.freedMB) })
      });
    } catch {
      pushToast({ tone: "danger", title: t("settings.saveFailed") });
    }
  };

  const handleExecuteCleanup = async () => {
    try {
      const res = await executeCleanupMutation.mutateAsync({
        candidateIds: selectedCandidates.map((item) => item.id),
        archiveToUhl
      });
      setCleanupConfirmOpen(false);
      setSelectedCleanupIds([]);
      pushToast({
        tone: "success",
        title: t("settings.pruneDone", { size: formatMegabytes(res.freedMB) })
      });
    } catch {
      pushToast({ tone: "danger", title: t("settings.saveFailed") });
    }
  };

  const handleReconnectService = async () => {
    try {
      await loomTransport.retryDaemonConnection();
      setConnectionState(loomTransport.getConnectionMode(), loomTransport.getModeDetail());
      await refetchHealth();
      if (loomTransport.isDemoMode()) {
        pushToast({ tone: "info", title: t("shell.demoToastTitle") });
      } else {
        pushToast({ tone: "success", title: t("shell.reconnectedTitle") });
      }
    } catch {
      pushToast({
        tone: "danger",
        title: t("shell.reconnectFailedTitle"),
        detail: t("shell.reconnectFailedDetail")
      });
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-5 py-2 lg:px-6">
        <div className="flex flex-wrap items-center gap-4">
          <h1 className="text-[18px] font-semibold tracking-tight">{t("settings.title")}</h1>
          <SegmentedControl
            size="sm"
            value={activeTab}
            onChange={setActiveTab}
            options={[
              { value: "general", label: t("settings.tabGeneral") },
              { value: "storage", label: t("settings.tabStorage"), count: openConflictCount },
              { value: "model", label: t("settings.tabModel") },
              { value: "advanced", label: t("settings.tabAdvanced") }
            ]}
          />
        </div>
      </div>

      <div className="loom-scrollbar flex-1 overflow-y-auto">
        {activeTab === "general" && (
          <div className="mx-auto w-full max-w-2xl space-y-6 px-5 py-7 lg:px-6">
            <section className="space-y-2.5">
              <h2 className="text-xs font-medium text-[var(--loom-text-muted)]">
                {t("settings.sectionAppearance")}
              </h2>
              <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                  <span className="inline-flex items-center gap-1.5 text-[13.5px] text-[var(--loom-text)]">
                    <span>{t("settings.language")}</span>
                    <InfoTooltip text={t("settings.languageTip")} />
                  </span>
                  <SegmentedControl<LocalePreference>
                    size="sm"
                    value={localePreference}
                    onChange={setLocalePreference}
                    options={[
                      { value: "system", label: t("settings.langSystem") },
                      { value: "zh-CN", label: t("settings.langZh") },
                      { value: "en", label: t("settings.langEn") }
                    ]}
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                  <span className="inline-flex items-center gap-1.5 text-[13.5px] text-[var(--loom-text)]">
                    <span>{t("settings.theme")}</span>
                    <InfoTooltip text={t("settings.themeTip")} />
                  </span>
                  <SegmentedControl
                    size="sm"
                    value={themePreference}
                    onChange={(theme) => void handleAppearancePatch({ theme })}
                    options={[
                      { value: "light", label: t("settings.themeLight") },
                      { value: "dark", label: t("settings.themeDark") },
                      { value: "system", label: t("settings.themeSystem") }
                    ]}
                  />
                </div>
              </div>
            </section>

            {runtime.supportsWindowClosePolicy && settings && (
              <section className="space-y-2.5">
                <h2 className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {t("settings.sectionDesktop")}
                </h2>
                <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                  <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                    <span className="inline-flex items-center gap-1.5 text-[13.5px] text-[var(--loom-text)]">
                      <span>{t("settings.closeWindow")}</span>
                      <InfoTooltip
                        text={t(
                          isMac
                            ? "settings.closeWindowTipMac"
                            : "settings.closeWindowTipOther"
                        )}
                      />
                    </span>
                    <select
                      aria-label={t("settings.closeWindow")}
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
                      <option value="destroy_webview_keep_tray">
                        {t(isMac ? "settings.closeDestroyMac" : "settings.closeDestroyOther")}
                      </option>
                      <option value="minimize_to_tray">
                        {t(isMac ? "settings.closeMinimizeMac" : "settings.closeMinimizeOther")}
                      </option>
                    </select>
                  </div>

                  {runtime.supportsLinuxBrowserFallback && (
                    <div className="flex items-center justify-between gap-3 px-4 py-3.5">
                      <span className="inline-flex items-center gap-1.5 text-[13.5px] text-[var(--loom-text)]">
                        <span>{t("settings.linuxBrowser")}</span>
                        <InfoTooltip text={t("settings.linuxBrowserTip")} />
                      </span>
                      <ToggleSwitch
                        ariaLabel={t("settings.linuxBrowser")}
                        checked={settings.appearance.linuxBrowserFallback}
                        onChange={(checked) =>
                          void handleAppearancePatch({ linuxBrowserFallback: checked })
                        }
                      />
                    </div>
                  )}
                </div>
              </section>
            )}
          </div>
        )}

        {activeTab === "storage" && (
          <div className="mx-auto w-full max-w-4xl space-y-6 px-5 py-6 lg:px-6">
            <div className="flex items-center justify-between border-b border-[var(--loom-border)] pb-3">
              <div className="flex items-center gap-5">
                {[
                  {
                    id: "conflicts" as const,
                    label: t("settings.subConflicts"),
                    count: openConflictCount
                  },
                  {
                    id: "snapshots" as const,
                    label: t("settings.subSnapshots"),
                    count: snapshots.length
                  },
                  { id: "cleanup" as const, label: t("settings.subCleanup") }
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
                  <EmptyState message={t("settings.noConflicts")} />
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
                            label={
                              conflict.status === "open"
                                ? t("settings.conflictOpen")
                                : t("settings.conflictResolved")
                            }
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
                            { value: "turns", label: t("settings.diffTurns") },
                            ...(conflict.fileDiff
                              ? [{ value: "file" as const, label: t("settings.diffFile") }]
                              : []),
                            ...(conflict.configConflict
                              ? [{ value: "config" as const, label: t("settings.diffConfig") }]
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
                          {t("settings.forkOrigin", {
                            turn: conflict.commonAncestor.turnNumber,
                            summary: conflict.commonAncestor.summary
                          })}
                        </span>
                        {ancestorExpanded ? (
                          <ChevronDown className="h-4 w-4 text-[var(--loom-text-muted)]" />
                        ) : (
                          <ChevronRight className="h-4 w-4 text-[var(--loom-text-muted)]" />
                        )}
                      </button>

                      {ancestorExpanded && (
                        <div className="px-1 font-mono text-xs text-[var(--loom-text-muted)]">
                          {conflict.commonAncestor.checkpointRef}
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
                                {t("settings.branchLabel", {
                                  tag: idx === 0 ? "A" : "B",
                                  label: branch.label
                                })}
                              </div>
                              <div className="space-y-3">
                                {branch.turns.map((turn) => (
                                  <div
                                    key={turn.turnId}
                                    className="space-y-1 rounded-lg bg-[var(--loom-surface-subtle)] p-3 text-xs"
                                  >
                                    <div className="flex items-center justify-between text-[var(--loom-text-muted)]">
                                      <span>
                                        {locale === "en"
                                          ? `Turn ${turn.turnNumber}`
                                          : `第 ${turn.turnNumber} 轮`}
                                      </span>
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
                          <span>{t("settings.keepBoth")}</span>
                        </ActionButton>
                        <ActionButton
                          size="sm"
                          variant="secondary"
                          disabled={resolveConflictMutation.isPending}
                          onClick={() =>
                            void handleResolveConflict(conflict.id, "select_baseline_a")
                          }
                        >
                          <span>{t("settings.useBranchA")}</span>
                        </ActionButton>
                        <ActionButton
                          size="sm"
                          variant="secondary"
                          disabled={resolveConflictMutation.isPending}
                          onClick={() =>
                            void handleResolveConflict(conflict.id, "select_baseline_b")
                          }
                        >
                          <span>{t("settings.useBranchB")}</span>
                        </ActionButton>
                        <ActionButton
                          size="sm"
                          variant="primary"
                          disabled={resolveConflictMutation.isPending}
                          onClick={() =>
                            void handleResolveConflict(conflict.id, "generate_fused_uhl")
                          }
                        >
                          <span>{t("settings.fuseHandoff")}</span>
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
                  <div className="inline-flex items-center gap-1.5 text-[var(--loom-text)]">
                    <span>{t("settings.retainLabel")}</span>
                    <InfoTooltip text={t("settings.retainTip")} />
                  </div>
                  <div className="flex items-center gap-2 text-[var(--loom-text)]">
                    <input
                      type="number"
                      aria-label={t("settings.retainLabel")}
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
                    <span className="text-xs text-[var(--loom-text-muted)]">
                      {t("settings.retainSuffix")}
                    </span>
                  </div>
                </div>

                {snapshots.length === 0 ? (
                  <EmptyState message={t("settings.noSnapshots")} />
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
                          <span>{t("settings.restore")}</span>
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
                  <div className="mb-3 flex flex-wrap items-center justify-between gap-3">
                    <div className="inline-flex items-center gap-1.5 text-xs font-medium text-[var(--loom-text-muted)]">
                      <span>{t("settings.diskUsageTitle")}</span>
                      <InfoTooltip text={t("settings.diskUsageTip")} />
                    </div>
                    <div className="inline-flex items-center gap-1.5">
                      <ActionButton
                        size="sm"
                        variant="secondary"
                        disabled={executeCleanupMutation.isPending}
                        onClick={() => void handlePruneExpiredSnapshots()}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                        <span>{t("settings.pruneSnapshots")}</span>
                      </ActionButton>
                      <InfoTooltip text={t("settings.pruneSnapshotsTip")} />
                    </div>
                  </div>
                  <DiskUsageChart data={diskUsage} />
                </div>

                {candidates.length === 0 ? (
                  <EmptyState message={t("settings.noCleanup")} />
                ) : (
                  <div className="space-y-3">
                    <div className="flex flex-wrap items-center justify-between gap-3">
                      <label className="flex cursor-pointer items-center gap-2 text-[13px] text-[var(--loom-text-secondary)]">
                        <input
                          type="checkbox"
                          checked={archiveToUhl}
                          onChange={(e) => setArchiveToUhl(e.target.checked)}
                          className="accent-[var(--loom-accent)]"
                        />
                        <span>{t("settings.archiveBeforeClean")}</span>
                      </label>

                      <ActionButton
                        size="sm"
                        variant="primary"
                        disabled={selectedCandidates.length === 0}
                        onClick={() => setCleanupConfirmOpen(true)}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                        <span>
                          {t("settings.cleanSelected")}
                          {selectedCandidates.length > 0
                            ? ` (${formatMegabytes(selectedTotalMB)})`
                            : ""}
                        </span>
                      </ActionButton>
                    </div>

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
                                  {item.workspaceName} · {item.deviceName} ·{" "}
                                  {locale === "en"
                                    ? `${item.inactiveDays}d inactive`
                                    : `${item.inactiveDays} 天未活跃`}
                                  {item.soleUnsyncedCopy
                                    ? locale === "en"
                                      ? " · Unsynced, protected"
                                      : " · 未同步，已保护"
                                    : ""}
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
                  </div>
                )}
              </div>
            )}
          </div>
        )}

        {activeTab === "model" && effectiveRefiner && (
          <div className="mx-auto w-full max-w-2xl space-y-5 px-5 py-7 lg:px-6">
            <div className="rounded-xl border border-[var(--loom-border)]">
              <div className="flex items-center justify-between gap-4 px-5 py-4">
                <span className="inline-flex items-center gap-1.5 text-[14px] font-medium text-[var(--loom-text)]">
                  <span>{t("settings.enableModel")}</span>
                  <InfoTooltip text={t("settings.enableModelTip")} />
                </span>
                <ToggleSwitch
                  ariaLabel={t("settings.enableModel")}
                  checked={effectiveRefiner.enabled}
                  onChange={(enabled) => void handleToggleRefinerEnabled(enabled)}
                />
              </div>

              {effectiveRefiner.enabled && (
                <div className="space-y-4 border-t border-[var(--loom-border)] px-5 py-5">
                  <label className="block space-y-1.5">
                    <span className="inline-flex items-center gap-1.5 text-xs text-[var(--loom-text-muted)]">
                      <span>{t("settings.baseUrl")}</span>
                      <InfoTooltip text={t("settings.baseUrlTip")} />
                    </span>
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
                      <span className="text-xs text-[var(--loom-text-muted)]">
                        {t("settings.modelName")}
                      </span>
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
                      <span className="text-xs text-[var(--loom-text-muted)]">
                        {t("settings.modelAlias")}
                      </span>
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
                      <span>
                        {updateSettingsMutation.isPending ? t("common.saving") : t("common.save")}
                      </span>
                    </ActionButton>
                  </div>
                </div>
              )}
            </div>
          </div>
        )}

        {activeTab === "advanced" && (
          <div className="mx-auto w-full max-w-2xl space-y-5 px-5 py-7 lg:px-6">
            <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)] text-[13.5px]">
              <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                <span className="inline-flex items-center gap-1.5 text-[var(--loom-text-secondary)]">
                  <span>{t("settings.clientType")}</span>
                  <InfoTooltip text={t("settings.clientTypeTip")} />
                </span>
                <span className="text-[13px] font-medium text-[var(--loom-text)]">
                  {t(resolveClientTypeKey(runtime))}
                </span>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                <span className="text-[var(--loom-text-secondary)]">
                  {t("settings.daemonVersion")}
                </span>
                <span className="font-mono text-[13px] text-[var(--loom-text)]">
                  {daemonVersionDisplay}
                </span>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                <span className="inline-flex items-center gap-1.5 text-[var(--loom-text-secondary)]">
                  <span>{t("settings.daemonResources")}</span>
                  <InfoTooltip text={t("settings.daemonResourcesTip")} />
                </span>
                <span className="font-mono text-[13px] text-[var(--loom-text)]">
                  {daemonResources
                    ? `${daemonResources.coreDaemonMiB.toFixed(1)} MB · ${daemonResources.coreDaemonCpuPct.toFixed(1)}% CPU`
                    : "--"}
                </span>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                <span className="inline-flex items-center gap-1.5 text-[var(--loom-text-secondary)]">
                  <span>{t("settings.deviceId")}</span>
                  <InfoTooltip text={t("settings.deviceIdTip")} />
                </span>
                <span className="font-mono text-xs text-[var(--loom-text-muted)]">
                  {deviceIdDisplay}
                </span>
              </div>
            </div>

            {isDemo && (
              <div className="flex justify-end">
                <ActionButton
                  variant="secondary"
                  onClick={() => void handleReconnectService()}
                >
                  <RefreshCw className="h-3.5 w-3.5" />
                  <span>{t("settings.reconnectService")}</span>
                </ActionButton>
              </div>
            )}
          </div>
        )}
      </div>

      <ModalDialog
        open={cleanupConfirmOpen}
        title={t("settings.confirmCleanup")}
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
            <span className="text-[var(--loom-text-muted)]">{t("settings.estimatedFree")}</span>
            <span className="font-mono font-semibold text-[var(--loom-text)]">
              {formatMegabytes(selectedTotalMB)}
            </span>
          </div>
          <div className="flex justify-end gap-2 pt-1">
            <ActionButton variant="ghost" onClick={() => setCleanupConfirmOpen(false)}>
              <span>{t("common.cancel")}</span>
            </ActionButton>
            <ActionButton
              variant="danger"
              disabled={executeCleanupMutation.isPending}
              onClick={() => void handleExecuteCleanup()}
            >
              <span>{t("settings.confirmCleanup")}</span>
            </ActionButton>
          </div>
        </div>
      </ModalDialog>
    </div>
  );
}
