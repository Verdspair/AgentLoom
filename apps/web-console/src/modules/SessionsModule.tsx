import {
  ArrowLeft,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  FolderOpen,
  GitFork,
  Link2,
  MoreHorizontal,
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
import { YamlMergeViewer } from "../components/YamlCodeEditor";
import {
  useAdaptersQuery,
  useAddPeerMutation,
  useConflictsQuery,
  useDiscoverLanPeersMutation,
  useHealthQuery,
  useMaterializeSessionMutation,
  useOverviewQuery,
  usePeersQuery,
  useRefineSessionMutation,
  useResolveConflictMutation,
  useRestoreSnapshotMutation,
  useSessionHandoffQuery,
  useSessionsQuery,
  useSettingsQuery,
  useSyncNowMutation,
  useWorkspacesQuery
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { copyTextToClipboard, formatRelativeIso } from "../lib/format";
import { localizeDaemonMessage, useI18n } from "../lib/i18n";
import { canPickNativeDirectory, pickNativeDirectory } from "../lib/nativeDialog";
import { useConsoleStore } from "../store/consoleStore";
import { loomTransport } from "../transport/loomTransport";
import type {
  ConflictRecord,
  DiscoveredLanPeer,
  RefineSessionResponse,
  SessionRecord,
  TimelineEntry
} from "../types/loom";

type SessionsView = "list" | "timeline";
type DetailTab = "summary" | "full";
type DayBucket = "today" | "yesterday" | "earlier";
type ConflictDiffMode = "turns" | "file" | "config";

function getSessionDayBucket(iso: string): DayBucket {
  const parsed = Date.parse(iso);
  if (Number.isNaN(parsed)) {
    return "earlier";
  }
  const target = new Date(parsed);
  const now = new Date();
  const todayStart = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const yesterdayStart = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1).getTime();
  const targetStart = new Date(target.getFullYear(), target.getMonth(), target.getDate()).getTime();
  if (targetStart >= todayStart) {
    return "today";
  }
  if (targetStart >= yesterdayStart) {
    return "yesterday";
  }
  return "earlier";
}

function findMatchingSessionForTimeline(
  entry: TimelineEntry,
  sessions: SessionRecord[]
): SessionRecord | null {
  const entryWithSession = entry as TimelineEntry & { sessionId?: string };
  if (entryWithSession.sessionId) {
    const bySessionId = sessions.find((s) => s.id === entryWithSession.sessionId);
    if (bySessionId) {
      return bySessionId;
    }
  }
  const byId = sessions.find((s) => s.id === entry.id);
  if (byId) {
    return byId;
  }
  const byExactSummary = sessions.find(
    (s) =>
      s.workspaceId === entry.workspaceId &&
      s.deviceId === entry.deviceId &&
      s.summary === entry.summary
  );
  if (byExactSummary) {
    return byExactSummary;
  }
  const byAgentAndDevice = sessions.find(
    (s) =>
      s.workspaceId === entry.workspaceId &&
      s.deviceId === entry.deviceId &&
      s.agentLabel === entry.agentLabel
  );
  if (byAgentAndDevice) {
    return byAgentAndDevice;
  }
  const byWorkspaceAndDevice = sessions.find(
    (s) => s.workspaceId === entry.workspaceId && s.deviceId === entry.deviceId
  );
  if (byWorkspaceAndDevice) {
    return byWorkspaceAndDevice;
  }
  return sessions.find((s) => s.workspaceId === entry.workspaceId) ?? null;
}

export function SessionsModule() {
  const { locale, t } = useI18n();
  const globalQuery = useConsoleStore((s) => s.globalQuery);
  const setGlobalQuery = useConsoleStore((s) => s.setGlobalQuery);
  const selectedConflictId = useConsoleStore((s) => s.selectedConflictId);
  const openConflictInSessions = useConsoleStore((s) => s.openConflictInSessions);
  const openDevicesView = useConsoleStore((s) => s.openDevicesView);
  const openSourcesTab = useConsoleStore((s) => s.openSourcesTab);
  const openSettingsTab = useConsoleStore((s) => s.openSettingsTab);
  const pushToast = useConsoleStore((s) => s.pushToast);

  const clientRuntime = useMemo(() => detectClientRuntime(), []);
  const canPickDir = clientRuntime.supportsNativeFolderPicker && canPickNativeDirectory();

  const [viewMode, setViewMode] = useState<SessionsView>("list");
  const [deviceFilter, setDeviceFilter] = useState("all");
  const [adapterFilter, setAdapterFilter] = useState("all");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(false);
  const [detailTab, setDetailTab] = useState<DetailTab>("summary");
  const [handoffFormat, setHandoffFormat] = useState<"markdown" | "json">("markdown");
  const [moreMenuOpen, setMoreMenuOpen] = useState(false);
  const [copiedQuick, setCopiedQuick] = useState(false);
  const [copiedUri, setCopiedUri] = useState(false);

  const [conflictsModalOpen, setConflictsModalOpen] = useState(false);
  const [activeConflictId, setActiveConflictId] = useState<string | null>(null);
  const [diffViewMode, setDiffViewMode] = useState<ConflictDiffMode>("turns");
  const [ancestorExpanded, setAncestorExpanded] = useState(false);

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

  const [rollbackOpen, setRollbackOpen] = useState(false);

  const [dayFilter, setDayFilter] = useState<"all" | "today" | "yesterday">("all");
  const [workspaceFilter, setWorkspaceFilter] = useState("all");

  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const moreMenuRef = useRef<HTMLDivElement | null>(null);

  const { data: health } = useHealthQuery();
  const { data: overview } = useOverviewQuery();
  const { data: adaptersData } = useAdaptersQuery();
  const { data: peersData } = usePeersQuery();
  const { data: conflictsData } = useConflictsQuery();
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
  const resolveConflictMutation = useResolveConflictMutation();

  const localDeviceId = health?.deviceId ?? overview?.localDeviceId ?? null;
  const allSessions = overview?.sessions ?? [];
  const visibleSessions = filteredSessions ?? allSessions;
  const conflicts = conflictsData?.conflicts ?? [];
  const adapterCount = adaptersData?.adapters.length ?? 0;
  const peerCount = peersData?.peers.length ?? 0;

  const hasActiveFilter =
    globalQuery.trim().length > 0 || deviceFilter !== "all" || adapterFilter !== "all";

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setMobileDetailOpen(false);
        setViewMode("list");
        setTimeout(() => {
          searchInputRef.current?.focus();
        }, 0);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  useEffect(() => {
    if (!moreMenuOpen) {
      return;
    }
    const handlePointerDown = (event: MouseEvent) => {
      if (moreMenuRef.current && !moreMenuRef.current.contains(event.target as Node)) {
        setMoreMenuOpen(false);
      }
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setMoreMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("mousedown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [moreMenuOpen]);

  useEffect(() => {
    if (selectedConflictId) {
      setActiveConflictId(selectedConflictId);
      setDiffViewMode("turns");
      setAncestorExpanded(false);
      setConflictsModalOpen(true);
    }
  }, [selectedConflictId]);

  useEffect(() => {
    if (visibleSessions.length === 0) {
      if (!selectedId || !allSessions.some((item) => item.id === selectedId) || hasActiveFilter) {
        setSelectedId(null);
      }
      return;
    }
    const inVisible = selectedId ? visibleSessions.some((item) => item.id === selectedId) : false;
    if (!inVisible) {
      const inAllWithoutFilter =
        !hasActiveFilter && selectedId
          ? allSessions.some((item) => item.id === selectedId)
          : false;
      if (!inAllWithoutFilter) {
        setSelectedId(visibleSessions[0].id);
      }
    }
  }, [allSessions, hasActiveFilter, selectedId, visibleSessions]);

  useEffect(() => {
    setMoreMenuOpen(false);
    setDetailTab("summary");
    setHandoffFormat("markdown");
    setRefineResult(null);
    setApproveOutbound(false);
    setCopiedQuick(false);
    setCopiedUri(false);
  }, [selectedId]);

  const selectedSession = useMemo<SessionRecord | null>(() => {
    if (selectedId) {
      const inVisible = visibleSessions.find((item) => item.id === selectedId);
      if (inVisible) {
        return inVisible;
      }
      if (!hasActiveFilter) {
        const inAll = allSessions.find((item) => item.id === selectedId);
        if (inAll) {
          return inAll;
        }
      }
    }
    return visibleSessions[0] ?? null;
  }, [allSessions, hasActiveFilter, selectedId, visibleSessions]);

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

  useEffect(() => {
    if (deviceOptions.length <= 1 && deviceFilter !== "all") {
      setDeviceFilter("all");
    }
  }, [deviceFilter, deviceOptions.length]);

  useEffect(() => {
    if (adapterOptions.length <= 1 && adapterFilter !== "all") {
      setAdapterFilter("all");
    }
  }, [adapterFilter, adapterOptions.length]);

  const groupedSessions = useMemo(() => {
    const buckets: Record<DayBucket, SessionRecord[]> = {
      today: [],
      yesterday: [],
      earlier: []
    };
    for (const session of visibleSessions) {
      buckets[getSessionDayBucket(session.updatedAt)].push(session);
    }
    const groups: Array<{ key: DayBucket; label: string; items: SessionRecord[] }> = [];
    if (buckets.today.length > 0) {
      groups.push({ key: "today", label: t("sessions.groupToday"), items: buckets.today });
    }
    if (buckets.yesterday.length > 0) {
      groups.push({
        key: "yesterday",
        label: t("sessions.groupYesterday"),
        items: buckets.yesterday
      });
    }
    if (buckets.earlier.length > 0) {
      groups.push({ key: "earlier", label: t("sessions.groupEarlier"), items: buckets.earlier });
    }
    return groups;
  }, [t, visibleSessions]);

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
        label: t("sessions.groupToday"),
        items: today
      });
    }
    if (yesterday.length > 0) {
      groups.push({
        key: "yesterday",
        label: t("sessions.groupYesterday"),
        items: yesterday
      });
    }
    return groups;
  }, [dayFilter, t, workspaceFilter, workspacesData?.dailyTimeline]);

  const focusedConflict = useMemo<ConflictRecord | null>(() => {
    if (conflicts.length === 0) {
      return null;
    }
    if (activeConflictId) {
      const exact = conflicts.find((c) => c.id === activeConflictId);
      if (exact) {
        return exact;
      }
    }
    return conflicts.find((c) => c.status === "open") ?? conflicts[0] ?? null;
  }, [activeConflictId, conflicts]);

  const effectiveConflictDiffMode: ConflictDiffMode =
    !focusedConflict ||
    (diffViewMode === "file" && !focusedConflict.fileDiff) ||
    (diffViewMode === "config" && !focusedConflict.configConflict)
      ? "turns"
      : diffViewMode;

  const openConflictsModal = (conflictId?: string | null) => {
    const targetId =
      conflictId ??
      conflicts.find((c) => c.status === "open")?.id ??
      conflicts[0]?.id ??
      null;
    setActiveConflictId(targetId);
    setDiffViewMode("turns");
    setAncestorExpanded(false);
    setConflictsModalOpen(true);
  };

  const handleCloseConflictsModal = () => {
    setConflictsModalOpen(false);
    if (selectedConflictId) {
      openConflictInSessions(null);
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

  const handleOpenMaterializeModal = (session: SessionRecord) => {
    const workspace = workspacesData?.workspaces.find((ws) => ws.id === session.workspaceId);
    const localMapping = localDeviceId
      ? workspace?.mappings.find((m) => m.deviceId === localDeviceId)
      : undefined;
    const sourceMapping =
      session.deviceId !== localDeviceId
        ? workspace?.mappings.find((m) => m.deviceId === session.deviceId)
        : undefined;

    setMatTargetDir(localMapping?.physicalRoot ?? "");
    setMatRewriteTo(localMapping?.physicalRoot ?? "");
    setMatRewriteFrom(sourceMapping?.physicalRoot ?? "");
    setMatFilename("");
    setMatWrittenPath(null);
    setMaterializeOpen(true);
  };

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

  const handleCopyResourceUri = async () => {
    const uri = handoffData?.mcpResourceUri;
    if (!uri) {
      return;
    }
    await copyTextToClipboard(uri);
    setCopiedUri(true);
    pushToast({
      tone: "success",
      title: t("sessions.copiedClipboard")
    });
    setTimeout(() => setCopiedUri(false), 1800);
  };

  const handleOpenTimelineEntry = (entry: TimelineEntry) => {
    const matched = findMatchingSessionForTimeline(entry, allSessions);
    if (!matched) {
      return;
    }
    if (!visibleSessions.some((s) => s.id === matched.id)) {
      setGlobalQuery("");
      setDeviceFilter("all");
      setAdapterFilter("all");
    }
    setSelectedId(matched.id);
    setViewMode("list");
    if (typeof window !== "undefined" && window.innerWidth < 1024) {
      setMobileDetailOpen(true);
    }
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
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("sessions.connectFailedDetail")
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
        title: t("settings.restoredToast")
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "zh-CN" ? "恢复失败" : "Restore failed",
        detail: err instanceof Error ? err.message : t("common.retry")
      });
    }
  };

  const openRefineModal = () => {
    setRefineResult(null);
    setApproveOutbound(false);
    setRefineOpen(true);
  };

  const renderSessionDetail = (session: SessionRecord) => {
    const status = sessionStatusMeta(session.status, locale);
    const isLocalDevice = Boolean(localDeviceId && session.deviceId === localDeviceId);
    const refinerEnabled = Boolean(settings?.refiner.enabled);
    const showMoreMenu = !refinerEnabled || Boolean(session.latestSnapshotId);
    const fullRecordContent = handoffData
      ? handoffFormat === "markdown"
        ? handoffData.markdown
        : JSON.stringify(handoffData.jsonPayload, null, 2)
      : session.summary;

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
            <span className="inline-flex items-center gap-1.5">
              <span>{session.deviceName}</span>
              {isLocalDevice && (
                <span className="rounded bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--loom-text-secondary)]">
                  {t("sessions.localDeviceBadge")}
                </span>
              )}
            </span>
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span>{session.agentLabel}</span>
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span>{t("sessions.turns", { count: session.turnCount })}</span>
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span className="text-[var(--loom-text-muted)]">
              {formatRelativeIso(session.updatedAt, locale)}
            </span>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="inline-flex items-center gap-1">
            <ActionButton
              variant="primary"
              disabled={!handoffData && !session.summary}
              onClick={() => void handleQuickCopyHandoff()}
            >
              {copiedQuick ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
              <span>{copiedQuick ? t("common.copied") : t("sessions.copyHandoff")}</span>
            </ActionButton>
            <ActionButton
              variant="ghost"
              disabled={!handoffData?.mcpResourceUri}
              title={t("sessions.copyResourceUri")}
              aria-label={t("sessions.copyResourceUri")}
              onClick={() => void handleCopyResourceUri()}
              className="px-2.5"
            >
              {copiedUri ? (
                <Check className="h-3.5 w-3.5 text-[var(--loom-success)]" />
              ) : (
                <Link2 className="h-3.5 w-3.5" />
              )}
            </ActionButton>
          </div>

          <ActionButton
            variant="secondary"
            onClick={() => handleOpenMaterializeModal(session)}
          >
            <Download className="h-3.5 w-3.5" />
            <span>{t("sessions.materialize")}</span>
          </ActionButton>

          {refinerEnabled && (
            <ActionButton variant="ghost" onClick={openRefineModal}>
              <Sparkles className="h-3.5 w-3.5" />
              <span>{t("sessions.refine")}</span>
            </ActionButton>
          )}

          {session.forkConflictId && (
            <ActionButton
              variant="ghost"
              onClick={() => openConflictsModal(session.forkConflictId)}
              className="border-[var(--loom-warn)]/30 bg-[var(--loom-warn-soft)] text-[var(--loom-warn)] hover:bg-[var(--loom-warn-soft)] hover:text-[var(--loom-warn)]"
            >
              <GitFork className="h-3.5 w-3.5" />
              <span>{t("sessions.resolveFork")}</span>
            </ActionButton>
          )}

          {showMoreMenu && (
            <div ref={moreMenuRef} className="relative">
              <ActionButton
                variant="ghost"
                aria-label={t("sessions.moreActions")}
                title={t("sessions.moreActions")}
                onClick={() => setMoreMenuOpen((prev) => !prev)}
                className="px-2.5"
              >
                <MoreHorizontal className="h-4 w-4" />
              </ActionButton>
              {moreMenuOpen && (
                <div className="loom-surface absolute top-10 right-0 z-20 w-44 rounded-lg py-1 shadow-lg sm:right-auto sm:left-0">
                  {!refinerEnabled && (
                    <button
                      type="button"
                      onClick={() => {
                        setMoreMenuOpen(false);
                        openRefineModal();
                      }}
                      className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left text-[13px] text-[var(--loom-text)] hover:bg-[var(--loom-surface-subtle)]"
                    >
                      <Sparkles className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                      <span>{t("sessions.refine")}</span>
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
                      <span>{t("sessions.restoreSnapshot")}</span>
                    </button>
                  )}
                </div>
              )}
            </div>
          )}
        </div>

        <div className="space-y-5 border-t border-[var(--loom-border)] pt-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <SegmentedControl
              size="sm"
              value={detailTab}
              onChange={setDetailTab}
              options={[
                { value: "summary", label: t("sessions.detailTabSummary") },
                { value: "full", label: t("sessions.detailTabFull") }
              ]}
            />
          </div>

          {detailTab === "summary" ? (
            <div className="space-y-5">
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

              {handoffData && (handoffData.jsonPayload?.highlights ?? []).length > 0 && (
                <div>
                  <h3 className="text-xs font-medium text-[var(--loom-text-muted)]">
                    {t("sessions.highlights")}
                  </h3>
                  <ul className="mt-2 space-y-2 text-[13.5px] leading-relaxed text-[var(--loom-text-secondary)]">
                    {(handoffData.jsonPayload?.highlights ?? []).map((item) => (
                      <li key={item} className="flex items-start gap-2.5">
                        <span className="mt-2 h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--loom-border-strong)]" />
                        <span>{item}</span>
                      </li>
                    ))}
                  </ul>
                </div>
              )}

              {handoffData && (handoffData.jsonPayload?.openTasks ?? []).length > 0 && (
                <div>
                  <h3 className="text-xs font-medium text-[var(--loom-text-muted)]">
                    {t("sessions.openTasks")}
                  </h3>
                  <ul className="mt-2 space-y-2 text-[13.5px] leading-relaxed text-[var(--loom-text-secondary)]">
                    {(handoffData.jsonPayload?.openTasks ?? []).map((task) => (
                      <li key={task} className="flex items-start gap-2.5">
                        <span className="mt-1.5 h-3.5 w-3.5 shrink-0 rounded border border-[var(--loom-border-strong)]" />
                        <span>{task}</span>
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </div>
          ) : (
            <div className="space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <SegmentedControl
                  size="sm"
                  value={handoffFormat}
                  onChange={setHandoffFormat}
                  options={[
                    { value: "markdown", label: "Markdown" },
                    { value: "json", label: "JSON" }
                  ]}
                />
                <CopyActionButton
                  variant="secondary"
                  size="sm"
                  label={t("sessions.copyAll")}
                  copiedLabel={t("common.copied")}
                  text={fullRecordContent}
                  onCopied={() =>
                    pushToast({
                      tone: "success",
                      title: t("sessions.copiedClipboard")
                    })
                  }
                />
              </div>
              <pre className="loom-scrollbar max-h-[60vh] overflow-auto rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap text-[var(--loom-text)]">
                {fullRecordContent}
              </pre>
            </div>
          )}
        </div>
      </div>
    );
  };

  const openForks = overview?.activeForkCount ?? 0;
  const pendingQueue = overview?.pendingApplyQueue ?? [];
  const showMobileDetail = mobileDetailOpen && Boolean(selectedSession);
  const shortcutLabel = clientRuntime.clientOs === "macos" ? "⌘K" : "Ctrl K";

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {showMobileDetail && selectedSession && (
        <div className="flex min-h-0 flex-1 flex-col bg-[var(--loom-surface)] lg:hidden">
          <div className="sticky top-0 z-20 flex h-12 shrink-0 items-center justify-between gap-3 border-b border-[var(--loom-border)] bg-[var(--loom-surface)]/95 px-4 backdrop-blur-xs">
            <button
              type="button"
              onClick={() => setMobileDetailOpen(false)}
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-md py-1 pr-2 text-[13px] font-medium text-[var(--loom-text)] hover:text-[var(--loom-accent-text)]"
            >
              <ArrowLeft className="h-4 w-4" />
              <span>{t("sessions.backToList")}</span>
            </button>
            <span className="truncate text-xs text-[var(--loom-text-muted)]">
              {selectedSession.workspaceName}
            </span>
          </div>
          <div className="loom-scrollbar flex-1 overflow-y-auto px-4 py-5 sm:px-6">
            <div className="mx-auto max-w-3xl">{renderSessionDetail(selectedSession)}</div>
          </div>
        </div>
      )}

      <div
        className={`${showMobileDetail ? "hidden lg:flex" : "flex"} min-h-0 flex-1 flex-col`}
      >
        <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-4 py-2 sm:px-5 lg:px-6">
          <div className="flex items-center gap-3 sm:gap-4">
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

          <div className="flex items-center gap-2.5 sm:gap-3">
            <button
              type="button"
              onClick={() => openDevicesView("list")}
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-full border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1 text-xs text-[var(--loom-text-secondary)] transition-colors hover:bg-[var(--loom-surface-hover)] hover:text-[var(--loom-text)]"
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
              <RefreshCw
                className={`h-3.5 w-3.5 ${syncNowMutation.isPending ? "animate-spin" : ""}`}
              />
              <span>{syncNowMutation.isPending ? t("common.syncing") : t("common.sync")}</span>
            </ActionButton>
          </div>
        </div>

        {viewMode === "list" ? (
          <div className="flex min-h-0 flex-1 flex-col">
            {(allSessions.length > 0 || hasActiveFilter) && (
            <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-[var(--loom-border)] px-4 py-2.5 sm:px-5 lg:px-6">
              <div className="relative min-w-[200px] flex-1 sm:max-w-xs">
                <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--loom-text-muted)]" />
                <input
                  ref={searchInputRef}
                  type="search"
                  value={globalQuery}
                  onChange={(e) => setGlobalQuery(e.target.value)}
                  placeholder={t("sessions.searchPlaceholder")}
                  className="h-8 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] pr-12 pl-8 text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:bg-[var(--loom-surface)] focus:outline-none"
                />
                {!clientRuntime.isMobileClient && !globalQuery && (
                  <kbd className="pointer-events-none absolute top-1/2 right-2 hidden -translate-y-1/2 rounded border border-[var(--loom-border)] bg-[var(--loom-surface)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--loom-text-muted)] sm:inline-flex">
                    {shortcutLabel}
                  </kbd>
                )}
              </div>

              {deviceOptions.length > 1 && (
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
              )}

              {adapterOptions.length > 1 && (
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
              )}
            </div>
            )}

            {(openForks > 0 || pendingQueue.length > 0) && (
              <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/70 px-4 py-2 text-xs sm:px-5 lg:px-6">
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
                  {openForks > 0 && (
                    <span className="inline-flex items-center gap-1.5 font-medium text-[var(--loom-warn)]">
                      <span className="h-1.5 w-1.5 rounded-full bg-[var(--loom-warn)]" />
                      <span>
                        {locale === "zh-CN"
                          ? `${openForks} 处分叉待处理`
                          : `${openForks} fork(s) to resolve`}
                      </span>
                    </span>
                  )}
                  {pendingQueue.length > 0 && (
                    <span className="inline-flex items-center gap-1.5 text-[var(--loom-text-secondary)]">
                      <span className="h-1.5 w-1.5 rounded-full bg-[var(--loom-info)]" />
                      <span>
                        {locale === "zh-CN"
                          ? `${pendingQueue.length} 个会话待生效`
                          : `${pendingQueue.length} queued`}
                      </span>
                    </span>
                  )}
                </div>

                {openForks > 0 && (
                  <button
                    type="button"
                    onClick={() => openConflictsModal()}
                    className="inline-flex cursor-pointer items-center gap-1 font-medium text-[var(--loom-warn)] hover:underline"
                  >
                    <GitFork className="h-3.5 w-3.5" />
                    <span>{t("sessions.resolveFork")}</span>
                  </button>
                )}
              </div>
            )}

            {visibleSessions.length === 0 ? (
              <div className="flex flex-1 items-center justify-center px-4 sm:px-6">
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
                          {adapterCount > 0 ? (
                            <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-success-soft)] text-[var(--loom-success)]">
                              <Check className="h-3.5 w-3.5" />
                            </span>
                          ) : (
                            <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-surface-subtle)] text-xs font-medium text-[var(--loom-text-secondary)]">
                              1
                            </span>
                          )}
                          <span
                            className={`text-[13.5px] ${
                              adapterCount > 0
                                ? "text-[var(--loom-text-secondary)]"
                                : "text-[var(--loom-text)]"
                            }`}
                          >
                            {adapterCount > 0
                              ? t("sessions.stepDoneAgents", { count: adapterCount })
                              : t("sessions.stepAddAgent")}
                          </span>
                        </div>
                        {adapterCount === 0 && (
                          <ActionButton
                            size="sm"
                            variant="primary"
                            onClick={() => openSourcesTab("agents")}
                          >
                            <span>{t("sessions.stepAddAgentBtn")}</span>
                          </ActionButton>
                        )}
                      </div>

                      <div className="px-4 py-3.5">
                        <div className="flex items-center justify-between gap-4">
                          <div className="flex items-center gap-3">
                            {peerCount > 0 ? (
                              <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-success-soft)] text-[var(--loom-success)]">
                                <Check className="h-3.5 w-3.5" />
                              </span>
                            ) : (
                              <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-surface-subtle)] text-xs font-medium text-[var(--loom-text-secondary)]">
                                2
                              </span>
                            )}
                            <span
                              className={`text-[13.5px] ${
                                peerCount > 0
                                  ? "text-[var(--loom-text-secondary)]"
                                  : "text-[var(--loom-text)]"
                              }`}
                            >
                              {peerCount > 0
                                ? t("sessions.stepDonePeers", { count: peerCount })
                                : t("sessions.stepConnectPeer")}
                            </span>
                          </div>
                          {peerCount === 0 && (
                            <ActionButton
                              size="sm"
                              variant="secondary"
                              onClick={() => openDevicesView("list")}
                            >
                              <span>{t("sessions.stepConnectPeerBtn")}</span>
                            </ActionButton>
                          )}
                        </div>

                        {peerCount === 0 && nearbyPeers.length > 0 && (
                          <div className="mt-3 space-y-2 border-t border-[var(--loom-border)] pt-3">
                            <div className="text-xs text-[var(--loom-text-muted)]">
                              {t("sessions.nearbyFound")}
                            </div>
                            <div className="divide-y divide-[var(--loom-border)] rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50">
                              {nearbyPeers.map((item) => (
                                <div
                                  key={`${item.baseUrl}-${item.instanceName}`}
                                  className="flex items-center justify-between gap-3 px-3 py-2.5"
                                >
                                  <div className="min-w-0">
                                    <div className="truncate text-[13px] font-medium text-[var(--loom-text)]">
                                      {item.instanceName.split(".")[0]}
                                    </div>
                                    <div className="truncate font-mono text-xs text-[var(--loom-text-muted)]">
                                      {item.baseUrl}
                                    </div>
                                  </div>
                                  <ActionButton
                                    size="sm"
                                    variant="primary"
                                    disabled={
                                      addPeerMutation.isPending || syncNowMutation.isPending
                                    }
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
                    </div>
                  </div>
                )}
              </div>
            ) : (
              <div className="flex min-h-0 flex-1">
                <div className="loom-scrollbar w-full shrink-0 overflow-y-auto lg:w-[340px] lg:border-r lg:border-[var(--loom-border)] xl:w-[380px]">
                  {groupedSessions.map((group) => (
                    <div key={group.key}>
                      <div className="sticky top-0 z-10 border-b border-[var(--loom-border)] bg-[var(--loom-surface)]/95 px-4 py-1.5 text-[11px] font-medium text-[var(--loom-text-muted)] backdrop-blur-xs sm:px-5">
                        {group.label}
                      </div>
                      {group.items.map((session) => {
                        const active = selectedSession?.id === session.id;
                        const status = sessionStatusMeta(session.status, locale);
                        const isLocal = Boolean(
                          localDeviceId && session.deviceId === localDeviceId
                        );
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
                            className={`w-full cursor-pointer border-b border-[var(--loom-border)] px-4 py-3.5 text-left transition-colors sm:px-5 ${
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
                                {formatRelativeIso(session.updatedAt, locale)}
                              </span>
                            </div>
                            <div className="mt-1 flex items-center gap-1.5 truncate pl-4 text-xs text-[var(--loom-text-muted)]">
                              <span className="truncate">
                                {session.agentLabel} · {session.workspaceName} ·{" "}
                                {session.deviceName}
                              </span>
                              {isLocal && (
                                <span className="shrink-0 rounded bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--loom-text-secondary)]">
                                  {t("sessions.localDeviceBadge")}
                                </span>
                              )}
                            </div>
                          </button>
                        );
                      })}
                    </div>
                  ))}
                </div>

                <div className="loom-scrollbar hidden min-w-0 flex-1 overflow-y-auto lg:block">
                  {selectedSession ? (
                    <div className="max-w-3xl px-8 py-7">
                      {renderSessionDetail(selectedSession)}
                    </div>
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
            <div className="mx-auto w-full max-w-3xl space-y-6 px-4 py-6 sm:px-5 lg:px-6">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <SegmentedControl
                  size="sm"
                  value={dayFilter}
                  onChange={setDayFilter}
                  options={[
                    { value: "all", label: locale === "zh-CN" ? "全部" : "All" },
                    { value: "today", label: t("sessions.groupToday") },
                    { value: "yesterday", label: t("sessions.groupYesterday") }
                  ]}
                />

                {(workspacesData?.workspaces.length ?? 0) > 1 && (
                  <select
                    aria-label={locale === "zh-CN" ? "筛选项目" : "Filter by workspace"}
                    value={workspaceFilter}
                    onChange={(e) => setWorkspaceFilter(e.target.value)}
                    className="h-8 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 text-xs text-[var(--loom-text-secondary)] focus:border-[var(--loom-accent)] focus:outline-none"
                  >
                    <option value="all">
                      {locale === "zh-CN" ? "全部项目" : "All workspaces"}
                    </option>
                    {(workspacesData?.workspaces ?? []).map((ws) => (
                      <option key={ws.id} value={ws.id}>
                        {ws.name}
                      </option>
                    ))}
                  </select>
                )}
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
                        {group.items.map((entry) => {
                          const hasMatch = Boolean(
                            findMatchingSessionForTimeline(entry, allSessions)
                          );
                          return (
                            <button
                              key={entry.id}
                              type="button"
                              disabled={!hasMatch}
                              onClick={() => handleOpenTimelineEntry(entry)}
                              className={`flex w-full gap-4 px-4 py-3.5 text-left transition-colors ${
                                hasMatch
                                  ? "cursor-pointer hover:bg-[var(--loom-surface-subtle)]/70"
                                  : "cursor-default"
                              }`}
                            >
                              <div className="w-12 shrink-0 pt-0.5 font-mono text-xs text-[var(--loom-text-muted)]">
                                {entry.displayTime}
                              </div>
                              <div className="min-w-0 flex-1 space-y-1">
                                <div className="flex flex-wrap items-center justify-between gap-2">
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
                                  {hasMatch && (
                                    <span className="inline-flex shrink-0 items-center gap-0.5 text-xs text-[var(--loom-text-muted)]">
                                      <span className="hidden sm:inline">
                                        {t("sessions.openSessionFromTimeline")}
                                      </span>
                                      <ChevronRight className="h-3.5 w-3.5" />
                                    </span>
                                  )}
                                </div>
                                <p className="text-[13.5px] leading-relaxed text-[var(--loom-text-secondary)]">
                                  {entry.summary}
                                </p>
                                {entry.syncGapNote && (
                                  <div className="text-xs text-[var(--loom-warn)]">
                                    {entry.syncGapNote}
                                  </div>
                                )}
                              </div>
                            </button>
                          );
                        })}
                      </div>
                    </section>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}
      </div>

      <ModalDialog
        open={conflictsModalOpen}
        title={t("sessions.conflictsModalTitle")}
        onClose={handleCloseConflictsModal}
        maxWidthClass="max-w-4xl"
      >
        {conflicts.length === 0 || !focusedConflict ? (
          <EmptyState message={t("settings.noConflicts")} />
        ) : (
          <div className="space-y-5">
            {conflicts.length > 1 && (
              <div className="flex flex-wrap gap-2">
                {conflicts.map((conflict) => {
                  const selected = conflict.id === focusedConflict.id;
                  return (
                    <button
                      key={conflict.id}
                      type="button"
                      onClick={() => {
                        setActiveConflictId(conflict.id);
                        setDiffViewMode("turns");
                        setAncestorExpanded(false);
                      }}
                      className={`inline-flex cursor-pointer items-center gap-2 rounded-lg border px-3 py-1.5 text-xs font-medium transition-colors ${
                        selected
                          ? "border-[var(--loom-border-strong)] bg-[var(--loom-selection)] text-[var(--loom-text)]"
                          : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-subtle)]"
                      }`}
                    >
                      <StatusDot tone={conflict.status === "open" ? "warn" : "success"} />
                      <span>{conflict.workspaceName}</span>
                      <span className="font-mono text-[11px] text-[var(--loom-text-muted)]">
                        {conflict.branch}
                      </span>
                    </button>
                  );
                })}
              </div>
            )}

            <section className="space-y-4 rounded-xl border border-[var(--loom-border)] p-4 sm:p-5">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2.5">
                  <StatusDot
                    tone={focusedConflict.status === "open" ? "warn" : "success"}
                    label={
                      focusedConflict.status === "open"
                        ? t("settings.conflictOpen")
                        : t("settings.conflictResolved")
                    }
                  />
                  <span className="text-[15px] font-semibold text-[var(--loom-text)]">
                    {focusedConflict.workspaceName}
                  </span>
                  <span className="text-xs text-[var(--loom-text-muted)]">
                    {focusedConflict.agentLabel} · {focusedConflict.branch}
                  </span>
                </div>

                <SegmentedControl
                  size="sm"
                  value={effectiveConflictDiffMode}
                  onChange={setDiffViewMode}
                  options={[
                    { value: "turns", label: t("settings.diffTurns") },
                    ...(focusedConflict.fileDiff
                      ? [{ value: "file" as const, label: t("settings.diffFile") }]
                      : []),
                    ...(focusedConflict.configConflict
                      ? [{ value: "config" as const, label: t("settings.diffConfig") }]
                      : [])
                  ]}
                />
              </div>

              <button
                type="button"
                onClick={() => setAncestorExpanded((prev) => !prev)}
                className="flex w-full cursor-pointer items-center justify-between rounded-lg bg-[var(--loom-surface-subtle)] px-3.5 py-2.5 text-left text-xs text-[var(--loom-text-secondary)]"
              >
                <span>
                  {t("settings.forkOrigin", {
                    turn: focusedConflict.commonAncestor.turnNumber,
                    summary: focusedConflict.commonAncestor.summary
                  })}
                </span>
                {ancestorExpanded ? (
                  <ChevronDown className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
                ) : (
                  <ChevronRight className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
                )}
              </button>

              {ancestorExpanded && (
                <div className="px-1 font-mono text-xs text-[var(--loom-text-muted)]">
                  {focusedConflict.commonAncestor.checkpointRef}
                </div>
              )}

              {effectiveConflictDiffMode === "turns" && (
                <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
                  {[focusedConflict.branchA, focusedConflict.branchB].map((branch, idx) => (
                    <div
                      key={`${branch.deviceId}-${idx}`}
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
                              <span>{formatRelativeIso(turn.observedAt, locale)}</span>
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

              {effectiveConflictDiffMode === "file" && focusedConflict.fileDiff && (
                <div className="space-y-2">
                  <div className="font-mono text-xs text-[var(--loom-text-muted)]">
                    {focusedConflict.fileDiff.pathRef}
                  </div>
                  <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
                    <pre className="overflow-auto rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 font-mono text-xs">
                      {focusedConflict.fileDiff.leftCode}
                    </pre>
                    <pre className="overflow-auto rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 font-mono text-xs">
                      {focusedConflict.fileDiff.rightCode}
                    </pre>
                  </div>
                </div>
              )}

              {effectiveConflictDiffMode === "config" && focusedConflict.configConflict && (
                <YamlMergeViewer
                  leftDoc={focusedConflict.configConflict.leftYaml}
                  rightDoc={focusedConflict.configConflict.rightYaml}
                  heightClass="h-60"
                />
              )}

              <div className="flex flex-wrap items-center justify-end gap-2 border-t border-[var(--loom-border)] pt-4">
                <ActionButton
                  size="sm"
                  variant="ghost"
                  disabled={resolveConflictMutation.isPending}
                  onClick={() => void handleResolveConflict(focusedConflict.id, "keep_both")}
                >
                  <span>{t("settings.keepBoth")}</span>
                </ActionButton>
                <ActionButton
                  size="sm"
                  variant="secondary"
                  disabled={resolveConflictMutation.isPending}
                  onClick={() =>
                    void handleResolveConflict(focusedConflict.id, "select_baseline_a")
                  }
                >
                  <span>{t("settings.useBranchA")}</span>
                </ActionButton>
                <ActionButton
                  size="sm"
                  variant="secondary"
                  disabled={resolveConflictMutation.isPending}
                  onClick={() =>
                    void handleResolveConflict(focusedConflict.id, "select_baseline_b")
                  }
                >
                  <span>{t("settings.useBranchB")}</span>
                </ActionButton>
                <ActionButton
                  size="sm"
                  variant="primary"
                  disabled={resolveConflictMutation.isPending}
                  onClick={() =>
                    void handleResolveConflict(focusedConflict.id, "generate_fused_uhl")
                  }
                >
                  <span>{t("settings.fuseHandoff")}</span>
                </ActionButton>
              </div>
            </section>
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
                    openSettingsTab("general");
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
        title={t("sessions.restoreSnapshot")}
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
