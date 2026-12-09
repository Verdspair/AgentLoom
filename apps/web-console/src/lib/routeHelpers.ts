import type { MessageKey } from "./i18n";
import type {
  AdapterSyncScope,
  AiConsolidateMode,
  CatalogSummaryApp,
  DeliveryMode,
  DeviceAppCatalog,
  DirectedFlowRule,
  MissingWorkspaceAction,
  OverwriteStrategy,
  PeerSummary,
  RouteDirection,
  RouteScopeMode,
  RouteTargetKind,
  SyncDirection,
  SyncRoute,
  SyncRouteUpsert,
  WorkspaceTargetMode
} from "../types/loom";

type TranslateFn = (key: MessageKey, params?: Record<string, string | number>) => string;

export function platformLabel(platform: string, t: TranslateFn): string {
  switch (platform) {
    case "macos":
      return t("platform.macos");
    case "windows":
      return t("platform.windows");
    case "linux":
      return t("platform.linux");
    case "wsl2":
      return "WSL2";
    case "android-apk":
    case "android":
      return t("platform.android");
    case "android-termux":
      return t("platform.android-termux");
    case "ios":
      return t("platform.ios");
    case "unknown":
      return t("platform.unknown");
    default:
      return platform || t("platform.unknown");
  }
}

export function createAllFlowRule(): DirectedFlowRule {
  return {
    enabled: true,
    mode: "all",
    includeAdapters: [],
    includeWorkspaces: [],
    includeStandaloneAdapters: [],
    includeSessions: []
  };
}

export function withPrefix(adapterId: string, itemId: string): string {
  return itemId.startsWith(`${adapterId}::`) ? itemId : `${adapterId}::${itemId}`;
}

export function stripPrefix(adapterId: string, itemId: string): string {
  return itemId.startsWith(`${adapterId}::`) ? itemId.slice(adapterId.length + 2) : itemId;
}

export function isInvalidFolderName(name: string): boolean {
  const trimmed = name.trim();
  return (
    !trimmed ||
    trimmed === "." ||
    trimmed === ".." ||
    /[/\\:]/.test(trimmed) ||
    trimmed.includes("\0") ||
    trimmed.includes("..")
  );
}

export function isMobilePlatform(platform: string | undefined): boolean {
  if (!platform) {
    return false;
  }
  const normalized = platform.toLowerCase();
  return normalized === "android" || normalized === "android-apk" || normalized === "ios";
}

export function canDeviceCrossApp(cat?: DeviceAppCatalog | null): boolean {
  return (cat?.apps.length ?? 0) >= 2;
}

export function getSelectableTargetApps(
  cat: DeviceAppCatalog | null | undefined,
  sameDevice: boolean,
  sourceAdapter: string
): CatalogSummaryApp[] {
  const apps = cat?.apps ?? [];
  if (!sameDevice) {
    return apps;
  }
  if (!sourceAdapter) {
    return apps.length >= 2 ? apps : [];
  }
  return apps.filter((a) => a.adapterId !== sourceAdapter);
}

export function countSelectableTargetApps(
  cat: DeviceAppCatalog | null | undefined,
  sameDevice: boolean,
  sourceAdapter: string
): number {
  return getSelectableTargetApps(cat, sameDevice, sourceAdapter).length;
}

export function formatAdapterScopeBadge(
  scope: AdapterSyncScope | null | undefined,
  t: TranslateFn
): string {
  if (!scope || scope.mode !== "selected") {
    return t("sources.scopeBadgeAll");
  }
  const parts: string[] = [];
  if (scope.includeWorkspaces.length > 0) {
    parts.push(t("sources.scopePartWorkspaces", { count: scope.includeWorkspaces.length }));
  }
  if (scope.includeSessions.length > 0) {
    parts.push(t("sources.scopePartSessions", { count: scope.includeSessions.length }));
  }
  if (scope.includeStandalone) {
    parts.push(t("sources.scopePartStandalone"));
  }
  if (parts.length === 0) {
    return t("sources.zeroSelectionBadge");
  }
  return `${t("sources.scopeSelectedPrefix")}${parts.join(" · ")}`;
}

export function formatTargetDeviceOptionLabel(
  cat: DeviceAppCatalog,
  sourceDeviceId: string,
  sourceAdapterId: string,
  targetKind: RouteTargetKind,
  t: TranslateFn
): string {
  const offlineSuffix = !cat.online ? ` · ${t("devices.offline")}` : "";
  if (targetKind !== "adapter" || isMobilePlatform(cat.platform)) {
    const base = cat.isLocal
      ? `${cat.deviceName} (${t("devices.localDeviceFallback")})`
      : cat.deviceName;
    return `${base}${offlineSuffix}`;
  }
  const isSameDevice = Boolean(sourceDeviceId) && cat.deviceId === sourceDeviceId;
  const selectable = countSelectableTargetApps(cat, isSameDevice, sourceAdapterId);
  let base: string;
  if (selectable > 0) {
    base = cat.isLocal
      ? t("routes.targetOptLocalApps", { device: cat.deviceName, count: selectable })
      : t("routes.targetOptRemoteApps", { device: cat.deviceName, count: selectable });
  } else if (isSameDevice && cat.apps.length > 0) {
    base = cat.isLocal
      ? t("routes.targetOptSameLocalNeedSecond", { device: cat.deviceName })
      : t("routes.targetOptSameRemoteNeedSecond", { device: cat.deviceName });
  } else if (cat.isLocal) {
    base = t("routes.targetOptLocalNoApps", { device: cat.deviceName });
  } else {
    base = t("routes.targetOptRemoteNoApps", { device: cat.deviceName });
  }
  return `${base}${offlineSuffix}`;
}

export function isOnlyStandaloneRouteSource(
  source: SyncRoute["source"],
  sourceApp: CatalogSummaryApp | null
): boolean {
  return (
    source.scopeMode === "selected" &&
    source.includeWorkspaces.length === 0 &&
    (source.includeStandalone || source.includeSessions.length > 0) &&
    (source.includeSessions.length === 0 ||
      (sourceApp
        ? source.includeSessions.every((sid) =>
            sourceApp.standaloneSessions.some((ss) => ss.sessionRef === sid)
          )
        : false))
  );
}

export function isZeroSelectionScope(scope?: AdapterSyncScope | null): boolean {
  if (!scope || scope.mode !== "selected") {
    return false;
  }
  return (
    scope.includeWorkspaces.length === 0 &&
    scope.includeSessions.length === 0 &&
    !scope.includeStandalone
  );
}

export function isZeroSelectionFlowRule(rule: DirectedFlowRule, adapterId: string): boolean {
  if (rule.mode !== "selected") {
    return false;
  }
  if (rule.includeAdapters.includes(adapterId)) {
    return false;
  }
  return (
    rule.includeWorkspaces.length === 0 &&
    rule.includeSessions.length === 0 &&
    !rule.includeStandaloneAdapters.includes(adapterId)
  );
}

export function resolveDeviceName(deviceId: string, catalogs: DeviceAppCatalog[]): string {
  return catalogs.find((c) => c.deviceId === deviceId)?.deviceName ?? deviceId;
}

export function resolveAppName(
  deviceId: string,
  adapterId: string,
  catalogs: DeviceAppCatalog[]
): string {
  const cat = catalogs.find((c) => c.deviceId === deviceId);
  return cat?.apps.find((a) => a.adapterId === adapterId)?.displayName ?? adapterId;
}

export function routeMatchesApp(route: SyncRoute, deviceId: string, adapterId: string): boolean {
  if (route.deleted) {
    return false;
  }
  if (route.source.deviceId === deviceId && route.source.adapterId === adapterId) {
    return true;
  }
  const effTarget = route.target.targetAdapterId || route.source.adapterId;
  return (
    route.direction === "bidirectional" &&
    route.target.deviceId === deviceId &&
    route.target.targetKind === "adapter" &&
    effTarget === adapterId
  );
}

export function routeMatchesWorkspace(
  route: SyncRoute,
  deviceId: string,
  adapterId: string,
  workspaceId: string
): boolean {
  if (route.deleted) {
    return false;
  }
  if (route.source.deviceId === deviceId && route.source.adapterId === adapterId) {
    if (route.source.scopeMode === "all") {
      return true;
    }
    return route.source.includeWorkspaces.includes(workspaceId);
  }
  const effTarget = route.target.targetAdapterId || route.source.adapterId;
  if (
    route.direction === "bidirectional" &&
    route.target.deviceId === deviceId &&
    route.target.targetKind === "adapter" &&
    effTarget === adapterId
  ) {
    if (
      (route.target.workspaceMode === "specific_dir" || route.target.workspaceMode === "new_dir") &&
      route.target.targetWorkspaceId
    ) {
      return route.target.targetWorkspaceId === workspaceId;
    }
    if (route.target.workspaceMode === "standalone") {
      return false;
    }
    if (route.target.workspaceMode === "auto_match") {
      return (
        route.source.scopeMode === "all" || route.source.includeWorkspaces.includes(workspaceId)
      );
    }
  }
  return false;
}

export function routeMatchesStandalone(
  route: SyncRoute,
  deviceId: string,
  adapterId: string
): boolean {
  if (route.deleted) {
    return false;
  }
  if (route.source.deviceId === deviceId && route.source.adapterId === adapterId) {
    return route.source.scopeMode === "all" || route.source.includeStandalone;
  }
  const effTarget = route.target.targetAdapterId || route.source.adapterId;
  if (
    route.direction === "bidirectional" &&
    route.target.deviceId === deviceId &&
    route.target.targetKind === "adapter" &&
    effTarget === adapterId
  ) {
    if (route.target.workspaceMode === "standalone") {
      return true;
    }
    if (route.target.workspaceMode === "auto_match") {
      return route.source.scopeMode === "all" || route.source.includeStandalone;
    }
  }
  return false;
}

export function formatPathLeaf(pathStr: string | null | undefined, fallback: string): string {
  if (!pathStr) {
    return fallback;
  }
  const leaf = pathStr.trim().split(/[/\\]/).filter(Boolean).pop();
  return leaf || fallback;
}

export function formatRouteScopeSummary(
  route: Pick<SyncRoute, "source">,
  catalogs: DeviceAppCatalog[],
  t: TranslateFn
): string {
  if (route.source.scopeMode === "all") {
    return t("routes.scopeAllShort");
  }
  const srcApp = catalogs
    .find((c) => c.deviceId === route.source.deviceId)
    ?.apps.find((a) => a.adapterId === route.source.adapterId);
  const parts: string[] = [];
  if (route.source.includeWorkspaces.length === 1) {
    const wsId = route.source.includeWorkspaces[0];
    const wsName = srcApp?.workspaces.find((w) => w.workspaceId === wsId)?.workspaceName ?? wsId;
    parts.push(wsName);
  } else if (route.source.includeWorkspaces.length > 1) {
    parts.push(t("routes.scopeWorkspacesCount", { count: route.source.includeWorkspaces.length }));
  }
  if (route.source.includeStandalone) {
    parts.push(t("sessions.standaloneGroup"));
  }
  if (route.source.includeSessions.length > 0) {
    parts.push(t("routes.scopeSessionsCount", { count: route.source.includeSessions.length }));
  }
  return parts.length > 0 ? parts.join(" + ") : t("routes.scopeNoneShort");
}

export function formatRouteTargetSummary(
  route: Pick<SyncRoute, "target">,
  catalogs: DeviceAppCatalog[],
  t: TranslateFn
): string {
  if (route.target.targetKind === "library") {
    return t("routes.targetLibraryShort");
  }
  const appLabel = route.target.targetAdapterId
    ? resolveAppName(route.target.deviceId, route.target.targetAdapterId, catalogs)
    : t("routes.targetKindAdapter");
  if (route.target.workspaceMode === "new_dir") {
    const name = route.target.newWorkspaceName?.trim() || t("routes.wsNewDir");
    return `${appLabel} / ${name}`;
  }
  if (route.target.workspaceMode === "specific_dir") {
    const leaf = formatPathLeaf(route.target.targetWorkspacePath, t("routes.wsSpecificDir"));
    return `${appLabel} / ${leaf}`;
  }
  if (route.target.workspaceMode === "standalone") {
    return `${appLabel} · ${t("routes.wsStandalone")}`;
  }
  return appLabel;
}

export function formatRouteWriteStrategy(route: SyncRoute, t: TranslateFn): string {
  if (route.target.targetKind === "library" || route.writeMode === "library_only") {
    return t("routes.writeShortLibrary");
  }
  if (route.writeMode === "new_copy") {
    const isCrossApp =
      route.target.targetKind === "adapter" &&
      Boolean(route.source.adapterId) &&
      Boolean(route.target.targetAdapterId) &&
      route.source.adapterId !== route.target.targetAdapterId;
    return isCrossApp ? t("routes.writeShortHandoff") : t("routes.writeShortNewCopy");
  }
  return route.overwriteStrategy === "ai_consolidate"
    ? t("routes.writeShortAi")
    : t("routes.writeShortOverwrite");
}

export function toRouteUpsert(
  route: SyncRoute,
  overrides: Partial<SyncRouteUpsert> = {}
): SyncRouteUpsert {
  return {
    name: route.name ?? null,
    source: route.source,
    target: route.target,
    direction: route.direction,
    writeMode: route.writeMode,
    overwriteStrategy: route.overwriteStrategy,
    baselineDeviceId: route.baselineDeviceId ?? null,
    aiConsolidateMode: route.aiConsolidateMode,
    missingWorkspaceAction: route.missingWorkspaceAction,
    ...overrides
  };
}

export function computePeerEdgeDirection(
  localDeviceId: string,
  peerId: string,
  peerPolicyDirection: SyncDirection | undefined,
  routes: SyncRoute[]
): SyncDirection {
  if (peerPolicyDirection === "paused") {
    return "paused";
  }
  const relevant = routes.filter(
    (r) =>
      !r.deleted &&
      ((r.source.deviceId === localDeviceId && r.target.deviceId === peerId) ||
        (r.source.deviceId === peerId && r.target.deviceId === localDeviceId))
  );
  if (relevant.length === 0) {
    return peerPolicyDirection ?? "bidirectional";
  }
  const active = relevant.filter((r) => r.direction !== "paused");
  if (active.length === 0) {
    return "paused";
  }
  let sends = false;
  let receives = false;
  for (const r of active) {
    if (r.direction === "bidirectional") {
      sends = true;
      receives = true;
    } else if (r.source.deviceId === localDeviceId) {
      sends = true;
    } else {
      receives = true;
    }
  }
  if (sends && receives) {
    return "bidirectional";
  }
  return sends ? "send_only" : "receive_only";
}

export interface SyncFlowGroup {
  key: string;
  sourceDeviceId: string;
  sourceDeviceName: string;
  sourcePlatform: string;
  isSourceLocal: boolean;
  adapterId: string;
  appDisplayName: string;
  sessionCount: number;
  singleWorkspaceId: string | null;
  singleWorkspaceName: string | null;
  customRoutes: SyncRoute[];
  hasDefaultFlow: boolean;
  defaultFlowTargetDeviceId: string | null;
}

export function buildSyncFlowGroups(
  routes: SyncRoute[],
  catalogs: DeviceAppCatalog[],
  peers: PeerSummary[],
  localDeviceId: string,
  filterDeviceId?: string | null
): SyncFlowGroup[] {
  const effectiveLocalId = localDeviceId || catalogs.find((c) => c.isLocal)?.deviceId || "";
  const nonDeletedRoutes = routes.filter((r) => !r.deleted);
  const filteredRoutes = filterDeviceId
    ? nonDeletedRoutes.filter(
        (r) => r.source.deviceId === filterDeviceId || r.target.deviceId === filterDeviceId
      )
    : nonDeletedRoutes;

  const activePeers = peers.filter((p) => p.policy?.direction !== "paused");
  const relevantPeers =
    filterDeviceId && filterDeviceId !== effectiveLocalId
      ? activePeers.filter((p) => p.id === filterDeviceId)
      : activePeers;

  const groups: SyncFlowGroup[] = [];
  const handledRouteIds = new Set<string>();

  for (const cat of catalogs) {
    const isLocalCat = cat.isLocal || (Boolean(effectiveLocalId) && cat.deviceId === effectiveLocalId);

    for (const app of cat.apps) {
      const key = `${cat.deviceId}::${app.adapterId}`;
      const appRoutes = filteredRoutes.filter(
        (r) => r.source.deviceId === cat.deviceId && r.source.adapterId === app.adapterId
      );
      for (const r of appRoutes) {
        handledRouteIds.add(r.routeId);
      }

      let hasDefaultFlow = false;
      let defaultFlowTargetDeviceId: string | null = null;

      if (isLocalCat) {
        const uncoveredOutboundPeers = relevantPeers.filter(
          (p) =>
            p.policy?.direction !== "receive_only" &&
            !filteredRoutes.some(
              (r) =>
                (r.source.deviceId === p.id || r.target.deviceId === p.id) &&
                routeMatchesApp(r, cat.deviceId, app.adapterId)
            )
        );
        if (uncoveredOutboundPeers.length > 0) {
          hasDefaultFlow = true;
          defaultFlowTargetDeviceId = uncoveredOutboundPeers[0].id;
        }
      } else {
        const coveredByCustom = filteredRoutes.some((r) =>
          routeMatchesApp(r, cat.deviceId, app.adapterId)
        );
        const matchesFilter =
          !filterDeviceId ||
          filterDeviceId === effectiveLocalId ||
          cat.deviceId === filterDeviceId;
        if (!coveredByCustom && matchesFilter) {
          const peer = peers.find((p) => p.id === cat.deviceId);
          if (
            peer &&
            peer.policy?.direction !== "paused" &&
            peer.policy?.direction !== "send_only"
          ) {
            hasDefaultFlow = true;
            defaultFlowTargetDeviceId = effectiveLocalId || null;
          }
        }
      }

      if (appRoutes.length > 0 || hasDefaultFlow) {
        const singleWs = app.workspaces.length === 1 ? app.workspaces[0] : null;
        groups.push({
          key,
          sourceDeviceId: cat.deviceId,
          sourceDeviceName: cat.deviceName,
          sourcePlatform: cat.platform,
          isSourceLocal: isLocalCat,
          adapterId: app.adapterId,
          appDisplayName: app.displayName,
          sessionCount: app.sessionCount,
          singleWorkspaceId: singleWs?.workspaceId ?? null,
          singleWorkspaceName: singleWs?.workspaceName ?? null,
          customRoutes: appRoutes,
          hasDefaultFlow,
          defaultFlowTargetDeviceId
        });
      }
    }
  }

  const remainingRoutes = filteredRoutes.filter((r) => !handledRouteIds.has(r.routeId));
  const extraGroupMap = new Map<string, SyncFlowGroup>();
  for (const route of remainingRoutes) {
    const key = `${route.source.deviceId}::${route.source.adapterId}`;
    const existing = extraGroupMap.get(key);
    if (existing) {
      existing.customRoutes.push(route);
      continue;
    }
    const srcCat = catalogs.find((c) => c.deviceId === route.source.deviceId);
    const isSourceLocal =
      Boolean(srcCat?.isLocal) ||
      (Boolean(effectiveLocalId) && route.source.deviceId === effectiveLocalId);
    const group: SyncFlowGroup = {
      key,
      sourceDeviceId: route.source.deviceId,
      sourceDeviceName: resolveDeviceName(route.source.deviceId, catalogs),
      sourcePlatform: srcCat?.platform ?? "unknown",
      isSourceLocal,
      adapterId: route.source.adapterId,
      appDisplayName: resolveAppName(route.source.deviceId, route.source.adapterId, catalogs),
      sessionCount: 0,
      singleWorkspaceId: null,
      singleWorkspaceName: null,
      customRoutes: [route],
      hasDefaultFlow: false,
      defaultFlowTargetDeviceId: null
    };
    extraGroupMap.set(key, group);
    groups.push(group);
  }

  return groups;
}

export function countActiveSyncFlows(
  routes: SyncRoute[],
  catalogs: DeviceAppCatalog[],
  peers: PeerSummary[],
  localDeviceId: string,
  filterDeviceId?: string | null
): number {
  const pausedPeerIds = new Set(
    peers.filter((p) => p.policy?.direction === "paused").map((p) => p.id)
  );
  const groups = buildSyncFlowGroups(routes, catalogs, peers, localDeviceId, filterDeviceId);
  let total = 0;
  for (const group of groups) {
    total += group.customRoutes.filter(
      (r) =>
        r.direction !== "paused" &&
        !pausedPeerIds.has(r.source.deviceId) &&
        !pausedPeerIds.has(r.target.deviceId)
    ).length;
    if (group.hasDefaultFlow) {
      total += 1;
    }
  }
  return total;
}

export function findRouteUnmappedWorkspaceId(
  route: SyncRoute,
  catalogs: DeviceAppCatalog[],
  localDeviceId: string,
  unmappedWorkspaceIds: string[]
): string | null {
  if (
    route.deleted ||
    route.direction === "paused" ||
    !localDeviceId ||
    route.target.deviceId !== localDeviceId ||
    route.target.targetKind !== "adapter" ||
    route.target.workspaceMode !== "auto_match" ||
    unmappedWorkspaceIds.length === 0
  ) {
    return null;
  }
  const unmappedSet = new Set(unmappedWorkspaceIds);
  if (route.source.scopeMode === "selected") {
    for (const wsId of route.source.includeWorkspaces) {
      if (unmappedSet.has(wsId)) {
        return wsId;
      }
    }
    return null;
  }
  const srcApp = catalogs
    .find((c) => c.deviceId === route.source.deviceId)
    ?.apps.find((a) => a.adapterId === route.source.adapterId);
  if (srcApp) {
    for (const ws of srcApp.workspaces) {
      if (unmappedSet.has(ws.workspaceId)) {
        return ws.workspaceId;
      }
    }
  }
  return null;
}


export interface SyncRoutePreset {
  sourceDeviceId?: string;
  sourceAdapterId?: string;
  sourceWorkspaceId?: string;
  sourceStandalone?: boolean;
  targetDeviceId?: string;
  defaultTargetKind?: RouteTargetKind;
}

export interface RouteDraft {
  sourceDeviceId: string;
  sourceAdapterId: string;
  manualSourceAdapter: boolean;
  customSourceAdapterId: string;
  scopeMode: RouteScopeMode;
  scopeRule: DirectedFlowRule;
  targetDeviceId: string;
  targetKind: RouteTargetKind;
  targetAdapterId: string;
  manualTargetAdapter: boolean;
  customTargetAdapterId: string;
  workspaceMode: WorkspaceTargetMode;
  targetWorkspacePath: string;
  newWorkspaceName: string;
  direction: RouteDirection;
  writeMode: DeliveryMode;
  overwriteStrategy: OverwriteStrategy;
  baselineDeviceId: string;
  aiConsolidateMode: AiConsolidateMode;
  missingWorkspaceAction: MissingWorkspaceAction;
}

export function serializeRoutePreset(p?: SyncRoutePreset | null): string {
  return p
    ? `${p.sourceDeviceId ?? ""}|${p.sourceAdapterId ?? ""}|${p.sourceWorkspaceId ?? ""}|${p.sourceStandalone ? 1 : 0}|${p.targetDeviceId ?? ""}|${p.defaultTargetKind ?? ""}`
    : "";
}

export function pickDefaultTargetApp(
  targetCat: DeviceAppCatalog | undefined,
  sameDevice: boolean,
  sourceAdapter: string
): string {
  const apps = targetCat?.apps ?? [];
  if (apps.length === 0) {
    return "";
  }
  if (sameDevice) {
    if (!canDeviceCrossApp(targetCat)) {
      return "";
    }
    return apps.find((a) => a.adapterId !== sourceAdapter)?.adapterId ?? "";
  }
  return apps.find((a) => a.adapterId === sourceAdapter)?.adapterId ?? apps[0]?.adapterId ?? "";
}

export function buildInitialRouteDraft(
  catalogs: DeviceAppCatalog[],
  localDeviceId: string,
  editingRoute: SyncRoute | null,
  preset?: SyncRoutePreset | null
): RouteDraft {
  const defaultLocal =
    catalogs.find((c) => c.deviceId === localDeviceId) ?? catalogs.find((c) => c.isLocal) ?? catalogs[0];
  const defaultRemote = catalogs.find((c) => c.deviceId !== defaultLocal?.deviceId) ?? defaultLocal;

  if (editingRoute) {
    const srcDev = editingRoute.source.deviceId;
    const srcCat = catalogs.find((c) => c.deviceId === srcDev);
    const srcKnown = Boolean(srcCat?.apps.some((a) => a.adapterId === editingRoute.source.adapterId));
    const tgtDev = editingRoute.target.deviceId;
    const tgtCat = catalogs.find((c) => c.deviceId === tgtDev);
    const tgtMobile = isMobilePlatform(tgtCat?.platform);
    const resolvedKind: RouteTargetKind = tgtMobile ? "library" : editingRoute.target.targetKind;
    const tgtAdapter = editingRoute.target.targetAdapterId ?? "";
    const tgtKnown = Boolean(tgtAdapter && tgtCat?.apps.some((a) => a.adapterId === tgtAdapter));
    const disallowBidir = srcDev === tgtDev || tgtMobile || resolvedKind === "library";

    return {
      sourceDeviceId: srcDev,
      sourceAdapterId: srcKnown ? editingRoute.source.adapterId : "",
      manualSourceAdapter: !srcKnown && Boolean(editingRoute.source.adapterId),
      customSourceAdapterId: srcKnown ? "" : editingRoute.source.adapterId,
      scopeMode: editingRoute.source.scopeMode,
      scopeRule:
        editingRoute.source.scopeMode === "selected"
          ? {
              enabled: true,
              mode: "selected",
              includeAdapters: [],
              includeWorkspaces: editingRoute.source.includeWorkspaces.map((id) =>
                withPrefix(editingRoute.source.adapterId, id)
              ),
              includeStandaloneAdapters: editingRoute.source.includeStandalone
                ? [editingRoute.source.adapterId]
                : [],
              includeSessions: editingRoute.source.includeSessions.map((id) =>
                withPrefix(editingRoute.source.adapterId, id)
              )
            }
          : createAllFlowRule(),
      targetDeviceId: tgtDev,
      targetKind: resolvedKind,
      targetAdapterId: tgtKnown
        ? tgtAdapter
        : tgtAdapter
          ? ""
          : pickDefaultTargetApp(tgtCat, srcDev === tgtDev, editingRoute.source.adapterId),
      manualTargetAdapter: Boolean(tgtAdapter && !tgtKnown),
      customTargetAdapterId: tgtAdapter && !tgtKnown ? tgtAdapter : "",
      workspaceMode: editingRoute.target.workspaceMode,
      targetWorkspacePath: editingRoute.target.targetWorkspacePath ?? "",
      newWorkspaceName: editingRoute.target.newWorkspaceName ?? "",
      direction:
        disallowBidir && editingRoute.direction === "bidirectional"
          ? "one_way"
          : editingRoute.direction,
      writeMode:
        resolvedKind === "library"
          ? "library_only"
          : editingRoute.writeMode === "library_only"
            ? "new_copy"
            : editingRoute.writeMode,
      overwriteStrategy: editingRoute.overwriteStrategy,
      baselineDeviceId: editingRoute.baselineDeviceId ?? srcDev,
      aiConsolidateMode: editingRoute.aiConsolidateMode,
      missingWorkspaceAction: editingRoute.missingWorkspaceAction
    };
  }

  const fallbackSrcCat =
    defaultLocal && defaultLocal.apps.length > 0
      ? defaultLocal
      : (catalogs.find(
          (c) =>
            c.apps.length > 0 &&
            (!preset?.targetDeviceId || c.deviceId !== preset.targetDeviceId)
        ) ?? defaultLocal);
  const srcDev = preset?.sourceDeviceId || fallbackSrcCat?.deviceId || "";
  const srcCat = catalogs.find((c) => c.deviceId === srcDev) ?? defaultLocal;
  const initSrcAdapter = preset?.sourceAdapterId || srcCat?.apps[0]?.adapterId || "";
  const srcKnown = Boolean(initSrcAdapter && srcCat?.apps.some((a) => a.adapterId === initSrcAdapter));
  const hasPresetScope = Boolean((preset?.sourceWorkspaceId || preset?.sourceStandalone) && initSrcAdapter);
  const initialTgtDev =
    preset?.targetDeviceId ||
    (srcDev === defaultLocal?.deviceId ? defaultRemote?.deviceId : defaultLocal?.deviceId) ||
    srcDev;
  let tgtDev = initialTgtDev;
  let tgtCat = catalogs.find((c) => c.deviceId === tgtDev);
  if (
    !preset?.targetDeviceId &&
    preset?.defaultTargetKind === "adapter" &&
    (isMobilePlatform(tgtCat?.platform) ||
      countSelectableTargetApps(tgtCat, Boolean(srcDev) && srcDev === tgtDev, initSrcAdapter) === 0)
  ) {
    const readyPeers = catalogs.filter(
      (c) =>
        c.deviceId !== srcDev &&
        !isMobilePlatform(c.platform) &&
        countSelectableTargetApps(c, false, initSrcAdapter) > 0
    );
    const preferred = readyPeers.find((c) => c.online) ?? readyPeers[0];
    if (preferred) {
      tgtDev = preferred.deviceId;
      tgtCat = preferred;
    }
  }
  const tgtMobile = isMobilePlatform(tgtCat?.platform);
  const initTargetKind: RouteTargetKind =
    !tgtMobile && preset?.defaultTargetKind === "adapter" ? "adapter" : "library";
  const sameDevice = Boolean(srcDev) && srcDev === tgtDev;
  const initTargetAdapter =
    sameDevice && !canDeviceCrossApp(tgtCat)
      ? ""
      : pickDefaultTargetApp(tgtCat, sameDevice, initSrcAdapter);

  return {
    sourceDeviceId: srcDev,
    sourceAdapterId: srcKnown ? initSrcAdapter : "",
    manualSourceAdapter: Boolean(initSrcAdapter && !srcKnown),
    customSourceAdapterId: srcKnown ? "" : initSrcAdapter,
    scopeMode: hasPresetScope ? "selected" : "all",
    scopeRule: hasPresetScope
      ? {
          enabled: true,
          mode: "selected",
          includeAdapters: [],
          includeWorkspaces: preset?.sourceWorkspaceId
            ? [withPrefix(initSrcAdapter, preset.sourceWorkspaceId)]
            : [],
          includeStandaloneAdapters: preset?.sourceStandalone ? [initSrcAdapter] : [],
          includeSessions: []
        }
      : createAllFlowRule(),
    targetDeviceId: tgtDev,
    targetKind: initTargetKind,
    targetAdapterId: initTargetAdapter,
    manualTargetAdapter: false,
    customTargetAdapterId: "",
    workspaceMode: preset?.sourceStandalone ? "standalone" : "auto_match",
    targetWorkspacePath: "",
    newWorkspaceName: "",
    direction: "one_way",
    writeMode: initTargetKind === "adapter" ? "new_copy" : "library_only",
    overwriteStrategy: "baseline_device",
    baselineDeviceId: srcDev,
    aiConsolidateMode: "discuss_first",
    missingWorkspaceAction: "wait_mapping"
  };
}

export function resolveRouteDraftScope(
  scopeMode: RouteScopeMode,
  scopeRule: DirectedFlowRule,
  effSourceAdapter: string,
  sourceApp: CatalogSummaryApp | null
) {
  if (scopeMode !== "selected") {
    return { includeWorkspaces: [] as string[], includeStandalone: true, includeSessions: [] as string[], total: 1 };
  }
  if (scopeRule.includeAdapters.includes(effSourceAdapter) && sourceApp) {
    const wsIds = sourceApp.workspaces.map((ws) => ws.workspaceId);
    const hasStandalone = sourceApp.standaloneSessions.length > 0;
    return {
      includeWorkspaces: wsIds,
      includeStandalone: hasStandalone,
      includeSessions: [] as string[],
      total: wsIds.length + (hasStandalone ? 1 : 0)
    };
  }
  const wsIds = scopeRule.includeWorkspaces.map((id) => stripPrefix(effSourceAdapter, id));
  const sessIds = scopeRule.includeSessions.map((id) => stripPrefix(effSourceAdapter, id));
  const incStandalone = scopeRule.includeStandaloneAdapters.includes(effSourceAdapter);
  return {
    includeWorkspaces: wsIds,
    includeStandalone: incStandalone,
    includeSessions: sessIds,
    total: wsIds.length + sessIds.length + (incStandalone ? 1 : 0)
  };
}

export function buildRouteDraftTarget(
  draft: RouteDraft,
  effTargetAdapter: string,
  editingRoute: SyncRoute | null
): SyncRoute["target"] {
  const trimmedPath = draft.targetWorkspacePath.trim();
  const trimmedNewName = draft.newWorkspaceName.trim();
  const prevTarget = editingRoute?.target;
  const prevEffAdapter = prevTarget ? prevTarget.targetAdapterId || editingRoute.source.adapterId : "";
  const preservedWorkspaceId =
    draft.targetKind === "adapter" &&
    prevTarget?.targetKind === "adapter" &&
    prevTarget.deviceId === draft.targetDeviceId &&
    prevEffAdapter === effTargetAdapter &&
    prevTarget.workspaceMode === draft.workspaceMode &&
    ((draft.workspaceMode === "specific_dir" && (prevTarget.targetWorkspacePath ?? "").trim() === trimmedPath) ||
      (draft.workspaceMode === "new_dir" &&
        (prevTarget.targetWorkspacePath ?? "").trim() === trimmedPath &&
        (prevTarget.newWorkspaceName ?? "").trim() === trimmedNewName))
      ? (prevTarget.targetWorkspaceId ?? null)
      : null;

  return {
    deviceId: draft.targetDeviceId,
    targetKind: draft.targetKind,
    targetAdapterId: draft.targetKind === "adapter" ? effTargetAdapter || null : null,
    workspaceMode: draft.targetKind === "library" ? "auto_match" : draft.workspaceMode,
    targetWorkspaceId: preservedWorkspaceId,
    targetWorkspacePath:
      draft.targetKind === "adapter" &&
      (draft.workspaceMode === "specific_dir" || draft.workspaceMode === "new_dir")
        ? trimmedPath || null
        : null,
    newWorkspaceName:
      draft.targetKind === "adapter" && draft.workspaceMode === "new_dir" ? trimmedNewName || null : null
  };
}

export function applySourceDeviceChange(
  draft: RouteDraft,
  nextDeviceId: string,
  catalogs: DeviceAppCatalog[]
): RouteDraft {
  const nextCat = catalogs.find((c) => c.deviceId === nextDeviceId);
  const nextSourceAdapter = nextCat?.apps[0]?.adapterId ?? "";
  const sameDev = nextDeviceId === draft.targetDeviceId;
  const tgtCat = catalogs.find((c) => c.deviceId === draft.targetDeviceId);
  const nextTargetAdapter = sameDev
    ? canDeviceCrossApp(tgtCat)
      ? draft.targetAdapterId && draft.targetAdapterId !== nextSourceAdapter
        ? draft.targetAdapterId
        : pickDefaultTargetApp(tgtCat, true, nextSourceAdapter)
      : ""
    : draft.targetAdapterId || pickDefaultTargetApp(tgtCat, false, nextSourceAdapter);
  const effTarget = draft.manualTargetAdapter
    ? draft.customTargetAdapterId.trim()
    : nextTargetAdapter;
  const nextCross =
    draft.targetKind === "adapter" &&
    Boolean(nextSourceAdapter) &&
    Boolean(effTarget) &&
    nextSourceAdapter !== effTarget;
  const nextWriteMode: DeliveryMode =
    nextCross && draft.writeMode === "overwrite" && draft.overwriteStrategy !== "ai_consolidate"
      ? "new_copy"
      : draft.writeMode;
  return {
    ...draft,
    sourceDeviceId: nextDeviceId,
    sourceAdapterId: nextSourceAdapter,
    manualSourceAdapter: false,
    customSourceAdapterId: "",
    scopeMode: "all",
    scopeRule: createAllFlowRule(),
    targetAdapterId: nextTargetAdapter,
    writeMode: nextWriteMode,
    direction:
      sameDev && draft.direction === "bidirectional"
        ? "one_way"
        : draft.direction,
    baselineDeviceId:
      draft.baselineDeviceId === draft.sourceDeviceId ? nextDeviceId : draft.baselineDeviceId
  };
}

export function applyTargetDeviceChange(
  draft: RouteDraft,
  nextDeviceId: string,
  effSourceAdapter: string,
  catalogs: DeviceAppCatalog[]
): RouteDraft {
  const nextCat = catalogs.find((c) => c.deviceId === nextDeviceId);
  const mobile = isMobilePlatform(nextCat?.platform);
  const nextKind: RouteTargetKind = mobile ? "library" : draft.targetKind;
  const sameDev = nextDeviceId === draft.sourceDeviceId;
  const disallowBidir = sameDev || mobile || nextKind === "library";
  const nextTargetAdapter =
    sameDev && !canDeviceCrossApp(nextCat)
      ? ""
      : pickDefaultTargetApp(nextCat, sameDev, effSourceAdapter);
  const nextCross =
    nextKind === "adapter" &&
    Boolean(effSourceAdapter) &&
    Boolean(nextTargetAdapter) &&
    effSourceAdapter !== nextTargetAdapter;
  const nextWriteMode: DeliveryMode = mobile
    ? "library_only"
    : nextCross && draft.writeMode === "overwrite" && draft.overwriteStrategy !== "ai_consolidate"
      ? "new_copy"
      : draft.writeMode;
  return {
    ...draft,
    targetDeviceId: nextDeviceId,
    targetKind: nextKind,
    writeMode: nextWriteMode,
    direction:
      disallowBidir && draft.direction === "bidirectional" ? "one_way" : draft.direction,
    targetAdapterId: nextTargetAdapter,
    manualTargetAdapter: false,
    customTargetAdapterId: "",
    baselineDeviceId:
      draft.baselineDeviceId !== draft.sourceDeviceId && draft.baselineDeviceId !== nextDeviceId
        ? draft.sourceDeviceId
        : draft.baselineDeviceId
  };
}

function sanitizeCrossAppWriteMode(
  targetKind: RouteTargetKind,
  sourceAdapter: string,
  targetAdapter: string,
  writeMode: DeliveryMode,
  overwriteStrategy: OverwriteStrategy
): DeliveryMode {
  const isCross =
    targetKind === "adapter" &&
    Boolean(sourceAdapter) &&
    Boolean(targetAdapter) &&
    sourceAdapter !== targetAdapter;
  if (isCross && writeMode === "overwrite" && overwriteStrategy !== "ai_consolidate") {
    return "new_copy";
  }
  return writeMode;
}

export function applySourceAdapterChange(
  draft: RouteDraft,
  nextSourceAdapter: string,
  targetCatalog: DeviceAppCatalog | null
): RouteDraft {
  const sameDev = Boolean(draft.sourceDeviceId) && draft.sourceDeviceId === draft.targetDeviceId;
  const nextTargetAdapter =
    sameDev && !draft.manualTargetAdapter && draft.targetAdapterId === nextSourceAdapter
      ? pickDefaultTargetApp(targetCatalog ?? undefined, true, nextSourceAdapter)
      : draft.targetAdapterId;
  const effTarget = draft.manualTargetAdapter
    ? draft.customTargetAdapterId.trim()
    : nextTargetAdapter;
  return {
    ...draft,
    sourceAdapterId: nextSourceAdapter,
    manualSourceAdapter: false,
    customSourceAdapterId: "",
    scopeMode: "all",
    scopeRule: createAllFlowRule(),
    targetAdapterId: nextTargetAdapter,
    writeMode: sanitizeCrossAppWriteMode(
      draft.targetKind,
      nextSourceAdapter,
      effTarget,
      draft.writeMode,
      draft.overwriteStrategy
    )
  };
}

export function applyTargetAdapterChange(
  draft: RouteDraft,
  nextTargetAdapter: string,
  effSourceAdapter: string
): RouteDraft {
  return {
    ...draft,
    targetAdapterId: nextTargetAdapter,
    manualTargetAdapter: false,
    customTargetAdapterId: "",
    writeMode: sanitizeCrossAppWriteMode(
      "adapter",
      effSourceAdapter,
      nextTargetAdapter,
      draft.writeMode,
      draft.overwriteStrategy
    )
  };
}

export function applyTargetKindChange(
  draft: RouteDraft,
  nextKind: RouteTargetKind,
  effSourceAdapter: string,
  targetCatalog: DeviceAppCatalog | null
): RouteDraft {
  const sameDev = Boolean(draft.sourceDeviceId) && draft.sourceDeviceId === draft.targetDeviceId;
  const nextTargetAdapter =
    nextKind === "adapter" && !draft.manualTargetAdapter && !draft.targetAdapterId
      ? sameDev && !canDeviceCrossApp(targetCatalog)
        ? ""
        : pickDefaultTargetApp(targetCatalog ?? undefined, sameDev, effSourceAdapter)
      : draft.targetAdapterId;
  const effTarget = draft.manualTargetAdapter
    ? draft.customTargetAdapterId.trim()
    : nextTargetAdapter;
  const baseWriteMode: DeliveryMode =
    nextKind === "library"
      ? "library_only"
      : draft.writeMode === "library_only"
        ? "new_copy"
        : draft.writeMode;
  return {
    ...draft,
    targetKind: nextKind,
    targetAdapterId: nextTargetAdapter,
    writeMode: sanitizeCrossAppWriteMode(
      nextKind,
      effSourceAdapter,
      effTarget,
      baseWriteMode,
      draft.overwriteStrategy
    ),
    direction:
      nextKind === "library" && draft.direction === "bidirectional" ? "one_way" : draft.direction
  };
}

export function applyScopeModeChange(
  draft: RouteDraft,
  nextMode: RouteScopeMode,
  sourceApp: CatalogSummaryApp | null
): RouteDraft {
  if (nextMode === "all") {
    return { ...draft, scopeMode: "all", scopeRule: createAllFlowRule() };
  }
  return {
    ...draft,
    scopeMode: "selected",
    scopeRule: {
      enabled: true,
      mode: "selected",
      includeAdapters: [],
      includeWorkspaces: sourceApp
        ? sourceApp.workspaces.map((ws) => withPrefix(sourceApp.adapterId, ws.workspaceId))
        : [],
      includeStandaloneAdapters:
        sourceApp && sourceApp.standaloneSessions.length > 0 ? [sourceApp.adapterId] : [],
      includeSessions: []
    }
  };
}

export function buildRouteUpsertPayload(
  draft: RouteDraft,
  draftSource: SyncRoute["source"],
  draftTarget: SyncRoute["target"],
  canBidirectional: boolean,
  editingRoute: SyncRoute | null
): SyncRouteUpsert {
  const isCrossApp =
    draftTarget.targetKind === "adapter" &&
    Boolean(draftSource.adapterId) &&
    Boolean(draftTarget.targetAdapterId) &&
    draftSource.adapterId !== draftTarget.targetAdapterId;
  const rawWriteMode: DeliveryMode =
    draft.targetKind === "library"
      ? "library_only"
      : draft.writeMode === "library_only"
        ? "new_copy"
        : draft.writeMode;
  const effectiveWriteMode: DeliveryMode =
    isCrossApp && rawWriteMode === "overwrite" && draft.overwriteStrategy !== "ai_consolidate"
      ? "new_copy"
      : rawWriteMode;
  const effectiveOverwriteStrategy: OverwriteStrategy =
    isCrossApp && effectiveWriteMode === "overwrite"
      ? "ai_consolidate"
      : draft.overwriteStrategy;
  return {
    name: editingRoute?.name ?? null,
    source: draftSource,
    target: draftTarget,
    direction:
      !canBidirectional && draft.direction === "bidirectional" ? "one_way" : draft.direction,
    writeMode: effectiveWriteMode,
    overwriteStrategy: effectiveOverwriteStrategy,
    baselineDeviceId:
      effectiveWriteMode === "overwrite" && effectiveOverwriteStrategy === "baseline_device"
        ? draft.baselineDeviceId || draft.sourceDeviceId
        : null,
    aiConsolidateMode: draft.aiConsolidateMode,
    missingWorkspaceAction: draft.missingWorkspaceAction
  };
}
