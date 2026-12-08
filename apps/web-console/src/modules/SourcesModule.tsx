import {
  AlertTriangle,
  ArrowLeft,
  ChevronDown,
  ChevronRight,
  Laptop,
  Plus,
  SlidersHorizontal,
  Trash2
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  AgentSetupWizard,
  AiAssistRow,
  SharedTemplatesList,
  type AgentWizardInitial,
  type AgentWizardStep
} from "../components/AgentSetupWizard";
import { ProjectsDisclosureSection } from "../components/ProjectsDisclosureSection";
import {
  ActionButton,
  EmptyState,
  SegmentedControl,
  StatusDot
} from "../components/StatusPrimitives";
import { SyncRouteModal, type SyncRoutePreset } from "../components/SyncRouteModal";
import { SyncRoutesList } from "../components/SyncRoutesList";
import {
  useAdaptersQuery,
  useDeleteAdapterMutation,
  useHealthQuery,
  usePeerAdapterTemplatesQuery,
  usePreviewAppScopeMutation,
  useRoutesQuery
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { formatRelativeIso } from "../lib/format";
import { localizeDaemonMessage, useI18n } from "../lib/i18n";
import { canPickNativeDirectory } from "../lib/nativeDialog";
import {
  formatRouteBadge,
  isZeroSelectionScope,
  platformLabel,
  routeMatchesApp,
  routeMatchesStandalone,
  routeMatchesWorkspace
} from "../lib/routeHelpers";
import { useConsoleStore } from "../store/consoleStore";
import type {
  AdapterSummary,
  CatalogSummaryApp,
  DeviceAppCatalog,
  SharedAdapterTemplate,
  SyncRoute
} from "../types/loom";

export function SourcesModule() {
  const { locale, t } = useI18n();
  const canPickDir = useMemo(
    () => detectClientRuntime().supportsNativeFolderPicker && canPickNativeDirectory(),
    []
  );

  const pushToast = useConsoleStore((s) => s.pushToast);
  const sourcesSubTab = useConsoleStore((s) => s.sourcesSubTab);
  const setSourcesSubTab = useConsoleStore((s) => s.setSourcesSubTab);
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
  const [wizardStep, setWizardStep] = useState<AgentWizardStep>("pick_app");
  const [loadingScopeAdapterId, setLoadingScopeAdapterId] = useState<string | null>(null);

  const [expandedApps, setExpandedApps] = useState<Record<string, boolean>>({});
  const [routeModalOpen, setRouteModalOpen] = useState(false);
  const [editingRoute, setEditingRoute] = useState<SyncRoute | null>(null);
  const [routePreset, setRoutePreset] = useState<SyncRoutePreset | null>(null);

  const { data: health } = useHealthQuery();
  const { data: routesOverview } = useRoutesQuery();
  const { data: adaptersData } = useAdaptersQuery();
  const { data: sharedTemplatesData } = usePeerAdapterTemplatesQuery();

  const previewScopeMutation = usePreviewAppScopeMutation();
  const deleteAdapterMutation = useDeleteAdapterMutation();

  const adapters = adaptersData?.adapters ?? [];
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

  const sharedTemplates = (sharedTemplatesData?.templates ?? []).filter(
    (tpl) => !adapters.some((local) => local.id === tpl.id)
  );

  const openWizard = useCallback(
    (initial: AgentWizardInitial) => {
      setSourcesSubTab("apps");
      setWizardKey((k) => k + 1);
      setWizardStep(
        initial.kind === "scope" ? "choose_scope" : initial.kind === "yaml" ? "manual_yaml" : "pick_app"
      );
      setWizardInitial(initial);
    },
    [setSourcesSubTab]
  );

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
  }, [adapters, adaptersData, consumeSourcesScopeAdapterId, handleOpenAdapterScope, sourcesScopeAdapterId]);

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

  const handleReusePeerTemplate = (tpl: SharedAdapterTemplate) => {
    openWizard({ kind: "yaml", configYaml: tpl.configYaml, agentDataDir: "" });
    pushToast({
      tone: "info",
      title: t("sources.reusedToastTitle", { id: tpl.id }),
      detail: t("sources.reusedToastDetail")
    });
  };

  const handleDeleteAdapter = async (id: string) => {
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

  const renderRouteBadges = (routesList: SyncRoute[], perspectiveDeviceId: string) => {
    if (routesList.length === 0) {
      return null;
    }
    return (
      <div className="flex flex-wrap items-center gap-1.5">
        {routesList.map((route) => {
          const paused = route.direction === "paused";
          return (
            <button
              key={route.routeId}
              type="button"
              onClick={() => openEditRouteModal(route)}
              className={`inline-flex max-w-full cursor-pointer items-center rounded-md px-2 py-0.5 text-[11px] font-medium transition-colors ${
                paused
                  ? "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface-hover)]"
                  : "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)] hover:opacity-85"
              }`}
            >
              <span className="truncate">
                {formatRouteBadge(route, perspectiveDeviceId, deviceCatalogs, t)}
              </span>
            </button>
          );
        })}
      </div>
    );
  };

  const addingAgent = wizardInitial !== null;
  const hasAnyApp = deviceCatalogs.some((cat) => cat.apps.length > 0);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-4 py-2.5 sm:px-5 lg:px-6">
        <div className="flex flex-wrap items-center gap-3 sm:gap-4">
          <h1 className="text-[18px] font-semibold tracking-tight text-[var(--loom-text)]">
            {t("sources.title")}
          </h1>
          <SegmentedControl
            size="sm"
            value={sourcesSubTab}
            onChange={(next) => {
              setSourcesSubTab(next);
              if (addingAgent) {
                handleCloseWizard();
              }
            }}
            options={[
              { value: "apps", label: t("sources.subTabApps") },
              {
                value: "routes",
                label: t("sources.subTabRoutes", { count: activeRoutes.length })
              }
            ]}
          />
        </div>

        {addingAgent ? (
          <div className="flex flex-wrap items-center gap-2.5 sm:gap-3">
            {(wizardStep === "pick_app" || wizardStep === "choose_scope") && (
              <div className="flex items-center gap-1.5 text-xs">
                <span
                  className={`rounded-full px-2.5 py-1 font-medium ${
                    wizardStep === "pick_app"
                      ? "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                      : "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)]"
                  }`}
                >
                  {t("sources.wizardStep1")}
                </span>
                <ChevronRight className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                <span
                  className={`rounded-full px-2.5 py-1 font-medium ${
                    wizardStep === "choose_scope"
                      ? "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                      : "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)]"
                  }`}
                >
                  {t("sources.wizardStep2")}
                </span>
              </div>
            )}
            <ActionButton variant="ghost" size="sm" onClick={handleCloseWizard}>
              <ArrowLeft className="h-3.5 w-3.5" />
              <span>{t("sources.backToList")}</span>
            </ActionButton>
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-2">
            <ActionButton variant="secondary" size="sm" onClick={() => openCreateRouteModal()}>
              <Plus className="h-3.5 w-3.5" />
              <span>{t("routes.newRouteBtn")}</span>
            </ActionButton>
            <ActionButton variant="primary" size="sm" onClick={() => openWizard({ kind: "add" })}>
              <Plus className="h-3.5 w-3.5" />
              <span>{t("sources.addAgent")}</span>
            </ActionButton>
          </div>
        )}
      </div>

      <div className="loom-scrollbar flex-1 overflow-y-auto">
        {!addingAgent && sourcesSubTab === "apps" && (
          <div className="mx-auto w-full max-w-4xl space-y-6 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
            {!hasAnyApp ? (
              <EmptyState
                message={t("sources.emptyAgents")}
                action={
                  <ActionButton variant="primary" onClick={() => openWizard({ kind: "add" })}>
                    <Plus className="h-3.5 w-3.5" />
                    <span>{t("sources.addAgent")}</span>
                  </ActionButton>
                }
              />
            ) : (
              <div className="space-y-5">
                {deviceCatalogs.map((cat) => {
                  if (cat.apps.length === 0 && !cat.isLocal) {
                    return null;
                  }
                  return (
                    <section key={cat.deviceId} className="space-y-2.5">
                      <div className="flex flex-wrap items-center justify-between gap-2 px-1">
                        <div className="flex items-center gap-2 text-xs font-semibold text-[var(--loom-text-secondary)]">
                          <Laptop className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                          <span>{cat.deviceName}</span>
                          {cat.isLocal && (
                            <span className="rounded bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--loom-text-muted)]">
                              {t("devices.localDeviceFallback")}
                            </span>
                          )}
                          <span className="font-normal text-[var(--loom-text-muted)]">
                            {platformLabel(cat.platform, t)}
                          </span>
                          {!cat.online && (
                            <span className="font-normal text-[var(--loom-text-muted)]">
                              · {t("devices.offline")}
                            </span>
                          )}
                        </div>
                        <span className="text-xs text-[var(--loom-text-muted)]">
                          {t("sources.deviceAppsCount", { count: cat.apps.length })}
                        </span>
                      </div>

                      {cat.apps.length === 0 ? (
                        <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-5 text-center">
                          <p className="text-xs text-[var(--loom-text-muted)]">{t("sources.emptyAgents")}</p>
                          <div className="mt-3">
                            <ActionButton size="sm" variant="primary" onClick={() => openWizard({ kind: "add" })}>
                              <Plus className="h-3.5 w-3.5" />
                              <span>{t("sources.addAgent")}</span>
                            </ActionButton>
                          </div>
                        </div>
                      ) : (
                        <div className="divide-y divide-[var(--loom-border)] overflow-hidden rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                          {cat.apps.map((app) => {
                            const appKey = `${cat.deviceId}::${app.adapterId}`;
                            const localAdapter = cat.isLocal
                              ? adapters.find((a) => a.id === app.adapterId) ?? null
                              : null;
                            const zeroSelected = isZeroSelectionScope(localAdapter?.syncScope);
                            const isAllScope =
                              !localAdapter?.syncScope || localAdapter.syncScope.mode === "all";
                            const isLoadingScope =
                              previewScopeMutation.isPending && loadingScopeAdapterId === app.adapterId;
                            const appRoutes = activeRoutes.filter((r) =>
                              routeMatchesApp(r, cat.deviceId, app.adapterId)
                            );
                            const hasChildren =
                              app.workspaces.length > 0 || app.standaloneSessions.length > 0;
                            const isExpanded = expandedApps[appKey] ?? (cat.isLocal && hasChildren);

                            return (
                              <div key={appKey}>
                                <div className="flex flex-wrap items-start justify-between gap-3 px-4 py-3.5 sm:px-5">
                                  <div className="min-w-0 flex-1 space-y-1.5">
                                    <div className="flex flex-wrap items-center gap-2">
                                      <button
                                        type="button"
                                        disabled={!hasChildren}
                                        onClick={() =>
                                          setExpandedApps((prev) => ({
                                            ...prev,
                                            [appKey]: !isExpanded
                                          }))
                                        }
                                        className="inline-flex min-h-[28px] cursor-pointer items-center gap-1.5 text-left disabled:cursor-default"
                                      >
                                        {hasChildren ? (
                                          isExpanded ? (
                                            <ChevronDown className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
                                          ) : (
                                            <ChevronRight className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
                                          )
                                        ) : (
                                          <StatusDot
                                            tone={
                                              localAdapter?.state === "active" || !cat.isLocal
                                                ? "success"
                                                : "warn"
                                            }
                                          />
                                        )}
                                        <span className="truncate text-[14px] font-semibold text-[var(--loom-text)]">
                                          {app.displayName}
                                        </span>
                                      </button>

                                      <span className="text-xs text-[var(--loom-text-muted)]">
                                        {t("sources.sessionsCountShort", { count: app.sessionCount })}
                                      </span>

                                      {localAdapter &&
                                        (zeroSelected ? (
                                          <span className="inline-flex items-center gap-1 rounded-full bg-[var(--loom-warn-soft)] px-2 py-0.5 text-[11px] font-medium text-[var(--loom-warn)]">
                                            <AlertTriangle className="h-3 w-3 shrink-0" />
                                            <span>{t("sources.zeroSelectionBadge")}</span>
                                          </span>
                                        ) : (
                                          <span
                                            className={`inline-flex shrink-0 items-center rounded-full px-2 py-0.5 text-[11px] font-medium ${
                                              isAllScope
                                                ? "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-secondary)]"
                                                : "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                                            }`}
                                          >
                                            {isAllScope
                                              ? t("sources.scopeBadgeAll")
                                              : t("sources.scopeBadgeSelected", {
                                                  workspaces: localAdapter.syncScope?.includeWorkspaces.length ?? 0,
                                                  sessions: localAdapter.syncScope?.includeSessions.length ?? 0
                                                })}
                                          </span>
                                        ))}
                                    </div>

                                    {localAdapter?.dataDir && (
                                      <div className="truncate pl-5.5 font-mono text-[11.5px] text-[var(--loom-text-muted)]">
                                        {localAdapter.dataDir}
                                      </div>
                                    )}

                                    {appRoutes.length > 0 && (
                                      <div className="pl-5.5 pt-0.5">
                                        {renderRouteBadges(appRoutes, cat.deviceId)}
                                      </div>
                                    )}
                                  </div>

                                  <div className="flex flex-wrap items-center gap-1">
                                    <ActionButton
                                      size="sm"
                                      variant="secondary"
                                      onClick={() =>
                                        openCreateRouteModal({
                                          sourceDeviceId: cat.deviceId,
                                          sourceAdapterId: app.adapterId
                                        })
                                      }
                                    >
                                      <Plus className="h-3.5 w-3.5" />
                                      <span>{t("routes.syncToBtn")}</span>
                                    </ActionButton>

                                    {localAdapter?.dataDir && (
                                      <ActionButton
                                        size="sm"
                                        variant={zeroSelected ? "primary" : "ghost"}
                                        disabled={previewScopeMutation.isPending}
                                        onClick={() => void handleOpenAdapterScope(localAdapter)}
                                      >
                                        <SlidersHorizontal className="h-3.5 w-3.5" />
                                        <span>{isLoadingScope ? t("sources.scanning") : t("sources.manageScope")}</span>
                                      </ActionButton>
                                    )}

                                    {localAdapter && (
                                      <>
                                        <ActionButton
                                          size="sm"
                                          variant="ghost"
                                          onClick={() =>
                                            openWizard({
                                              kind: "yaml",
                                              configYaml: localAdapter.configYaml,
                                              agentDataDir: localAdapter.dataDir ?? ""
                                            })
                                          }
                                        >
                                          <span>YAML</span>
                                        </ActionButton>
                                        <ActionButton
                                          size="sm"
                                          variant="ghost"
                                          aria-label={`${t("common.delete")} ${localAdapter.id}`}
                                          disabled={deleteAdapterMutation.isPending}
                                          onClick={() => void handleDeleteAdapter(localAdapter.id)}
                                        >
                                          <Trash2 className="h-3.5 w-3.5 text-[var(--loom-text-muted)] hover:text-[var(--loom-danger)]" />
                                        </ActionButton>
                                      </>
                                    )}
                                  </div>
                                </div>

                                {isExpanded && hasChildren && (
                                  <div className="divide-y divide-[var(--loom-border)] border-t border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/30">
                                    {app.workspaces.map((ws) => {
                                      const wsRoutes = activeRoutes.filter((r) =>
                                        routeMatchesWorkspace(r, cat.deviceId, app.adapterId, ws.workspaceId)
                                      );
                                      return (
                                        <div
                                          key={ws.workspaceId}
                                          className="flex flex-wrap items-center justify-between gap-2.5 py-2.5 pr-4 pl-9 sm:pr-5 sm:pl-11"
                                        >
                                          <div className="min-w-0 flex-1 space-y-1">
                                            <div className="flex flex-wrap items-center gap-2 text-[13px]">
                                              <span className="truncate font-medium text-[var(--loom-text)]">
                                                {ws.workspaceName}
                                              </span>
                                              <span className="text-xs text-[var(--loom-text-muted)]">
                                                {t("sources.sessionsCountShort", { count: ws.sessionCount })}
                                              </span>
                                              {ws.latestUpdatedAt && (
                                                <span className="text-[11px] text-[var(--loom-text-muted)]">
                                                  · {formatRelativeIso(ws.latestUpdatedAt, locale)}
                                                </span>
                                              )}
                                            </div>
                                            {renderRouteBadges(wsRoutes, cat.deviceId)}
                                          </div>
                                          <ActionButton
                                            size="sm"
                                            variant="ghost"
                                            onClick={() =>
                                              openCreateRouteModal({
                                                sourceDeviceId: cat.deviceId,
                                                sourceAdapterId: app.adapterId,
                                                sourceWorkspaceId: ws.workspaceId
                                              })
                                            }
                                          >
                                            <Plus className="h-3.5 w-3.5" />
                                            <span>{t("routes.syncToBtn")}</span>
                                          </ActionButton>
                                        </div>
                                      );
                                    })}

                                    {app.standaloneSessions.length > 0 && (() => {
                                      const standaloneRoutes = activeRoutes.filter((r) =>
                                        routeMatchesStandalone(r, cat.deviceId, app.adapterId)
                                      );
                                      return (
                                        <div className="flex flex-wrap items-center justify-between gap-2.5 py-2.5 pr-4 pl-9 sm:pr-5 sm:pl-11">
                                          <div className="min-w-0 flex-1 space-y-1">
                                            <div className="flex flex-wrap items-center gap-2 text-[13px]">
                                              <span className="font-medium text-[var(--loom-text-secondary)]">
                                                {t("sessions.standaloneGroup")}
                                              </span>
                                              <span className="text-xs text-[var(--loom-text-muted)]">
                                                {t("sources.sessionsCountShort", {
                                                  count: app.standaloneSessions.length
                                                })}
                                              </span>
                                            </div>
                                            {renderRouteBadges(standaloneRoutes, cat.deviceId)}
                                          </div>
                                          <ActionButton
                                            size="sm"
                                            variant="ghost"
                                            onClick={() =>
                                              openCreateRouteModal({
                                                sourceDeviceId: cat.deviceId,
                                                sourceAdapterId: app.adapterId,
                                                sourceStandalone: true
                                              })
                                            }
                                          >
                                            <Plus className="h-3.5 w-3.5" />
                                            <span>{t("routes.syncToBtn")}</span>
                                          </ActionButton>
                                        </div>
                                      );
                                    })()}
                                  </div>
                                )}
                              </div>
                            );
                          })}
                        </div>
                      )}
                    </section>
                  );
                })}
              </div>
            )}

            <SharedTemplatesList templates={sharedTemplates} onReuse={handleReusePeerTemplate} />
            <AiAssistRow />

            <ProjectsDisclosureSection
              localDeviceId={localDeviceId}
              canPickDir={canPickDir}
              forceExpand={sourcesExpandProjects}
              onConsumedForceExpand={consumeSourcesExpandProjects}
            />
          </div>
        )}

        {!addingAgent && sourcesSubTab === "routes" && (
          <SyncRoutesList
            routes={activeRoutes}
            catalogs={deviceCatalogs}
            filterDeviceId={routeFilterDeviceId}
            onClearFilter={() => setRouteFilterDeviceId(null)}
            onCreateRoute={openCreateRouteModal}
            onEditRoute={openEditRouteModal}
          />
        )}

        {wizardInitial && (
          <AgentSetupWizard
            key={wizardKey}
            initial={wizardInitial}
            sharedTemplates={sharedTemplates}
            mcpCommandTemplate={adaptersData?.mcpStatus.commandTemplate ?? "loom mcp --mode adapter"}
            onStepChange={setWizardStep}
            onClose={handleCloseWizard}
          />
        )}
      </div>

      <SyncRouteModal
        open={routeModalOpen}
        editingRoute={editingRoute}
        preset={routePreset}
        catalogs={deviceCatalogs}
        localDeviceId={localDeviceId}
        onClose={() => {
          setRouteModalOpen(false);
          setEditingRoute(null);
          setRoutePreset(null);
        }}
      />
    </div>
  );
}
