import {
  AlertTriangle,
  ArrowLeft,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronsDownUp,
  ChevronsUpDown,
  Copy,
  Cpu,
  Download,
  Folder,
  GitFork,
  GitMerge,
  Link2,
  MessageSquare,
  MoreHorizontal,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  SlidersHorizontal,
  Sparkles
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  MaterializeAlignModal,
  type MaterializeModalTab
} from "../components/MaterializeAlignModal";
import {
  ActionButton,
  CopyActionButton,
  EmptyState,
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
  useOverviewQuery,
  usePeersQuery,
  useRefineSessionMutation,
  useResolveConflictMutation,
  useRestoreSnapshotMutation,
  useRoutesQuery,
  useSessionHandoffQuery,
  useSessionsQuery,
  useSettingsQuery,
  useSyncNowMutation,
  useWorkspacesQuery
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { copyTextToClipboard, formatRelativeIso } from "../lib/format";
import { localizeDaemonMessage, useI18n } from "../lib/i18n";
import { isZeroSelectionScope } from "../lib/routeHelpers";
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
type SessionGroupMode = "app" | "workspace" | "time";
type DetailTab = "summary" | "full";
type DayBucket = "today" | "yesterday" | "earlier";
type ConflictDiffMode = "turns" | "file" | "config";

interface WorkspaceGroupNode {
  key: string;
  workspaceId: string;
  name: string;
  sessions: SessionRecord[];
  latestTs: number;
  isStandalone: boolean;
}

interface AppGroupNode {
  key: string;
  adapterId: string;
  label: string;
  totalCount: number;
  latestTs: number;
  workspaces: WorkspaceGroupNode[];
  standaloneKey: string | null;
  standaloneSessions: SessionRecord[];
}

const STANDALONE_WORKSPACE_IDS = new Set([
  "default-workspace",
  "standalone",
  "unassigned",
  "unknown",
  "none"
]);

function isStandaloneWorkspace(workspaceId: string, workspaceName: string): boolean {
  const normalizedId = workspaceId.trim().toLowerCase();
  if (!normalizedId || STANDALONE_WORKSPACE_IDS.has(normalizedId)) {
    return true;
  }
  return workspaceName.trim().length === 0;
}

function isStandaloneSession(session: SessionRecord): boolean {
  if (session.isStandalone === true) {
    return true;
  }
  return isStandaloneWorkspace(session.workspaceId, session.workspaceName);
}

const LEGACY_UUID_PREFIX_RE =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\s*:\s*/i;

function normalizeComparableText(value: string): string {
  return value.trim().replace(/\s+/g, " ");
}

function formatDisplayTitle(rawTitle: string): string {
  const stripped = rawTitle.replace(LEGACY_UUID_PREFIX_RE, "").trim();
  return stripped || rawTitle.trim();
}

function hasVisibleBranch(session: SessionRecord, standalone: boolean): boolean {
  const branch = session.branch.trim();
  if (standalone || branch.length === 0) {
    return false;
  }
  return branch !== "main" || session.status === "forked";
}

function buildHandoffPreview(markdown: string, displayTitle: string): string {
  const normalizedTitle = normalizeComparableText(displayTitle);
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  while (lines.length > 0 && lines[0].trim().length === 0) {
    lines.shift();
  }
  if (lines.length > 1) {
    const firstHeading = lines[0].replace(/^#+\s*/, "");
    if (normalizeComparableText(firstHeading) === normalizedTitle) {
      lines.shift();
      while (lines.length > 0 && lines[0].trim().length === 0) {
        lines.shift();
      }
    }
  }
  const cleaned = lines.join("\n").trim();
  const content = cleaned || markdown.trim();
  const maxChars = 1200;
  if (content.length <= maxChars) {
    return content;
  }
  return `${content.slice(0, maxChars).trimEnd()}…`;
}

function parseSessionTimestamp(iso: string): number {
  const parsed = Date.parse(iso);
  return Number.isNaN(parsed) ? 0 : parsed;
}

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
  const openSourcesSubTab = useConsoleStore((s) => s.openSourcesSubTab);
  const openAdapterScopeEditor = useConsoleStore((s) => s.openAdapterScopeEditor);
  const openAddSessionWizard = useConsoleStore((s) => s.openAddSessionWizard);
  const openSettingsTab = useConsoleStore((s) => s.openSettingsTab);
  const pushToast = useConsoleStore((s) => s.pushToast);

  const clientRuntime = useMemo(() => detectClientRuntime(), []);

  const [viewMode, setViewMode] = useState<SessionsView>("list");
  const [groupMode, setGroupMode] = useState<SessionGroupMode>("app");
  const [manualGroupExpanded, setManualGroupExpanded] = useState<Record<string, boolean>>({});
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
  const [materializeTab, setMaterializeTab] = useState<MaterializeModalTab>("single");
  const [nearbyPeers, setNearbyPeers] = useState<DiscoveredLanPeer[]>([]);
  const autoDiscoveredRef = useRef(false);

  const [rollbackOpen, setRollbackOpen] = useState(false);

  const [dayFilter, setDayFilter] = useState<"all" | "today" | "yesterday">("all");
  const [workspaceFilter, setWorkspaceFilter] = useState("all");

  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const moreMenuRef = useRef<HTMLDivElement | null>(null);
  const sessionRowRefs = useRef<Map<string, HTMLButtonElement>>(new Map());

  const effectiveAdapterFilter = groupMode === "app" ? "all" : adapterFilter;

  const { data: health } = useHealthQuery();
  const { data: overview } = useOverviewQuery();
  const { data: adaptersData } = useAdaptersQuery();
  const { data: peersData } = usePeersQuery();
  const { data: routesData } = useRoutesQuery();
  const { data: conflictsData } = useConflictsQuery();
  const { data: settings } = useSettingsQuery();
  const { data: workspacesData } = useWorkspacesQuery();
  const { data: filteredSessions } = useSessionsQuery({
    deviceId: deviceFilter,
    adapterId: effectiveAdapterFilter,
    query: globalQuery
  });

  const syncNowMutation = useSyncNowMutation();
  const refineMutation = useRefineSessionMutation();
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
  const onlinePeerCount = (peersData?.peers ?? []).filter((p) => p.online).length;
  const zeroSelectedAdapter =
    (adaptersData?.adapters ?? []).find((a) => isZeroSelectionScope(a.syncScope)) ?? null;
  const activeRoutes = (routesData?.routes ?? []).filter((r) => !r.deleted);
  const syncFlowBlocked =
    (peerCount > 0 &&
      (peersData?.peers ?? []).every(
        (p) => p.policy?.direction === "paused" || p.policy?.direction === "send_only"
      )) ||
    (activeRoutes.length > 0 && activeRoutes.every((r) => r.direction === "paused"));
  const filteredInboundPeersCount = useMemo(
    () =>
      (peersData?.peers ?? []).filter(
        (p) =>
          p.policy && (p.policy.direction === "send_only" || p.policy.direction === "paused")
      ).length,
    [peersData?.peers]
  );

  const searchActive = globalQuery.trim().length > 0;
  const hasActiveFilter =
    searchActive || deviceFilter !== "all" || effectiveAdapterFilter !== "all";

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
    if ((adapterOptions.length <= 1 || groupMode === "app") && adapterFilter !== "all") {
      setAdapterFilter("all");
    }
  }, [adapterFilter, adapterOptions.length, groupMode]);

  const appTree = useMemo<AppGroupNode[]>(() => {
    const appMap = new Map<
      string,
      {
        key: string;
        adapterId: string;
        label: string;
        totalCount: number;
        latestTs: number;
        workspaceMap: Map<string, WorkspaceGroupNode>;
        standaloneSessions: SessionRecord[];
      }
    >();

    for (const session of visibleSessions) {
      const adapterId = session.adapterId.trim() || session.agentLabel.trim() || "unknown";
      const label = session.agentLabel.trim() || adapterId;
      const appKey = `app:${adapterId}`;
      const ts = parseSessionTimestamp(session.updatedAt);

      let appBucket = appMap.get(adapterId);
      if (!appBucket) {
        appBucket = {
          key: appKey,
          adapterId,
          label,
          totalCount: 0,
          latestTs: ts,
          workspaceMap: new Map(),
          standaloneSessions: []
        };
        appMap.set(adapterId, appBucket);
      }

      appBucket.totalCount += 1;
      if (ts > appBucket.latestTs) {
        appBucket.latestTs = ts;
      }

      if (isStandaloneSession(session)) {
        appBucket.standaloneSessions.push(session);
      } else {
        const wsId = session.workspaceId.trim() || session.workspaceName.trim();
        const wsName = session.workspaceName.trim() || wsId;
        const wsKey = `${appKey}:ws:${wsId}`;
        let wsBucket = appBucket.workspaceMap.get(wsId);
        if (!wsBucket) {
          wsBucket = {
            key: wsKey,
            workspaceId: wsId,
            name: wsName,
            sessions: [],
            latestTs: ts,
            isStandalone: false
          };
          appBucket.workspaceMap.set(wsId, wsBucket);
        }
        wsBucket.sessions.push(session);
        if (ts > wsBucket.latestTs) {
          wsBucket.latestTs = ts;
        }
      }
    }

    const apps: AppGroupNode[] = Array.from(appMap.values()).map((bucket) => {
      const workspaces = Array.from(bucket.workspaceMap.values())
        .map((ws) => ({
          ...ws,
          sessions: [...ws.sessions].sort(
            (a, b) => parseSessionTimestamp(b.updatedAt) - parseSessionTimestamp(a.updatedAt)
          )
        }))
        .sort((a, b) => b.latestTs - a.latestTs || a.name.localeCompare(b.name));

      const standaloneSessions = [...bucket.standaloneSessions].sort(
        (a, b) => parseSessionTimestamp(b.updatedAt) - parseSessionTimestamp(a.updatedAt)
      );

      return {
        key: bucket.key,
        adapterId: bucket.adapterId,
        label: bucket.label,
        totalCount: bucket.totalCount,
        latestTs: bucket.latestTs,
        workspaces,
        standaloneKey: standaloneSessions.length > 0 ? `${bucket.key}:standalone` : null,
        standaloneSessions
      };
    });

    apps.sort((a, b) => b.latestTs - a.latestTs || a.label.localeCompare(b.label));
    return apps;
  }, [visibleSessions]);

  const workspaceGroups = useMemo<WorkspaceGroupNode[]>(() => {
    const wsMap = new Map<string, WorkspaceGroupNode>();
    const standaloneSessions: SessionRecord[] = [];
    let standaloneLatestTs = 0;

    for (const session of visibleSessions) {
      const ts = parseSessionTimestamp(session.updatedAt);
      if (isStandaloneSession(session)) {
        standaloneSessions.push(session);
        if (ts > standaloneLatestTs) {
          standaloneLatestTs = ts;
        }
        continue;
      }
      const wsId = session.workspaceId.trim() || session.workspaceName.trim();
      const wsName = session.workspaceName.trim() || wsId;
      let wsBucket = wsMap.get(wsId);
      if (!wsBucket) {
        wsBucket = {
          key: `ws:${wsId}`,
          workspaceId: wsId,
          name: wsName,
          sessions: [],
          latestTs: ts,
          isStandalone: false
        };
        wsMap.set(wsId, wsBucket);
      }
      wsBucket.sessions.push(session);
      if (ts > wsBucket.latestTs) {
        wsBucket.latestTs = ts;
      }
    }

    const groups = Array.from(wsMap.values())
      .map((ws) => ({
        ...ws,
        sessions: [...ws.sessions].sort(
          (a, b) => parseSessionTimestamp(b.updatedAt) - parseSessionTimestamp(a.updatedAt)
        )
      }))
      .sort((a, b) => b.latestTs - a.latestTs || a.name.localeCompare(b.name));

    if (standaloneSessions.length > 0) {
      groups.push({
        key: "ws:standalone",
        workspaceId: "standalone",
        name: t("sessions.standaloneGroup"),
        sessions: [...standaloneSessions].sort(
          (a, b) => parseSessionTimestamp(b.updatedAt) - parseSessionTimestamp(a.updatedAt)
        ),
        latestTs: standaloneLatestTs,
        isStandalone: true
      });
    }

    return groups;
  }, [t, visibleSessions]);

  const timeGroups = useMemo(() => {
    const buckets: Record<DayBucket, SessionRecord[]> = {
      today: [],
      yesterday: [],
      earlier: []
    };
    const sorted = [...visibleSessions].sort(
      (a, b) => parseSessionTimestamp(b.updatedAt) - parseSessionTimestamp(a.updatedAt)
    );
    for (const session of sorted) {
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

  const { activeCollapsibleKeys, topLevelCollapsibleKeys } = useMemo(() => {
    if (groupMode === "app") {
      const allKeys: string[] = [];
      const topKeys: string[] = [];
      for (const app of appTree) {
        topKeys.push(app.key);
        allKeys.push(app.key);
        for (const ws of app.workspaces) {
          allKeys.push(ws.key);
        }
        if (app.standaloneKey) {
          allKeys.push(app.standaloneKey);
        }
      }
      return { activeCollapsibleKeys: allKeys, topLevelCollapsibleKeys: topKeys };
    }
    if (groupMode === "workspace") {
      const keys = workspaceGroups.map((group) => group.key);
      return { activeCollapsibleKeys: keys, topLevelCollapsibleKeys: keys };
    }
    return { activeCollapsibleKeys: [] as string[], topLevelCollapsibleKeys: [] as string[] };
  }, [appTree, groupMode, workspaceGroups]);

  const autoCollapsedKeys = useMemo(() => {
    const result = new Set<string>();
    if (visibleSessions.length <= 15 || searchActive) {
      return result;
    }
    if (groupMode === "app") {
      const candidates: Array<{ key: string; latestTs: number }> = [];
      for (const app of appTree) {
        for (const ws of app.workspaces) {
          candidates.push({ key: ws.key, latestTs: ws.latestTs });
        }
        if (app.standaloneKey && app.standaloneSessions.length > 0) {
          const standaloneLatestTs = app.standaloneSessions.reduce(
            (maxTs, session) => Math.max(maxTs, parseSessionTimestamp(session.updatedAt)),
            0
          );
          candidates.push({ key: app.standaloneKey, latestTs: standaloneLatestTs });
        }
      }
      candidates.sort((a, b) => b.latestTs - a.latestTs);
      for (let index = 3; index < candidates.length; index += 1) {
        result.add(candidates[index].key);
      }
    } else if (groupMode === "workspace") {
      const candidates = workspaceGroups
        .map((group) => ({ key: group.key, latestTs: group.latestTs }))
        .sort((a, b) => b.latestTs - a.latestTs);
      for (let index = 3; index < candidates.length; index += 1) {
        result.add(candidates[index].key);
      }
    }
    return result;
  }, [appTree, groupMode, searchActive, visibleSessions.length, workspaceGroups]);

  const selectedGroupKeys = useMemo(() => {
    const keys = new Set<string>();
    const target = selectedId
      ? (visibleSessions.find((item) => item.id === selectedId) ?? null)
      : null;
    if (!target) {
      return keys;
    }
    const appId = target.adapterId.trim() || target.agentLabel.trim() || "unknown";
    const appKey = `app:${appId}`;
    keys.add(appKey);
    if (isStandaloneSession(target)) {
      keys.add(`${appKey}:standalone`);
      keys.add("ws:standalone");
    } else {
      const wsId = target.workspaceId.trim() || target.workspaceName.trim();
      keys.add(`${appKey}:ws:${wsId}`);
      keys.add(`ws:${wsId}`);
    }
    return keys;
  }, [selectedId, visibleSessions]);

  const isGroupExpanded = useCallback(
    (key: string) => {
      if (searchActive) {
        return true;
      }
      if (key in manualGroupExpanded) {
        return manualGroupExpanded[key];
      }
      if (selectedGroupKeys.has(key)) {
        return true;
      }
      return !autoCollapsedKeys.has(key);
    },
    [autoCollapsedKeys, manualGroupExpanded, searchActive, selectedGroupKeys]
  );

  const hasAnyCollapsed =
    !searchActive && activeCollapsibleKeys.some((key) => !isGroupExpanded(key));

  const hasAutoCollapsedGroups = useMemo(() => {
    if (
      (groupMode !== "app" && groupMode !== "workspace") ||
      autoCollapsedKeys.size === 0 ||
      searchActive
    ) {
      return false;
    }
    for (const key of autoCollapsedKeys) {
      if (!isGroupExpanded(key)) {
        return true;
      }
    }
    return false;
  }, [autoCollapsedKeys, groupMode, isGroupExpanded, searchActive]);

  const toggleGroupCollapse = (key: string) => {
    if (searchActive) {
      return;
    }
    const currentlyExpanded = isGroupExpanded(key);
    setManualGroupExpanded((prev) => ({
      ...prev,
      [key]: !currentlyExpanded
    }));
  };

  const handleToggleExpandAll = () => {
    if (searchActive || activeCollapsibleKeys.length === 0) {
      return;
    }
    setManualGroupExpanded((prev) => {
      const next = { ...prev };
      if (hasAnyCollapsed) {
        for (const key of activeCollapsibleKeys) {
          next[key] = true;
        }
      } else {
        for (const key of topLevelCollapsibleKeys) {
          next[key] = false;
        }
      }
      return next;
    });
  };

  const displayedSessions = useMemo<SessionRecord[]>(() => {
    const flat: SessionRecord[] = [];
    if (groupMode === "app") {
      for (const app of appTree) {
        if (!isGroupExpanded(app.key)) {
          continue;
        }
        for (const ws of app.workspaces) {
          if (isGroupExpanded(ws.key)) {
            flat.push(...ws.sessions);
          }
        }
        if (app.standaloneKey && isGroupExpanded(app.standaloneKey)) {
          flat.push(...app.standaloneSessions);
        }
      }
      return flat;
    }
    if (groupMode === "workspace") {
      for (const group of workspaceGroups) {
        if (isGroupExpanded(group.key)) {
          flat.push(...group.sessions);
        }
      }
      return flat;
    }
    for (const group of timeGroups) {
      flat.push(...group.items);
    }
    return flat;
  }, [appTree, groupMode, isGroupExpanded, timeGroups, workspaceGroups]);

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
        setSelectedId(displayedSessions[0]?.id ?? visibleSessions[0].id);
      }
    }
  }, [allSessions, displayedSessions, hasActiveFilter, selectedId, visibleSessions]);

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
    return displayedSessions[0] ?? visibleSessions[0] ?? null;
  }, [allSessions, displayedSessions, hasActiveFilter, selectedId, visibleSessions]);

  const { data: handoffData, isLoading: handoffLoading } = useSessionHandoffQuery(
    selectedSession?.id ?? null
  );

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setMobileDetailOpen(false);
        setViewMode("list");
        setTimeout(() => {
          searchInputRef.current?.focus();
        }, 0);
        return;
      }

      if (clientRuntime.isMobileClient) {
        return;
      }

      const anyModalOpen =
        conflictsModalOpen || materializeOpen || refineOpen || rollbackOpen;
      if (viewMode !== "list" || anyModalOpen) {
        return;
      }

      const target = event.target as HTMLElement | null;
      const tagName = target?.tagName.toLowerCase();
      const isFormField =
        tagName === "input" ||
        tagName === "textarea" ||
        tagName === "select" ||
        Boolean(target?.isContentEditable);

      if (event.key === "Escape") {
        if (target === searchInputRef.current) {
          if (globalQuery.length > 0) {
            event.preventDefault();
            setGlobalQuery("");
          }
          return;
        }
        if (!isFormField && !moreMenuOpen && mobileDetailOpen) {
          event.preventDefault();
          setMobileDetailOpen(false);
        }
        return;
      }

      if (
        isFormField ||
        moreMenuOpen ||
        event.metaKey ||
        event.ctrlKey ||
        event.altKey ||
        displayedSessions.length === 0
      ) {
        return;
      }

      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        const currentIndex = selectedSession
          ? displayedSessions.findIndex((item) => item.id === selectedSession.id)
          : -1;
        const nextIndex =
          event.key === "ArrowDown"
            ? currentIndex < 0
              ? 0
              : Math.min(displayedSessions.length - 1, currentIndex + 1)
            : currentIndex < 0
              ? displayedSessions.length - 1
              : Math.max(0, currentIndex - 1);
        const nextSession = displayedSessions[nextIndex];
        if (nextSession) {
          setSelectedId(nextSession.id);
          sessionRowRefs.current.get(nextSession.id)?.scrollIntoView({ block: "nearest" });
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    clientRuntime.isMobileClient,
    conflictsModalOpen,
    displayedSessions,
    globalQuery,
    materializeOpen,
    mobileDetailOpen,
    moreMenuOpen,
    refineOpen,
    rollbackOpen,
    selectedSession,
    setGlobalQuery,
    viewMode
  ]);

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
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail:
          err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const handleOpenMaterializeModal = (
    session: SessionRecord,
    initialTab: MaterializeModalTab = "single"
  ) => {
    setMaterializeTab(isStandaloneSession(session) ? "single" : initialTab);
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
            ? localizeDaemonMessage(err.message, locale)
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
    const appId = matched.adapterId.trim() || matched.agentLabel.trim() || "unknown";
    const appKey = `app:${appId}`;
    const wsId = matched.workspaceId.trim() || matched.workspaceName.trim();
    const keysToExpand = isStandaloneSession(matched)
      ? [appKey, `${appKey}:standalone`, "ws:standalone"]
      : [appKey, `${appKey}:ws:${wsId}`, `ws:${wsId}`];
    setManualGroupExpanded((prev) => {
      let changed = false;
      const next = { ...prev };
      for (const key of keysToExpand) {
        if (next[key] !== true) {
          next[key] = true;
          changed = true;
        }
      }
      return changed ? next : prev;
    });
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
            ? localizeDaemonMessage(err.message, locale)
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
        detail:
          err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const openRefineModal = () => {
    setRefineResult(null);
    setApproveOutbound(false);
    setRefineOpen(true);
  };

  const renderDeliveryStatusCapsule = (session: SessionRecord) => {
    const status = session.deliveryStatus;
    if (!status || status === "library_only") {
      return null;
    }
    if (status === "written_native") {
      return (
        <span
          title={session.deliveryTargetPath ?? undefined}
          className="inline-flex items-center gap-1.5 rounded-full bg-[var(--loom-success-soft)] px-2.5 py-0.5 text-xs font-medium text-[var(--loom-success)]"
        >
          <Check className="h-3 w-3 shrink-0" />
          <span>{t("delivery.statusWrittenNative")}</span>
        </span>
      );
    }
    if (status === "written_handoff") {
      return (
        <span
          title={session.deliveryTargetPath ?? undefined}
          className="inline-flex items-center gap-1.5 rounded-full bg-[var(--loom-info-soft)] px-2.5 py-0.5 text-xs font-medium text-[var(--loom-info)]"
        >
          <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--loom-info)]" />
          <span>{t("delivery.statusWrittenHandoff")}</span>
        </span>
      );
    }
    if (status === "waiting_mapping") {
      return (
        <span className="inline-flex flex-wrap items-center gap-1.5">
          <span className="inline-flex items-center gap-1.5 rounded-full bg-[var(--loom-warn-soft)] px-2.5 py-0.5 text-xs font-medium text-[var(--loom-warn)]">
            <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--loom-warn)]" />
            <span>{t("delivery.statusWaitingMapping")}</span>
          </span>
          <button
            type="button"
            onClick={() => openSourcesSubTab("apps", { expandProjects: true })}
            className="inline-flex min-h-[44px] cursor-pointer items-center rounded-full border border-[var(--loom-warn)]/35 bg-[var(--loom-surface)] px-2.5 py-0.5 text-xs font-medium text-[var(--loom-warn)] transition-colors hover:bg-[var(--loom-warn-soft)] sm:min-h-[22px]"
          >
            {t("sessions.bindMissingDirBtn")}
          </button>
        </span>
      );
    }
    if (status === "waiting_ai_review") {
      return (
        <span className="inline-flex items-center gap-1.5 rounded-full bg-[var(--loom-accent-soft)] px-2.5 py-0.5 text-xs font-medium text-[var(--loom-accent-text)]">
          <Sparkles className="h-3 w-3 shrink-0" />
          <span>{t("delivery.statusWaitingAi")}</span>
        </span>
      );
    }
    if (status === "queued_running") {
      return (
        <span className="inline-flex items-center gap-1.5 rounded-full bg-[var(--loom-info-soft)] px-2.5 py-0.5 text-xs font-medium text-[var(--loom-info)]">
          <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--loom-info)]" />
          <span>{t("delivery.statusQueuedRunning")}</span>
        </span>
      );
    }
    return null;
  };

  const renderSessionDetail = (session: SessionRecord) => {
    const status = sessionStatusMeta(session.status, locale);
    const standalone = isStandaloneSession(session);
    const scopeLabel = standalone ? t("sessions.standaloneLabel") : session.workspaceName.trim();
    const displayTitle = formatDisplayTitle(session.title);
    const branchLabel = session.branch.trim();
    const showBranch = hasVisibleBranch(session, standalone);
    const isLocalDevice = Boolean(localDeviceId && session.deviceId === localDeviceId);
    const refinerEnabled = Boolean(settings?.refiner.enabled);
    const showAlignAction = !standalone && (session.multiDeviceCount ?? 0) > 1;
    const showMoreMenu =
      Boolean(handoffData?.mcpResourceUri) || !refinerEnabled || Boolean(session.latestSnapshotId);
    const fullRecordContent = handoffData
      ? handoffFormat === "markdown"
        ? handoffData.markdown
        : JSON.stringify(handoffData.jsonPayload, null, 2)
      : session.summary;

    const normalizedTitle = normalizeComparableText(displayTitle);
    const normalizedRawTitle = normalizeComparableText(session.title);
    const cleanedSummary = formatDisplayTitle(session.summary ?? "");
    const normalizedSummary = normalizeComparableText(cleanedSummary);
    const summaryDistinct =
      normalizedSummary.length > 0 &&
      normalizedSummary !== normalizedTitle &&
      normalizedSummary !== normalizedRawTitle;
    const seenHighlights = new Set<string>();
    const distinctHighlights = (handoffData?.jsonPayload?.highlights ?? []).filter((item) => {
      const normalizedItem = normalizeComparableText(item);
      if (
        normalizedItem.length === 0 ||
        normalizedItem === normalizedTitle ||
        normalizedItem === normalizedRawTitle ||
        normalizedItem === normalizedSummary ||
        seenHighlights.has(normalizedItem)
      ) {
        return false;
      }
      seenHighlights.add(normalizedItem);
      return true;
    });
    const seenTasks = new Set<string>();
    const openTasks = (handoffData?.jsonPayload?.openTasks ?? []).filter((item) => {
      const normalizedItem = normalizeComparableText(item);
      if (normalizedItem.length === 0 || seenTasks.has(normalizedItem)) {
        return false;
      }
      seenTasks.add(normalizedItem);
      return true;
    });
    const showSummarySection =
      summaryDistinct || Boolean(!session.canResumeLocally && session.resumeBlockedReason);
    const hasStructuredSummary =
      showSummarySection || distinctHighlights.length > 0 || openTasks.length > 0;
    const handoffPreview =
      !hasStructuredSummary && handoffData?.markdown?.trim()
        ? buildHandoffPreview(handoffData.markdown, displayTitle)
        : "";

    return (
      <div className="space-y-6">
        <div>
          <div className="mb-2 flex flex-wrap items-center gap-x-2.5 gap-y-1.5 text-xs font-medium text-[var(--loom-text-muted)]">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="inline-flex items-center gap-1">
                <Cpu className="h-3.5 w-3.5 shrink-0" />
                <span>{session.agentLabel}</span>
              </span>
              <ChevronRight className="h-3.5 w-3.5 shrink-0 text-[var(--loom-border-strong)]" />
              <span className="inline-flex items-center gap-1">
                {standalone ? (
                  <MessageSquare className="h-3.5 w-3.5 shrink-0" />
                ) : (
                  <Folder className="h-3.5 w-3.5 shrink-0" />
                )}
                <span>{scopeLabel}</span>
              </span>
            </div>
            {renderDeliveryStatusCapsule(session)}
          </div>
          <h2 className="break-words [overflow-wrap:anywhere] text-[18px] leading-snug font-semibold tracking-tight text-[var(--loom-text)]">
            {displayTitle}
          </h2>
          <div className="mt-2.5 flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[13px] text-[var(--loom-text-secondary)]">
            <StatusDot tone={status.tone} label={status.label} />
            {showBranch && (
              <>
                <span className="text-[var(--loom-border-strong)]">·</span>
                <span className="font-mono text-xs">{branchLabel}</span>
              </>
            )}
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span className="inline-flex items-center gap-1.5">
              <span>{session.deviceName}</span>
              {isLocalDevice && (
                <span className="rounded bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 text-xs font-medium text-[var(--loom-text-secondary)]">
                  {t("sessions.localDeviceBadge")}
                </span>
              )}
            </span>
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span>{t("sessions.turns", { count: session.turnCount })}</span>
            <span className="text-[var(--loom-border-strong)]">·</span>
            <span className="text-[var(--loom-text-muted)]">
              {formatRelativeIso(session.updatedAt, locale)}
            </span>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <ActionButton
            variant="primary"
            disabled={!handoffData && !session.summary}
            onClick={() => void handleQuickCopyHandoff()}
            className="min-h-[44px] sm:min-h-9"
          >
            {copiedQuick ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
            <span>{copiedQuick ? t("common.copied") : t("sessions.copyHandoff")}</span>
          </ActionButton>

          <ActionButton
            variant="secondary"
            onClick={() => handleOpenMaterializeModal(session, "single")}
            className="min-h-[44px] sm:min-h-9"
          >
            <Download className="h-3.5 w-3.5" />
            <span>{t("sessions.materialize")}</span>
          </ActionButton>

          {showAlignAction && (
            <ActionButton
              variant="ghost"
              onClick={() => handleOpenMaterializeModal(session, "align")}
              className="min-h-[44px] border-[var(--loom-border)] sm:min-h-9"
            >
              <GitMerge className="h-3.5 w-3.5" />
              <span>{t("sessions.alignAction")}</span>
            </ActionButton>
          )}

          {refinerEnabled && (
            <ActionButton
              variant="ghost"
              onClick={openRefineModal}
              className="min-h-[44px] sm:min-h-9"
            >
              <Sparkles className="h-3.5 w-3.5" />
              <span>{t("sessions.refine")}</span>
            </ActionButton>
          )}

          {session.forkConflictId && (
            <ActionButton
              variant="ghost"
              onClick={() => openConflictsModal(session.forkConflictId)}
              className="min-h-[44px] border-[var(--loom-warn)]/30 bg-[var(--loom-warn-soft)] text-[var(--loom-warn)] hover:bg-[var(--loom-warn-soft)] hover:text-[var(--loom-warn)] sm:min-h-9"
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
                className="min-h-[44px] px-2.5 sm:min-h-9"
              >
                <MoreHorizontal className="h-4 w-4" />
              </ActionButton>
              {moreMenuOpen && (
                <div className="loom-surface absolute top-full right-0 z-20 mt-1.5 w-48 rounded-lg py-1 shadow-lg sm:right-auto sm:left-0">
                  {handoffData?.mcpResourceUri && (
                    <button
                      type="button"
                      onClick={() => {
                        setMoreMenuOpen(false);
                        void handleCopyResourceUri();
                      }}
                      className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left text-[13px] text-[var(--loom-text)] hover:bg-[var(--loom-surface-subtle)]"
                    >
                      {copiedUri ? (
                        <Check className="h-3.5 w-3.5 shrink-0 text-[var(--loom-success)]" />
                      ) : (
                        <Link2 className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                      )}
                      <span>{copiedUri ? t("common.copied") : t("sessions.copyResourceUri")}</span>
                    </button>
                  )}
                  {!refinerEnabled && (
                    <button
                      type="button"
                      onClick={() => {
                        setMoreMenuOpen(false);
                        openRefineModal();
                      }}
                      className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left text-[13px] text-[var(--loom-text)] hover:bg-[var(--loom-surface-subtle)]"
                    >
                      <Sparkles className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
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
                      <RotateCcw className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                      <span>{t("sessions.restoreSnapshot")}</span>
                    </button>
                  )}
                </div>
              )}
            </div>
          )}
        </div>

        <div className="space-y-6 border-t border-[var(--loom-border)] pt-6">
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
            <div className="space-y-6">
              {showSummarySection && (
                <div>
                  {summaryDistinct && (
                    <>
                      <h3 className="text-xs font-medium text-[var(--loom-text-muted)]">
                        {t("sessions.summary")}
                      </h3>
                      <p className="mt-2 break-words text-[14px] leading-relaxed text-[var(--loom-text)]">
                        {cleanedSummary}
                      </p>
                    </>
                  )}
                  {!session.canResumeLocally && session.resumeBlockedReason && (
                    <p
                      className={`${summaryDistinct ? "mt-2.5" : ""} text-[13px] text-[var(--loom-warn)]`}
                    >
                      {session.resumeBlockedReason}
                    </p>
                  )}
                </div>
              )}

              {distinctHighlights.length > 0 && (
                <div>
                  <h3 className="text-xs font-medium text-[var(--loom-text-muted)]">
                    {t("sessions.highlights")}
                  </h3>
                  <ul className="mt-2.5 space-y-2.5 text-[13.5px] leading-relaxed text-[var(--loom-text-secondary)]">
                    {distinctHighlights.map((item) => (
                      <li key={item} className="flex items-start gap-2.5">
                        <span className="mt-2 h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--loom-border-strong)]" />
                        <span className="break-words">{item}</span>
                      </li>
                    ))}
                  </ul>
                </div>
              )}

              {openTasks.length > 0 && (
                <div>
                  <h3 className="text-xs font-medium text-[var(--loom-text-muted)]">
                    {t("sessions.openTasks")}
                  </h3>
                  <ul className="mt-2.5 space-y-2.5 text-[13.5px] leading-relaxed text-[var(--loom-text-secondary)]">
                    {openTasks.map((task) => (
                      <li key={task} className="flex items-start gap-2.5">
                        <span className="mt-1.5 h-3.5 w-3.5 shrink-0 rounded border border-[var(--loom-border-strong)]" />
                        <span className="break-words">{task}</span>
                      </li>
                    ))}
                  </ul>
                </div>
              )}

              {!hasStructuredSummary && handoffPreview && (
                <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55 p-4 sm:p-5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <h3 className="text-xs font-medium text-[var(--loom-text-muted)]">
                      {t("sessions.handoffPreview")}
                    </h3>
                    <button
                      type="button"
                      onClick={() => setDetailTab("full")}
                      className="inline-flex cursor-pointer items-center gap-1 text-xs font-medium text-[var(--loom-accent-text)] transition-colors hover:underline"
                    >
                      <span>{t("sessions.viewFullRecord")}</span>
                      <ChevronRight className="h-3.5 w-3.5" />
                    </button>
                  </div>
                  <div className="loom-scrollbar mt-3 max-h-72 overflow-y-auto whitespace-pre-wrap break-words text-[13.5px] leading-relaxed text-[var(--loom-text-secondary)]">
                    {handoffPreview}
                  </div>
                </div>
              )}

              {!hasStructuredSummary && !handoffPreview && (
                <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/40 px-4 py-4 text-xs text-[var(--loom-text-muted)]">
                  {handoffLoading ? (
                    <span>{locale === "en" ? "Loading..." : "加载中..."}</span>
                  ) : (
                    <button
                      type="button"
                      onClick={() => setDetailTab("full")}
                      className="inline-flex cursor-pointer items-center gap-1 font-medium text-[var(--loom-accent-text)] transition-colors hover:underline"
                    >
                      <span>{t("sessions.viewFullRecord")}</span>
                      <ChevronRight className="h-3.5 w-3.5" />
                    </button>
                  )}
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

  const renderSessionRow = (session: SessionRecord, mode: SessionGroupMode) => {
    const active = selectedSession?.id === session.id;
    const status = sessionStatusMeta(session.status, locale);
    const standalone = isStandaloneSession(session);
    const scopeLabel = standalone ? t("sessions.standaloneLabel") : session.workspaceName.trim();
    const displayTitle = formatDisplayTitle(session.title);
    const branchLabel = session.branch.trim();
    const isLocal = Boolean(localDeviceId && session.deviceId === localDeviceId);
    const showBranch = hasVisibleBranch(session, standalone);
    const paddingClass =
      mode === "time"
        ? "px-4 py-3 sm:px-5"
        : "px-3.5 py-3 sm:px-4";

    return (
      <button
        key={session.id}
        ref={(el) => {
          if (el) {
            sessionRowRefs.current.set(session.id, el);
          } else {
            sessionRowRefs.current.delete(session.id);
          }
        }}
        type="button"
        aria-current={active ? "true" : undefined}
        onClick={() => {
          setSelectedId(session.id);
          if (typeof window !== "undefined" && window.innerWidth < 1024) {
            setMobileDetailOpen(true);
          }
        }}
        className={`flex min-h-[52px] w-full cursor-pointer flex-col justify-center border-b border-l-2 border-b-[var(--loom-border)] text-left transition-colors ${paddingClass} ${
          active
            ? "border-l-[var(--loom-accent)] bg-[var(--loom-selection)]"
            : "border-l-transparent hover:bg-[var(--loom-surface-subtle)]/70"
        }`}
      >
        <div className="flex w-full items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2">
            <StatusDot tone={status.tone} />
            <span className="truncate text-[13.5px] font-medium text-[var(--loom-text)]">
              {displayTitle}
            </span>
          </div>
          <span className="shrink-0 text-xs text-[var(--loom-text-muted)]">
            {formatRelativeIso(session.updatedAt, locale)}
          </span>
        </div>

        {mode === "app" ? (
          <div className="mt-1.5 flex w-full items-center gap-1.5 pl-4 text-xs text-[var(--loom-text-muted)]">
            <span className="truncate">{session.deviceName}</span>
            {isLocal && (
              <span className="shrink-0 rounded bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 text-xs font-medium text-[var(--loom-text-secondary)]">
                {t("sessions.localDeviceBadge")}
              </span>
            )}
            <span className="shrink-0">·</span>
            <span className="shrink-0">{t("sessions.turns", { count: session.turnCount })}</span>
            {showBranch && (
              <>
                <span className="shrink-0">·</span>
                <span className="truncate font-mono text-xs">{branchLabel}</span>
              </>
            )}
          </div>
        ) : mode === "workspace" ? (
          <div className="mt-1.5 flex w-full items-center gap-1.5 pl-4 text-xs text-[var(--loom-text-muted)]">
            <span className="truncate">
              {session.agentLabel} · {session.deviceName}
            </span>
            {isLocal && (
              <span className="shrink-0 rounded bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 text-xs font-medium text-[var(--loom-text-secondary)]">
                {t("sessions.localDeviceBadge")}
              </span>
            )}
            <span className="shrink-0">·</span>
            <span className="shrink-0">{t("sessions.turns", { count: session.turnCount })}</span>
            {showBranch && (
              <>
                <span className="shrink-0">·</span>
                <span className="truncate font-mono text-xs">{branchLabel}</span>
              </>
            )}
          </div>
        ) : (
          <div className="mt-1.5 flex w-full items-center gap-1.5 pl-4 text-xs text-[var(--loom-text-muted)]">
            <span className="truncate">
              {session.agentLabel} · {scopeLabel} · {session.deviceName}
            </span>
            {isLocal && (
              <span className="shrink-0 rounded bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 text-xs font-medium text-[var(--loom-text-secondary)]">
                {t("sessions.localDeviceBadge")}
              </span>
            )}
          </div>
        )}
      </button>
    );
  };

  const openForks = overview?.activeForkCount ?? 0;
  const pendingQueue = overview?.pendingApplyQueue ?? [];
  const showMobileDetail = mobileDetailOpen && Boolean(selectedSession);
  const shortcutLabel = clientRuntime.clientOs === "macos" ? "⌘K" : "Ctrl K";
  const selectedScopeLabel = selectedSession
    ? isStandaloneSession(selectedSession)
      ? t("sessions.standaloneLabel")
      : selectedSession.workspaceName.trim()
    : "";

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {showMobileDetail && selectedSession && (
        <div className="flex min-h-0 flex-1 flex-col bg-[var(--loom-surface)] lg:hidden">
          <div className="sticky top-0 z-20 flex h-12 shrink-0 items-center justify-between gap-3 border-b border-[var(--loom-border)] bg-[var(--loom-surface)]/95 px-4 backdrop-blur-xs">
            <button
              type="button"
              onClick={() => setMobileDetailOpen(false)}
              className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-md py-1 pr-2 text-[13px] font-medium text-[var(--loom-text)] hover:text-[var(--loom-accent-text)]"
            >
              <ArrowLeft className="h-4 w-4" />
              <span>{t("sessions.backToList")}</span>
            </button>
            <span className="truncate text-xs text-[var(--loom-text-muted)]">
              {selectedSession.agentLabel} › {selectedScopeLabel}
            </span>
          </div>
          <div className="loom-scrollbar flex-1 overflow-y-auto px-5 py-6 sm:px-7">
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
              variant="secondary"
              size="sm"
              onClick={() => openAddSessionWizard()}
            >
              <Plus className="h-3.5 w-3.5" />
              <span>{t("sources.addSessionBtn")}</span>
            </ActionButton>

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
              <div className="flex shrink-0 flex-col gap-2 border-b border-[var(--loom-border)] px-4 py-2.5 sm:flex-row sm:flex-wrap sm:items-center sm:px-5 lg:px-6">
                <div className="relative w-full sm:min-w-[200px] sm:max-w-xs sm:flex-1">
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
                    <kbd className="pointer-events-none absolute top-1/2 right-2 hidden -translate-y-1/2 rounded border border-[var(--loom-border)] bg-[var(--loom-surface)] px-1.5 py-0.5 font-mono text-xs text-[var(--loom-text-muted)] sm:inline-flex">
                      {shortcutLabel}
                    </kbd>
                  )}
                </div>

                <div className="flex flex-wrap items-center gap-2 sm:contents">
                  <SegmentedControl
                    size="sm"
                    value={groupMode}
                    onChange={setGroupMode}
                    options={[
                      { value: "app", label: t("sessions.groupByApp") },
                      { value: "workspace", label: t("sessions.groupByWorkspace") },
                      { value: "time", label: t("sessions.groupByTime") }
                    ]}
                  />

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

                  {adapterOptions.length > 1 && groupMode !== "app" && (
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

                  {(groupMode === "app" || groupMode === "workspace") &&
                    activeCollapsibleKeys.length > 0 && (
                      <button
                        type="button"
                        disabled={searchActive}
                        onClick={handleToggleExpandAll}
                        className="ml-auto inline-flex h-8 shrink-0 cursor-pointer items-center gap-1 rounded-lg px-2 text-xs font-medium text-[var(--loom-text-muted)] transition-colors hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)] disabled:cursor-default disabled:opacity-45"
                      >
                        {hasAnyCollapsed ? (
                          <ChevronsUpDown className="h-3.5 w-3.5" />
                        ) : (
                          <ChevronsDownUp className="h-3.5 w-3.5" />
                        )}
                        <span>
                          {hasAnyCollapsed ? t("sessions.expandAll") : t("sessions.collapseAll")}
                        </span>
                      </button>
                    )}
                </div>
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

            {filteredInboundPeersCount > 0 && (
              <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-4 py-2 text-xs text-[var(--loom-text-secondary)] sm:px-5 lg:px-6">
                <div className="flex min-w-0 items-center gap-2">
                  <SlidersHorizontal className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                  <span className="min-w-0 leading-snug">
                    {t("sessions.filteredPeersHint", { count: filteredInboundPeersCount })}
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() => openSourcesSubTab("routes")}
                  className="inline-flex min-h-[44px] shrink-0 cursor-pointer items-center font-medium text-[var(--loom-accent-text)] transition-colors hover:underline sm:min-h-[24px]"
                >
                  {t("sessions.viewDeviceRules")}
                </button>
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
                  <div className="w-full max-w-lg space-y-5 py-12">
                    <div className="text-center text-[15px] font-medium text-[var(--loom-text)]">
                      {t("sessions.emptyTitle")}
                    </div>
                    <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                      <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                        <div className="flex min-w-0 flex-1 items-center gap-3">
                          {adapterCount === 0 ? (
                            <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-surface-subtle)] text-xs font-medium text-[var(--loom-text-secondary)]">
                              1
                            </span>
                          ) : zeroSelectedAdapter ? (
                            <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-warn-soft)] text-[var(--loom-warn)]">
                              <AlertTriangle className="h-3.5 w-3.5" />
                            </span>
                          ) : (
                            <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-success-soft)] text-[var(--loom-success)]">
                              <Check className="h-3.5 w-3.5" />
                            </span>
                          )}
                          <span
                            className={`text-[13.5px] ${
                              zeroSelectedAdapter
                                ? "text-[var(--loom-warn)]"
                                : adapterCount > 0
                                  ? "text-[var(--loom-text-secondary)]"
                                  : "text-[var(--loom-text)]"
                            }`}
                          >
                            {adapterCount === 0
                              ? t("sessions.stepAddAgent")
                              : zeroSelectedAdapter
                                ? t("sessions.stepZeroSelectedAgent", {
                                    name: zeroSelectedAdapter.displayName
                                  })
                                : t("sessions.stepDoneAgents", { count: adapterCount })}
                          </span>
                        </div>
                        {adapterCount === 0 && (
                          <ActionButton
                            size="sm"
                            variant="primary"
                            onClick={() => openAddSessionWizard()}
                          >
                            <span>{t("sessions.stepAddAgentBtn")}</span>
                          </ActionButton>
                        )}
                        {zeroSelectedAdapter && (
                          <ActionButton
                            size="sm"
                            variant="primary"
                            onClick={() => openAdapterScopeEditor(zeroSelectedAdapter.id)}
                          >
                            <span>{t("sessions.stepAdjustScopeBtn")}</span>
                          </ActionButton>
                        )}
                      </div>

                      <div className="px-4 py-3.5">
                        <div className="flex flex-wrap items-center justify-between gap-3">
                          <div className="flex min-w-0 flex-1 items-center gap-3">
                            {peerCount === 0 ? (
                              <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-surface-subtle)] text-xs font-medium text-[var(--loom-text-secondary)]">
                                2
                              </span>
                            ) : onlinePeerCount === 0 ? (
                              <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-warn-soft)] text-[var(--loom-warn)]">
                                <AlertTriangle className="h-3.5 w-3.5" />
                              </span>
                            ) : (
                              <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-success-soft)] text-[var(--loom-success)]">
                                <Check className="h-3.5 w-3.5" />
                              </span>
                            )}
                            <span
                              className={`text-[13.5px] ${
                                peerCount > 0 && onlinePeerCount === 0
                                  ? "text-[var(--loom-warn)]"
                                  : peerCount > 0
                                    ? "text-[var(--loom-text-secondary)]"
                                    : "text-[var(--loom-text)]"
                              }`}
                            >
                              {peerCount === 0
                                ? t("sessions.stepConnectPeer")
                                : onlinePeerCount === 0
                                  ? t("sessions.stepPeersOffline", { count: peerCount })
                                  : t("sessions.stepDonePeersOnline", {
                                      count: peerCount,
                                      online: onlinePeerCount
                                    })}
                            </span>
                          </div>
                          {peerCount === 0 ? (
                            <ActionButton
                              size="sm"
                              variant="secondary"
                              onClick={() => openDevicesView("list")}
                            >
                              <span>{t("sessions.stepConnectPeerBtn")}</span>
                            </ActionButton>
                          ) : onlinePeerCount === 0 ? (
                            <ActionButton
                              size="sm"
                              variant="secondary"
                              onClick={() => openDevicesView("list")}
                            >
                              <span>{t("sessions.stepCheckPeersBtn")}</span>
                            </ActionButton>
                          ) : null}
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

                      <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                        <div className="flex min-w-0 flex-1 items-center gap-3">
                          {syncFlowBlocked ? (
                            <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-warn-soft)] text-[var(--loom-warn)]">
                              <AlertTriangle className="h-3.5 w-3.5" />
                            </span>
                          ) : (
                            <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--loom-surface-subtle)] text-xs font-medium text-[var(--loom-text-secondary)]">
                              3
                            </span>
                          )}
                          <span
                            className={`text-[13.5px] ${
                              syncFlowBlocked
                                ? "text-[var(--loom-warn)]"
                                : "text-[var(--loom-text-secondary)]"
                            }`}
                          >
                            {syncFlowBlocked
                              ? t("sessions.stepFlowBlocked")
                              : t("sessions.stepFlowReady")}
                          </span>
                        </div>
                        {syncFlowBlocked ? (
                          <ActionButton
                            size="sm"
                            variant="secondary"
                            onClick={() => openSourcesSubTab("routes")}
                          >
                            <span>{t("sessions.stepViewRoutesBtn")}</span>
                          </ActionButton>
                        ) : (
                          <ActionButton
                            size="sm"
                            variant="secondary"
                            disabled={syncNowMutation.isPending}
                            onClick={() => void handleSyncNow()}
                          >
                            <RefreshCw
                              className={`h-3.5 w-3.5 ${
                                syncNowMutation.isPending ? "animate-spin" : ""
                              }`}
                            />
                            <span>
                              {syncNowMutation.isPending
                                ? t("common.syncing")
                                : t("sessions.stepSyncNowBtn")}
                            </span>
                          </ActionButton>
                        )}
                      </div>
                    </div>
                  </div>
                )}
              </div>
            ) : (
              <div className="flex min-h-0 flex-1">
                <div className="loom-scrollbar w-full shrink-0 overflow-y-auto lg:w-[360px] lg:border-r lg:border-[var(--loom-border)] xl:w-[400px]">
                  {groupMode === "app"
                    ? appTree.map((app) => {
                        const appExpanded = isGroupExpanded(app.key);
                        return (
                          <div key={app.key}>
                            <button
                              type="button"
                              aria-expanded={appExpanded}
                              onClick={() => toggleGroupCollapse(app.key)}
                              className="sticky top-0 z-10 flex min-h-[38px] w-full cursor-pointer items-center justify-between gap-2 border-b border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/90 px-3.5 py-2 text-left backdrop-blur-xs transition-colors hover:bg-[var(--loom-surface-hover)]/80 sm:px-4"
                            >
                              <div className="flex min-w-0 items-center gap-2">
                                {appExpanded ? (
                                  <ChevronDown className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                ) : (
                                  <ChevronRight className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                )}
                                <Cpu className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                <span className="truncate text-[12.5px] font-semibold text-[var(--loom-text)]">
                                  {app.label}
                                </span>
                              </div>
                              <span className="shrink-0 rounded-full bg-[var(--loom-surface)] px-2 py-0.5 text-xs font-medium tabular-nums text-[var(--loom-text-muted)]">
                                {app.totalCount}
                              </span>
                            </button>

                            {appExpanded && (
                              <div>
                                {app.workspaces.map((ws) => {
                                  const wsExpanded = isGroupExpanded(ws.key);
                                  return (
                                    <div key={ws.key}>
                                      <button
                                        type="button"
                                        aria-expanded={wsExpanded}
                                        onClick={() => toggleGroupCollapse(ws.key)}
                                        className="flex min-h-[36px] w-full cursor-pointer items-center justify-between gap-2 border-b border-[var(--loom-border)]/70 bg-[var(--loom-surface)] py-1.5 pr-3.5 pl-5 text-left transition-colors hover:bg-[var(--loom-surface-subtle)]/60 sm:pr-4 sm:pl-6"
                                      >
                                        <div className="flex min-w-0 items-center gap-2">
                                          {wsExpanded ? (
                                            <ChevronDown className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                          ) : (
                                            <ChevronRight className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                          )}
                                          <Folder className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                          <span className="truncate text-xs font-medium text-[var(--loom-text-secondary)]">
                                            {ws.name}
                                          </span>
                                        </div>
                                        <span className="shrink-0 text-xs tabular-nums text-[var(--loom-text-muted)]">
                                          {ws.sessions.length}
                                        </span>
                                      </button>

                                      {wsExpanded && ws.sessions.length > 0 && (
                                        <div className="ml-5 border-l border-[var(--loom-border)] sm:ml-6">
                                          {ws.sessions.map((session) =>
                                            renderSessionRow(session, "app")
                                          )}
                                        </div>
                                      )}
                                    </div>
                                  );
                                })}

                                {app.standaloneKey && app.standaloneSessions.length > 0 && (() => {
                                  const standaloneKey = app.standaloneKey;
                                  const standaloneExpanded = isGroupExpanded(standaloneKey);
                                  return (
                                    <div key={standaloneKey}>
                                      <button
                                        type="button"
                                        aria-expanded={standaloneExpanded}
                                        onClick={() => toggleGroupCollapse(standaloneKey)}
                                        className="flex min-h-[36px] w-full cursor-pointer items-center justify-between gap-2 border-b border-[var(--loom-border)]/70 bg-[var(--loom-surface)] py-1.5 pr-3.5 pl-5 text-left transition-colors hover:bg-[var(--loom-surface-subtle)]/60 sm:pr-4 sm:pl-6"
                                      >
                                        <div className="flex min-w-0 items-center gap-2">
                                          {standaloneExpanded ? (
                                            <ChevronDown className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                          ) : (
                                            <ChevronRight className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                          )}
                                          <MessageSquare className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                          <span className="truncate text-xs font-medium text-[var(--loom-text-secondary)]">
                                            {t("sessions.standaloneGroup")}
                                          </span>
                                        </div>
                                        <span className="shrink-0 text-xs tabular-nums text-[var(--loom-text-muted)]">
                                          {app.standaloneSessions.length}
                                        </span>
                                      </button>

                                      {standaloneExpanded && app.standaloneSessions.length > 0 && (
                                        <div className="ml-5 border-l border-[var(--loom-border)] sm:ml-6">
                                          {app.standaloneSessions.map((session) =>
                                            renderSessionRow(session, "app")
                                          )}
                                        </div>
                                      )}
                                    </div>
                                  );
                                })()}
                              </div>
                            )}
                          </div>
                        );
                      })
                    : groupMode === "workspace"
                      ? workspaceGroups.map((group) => {
                          const groupExpanded = isGroupExpanded(group.key);
                          return (
                            <div key={group.key}>
                              <button
                                type="button"
                                aria-expanded={groupExpanded}
                                onClick={() => toggleGroupCollapse(group.key)}
                                className="sticky top-0 z-10 flex min-h-[38px] w-full cursor-pointer items-center justify-between gap-2 border-b border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/90 px-3.5 py-2 text-left backdrop-blur-xs transition-colors hover:bg-[var(--loom-surface-hover)]/80 sm:px-4"
                              >
                                <div className="flex min-w-0 items-center gap-2">
                                  {groupExpanded ? (
                                    <ChevronDown className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                  ) : (
                                    <ChevronRight className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                  )}
                                  {group.isStandalone ? (
                                    <MessageSquare className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                  ) : (
                                    <Folder className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                  )}
                                  <span className="truncate text-[12.5px] font-semibold text-[var(--loom-text)]">
                                    {group.name}
                                  </span>
                                </div>
                                <span className="shrink-0 rounded-full bg-[var(--loom-surface)] px-2 py-0.5 text-xs font-medium tabular-nums text-[var(--loom-text-muted)]">
                                  {group.sessions.length}
                                </span>
                              </button>

                              {groupExpanded && group.sessions.length > 0 && (
                                <div className="ml-4 border-l border-[var(--loom-border)] sm:ml-5">
                                  {group.sessions.map((session) =>
                                    renderSessionRow(session, "workspace")
                                  )}
                                </div>
                              )}
                            </div>
                          );
                        })
                      : timeGroups.map((group) => (
                          <div key={group.key}>
                            <div className="sticky top-0 z-10 border-b border-[var(--loom-border)] bg-[var(--loom-surface)]/95 px-4 py-1.5 text-xs font-medium text-[var(--loom-text-muted)] backdrop-blur-xs sm:px-5">
                              {group.label}
                            </div>
                            {group.items.map((session) => renderSessionRow(session, "time"))}
                          </div>
                        ))}

                  {hasAutoCollapsedGroups && (
                    <div className="px-4 py-3 text-center text-xs text-[var(--loom-text-muted)] sm:px-5">
                      {t("sessions.collapsedWorkspacesHint")}
                    </div>
                  )}
                </div>

                <div className="loom-scrollbar hidden min-w-0 flex-1 overflow-y-auto lg:block">
                  {selectedSession ? (
                    <div className="max-w-3xl px-5 py-6 sm:px-7">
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
                                      {isStandaloneWorkspace(entry.workspaceId, entry.workspaceName)
                                        ? t("sessions.standaloneLabel")
                                        : entry.workspaceName}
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
                      <span className="font-mono text-xs text-[var(--loom-text-muted)]">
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

      <MaterializeAlignModal
        open={materializeOpen && Boolean(selectedSession)}
        session={selectedSession}
        initialTab={materializeTab}
        isStandalone={selectedSession ? isStandaloneSession(selectedSession) : false}
        scopeLabel={selectedScopeLabel}
        localDeviceId={localDeviceId}
        workspaces={workspacesData?.workspaces ?? []}
        adapters={adaptersData?.adapters ?? []}
        onClose={() => setMaterializeOpen(false)}
        onOpenProjectMappings={() => {
          setMaterializeOpen(false);
          openSourcesSubTab("apps", { expandProjects: true });
        }}
      />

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
                  将 <strong>{selectedScopeLabel}</strong> 恢复到快照{" "}
                  <span className="font-mono text-xs">{selectedSession.latestSnapshotId}</span>
                  ，恢复前会自动备份当前状态。
                </>
              ) : (
                <>
                  Restore <strong>{selectedScopeLabel}</strong> to snapshot{" "}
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
