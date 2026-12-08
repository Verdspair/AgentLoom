import type { MessageKey } from "./i18n";
import type {
  AdapterSyncScope,
  DeviceAppCatalog,
  DirectedFlowRule,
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

export function formatRouteBadge(
  route: SyncRoute,
  perspectiveDeviceId: string,
  catalogs: DeviceAppCatalog[],
  t: TranslateFn
): string {
  const arrow =
    route.direction === "paused" ? "⏸" : route.direction === "bidirectional" ? "⇄" : "→";
  const isSourcePerspective = route.source.deviceId === perspectiveDeviceId;
  if (isSourcePerspective) {
    const dev = resolveDeviceName(route.target.deviceId, catalogs);
    const dest = formatRouteTargetSummary(route, catalogs, t);
    const strategy = formatRouteWriteStrategy(route, t);
    return route.target.targetKind === "library"
      ? `${arrow} ${dev} · ${dest}`
      : `${arrow} ${dev} · ${dest} · ${strategy}`;
  }
  const srcDev = resolveDeviceName(route.source.deviceId, catalogs);
  const srcApp = resolveAppName(route.source.deviceId, route.source.adapterId, catalogs);
  const strategy = formatRouteWriteStrategy(route, t);
  return `${arrow} ${srcDev} · ${srcApp} · ${strategy}`;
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
