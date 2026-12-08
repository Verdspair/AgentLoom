import type { MessageKey } from "./i18n";
import type {
  AdapterSyncScope,
  DeviceAppCatalog,
  DirectedFlowRule,
  PeerSummary,
  SyncDirection,
  SyncRoute,
  SyncRouteUpsert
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
    return t("routes.writeShortNewCopy");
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

