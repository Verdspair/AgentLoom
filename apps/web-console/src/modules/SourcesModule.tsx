import {
  AlertTriangle,
  Code2,
  MoreHorizontal,
  Plus,
  SlidersHorizontal,
  Trash2,
  X
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AgentSetupWizard, type AgentWizardInitial } from "../components/AgentSetupWizard";
import { ProjectsDisclosureSection } from "../components/ProjectsDisclosureSection";
import { ActionButton, StatusDot } from "../components/StatusPrimitives";
import { SyncRouteModal, type SyncRoutePreset } from "../components/SyncRouteModal";
import { SyncRoutesList } from "../components/SyncRoutesList";
import {
  useAdaptersQuery,
  useDeleteAdapterMutation,
  useDeleteRouteMutation,
  useHealthQuery,
  usePeerAdapterTemplatesQuery,
  usePeersQuery,
  usePreviewAppScopeMutation,
  useRoutesQuery,
  useUpdateRouteMutation,
  useWorkspacesQuery
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { localizeDaemonMessage, useI18n } from "../lib/i18n";
import { canPickNativeDirectory } from "../lib/nativeDialog";
import {
  isMobilePlatform,
  isZeroSelectionScope,
  resolveDeviceName,
  toRouteUpsert
} from "../lib/routeHelpers";
import { useConsoleStore } from "../store/consoleStore";
import type {
  AdapterSummary,
  CatalogSummaryApp,
  DeviceAppCatalog,
  RouteDirection,
  SyncRoute
} from "../types/loom";

export function SourcesModule() {
  const { locale, t } = useI18n();
  const canPickDir = useMemo(
    () => detectClientRuntime().supportsNativeFolderPicker && canPickNativeDirectory(),
    []
  );

  const pushToast = useConsoleStore((s) => s.pushToast);
  const routeFilterDeviceId = useConsoleStore((s) => s.routeFilterDeviceId);
  const setRouteFilterDeviceId = useConsoleStore((s) => s.setRouteFilterDeviceId);
  const sourcesOpenWizard = useConsoleStore((s) => s.sourcesOpenWizard);
  const consumeSourcesOpenWizard = useConsoleStore((s) => s.consumeSourcesOpenWizard);
  const sourcesExpandProjects = useConsoleStore((s) => s.sourcesExpandProjects);
  const consumeSourcesExpandProjects = useConsoleStore((s) => s.consumeSourcesExpandProjects);
  const sourcesScopeAdapterId = useConsoleStore((s) => s.sourcesScopeAdapterId);
  const consumeSourcesScopeAdapterId = useConsoleStore((s) => s.consumeSourcesScopeAdapterId);

  const [wizardInitial, setWizardInitial] = useState<AgentWizardInitial | null>(null);
  const [wizardKey, setWizardKey] = useState(0);
  const [loadingScopeAdapterId, setLoadingScopeAdapterId] = useState<string | null>(null);
  const [openMenuAdapterId, setOpenMenuAdapterId] = useState<string | null>(null);

  const [routeModalOpen, setRouteModalOpen] = useState(false);
  const [editingRoute, setEditingRoute] = useState<SyncRoute | null>(null);
  const [routePreset, setRoutePreset] = useState<SyncRoutePreset | null>(null);
  const [mutatingRouteId, setMutatingRouteId] = useState<string | null>(null);
  const [focusWorkspaceId, setFocusWorkspaceId] = useState<string | null>(null);

  const pausedPrevDirRef = useRef<Record<string, RouteDirection>>({});
  const menuContainerRef = useRef<HTMLDivElement | null>(null);

  const { data: health } = useHealthQuery();
  const { data: routesOverview } = useRoutesQuery();
  const { data: adaptersData } = useAdaptersQuery();
  const { data: peersData } = usePeersQuery();
  const { data: workspacesData } = useWorkspacesQuery();
  const { data: sharedTemplatesData } = usePeerAdapterTemplatesQuery();

  const previewScopeMutation = usePreviewAppScopeMutation();
  const deleteAdapterMutation = useDeleteAdapterMutation();
  const updateRouteMutation = useUpdateRouteMutation();
  const deleteRouteMutation = useDeleteRouteMutation();

  const adapters = adaptersData?.adapters ?? [];
  const peers = peersData?.peers ?? [];
  const activeRoutes = useMemo(
    () => (routesOverview?.routes ?? []).filter((r) => !r.deleted),
    [routesOverview?.routes]
  );
  const localDeviceId =
    health?.deviceId ?? routesOverview?.catalogs.find((c) => c.isLocal)?.deviceId ?? "";

  const deviceCatalogs = useMemo<DeviceAppCatalog[]>(() => {
    const rawCatalogs = routesOverview?.catalogs ?? [];
    const localCat =
      rawCatalogs.find((c) => c.isLocal || (localDeviceId && c.deviceId === localDeviceId)) ?? null;
    const remotes = rawCatalogs.filter((c) => c !== localCat);

    const localApps: CatalogSummaryApp[] = [...(localCat?.apps ?? [])];
    for (const adapter of adapters) {
      if (!localApps.some((a) => a.adapterId === adapter.id)) {
        localApps.push({
          adapterId: adapter.id,
          displayName: adapter.displayName,
          sessionCount: 0,
          latestUpdatedAt: adapter.updatedAt,
          workspaces: [],
          standaloneSessions: []
        });
      }
    }

    const mergedLocal: DeviceAppCatalog | null =
      localCat || localApps.length > 0 || localDeviceId
        ? {
            deviceId: localCat?.deviceId ?? localDeviceId,
            deviceName:
              localCat?.deviceName ?? health?.deviceName ?? t("devices.localDeviceFallback"),
            isLocal: true,
            online: true,
            platform: localCat?.platform ?? "unknown",
            totalSessions:
              localCat?.totalSessions ??
              localApps.reduce((sum, app) => sum + app.sessionCount, 0),
            cachedOffline: false,
            apps: localApps
          }
        : null;

    return mergedLocal ? [mergedLocal, ...remotes] : remotes;
  }, [adapters, health?.deviceName, localDeviceId, routesOverview?.catalogs, t]);

  const localSessionCountMap = useMemo(() => {
    const map = new Map<string, number>();
    const localCat = deviceCatalogs.find((c) => c.isLocal);
    for (const app of localCat?.apps ?? []) {
      map.set(app.adapterId, app.sessionCount);
    }
    return map;
  }, [deviceCatalogs]);

  const peerTemplates = useMemo(
    () =>
      (sharedTemplatesData?.templates ?? []).filter(
        (tpl) => !adapters.some((local) => local.id === tpl.id)
      ),
    [adapters, sharedTemplatesData?.templates]
  );

  const unmappedWorkspaceIds = useMemo(
    () =>
      (workspacesData?.workspaces ?? [])
        .filter((ws) => ws.missingLocalMapping)
        .map((ws) => ws.id),
    [workspacesData?.workspaces]
  );

  const filterDeviceName = routeFilterDeviceId
    ? resolveDeviceName(routeFilterDeviceId, deviceCatalogs)
    : "";

  const openWizard = useCallback((initial: AgentWizardInitial) => {
    setWizardKey((k) => k + 1);
    setWizardInitial(initial);
  }, []);

  const handleCloseWizard = useCallback(() => {
    setWizardInitial(null);
  }, []);

  const handleOpenAdapterScope = useCallback(
    async (adapter: AdapterSummary) => {
      if (!adapter.dataDir) {
        return;
      }
      setLoadingScopeAdapterId(adapter.id);
      try {
        const preview = await previewScopeMutation.mutateAsync(adapter.dataDir);
        openWizard({ kind: "scope", preview, existingAdapter: adapter });
      } catch (err) {
        pushToast({
          tone: "danger",
          title: locale === "en" ? "Failed to scan folder" : "读取目录失败",
          detail:
            err instanceof Error
              ? localizeDaemonMessage(err.message, locale)
              : locale === "en"
                ? "Verify the folder path is valid"
                : "请确认目录路径有效"
        });
      } finally {
        setLoadingScopeAdapterId((curr) => (curr === adapter.id ? null : curr));
      }
    },
    [locale, openWizard, previewScopeMutation, pushToast]
  );

  useEffect(() => {
    if (sourcesOpenWizard) {
      openWizard({ kind: "add" });
      consumeSourcesOpenWizard();
    }
  }, [consumeSourcesOpenWizard, openWizard, sourcesOpenWizard]);

  useEffect(() => {
    if (!sourcesScopeAdapterId || !adaptersData) {
      return;
    }
    const target = adapters.find((a) => a.id === sourcesScopeAdapterId);
    consumeSourcesScopeAdapterId();
    if (target?.dataDir) {
      void handleOpenAdapterScope(target);
    }
  }, [
    adapters,
    adaptersData,
    consumeSourcesScopeAdapterId,
    handleOpenAdapterScope,
    sourcesScopeAdapterId
  ]);

  useEffect(() => {
    if (!openMenuAdapterId) {
      return;
    }
    const handleMouseDown = (e: MouseEvent) => {
      if (menuContainerRef.current && !menuContainerRef.current.contains(e.target as Node)) {
        setOpenMenuAdapterId(null);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setOpenMenuAdapterId(null);
      }
    };
    window.addEventListener("mousedown", handleMouseDown);
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("mousedown", handleMouseDown);
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [openMenuAdapterId]);

  const openCreateRouteModal = (preset?: SyncRoutePreset) => {
    setEditingRoute(null);
    setRoutePreset(preset ?? null);
    setRouteModalOpen(true);
  };

  const openEditRouteModal = (route: SyncRoute) => {
    setEditingRoute(route);
    setRoutePreset(null);
    setRouteModalOpen(true);
  };

  const handleDeleteAdapter = async (id: string) => {
    setOpenMenuAdapterId(null);
    try {
      await deleteAdapterMutation.mutateAsync(id);
      pushToast({ tone: "info", title: t("sources.deletedToast", { id }) });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Delete failed" : "移除失败",
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const handleToggleRoutePause = async (route: SyncRoute) => {
    const isPaused = route.direction === "paused";
    let nextDirection: RouteDirection;
    if (isPaused) {
      const targetCat = deviceCatalogs.find((c) => c.deviceId === route.target.deviceId);
      const disallowBidir =
        route.source.deviceId === route.target.deviceId ||
        route.target.targetKind === "library" ||
        isMobilePlatform(targetCat?.platform);
      const prevDir = pausedPrevDirRef.current[route.routeId];
      nextDirection = disallowBidir
        ? "one_way"
        : prevDir && prevDir !== "paused"
          ? prevDir
          : "bidirectional";
    } else {
      pausedPrevDirRef.current[route.routeId] = route.direction;
      nextDirection = "paused";
    }
    setMutatingRouteId(route.routeId);
    try {
      await updateRouteMutation.mutateAsync({
        routeId: route.routeId,
        payload: toRouteUpsert(route, { direction: nextDirection })
      });
      pushToast({
        tone: "info",
        title: isPaused ? t("routes.resumedToast") : t("routes.pausedToast")
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    } finally {
      setMutatingRouteId((curr) => (curr === route.routeId ? null : curr));
    }
  };

  const handleDeleteRoute = async (route: SyncRoute) => {
    setMutatingRouteId(route.routeId);
    try {
      await deleteRouteMutation.mutateAsync(route.routeId);
      pushToast({ tone: "info", title: t("routes.deletedToast") });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("routes.deleteFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    } finally {
      setMutatingRouteId((curr) => (curr === route.routeId ? null : curr));
    }
  };

  const handleConsumedFocusWorkspace = useCallback(() => {
    setFocusWorkspaceId(null);
  }, []);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-4 py-2.5 sm:px-5 lg:px-6">
        <div className="flex flex-wrap items-center gap-2.5">
          <h1 className="text-[18px] font-semibold tracking-tight text-[var(--loom-text)]">
            {t("sources.title")}
          </h1>

          {routeFilterDeviceId && (
            <span className="inline-flex items-center gap-1.5 rounded-full border border-[var(--loom-accent)]/35 bg-[var(--loom-accent-soft)] px-3 py-1 text-xs font-medium text-[var(--loom-accent-text)]">
              <span>{t("routes.filteredByDevice", { device: filterDeviceName })}</span>
              <button
                type="button"
                aria-label={t("common.close")}
                onClick={() => setRouteFilterDeviceId(null)}
                className="cursor-pointer rounded-full p-0.5 hover:bg-[var(--loom-surface)]/50"
              >
                <X className="h-3 w-3" />
              </button>
            </span>
          )}
        </div>
      </div>

      <div className="loom-scrollbar flex-1 overflow-y-auto">
        <div className="mx-auto w-full max-w-4xl space-y-6 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
          <section className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2 px-0.5">
              <div className="flex items-center gap-2">
                <h2 className="text-[13.5px] font-semibold text-[var(--loom-text)]">
                  {t("sync.localAppsTitle")}
                </h2>
                {adapters.length > 0 && (
                  <span className="inline-flex min-w-[22px] items-center justify-center rounded-full bg-[var(--loom-surface-subtle)] px-2 py-0.5 text-xs font-medium text-[var(--loom-text-secondary)]">
                    {adapters.length}
                  </span>
                )}
              </div>

              <ActionButton
                size="sm"
                variant="primary"
                className="min-h-[44px] sm:min-h-[32px]"
                onClick={() => openWizard({ kind: "add" })}
              >
                <Plus className="h-3.5 w-3.5" />
                <span>
                  {peerTemplates.length > 0
                    ? t("sync.addLocalAppWithTemplates", { count: peerTemplates.length })
                    : t("sync.addLocalAppBtn")}
                </span>
              </ActionButton>
            </div>

            {adapters.length === 0 ? (
              <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] px-5 py-5 text-center text-xs leading-relaxed text-[var(--loom-text-muted)]">
                {t("sync.localAppsEmpty")}
              </div>
            ) : (
              <div
                ref={menuContainerRef}
                className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]"
              >
                {adapters.map((adapter) => {
                  const zeroSelected = isZeroSelectionScope(adapter.syncScope);
                  const isAllScope = !adapter.syncScope || adapter.syncScope.mode === "all";
                  const sessionCount = localSessionCountMap.get(adapter.id) ?? 0;
                  const isLoadingScope =
                    previewScopeMutation.isPending && loadingScopeAdapterId === adapter.id;
                  const menuOpen = openMenuAdapterId === adapter.id;

                  return (
                    <div
                      key={adapter.id}
                      className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5"
                    >
                      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
                        <StatusDot tone={adapter.state === "active" ? "success" : "warn"} />
                        <span className="truncate text-[14px] font-semibold text-[var(--loom-text)]">
                          {adapter.displayName || adapter.id}
                        </span>

                        {zeroSelected ? (
                          <span className="inline-flex items-center gap-1 rounded-full bg-[var(--loom-warn-soft)] px-2 py-0.5 text-xs font-medium text-[var(--loom-warn)]">
                            <AlertTriangle className="h-3 w-3 shrink-0" />
                            <span>{t("sources.zeroSelectionBadge")}</span>
                          </span>
                        ) : (
                          <span
                            className={`inline-flex shrink-0 items-center rounded-full px-2 py-0.5 text-xs font-medium ${
                              isAllScope
                                ? "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-secondary)]"
                                : "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                            }`}
                          >
                            {isAllScope
                              ? t("sources.scopeBadgeAll")
                              : t("sources.scopeBadgeSelected", {
                                  workspaces: adapter.syncScope?.includeWorkspaces.length ?? 0,
                                  sessions: adapter.syncScope?.includeSessions.length ?? 0
                                })}
                          </span>
                        )}

                        <span className="text-xs text-[var(--loom-text-muted)]">
                          {t("sources.sessionsCountShort", { count: sessionCount })}
                        </span>
                      </div>

                      <div className="flex shrink-0 items-center gap-1.5">
                        {adapter.dataDir && (
                          <ActionButton
                            size="sm"
                            variant={zeroSelected ? "primary" : "secondary"}
                            disabled={previewScopeMutation.isPending}
                            className="min-h-[44px] sm:min-h-[32px]"
                            onClick={() => void handleOpenAdapterScope(adapter)}
                          >
                            <SlidersHorizontal className="h-3.5 w-3.5" />
                            <span>
                              {isLoadingScope ? t("sources.scanning") : t("sources.manageScope")}
                            </span>
                          </ActionButton>
                        )}

                        <div className="relative">
                          <ActionButton
                            size="sm"
                            variant="ghost"
                            aria-label={t("sync.moreAppActions")}
                            className="min-h-[44px] min-w-[44px] sm:min-h-[32px] sm:min-w-[32px]"
                            onClick={() =>
                              setOpenMenuAdapterId((curr) =>
                                curr === adapter.id ? null : adapter.id
                              )
                            }
                          >
                            <MoreHorizontal className="h-4 w-4" />
                          </ActionButton>

                          {menuOpen && (
                            <div className="absolute right-0 z-30 mt-1 w-36 overflow-hidden rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-1 shadow-lg">
                              <button
                                type="button"
                                onClick={() => {
                                  setOpenMenuAdapterId(null);
                                  openWizard({
                                    kind: "yaml",
                                    configYaml: adapter.configYaml,
                                    agentDataDir: adapter.dataDir ?? ""
                                  });
                                }}
                                className="flex min-h-[40px] w-full cursor-pointer items-center gap-2 rounded-lg px-2.5 text-left text-xs font-medium text-[var(--loom-text)] hover:bg-[var(--loom-surface-subtle)] sm:min-h-[32px]"
                              >
                                <Code2 className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                                <span>YAML</span>
                              </button>
                              <button
                                type="button"
                                disabled={deleteAdapterMutation.isPending}
                                onClick={() => void handleDeleteAdapter(adapter.id)}
                                className="flex min-h-[40px] w-full cursor-pointer items-center gap-2 rounded-lg px-2.5 text-left text-xs font-medium text-[var(--loom-danger)] hover:bg-[var(--loom-danger-soft)] disabled:opacity-40 sm:min-h-[32px]"
                              >
                                <Trash2 className="h-3.5 w-3.5" />
                                <span>{t("common.delete")}</span>
                              </button>
                            </div>
                          )}
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          <SyncRoutesList
            routes={activeRoutes}
            catalogs={deviceCatalogs}
            peers={peers}
            localDeviceId={localDeviceId}
            filterDeviceId={routeFilterDeviceId}
            unmappedWorkspaceIds={unmappedWorkspaceIds}
            mutatingRouteId={mutatingRouteId}
            onClearFilter={() => setRouteFilterDeviceId(null)}
            onCreateRoute={openCreateRouteModal}
            onEditRoute={openEditRouteModal}
            onTogglePause={(route) => void handleToggleRoutePause(route)}
            onDeleteRoute={(route) => void handleDeleteRoute(route)}
            onBindWorkspace={(workspaceId) => setFocusWorkspaceId(workspaceId)}
          />

          <ProjectsDisclosureSection
            localDeviceId={localDeviceId}
            canPickDir={canPickDir}
            forceExpand={sourcesExpandProjects}
            onConsumedForceExpand={consumeSourcesExpandProjects}
            focusWorkspaceId={focusWorkspaceId}
            onConsumedFocusWorkspace={handleConsumedFocusWorkspace}
          />
        </div>
      </div>

      <SyncRouteModal
        open={routeModalOpen}
        editingRoute={editingRoute}
        preset={routePreset}
        catalogs={deviceCatalogs}
        localDeviceId={localDeviceId}
        onRequestAddLocalApp={() => openWizard({ kind: "add" })}
        disableEscape={Boolean(wizardInitial)}
        onClose={() => {
          setRouteModalOpen(false);
          setEditingRoute(null);
          setRoutePreset(null);
        }}
      />

      {wizardInitial && (
        <AgentSetupWizard
          key={wizardKey}
          initial={wizardInitial}
          sharedTemplates={peerTemplates}
          mcpCommandTemplate={adaptersData?.mcpStatus.commandTemplate ?? "loom mcp --mode adapter"}
          onClose={handleCloseWizard}
        />
      )}
    </div>
  );
}
