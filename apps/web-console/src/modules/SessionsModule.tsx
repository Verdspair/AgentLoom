import {
  Check,
  Copy,
  Download,
  FileText,
  FolderOpen,
  GitFork,
  MoreHorizontal,
  Play,
  RefreshCw,
  RotateCcw,
  Search,
  Sparkles
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  ActionButton,
  CopyActionButton,
  EmptyState,
  InfoTooltip,
  ModalDialog,
  SegmentedControl,
  StatusDot,
  sessionStatusMeta
} from "../components/StatusPrimitives";
import {
  useAddPeerMutation,
  useDiscoverLanPeersMutation,
  useMaterializeSessionMutation,
  useOverviewQuery,
  usePeersQuery,
  useRefineSessionMutation,
  useRestoreSnapshotMutation,
  useSessionHandoffQuery,
  useSessionsQuery,
  useSettingsQuery,
  useSyncNowMutation,
  useWorkspacesQuery
} from "../hooks/useLoomApi";
import { copyTextToClipboard, formatRelativeIso } from "../lib/format";
import { useI18n } from "../lib/i18n";
import { canPickNativeDirectory, pickNativeDirectory } from "../lib/nativeDialog";
import { useConsoleStore } from "../store/consoleStore";
import { loomTransport } from "../transport/loomTransport";
import type { DiscoveredLanPeer, RefineSessionResponse, SessionRecord } from "../types/loom";

type SessionsView = "list" | "timeline";

export function SessionsModule() {
  const { locale, t } = useI18n();
  const globalQuery = useConsoleStore((s) => s.globalQuery);
  const setGlobalQuery = useConsoleStore((s) => s.setGlobalQuery);
  const openConflictInSettings = useConsoleStore((s) => s.openConflictInSettings);
  const openDevicesTab = useConsoleStore((s) => s.openDevicesTab);
  const openSourcesTab = useConsoleStore((s) => s.openSourcesTab);
  const openSettingsTab = useConsoleStore((s) => s.openSettingsTab);
  const pushToast = useConsoleStore((s) => s.pushToast);

  const [viewMode, setViewMode] = useState<SessionsView>("list");
  const [deviceFilter, setDeviceFilter] = useState("all");
  const [adapterFilter, setAdapterFilter] = useState("all");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(false);
  const [moreMenuOpen, setMoreMenuOpen] = useState(false);
  const [copiedQuick, setCopiedQuick] = useState(false);

  const [fullRecordOpen, setFullRecordOpen] = useState(false);
  const [handoffFormat, setHandoffFormat] = useState<"markdown" | "json">("markdown");

  const [refineOpen, setRefineOpen] = useState(false);
  const [approveOutbound, setApproveOutbound] = useState(false);
  const [refineResult, setRefineResult] = useState<RefineSessionResponse | null>(null);
  const [materializeOpen, setMaterializeOpen] = useState(false);
  const [matTargetDir, setMatTargetDir] = useState("");
  const [matFilename, setMatFilename] = useState("");
  const [matRewriteFrom, setMatRewriteFrom] = useState("");
  const [matRewriteTo, setMatRewriteTo] = useState("");
  const [matWrittenPath, setMatWrittenPath] = useState<string | null>(null);
  const [nearbyPeers, setNearbyPeers] = useState<DiscoveredLanPeer[]>([]);
  const autoDiscoveredRef = useRef(false);
  const canPickDir = canPickNativeDirectory();

  const [rollbackOpen, setRollbackOpen] = useState(false);

  const [dayFilter, setDayFilter] = useState<"all" | "today" | "yesterday">("all");
  const [workspaceFilter, setWorkspaceFilter] = useState("all");

  const searchInputRef = useRef<HTMLInputElement | null>(null);

  const { data: overview } = useOverviewQuery();
  const { data: peersData } = usePeersQuery();
  const { data: settings } = useSettingsQuery();
  const { data: workspacesData } = useWorkspacesQuery();
  const { data: filteredSessions } = useSessionsQuery({
    deviceId: deviceFilter,
    adapterId: adapterFilter,
    query: globalQuery
  });

  const syncNowMutation = useSyncNowMutation();
  const refineMutation = useRefineSessionMutation();
  const materializeMutation = useMaterializeSessionMutation();
  const discoverMutation = useDiscoverLanPeersMutation();
  const addPeerMutation = useAddPeerMutation();
  const restoreMutation = useRestoreSnapshotMutation();

  const allSessions = overview?.sessions ?? [];
  const visibleSessions = filteredSessions ?? allSessions;

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setViewMode("list");
        searchInputRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  useEffect(() => {
    if (visibleSessions.length === 0) {
      setSelectedId(null);
      return;
    }
    if (!selectedId || !visibleSessions.some((item) => item.id === selectedId)) {
      setSelectedId(visibleSessions[0].id);
    }
  }, [selectedId, visibleSessions]);

  useEffect(() => {
    setMoreMenuOpen(false);
    setRefineResult(null);
    setApproveOutbound(false);
  }, [selectedId]);

  const selectedSession = useMemo<SessionRecord | null>(
    () => visibleSessions.find((item) => item.id === selectedId) ?? visibleSessions[0] ?? null,
    [selectedId, visibleSessions]
  );

  const { data: handoffData } = useSessionHandoffQuery(selectedSession?.id ?? null);

  const deviceOptions = useMemo(() => {
    const map = new Map<string, string>();
    for (const s of allSessions) {
      map.set(s.deviceId, s.deviceName);
    }
    return Array.from(map.entries());
  }, [allSessions]);

  const adapterOptions = useMemo(() => {
    const map = new Map<string, string>();
    for (const s of allSessions) {
      map.set(s.adapterId, s.agentLabel);
    }
    return Array.from(map.entries());
  }, [allSessions]);

  const timelineGroups = useMemo(() => {
    const entries = (workspacesData?.dailyTimeline ?? []).filter((entry) => {
      if (dayFilter !== "all" && entry.dateKey !== dayFilter) {
        return false;
      }
      if (workspaceFilter !== "all" && entry.workspaceId !== workspaceFilter) {
        return false;
      }
      return true;
    });
    const today = entries.filter((e) => e.dateKey === "today");
    const yesterday = entries.filter((e) => e.dateKey !== "today");
    const groups: Array<{ key: string; label: string; items: typeof entries }> = [];
    if (today.length > 0) {
      groups.push({
        key: "today",
        label: locale === "zh-CN" ? "今天" : "Today",
        items: today
      });
    }
    if (yesterday.length > 0) {
      groups.push({
        key: "yesterday",
        label: locale === "zh-CN" ? "昨天" : "Yesterday",
        items: yesterday
      });
    }
    return groups;
  }, [dayFilter, locale, workspaceFilter, workspacesData?.dailyTimeline]);

  const handleSyncNow = async () => {
    try {
      const res = await syncNowMutation.mutateAsync();
      pushToast({
        tone: "success",
        title: t("sessions.syncDone"),
        detail: t("sessions.syncDetail", {
          pushed: res.pushedBundles,
          pulled: res.pulledBundles
        })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("sessions.syncFailed"),
        detail:
          err instanceof Error
            ? err.message
            : locale === "zh-CN"
              ? "请检查设备连接"
              : "Check device connections"
      });
    }
  };

  const handleQuickCopyHandoff = async () => {
    const text = handoffData?.markdown ?? selectedSession?.summary ?? "";
    if (!text) {
      return;
    }
    await copyTextToClipboard(text);
    setCopiedQuick(true);
    pushToast({
      tone: "success",
      title: t("sessions.copiedHandoff")
    });
    setTimeout(() => setCopiedQuick(false), 1800);
  };

  useEffect(() => {
    if (
      autoDiscoveredRef.current ||
      loomTransport.isDemoMode() ||
      (overview?.sessions.length ?? 0) > 0 ||
      (peersData?.peers.length ?? 0) > 0
    ) {
      return;
    }
    autoDiscoveredRef.current = true;
    discoverMutation
      .mutateAsync()
      .then((res) => {
        if (res.discovered.length > 0) {
          setNearbyPeers(res.discovered);
        }
      })
      .catch(() => {});
  }, [discoverMutation, overview?.sessions.length, peersData?.peers.length]);

  const handleQuickConnectPeer = async (peer: DiscoveredLanPeer) => {
    try {
      const name = peer.instanceName.split(".")[0];
      await addPeerMutation.mutateAsync({ baseUrl: peer.baseUrl, name });
      await syncNowMutation.mutateAsync();
      setNearbyPeers((prev) => prev.filter((item) => item.baseUrl !== peer.baseUrl));
      pushToast({
        tone: "success",
        title: t("sessions.quickConnectedToast", { name })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("sessions.connectFailed"),
        detail: err instanceof Error ? err.message : t("sessions.connectFailedDetail")
      });
    }
  };

  const handleRunMaterialize = async () => {
    if (!selectedSession) {
      return;
    }
    try {
      const res = await materializeMutation.mutateAsync({
        sessionId: selectedSession.id,
        req: {
          targetDir: matTargetDir.trim() || undefined,
          filename: matFilename.trim() || undefined,
          rewriteFromPrefix: matRewriteFrom.trim() || undefined,
          rewriteToPrefix: matRewriteTo.trim() || undefined
        }
      });
      setMatWrittenPath(res.writtenPath);
      pushToast({
        tone: "success",
        title: t("sessions.materializeSuccess"),
        detail: res.writtenPath ?? undefined
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("sessions.materializeFailed"),
        detail: err instanceof Error ? err.message : t("sessions.materializeFailedDetail")
      });
    }
  };

  const handleRunRefine = async () => {
    if (!selectedSession || !handoffData) {
      return;
    }
    try {
      const res = await refineMutation.mutateAsync({
        sessionId: selectedSession.id,
        req: {
          destinationAlias: settings?.refiner.destinationAlias ?? "local-ollama",
          approvedOutboundPreview: approveOutbound,
          previewText: handoffData.outboundProjectionPreview
        }
      });
      setRefineResult(res);
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "zh-CN" ? "提炼失败" : "Refinement failed",
        detail:
          err instanceof Error
            ? err.message
            : locale === "zh-CN"
              ? "请先确认预览内容"
              : "Confirm the preview first"
      });
    }
  };

  const handleConfirmRollback = async () => {
    if (!selectedSession?.latestSnapshotId) {
      return;
    }
    try {
      await restoreMutation.mutateAsync(selectedSession.latestSnapshotId);
      setRollbackOpen(false);
      pushToast({
        tone: "success",
        title: locale === "zh-CN" ? "已恢复到最近快照" : "Restored to latest snapshot"
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "zh-CN" ? "恢复失败" : "Restore failed",
        detail: err instanceof Error ? err.message : t("common.retry")
      });
    }
  };

  const renderSessionDetail = (session: SessionRecord) => {
    const status = sessionStatusMeta(session.status, locale);
    return (
      <div className="space-y-6">
        <div>
          <h2 className="text-[19px] font-semibold tracking-tight text-[var(--loom-text)]">
            {session.title}
          </h2>
          <div className="mt-2 flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[13px] text-[var(--loom-text-secondary)]">
            <StatusDot tone={status.tone} label={status.label} />
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span>{session.workspaceName}</span>
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span className="font-mono text-xs">{session.branch}</span>
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span>{session.deviceName}</span>
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span>{session.agentLabel}</span>
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span>{t("sessions.turns", { count: session.turnCount })}</span>
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span className="text-[var(--loom-text-muted)]">
              {formatRelativeIso(session.updatedAt)}
            </span>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <ActionButton
            variant="secondary"
            disabled={!handoffData && !session.summary}
            onClick={() => void handleQuickCopyHandoff()}
          >
            {copiedQuick ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
            <span>{copiedQuick ? t("common.copied") : t("sessions.copyHandoff")}</span>
          </ActionButton>

          <ActionButton
            variant="secondary"
            onClick={() => {
              setHandoffFormat("markdown");
              setFullRecordOpen(true);
            }}
          >
            <FileText className="h-3.5 w-3.5" />
            <span>{t("sessions.viewFull")}</span>
          </ActionButton>

          <ActionButton
            variant="secondary"
            onClick={() => {
              setMatWrittenPath(null);
              setMaterializeOpen(true);
            }}
          >
            <Download className="h-3.5 w-3.5" />
            <span>{t("sessions.materialize")}</span>
          </ActionButton>

          <ActionButton
            variant="ghost"
            onClick={() => {
              setRefineResult(null);
              setApproveOutbound(false);
              setRefineOpen(true);
            }}
          >
            <Sparkles className="h-3.5 w-3.5" />
            <span>{t("sessions.refine")}</span>
          </ActionButton>

          {session.forkConflictId && (
            <ActionButton
              variant="ghost"
              onClick={() => openConflictInSettings(session.forkConflictId!)}
              className="text-[var(--loom-warn)]"
            >
              <GitFork className="h-3.5 w-3.5" />
              <span>{t("sessions.viewFork")}</span>
            </ActionButton>
          )}

          {(session.canResumeLocally || session.latestSnapshotId) && (
            <div className="relative">
              <ActionButton
                variant="ghost"
                aria-label={locale === "zh-CN" ? "更多操作" : "More actions"}
                onClick={() => setMoreMenuOpen((prev) => !prev)}
              >
                <MoreHorizontal className="h-4 w-4" />
              </ActionButton>
              {moreMenuOpen && (
                <div className="loom-surface absolute top-10 left-0 z-20 w-40 rounded-lg py-1 shadow-lg">
                  {session.canResumeLocally && (
                    <button
                      type="button"
                      onClick={() => {
                        setMoreMenuOpen(false);
                        pushToast({
                          tone: "info",
                          title:
                            locale === "zh-CN"
                              ? `已提交 ${session.workspaceName} 本机续接`
                              : `Queued local resume for ${session.workspaceName}`
                        });
                      }}
                      className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left text-[13px] text-[var(--loom-text)] hover:bg-[var(--loom-surface-subtle)]"
                    >
                      <Play className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                      <span>{locale === "zh-CN" ? "本机继续" : "Resume Locally"}</span>
                    </button>
                  )}
                  {session.latestSnapshotId && (
                    <button
                      type="button"
                      onClick={() => {
                        setMoreMenuOpen(false);
                        setRollbackOpen(true);
                      }}
                      className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left text-[13px] text-[var(--loom-text)] hover:bg-[var(--loom-surface-subtle)]"
                    >
                      <RotateCcw className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                      <span>{locale === "zh-CN" ? "恢复快照" : "Restore Snapshot"}</span>
                    </button>
                  )}
                </div>
              )}
            </div>
          )}
        </div>

        <div className="space-y-5 border-t border-[var(--loom-border)] pt-6">
          <div>
            <h3 className="text-xs font-medium text-[var(--loom-text-muted)]">
              {t("sessions.summary")}
            </h3>
            <p className="mt-2 text-[14px] leading-relaxed text-[var(--loom-text)]">
              {session.summary}
            </p>
            {!session.canResumeLocally && session.resumeBlockedReason && (
              <p className="mt-2.5 text-[13px] text-[var(--loom-warn)]">
                {session.resumeBlockedReason}
              </p>
            )}
          </div>

          {handoffData && handoffData.jsonPayload.highlights.length > 0 && (
            <div>
              <h3 className="text-xs font-medium text-[var(--loom-text-muted)]">
                {t("sessions.highlights")}
              </h3>
              <ul className="mt-2 space-y-2 text-[13.5px] leading-relaxed text-[var(--loom-text-secondary)]">
                {handoffData.jsonPayload.highlights.map((item) => (
                  <li key={item} className="flex items-start gap-2.5">
                    <span className="mt-2 h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--loom-border-strong)]" />
                    <span>{item}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}

          {handoffData && handoffData.jsonPayload.openTasks.length > 0 && (
            <div>
              <h3 className="text-xs font-medium text-[var(--loom-text-muted)]">
                {t("sessions.openTasks")}
              </h3>
              <ul className="mt-2 space-y-2 text-[13.5px] leading-relaxed text-[var(--loom-text-secondary)]">
                {handoffData.jsonPayload.openTasks.map((task) => (
                  <li key={task} className="flex items-start gap-2.5">
                    <span className="mt-1.5 h-3.5 w-3.5 shrink-0 rounded border border-[var(--loom-border-strong)]" />
                    <span>{task}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      </div>
    );
  };

  const openForks = overview?.activeForkCount ?? 0;
  const pendingQueue = overview?.pendingApplyQueue ?? [];
  const hasActiveFilter =
    globalQuery.trim().length > 0 || deviceFilter !== "all" || adapterFilter !== "all";

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-5 py-2 lg:px-6">
        <div className="flex items-center gap-4">
          <h1 className="text-[18px] font-semibold tracking-tight">{t("sessions.title")}</h1>
          <SegmentedControl
            size="sm"
            value={viewMode}
            onChange={setViewMode}
            options={[
              { value: "list", label: t("sessions.tabList") },
              { value: "timeline", label: t("sessions.tabTimeline") }
            ]}
          />
        </div>

        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={() => openDevicesTab("peers")}
            className="hidden cursor-pointer items-center gap-1.5 rounded-md px-2 py-1 text-xs text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)] sm:inline-flex"
          >
            <span className="h-2 w-2 rounded-full bg-[var(--loom-success)]" />
            <span>{t("sessions.onlineCount", { count: overview?.onlineDevices ?? 0 })}</span>
          </button>

          <ActionButton
            variant="primary"
            size="sm"
            disabled={syncNowMutation.isPending}
            onClick={() => void handleSyncNow()}
          >
            <RefreshCw className={`h-3.5 w-3.5 ${syncNowMutation.isPending ? "animate-spin" : ""}`} />
            <span>{syncNowMutation.isPending ? t("common.syncing") : t("common.sync")}</span>
          </ActionButton>
        </div>
      </div>

      {viewMode === "list" ? (
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="flex shrink-0 flex-wrap items-center justify-between gap-2.5 border-b border-[var(--loom-border)] px-5 py-2.5 lg:px-6">
            <div className="flex flex-1 flex-wrap items-center gap-2">
              <div className="relative min-w-[200px] flex-1 sm:max-w-xs">
                <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--loom-text-muted)]" />
                <input
                  ref={searchInputRef}
                  type="search"
                  value={globalQuery}
                  onChange={(e) => setGlobalQuery(e.target.value)}
                  placeholder={t("sessions.searchPlaceholder")}
                  className="h-8 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] pr-3 pl-8 text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:bg-[var(--loom-surface)] focus:outline-none"
                />
              </div>

              <select
                aria-label={t("sessions.filterDeviceAria")}
                value={deviceFilter}
                onChange={(e) => setDeviceFilter(e.target.value)}
                className="h-8 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 text-xs text-[var(--loom-text-secondary)] focus:border-[var(--loom-accent)] focus:outline-none"
              >
                <option value="all">{t("sessions.filterAllDevices")}</option>
                {deviceOptions.map(([id, name]) => (
                  <option key={id} value={id}>
                    {name}
                  </option>
                ))}
              </select>

              <select
                aria-label={t("sessions.filterAgentAria")}
                value={adapterFilter}
                onChange={(e) => setAdapterFilter(e.target.value)}
                className="h-8 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 text-xs text-[var(--loom-text-secondary)] focus:border-[var(--loom-accent)] focus:outline-none"
              >
                <option value="all">{t("sessions.filterAllAgents")}</option>
                {adapterOptions.map(([id, label]) => (
                  <option key={id} value={id}>
                    {label}
                  </option>
                ))}
              </select>
            </div>

            {(openForks > 0 || pendingQueue.length > 0) && (
              <div className="flex items-center gap-3 text-xs">
                {pendingQueue.length > 0 && (
                  <span className="text-[var(--loom-text-muted)]">
                    {locale === "zh-CN"
                      ? `${pendingQueue.length} 个会话待生效`
                      : `${pendingQueue.length} queued`}
                  </span>
                )}
                {openForks > 0 && (
                  <button
                    type="button"
                    onClick={() => openConflictInSettings("conf_fork_01")}
                    className="inline-flex cursor-pointer items-center gap-1.5 font-medium text-[var(--loom-warn)] hover:underline"
                  >
                    <span className="h-1.5 w-1.5 rounded-full bg-[var(--loom-warn)]" />
                    <span>
                      {locale === "zh-CN"
                        ? `${openForks} 处分叉待处理`
                        : `${openForks} fork(s) to resolve`}
                    </span>
                  </button>
                )}
              </div>
            )}
          </div>

          {visibleSessions.length === 0 ? (
            <div className="flex flex-1 items-center justify-center px-6">
              {hasActiveFilter ? (
                <EmptyState
                  message={t("sessions.noMatches")}
                  action={
                    <ActionButton
                      variant="secondary"
                      onClick={() => {
                        setGlobalQuery("");
                        setDeviceFilter("all");
                        setAdapterFilter("all");
                      }}
                    >
                      <span>{t("sessions.clearFilters")}</span>
                    </ActionButton>
                  }
                />
              ) : (
                <div className="w-full max-w-md space-y-5 py-12">
                  <div className="text-center text-[15px] font-medium text-[var(--loom-text)]">
                    {t("sessions.emptyTitle")}
                  </div>
                  <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                    <div className="flex items-center justify-between gap-4 px-4 py-3.5">
                      <div className="flex items-center gap-3">
                        <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-surface-subtle)] text-xs font-medium text-[var(--loom-text-secondary)]">
                          1
                        </span>
                        <span className="text-[13.5px] text-[var(--loom-text)]">
                          {t("sessions.stepAddAgent")}
                        </span>
                      </div>
                      <ActionButton
                        size="sm"
                        variant="primary"
                        onClick={() => openSourcesTab("agents")}
                      >
                        <span>{t("sessions.stepAddAgentBtn")}</span>
                      </ActionButton>
                    </div>
                    <div className="flex items-center justify-between gap-4 px-4 py-3.5">
                      <div className="flex items-center gap-3">
                        <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-surface-subtle)] text-xs font-medium text-[var(--loom-text-secondary)]">
                          2
                        </span>
                        <span className="text-[13.5px] text-[var(--loom-text)]">
                          {t("sessions.stepConnectPeer")}
                        </span>
                      </div>
                      <ActionButton
                        size="sm"
                        variant="secondary"
                        onClick={() => openDevicesTab("peers")}
                      >
                        <span>{t("sessions.stepConnectPeerBtn")}</span>
                      </ActionButton>
                    </div>
                  </div>
                  {nearbyPeers.length > 0 && (
                    <div className="space-y-2">
                      <div className="text-center text-xs text-[var(--loom-text-muted)]">
                        {t("sessions.nearbyFound")}
                      </div>
                      <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                        {nearbyPeers.map((item) => (
                          <div
                            key={`${item.baseUrl}-${item.instanceName}`}
                            className="flex items-center justify-between gap-3 px-4 py-3"
                          >
                            <div className="min-w-0">
                              <div className="truncate text-[13.5px] font-medium text-[var(--loom-text)]">
                                {item.instanceName.split(".")[0]}
                              </div>
                              <div className="font-mono text-xs text-[var(--loom-text-muted)]">
                                {item.baseUrl}
                              </div>
                            </div>
                            <ActionButton
                              size="sm"
                              variant="primary"
                              disabled={addPeerMutation.isPending || syncNowMutation.isPending}
                              onClick={() => void handleQuickConnectPeer(item)}
                            >
                              <span>{t("sessions.quickConnect")}</span>
                            </ActionButton>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              )}
            </div>
          ) : (
            <div className="flex min-h-0 flex-1">
              <div className="loom-scrollbar w-full shrink-0 overflow-y-auto lg:w-[340px] lg:border-r lg:border-[var(--loom-border)] xl:w-[380px]">
                {visibleSessions.map((session) => {
                  const active = selectedSession?.id === session.id;
                  const status = sessionStatusMeta(session.status, locale);
                  return (
                    <button
                      key={session.id}
                      type="button"
                      onClick={() => {
                        setSelectedId(session.id);
                        if (typeof window !== "undefined" && window.innerWidth < 1024) {
                          setMobileDetailOpen(true);
                        }
                      }}
                      className={`w-full cursor-pointer border-b border-[var(--loom-border)] px-5 py-3.5 text-left transition-colors ${
                        active
                          ? "bg-[var(--loom-selection)]"
                          : "hover:bg-[var(--loom-surface-subtle)]/70"
                      }`}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-2">
                          <StatusDot tone={status.tone} />
                          <span className="truncate text-[13.5px] font-medium text-[var(--loom-text)]">
                            {session.title}
                          </span>
                        </div>
                        <span className="shrink-0 text-xs text-[var(--loom-text-muted)]">
                          {formatRelativeIso(session.updatedAt)}
                        </span>
                      </div>
                      <div className="mt-1 truncate pl-4 text-xs text-[var(--loom-text-muted)]">
                        {session.deviceName} · {session.agentLabel} · {session.workspaceName}
                      </div>
                    </button>
                  );
                })}
              </div>

              <div className="loom-scrollbar hidden min-w-0 flex-1 overflow-y-auto lg:block">
                {selectedSession ? (
                  <div className="max-w-3xl px-8 py-7">{renderSessionDetail(selectedSession)}</div>
                ) : (
                  <EmptyState
                    message={
                      locale === "zh-CN"
                        ? "选择一个会话查看详情"
                        : "Select a session to view details"
                    }
                  />
                )}
              </div>
            </div>
          )}
        </div>
      ) : (
        <div className="loom-scrollbar flex-1 overflow-y-auto">
          <div className="mx-auto w-full max-w-3xl space-y-6 px-5 py-6 lg:px-6">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <SegmentedControl
                size="sm"
                value={dayFilter}
                onChange={setDayFilter}
                options={[
                  { value: "all", label: locale === "zh-CN" ? "全部" : "All" },
                  { value: "today", label: locale === "zh-CN" ? "今天" : "Today" },
                  { value: "yesterday", label: locale === "zh-CN" ? "昨天" : "Yesterday" }
                ]}
              />

              <select
                aria-label={locale === "zh-CN" ? "筛选项目" : "Filter by workspace"}
                value={workspaceFilter}
                onChange={(e) => setWorkspaceFilter(e.target.value)}
                className="h-8 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 text-xs text-[var(--loom-text-secondary)] focus:border-[var(--loom-accent)] focus:outline-none"
              >
                <option value="all">{locale === "zh-CN" ? "全部项目" : "All workspaces"}</option>
                {(workspacesData?.workspaces ?? []).map((ws) => (
                  <option key={ws.id} value={ws.id}>
                    {ws.name}
                  </option>
                ))}
              </select>
            </div>

            {timelineGroups.length === 0 ? (
              <EmptyState message={t("sessions.noTimeline")} />
            ) : (
              <div className="space-y-8">
                {timelineGroups.map((group) => (
                  <section key={group.key} className="space-y-3">
                    <h2 className="text-xs font-medium text-[var(--loom-text-muted)]">
                      {group.label}
                    </h2>
                    <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                      {group.items.map((entry) => (
                        <div key={entry.id} className="flex gap-4 px-4 py-3.5">
                          <div className="w-12 shrink-0 pt-0.5 font-mono text-xs text-[var(--loom-text-muted)]">
                            {entry.displayTime}
                          </div>
                          <div className="min-w-0 flex-1 space-y-1">
                            <div className="flex flex-wrap items-center gap-2 text-xs text-[var(--loom-text-muted)]">
                              <span className="font-medium text-[var(--loom-text)]">
                                {entry.workspaceName}
                              </span>
                              <span>·</span>
                              <span>{entry.deviceName}</span>
                              <span>·</span>
                              <span>{entry.agentLabel}</span>
                              <span>·</span>
                              <span>{t("sessions.turns", { count: entry.turnCount })}</span>
                            </div>
                            <p className="text-[13.5px] leading-relaxed text-[var(--loom-text-secondary)]">
                              {entry.summary}
                            </p>
                          </div>
                        </div>
                      ))}
                    </div>
                  </section>
                ))}
              </div>
            )}
          </div>
        </div>
      )}

      <div className="lg:hidden">
        <ModalDialog
          open={mobileDetailOpen && Boolean(selectedSession)}
          title={
            selectedSession?.workspaceName ??
            (locale === "zh-CN" ? "会话详情" : "Session Details")
          }
          onClose={() => setMobileDetailOpen(false)}
        >
          {selectedSession && renderSessionDetail(selectedSession)}
        </ModalDialog>
      </div>

      <ModalDialog
        open={fullRecordOpen && Boolean(selectedSession)}
        title={selectedSession?.title ?? t("sessions.fullRecordTitle")}
        onClose={() => setFullRecordOpen(false)}
        maxWidthClass="max-w-3xl"
      >
        {handoffData && (
          <div className="space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <SegmentedControl
                size="sm"
                value={handoffFormat}
                onChange={setHandoffFormat}
                options={[
                  { value: "markdown", label: locale === "zh-CN" ? "文本" : "Text" },
                  { value: "json", label: "JSON" }
                ]}
              />
              <div className="flex items-center gap-2">
                <CopyActionButton
                  text={handoffData.mcpResourceUri}
                  label={t("sessions.copyResourceUri")}
                  copiedLabel={t("common.copied")}
                  variant="ghost"
                  size="sm"
                />
                <CopyActionButton
                  variant="primary"
                  size="sm"
                  label={t("sessions.copyAll")}
                  copiedLabel={t("common.copied")}
                  text={
                    handoffFormat === "markdown"
                      ? handoffData.markdown
                      : JSON.stringify(handoffData.jsonPayload, null, 2)
                  }
                  onCopied={() =>
                    pushToast({
                      tone: "success",
                      title: t("sessions.copiedClipboard")
                    })
                  }
                />
              </div>
            </div>

            <pre className="loom-scrollbar max-h-[55vh] overflow-auto rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap">
              {handoffFormat === "markdown"
                ? handoffData.markdown
                : JSON.stringify(handoffData.jsonPayload, null, 2)}
            </pre>
          </div>
        )}
      </ModalDialog>

      <ModalDialog
        open={materializeOpen && Boolean(selectedSession)}
        title={t("sessions.materializeTitle")}
        onClose={() => setMaterializeOpen(false)}
      >
        <div className="space-y-4">
          <div className="space-y-1.5">
            <div className="flex items-center gap-1.5">
              <label className="text-xs font-medium text-[var(--loom-text-muted)]">
                {t("sessions.materializeTargetDir")}
              </label>
              <InfoTooltip text={t("sessions.materializeTargetDirTip")} />
            </div>
            <div className="flex items-center gap-2">
              <input
                type="text"
                value={matTargetDir}
                onChange={(e) => setMatTargetDir(e.target.value)}
                placeholder={t("sessions.materializeTargetPlaceholder")}
                className="h-9 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
              />
              {canPickDir && (
                <ActionButton
                  size="sm"
                  variant="secondary"
                  onClick={async () => {
                    const dir = await pickNativeDirectory(t("sessions.materializeTargetDir"));
                    if (dir) {
                      setMatTargetDir(dir);
                    }
                  }}
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                  <span>{t("common.choose")}</span>
                </ActionButton>
              )}
            </div>
          </div>

          <div className="space-y-1.5">
            <label className="text-xs font-medium text-[var(--loom-text-muted)]">
              {t("sessions.materializeFilename")}
            </label>
            <input
              type="text"
              value={matFilename}
              onChange={(e) => setMatFilename(e.target.value)}
              placeholder={t("sessions.materializeFilenamePlaceholder")}
              className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
            />
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div className="space-y-1.5">
              <div className="flex min-h-4 items-center gap-1.5">
                <label className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {t("sessions.materializeFromPrefix")}
                </label>
                <InfoTooltip text={t("sessions.materializePathTip")} />
              </div>
              <input
                type="text"
                value={matRewriteFrom}
                onChange={(e) => setMatRewriteFrom(e.target.value)}
                placeholder="/Users/alice/project"
                className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
              />
            </div>
            <div className="space-y-1.5">
              <div className="flex min-h-4 items-center">
                <label className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {t("sessions.materializeToPrefix")}
                </label>
              </div>
              <input
                type="text"
                value={matRewriteTo}
                onChange={(e) => setMatRewriteTo(e.target.value)}
                placeholder="E:\project"
                className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
              />
            </div>
          </div>

          <div className="flex items-center justify-end gap-2">
            <ActionButton variant="ghost" onClick={() => setMaterializeOpen(false)}>
              <span>{t("common.cancel")}</span>
            </ActionButton>
            <ActionButton
              variant="primary"
              disabled={materializeMutation.isPending}
              onClick={() => void handleRunMaterialize()}
            >
              <Download className="h-3.5 w-3.5" />
              <span>
                {materializeMutation.isPending
                  ? t("sessions.materializeSubmitting")
                  : t("sessions.materializeSubmit")}
              </span>
            </ActionButton>
          </div>

          {matWrittenPath && (
            <div className="rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 text-xs text-[var(--loom-text-secondary)]">
              {t("sessions.materializeWrittenPrefix")}
              <code className="font-mono text-[var(--loom-text)]">{matWrittenPath}</code>
              {t("sessions.materializeWrittenSuffix")}
            </div>
          )}
        </div>
      </ModalDialog>

      <ModalDialog
        open={refineOpen && Boolean(selectedSession)}
        title={t("sessions.refineTitle")}
        onClose={() => setRefineOpen(false)}
      >
        {handoffData && (
          <div className="space-y-4 text-[13px]">
            {!settings?.refiner.enabled && (
              <div className="flex items-center justify-between rounded-lg bg-[var(--loom-surface-subtle)] px-3.5 py-2.5 text-xs text-[var(--loom-text-secondary)]">
                <span>{t("sessions.refineDisabledNotice")}</span>
                <button
                  type="button"
                  onClick={() => {
                    setRefineOpen(false);
                    openSettingsTab("model");
                  }}
                  className="cursor-pointer font-medium text-[var(--loom-accent-text)] hover:underline"
                >
                  {t("sessions.refineGoSettings")}
                </button>
              </div>
            )}

            <div className="space-y-1.5">
              <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                {t("sessions.refinePreviewLabel")}
              </div>
              <pre className="max-h-40 overflow-auto rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 font-mono text-xs whitespace-pre-wrap text-[var(--loom-text-secondary)]">
                {handoffData.outboundProjectionPreview}
              </pre>
            </div>

            <label className="flex cursor-pointer items-center gap-2.5 text-[13px] text-[var(--loom-text-secondary)]">
              <input
                type="checkbox"
                checked={approveOutbound}
                onChange={(e) => setApproveOutbound(e.target.checked)}
                className="accent-[var(--loom-accent)]"
              />
              <span>{t("sessions.refineConfirm")}</span>
            </label>

            <div className="flex justify-end gap-2">
              <ActionButton variant="ghost" onClick={() => setRefineOpen(false)}>
                <span>{t("common.cancel")}</span>
              </ActionButton>
              <ActionButton
                variant="primary"
                disabled={!approveOutbound || refineMutation.isPending}
                onClick={() => void handleRunRefine()}
              >
                <span>
                  {refineMutation.isPending ? t("sessions.refineRunning") : t("sessions.refineRun")}
                </span>
              </ActionButton>
            </div>

            {refineResult && (
              <div className="space-y-2 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-4">
                <p className="text-[13.5px] leading-relaxed text-[var(--loom-text)]">
                  {refineResult.refinedSummary}
                </p>
                {refineResult.bulletHighlights.length > 0 && (
                  <ul className="space-y-1 text-xs text-[var(--loom-text-secondary)]">
                    {refineResult.bulletHighlights.map((item) => (
                      <li key={item}>· {item}</li>
                    ))}
                  </ul>
                )}
              </div>
            )}
          </div>
        )}
      </ModalDialog>

      <ModalDialog
        open={rollbackOpen && Boolean(selectedSession)}
        title={locale === "zh-CN" ? "恢复快照" : "Restore Snapshot"}
        onClose={() => setRollbackOpen(false)}
        maxWidthClass="max-w-md"
      >
        {selectedSession && (
          <div className="space-y-5 text-[13.5px]">
            <p className="text-[var(--loom-text-secondary)]">
              {locale === "zh-CN" ? (
                <>
                  将 <strong>{selectedSession.workspaceName}</strong> 恢复到快照{" "}
                  <span className="font-mono text-xs">{selectedSession.latestSnapshotId}</span>
                  ，恢复前会自动备份当前状态。
                </>
              ) : (
                <>
                  Restore <strong>{selectedSession.workspaceName}</strong> to snapshot{" "}
                  <span className="font-mono text-xs">{selectedSession.latestSnapshotId}</span>.
                  A backup snapshot of the current state is saved first.
                </>
              )}
            </p>
            <div className="flex justify-end gap-2">
              <ActionButton variant="ghost" onClick={() => setRollbackOpen(false)}>
                <span>{t("common.cancel")}</span>
              </ActionButton>
              <ActionButton
                variant="danger"
                disabled={restoreMutation.isPending}
                onClick={() => void handleConfirmRollback()}
              >
                <span>{locale === "zh-CN" ? "确认恢复" : "Confirm Restore"}</span>
              </ActionButton>
            </div>
          </div>
        )}
      </ModalDialog>
    </div>
  );
}
