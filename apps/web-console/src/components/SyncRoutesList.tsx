import {
  AlertTriangle,
  ArrowLeftRight,
  ArrowRight,
  FolderOpen,
  Laptop,
  Library,
  Pause,
  Pencil,
  Play,
  Plus,
  Smartphone,
  Sparkles,
  Trash2
} from "lucide-react";
import { useMemo } from "react";
import { useI18n } from "../lib/i18n";
import {
  buildSyncFlowGroups,
  countActiveSyncFlows,
  findRouteUnmappedWorkspaceId,
  formatRouteScopeSummary,
  formatRouteTargetSummary,
  formatRouteWriteStrategy,
  isMobilePlatform,
  resolveDeviceName
} from "../lib/routeHelpers";
import type { DeviceAppCatalog, PeerSummary, SyncRoute } from "../types/loom";
import { ActionButton } from "./StatusPrimitives";
import type { SyncRoutePreset } from "./SyncRouteModal";

export interface SyncRoutesListProps {
  routes: SyncRoute[];
  catalogs: DeviceAppCatalog[];
  peers: PeerSummary[];
  localDeviceId: string;
  filterDeviceId: string | null;
  unmappedWorkspaceIds: string[];
  mutatingRouteId?: string | null;
  onClearFilter: () => void;
  onCreateRoute: (preset?: SyncRoutePreset) => void;
  onEditRoute: (route: SyncRoute) => void;
  onTogglePause: (route: SyncRoute) => void;
  onDeleteRoute: (route: SyncRoute) => void;
  onBindWorkspace: (workspaceId: string) => void;
}

function DevicePlatformIcon({ platform }: { platform: string }) {
  return isMobilePlatform(platform) ? (
    <Smartphone className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
  ) : (
    <Laptop className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
  );
}

export function SyncRoutesList({
  routes,
  catalogs,
  peers,
  localDeviceId,
  filterDeviceId,
  unmappedWorkspaceIds,
  mutatingRouteId,
  onClearFilter,
  onCreateRoute,
  onEditRoute,
  onTogglePause,
  onDeleteRoute,
  onBindWorkspace
}: SyncRoutesListProps) {
  const { t } = useI18n();

  const flowGroups = useMemo(
    () => buildSyncFlowGroups(routes, catalogs, peers, localDeviceId, filterDeviceId),
    [catalogs, filterDeviceId, localDeviceId, peers, routes]
  );

  const activeFlowCount = useMemo(
    () => countActiveSyncFlows(routes, catalogs, peers, localDeviceId, filterDeviceId),
    [catalogs, filterDeviceId, localDeviceId, peers, routes]
  );

  const filterDeviceName = filterDeviceId ? resolveDeviceName(filterDeviceId, catalogs) : "";

  return (
    <section className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2 px-0.5">
        <div className="flex items-center gap-2">
          <h2 className="text-[13.5px] font-semibold text-[var(--loom-text)]">
            {t("sync.flowsTitle")}
          </h2>
          <span className="inline-flex min-w-[22px] items-center justify-center rounded-full bg-[var(--loom-surface-subtle)] px-2 py-0.5 text-xs font-medium text-[var(--loom-text-secondary)]">
            {activeFlowCount}
          </span>
        </div>

        <ActionButton
          size="sm"
          variant="secondary"
          className="min-h-[44px] sm:min-h-[32px]"
          onClick={() =>
            onCreateRoute(filterDeviceId ? { targetDeviceId: filterDeviceId } : undefined)
          }
        >
          <Plus className="h-3.5 w-3.5" />
          <span>{t("sync.addFlowBtn")}</span>
        </ActionButton>
      </div>

      {flowGroups.length === 0 ? (
        <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] px-5 py-7 text-center">
          <p className="text-xs leading-relaxed text-[var(--loom-text-muted)]">
            {filterDeviceId
              ? t("routes.emptyFiltered", { device: filterDeviceName })
              : t("sync.flowsEmpty")}
          </p>
          {filterDeviceId && (
            <div className="mt-3">
              <ActionButton size="sm" variant="ghost" onClick={onClearFilter}>
                <span>{t("common.close")}</span>
              </ActionButton>
            </div>
          )}
        </div>
      ) : (
        <div className="space-y-3">
          {flowGroups.map((group) => {
            if (group.customRoutes.length === 0 && group.hasDefaultFlow) {
              const targetLabel = group.isSourceLocal
                ? t("sync.defaultFlowTargetPeers")
                : t("sync.defaultFlowTargetLocal");
              const sourceLabel = [
                group.sourceDeviceName,
                group.appDisplayName,
                group.singleWorkspaceName
              ]
                .filter(Boolean)
                .join(" · ");

              return (
                <div
                  key={group.key}
                  className="space-y-2.5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4"
                >
                  <div className="flex flex-wrap items-center gap-2 text-xs">
                    <span className="inline-flex shrink-0 items-center rounded-full bg-[var(--loom-accent-soft)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--loom-accent-text)]">
                      {t("sync.defaultFlowBadge")}
                    </span>

                    <span className="inline-flex max-w-full items-center gap-1.5 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1 font-medium text-[var(--loom-text)]">
                      <DevicePlatformIcon platform={group.sourcePlatform} />
                      <span className="truncate">
                        {sourceLabel}
                        {group.sessionCount > 0 ? ` (${group.sessionCount})` : ""}
                      </span>
                    </span>

                    <ArrowRight className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />

                    <span className="inline-flex max-w-full items-center gap-1.5 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1 font-medium text-[var(--loom-text)]">
                      <Library className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                      <span className="truncate">{targetLabel}</span>
                    </span>
                  </div>

                  <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center sm:justify-between">
                    <p className="text-xs leading-relaxed text-[var(--loom-text-muted)]">
                      {t("sync.defaultFlowDesc")}
                    </p>

                    <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                      <ActionButton
                        size="sm"
                        variant="secondary"
                        className="min-h-[44px] sm:min-h-[32px]"
                        onClick={() =>
                          onCreateRoute({
                            sourceDeviceId: group.sourceDeviceId,
                            sourceAdapterId: group.adapterId,
                            ...(group.singleWorkspaceId
                              ? { sourceWorkspaceId: group.singleWorkspaceId }
                              : {}),
                            ...(group.defaultFlowTargetDeviceId
                              ? { targetDeviceId: group.defaultFlowTargetDeviceId }
                              : {}),
                            defaultTargetKind: "adapter"
                          })
                        }
                      >
                        <Sparkles className="h-3.5 w-3.5" />
                        <span>{t("sync.writeToAppBtn")}</span>
                      </ActionButton>
                      <ActionButton
                        size="sm"
                        variant="ghost"
                        className="min-h-[44px] sm:min-h-[32px]"
                        onClick={() =>
                          onCreateRoute({
                            sourceDeviceId: group.sourceDeviceId,
                            sourceAdapterId: group.adapterId
                          })
                        }
                      >
                        <Plus className="h-3.5 w-3.5" />
                        <span>{t("sync.addAnotherTargetBtn")}</span>
                      </ActionButton>
                    </div>
                  </div>
                </div>
              );
            }

            return (
              <div
                key={group.key}
                className="overflow-hidden rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]"
              >
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/40 px-4 py-2.5">
                  <div className="flex min-w-0 flex-wrap items-center gap-1.5 text-xs font-medium text-[var(--loom-text)]">
                    <DevicePlatformIcon platform={group.sourcePlatform} />
                    <span className="truncate">{group.sourceDeviceName}</span>
                    <span className="text-[var(--loom-text-muted)]">·</span>
                    <span className="truncate">{group.appDisplayName}</span>
                    {group.sessionCount > 0 && (
                      <span className="font-normal text-[var(--loom-text-muted)]">
                        · {t("sources.sessionsCountShort", { count: group.sessionCount })}
                      </span>
                    )}
                  </div>

                  <ActionButton
                    size="sm"
                    variant="ghost"
                    className="min-h-[44px] sm:min-h-[30px]"
                    onClick={() =>
                      onCreateRoute({
                        sourceDeviceId: group.sourceDeviceId,
                        sourceAdapterId: group.adapterId
                      })
                    }
                  >
                    <Plus className="h-3.5 w-3.5" />
                    <span>{t("sync.addAnotherTargetBtn")}</span>
                  </ActionButton>
                </div>

                <div className="divide-y divide-[var(--loom-border)]">
                  {group.customRoutes.map((route) => {
                    const paused = route.direction === "paused";
                    const busy = mutatingRouteId === route.routeId;
                    const scopeSummary = formatRouteScopeSummary(route, catalogs, t);
                    const tgtDevice = resolveDeviceName(route.target.deviceId, catalogs);
                    const tgtSummary = formatRouteTargetSummary(route, catalogs, t);
                    const strategyLabel = paused
                      ? t("routes.dirPaused")
                      : route.target.targetKind === "adapter" &&
                          route.writeMode === "overwrite" &&
                          route.overwriteStrategy === "baseline_device"
                        ? `${t("routes.writeShortOverwrite")} · ${resolveDeviceName(
                            route.baselineDeviceId || route.source.deviceId,
                            catalogs
                          )}`
                        : formatRouteWriteStrategy(route, t);
                    const missingWsId = findRouteUnmappedWorkspaceId(
                      route,
                      catalogs,
                      localDeviceId,
                      unmappedWorkspaceIds
                    );

                    return (
                      <div
                        key={route.routeId}
                        className={`flex flex-col gap-3 px-4 py-3.5 transition-opacity sm:flex-row sm:items-center sm:justify-between ${
                          paused ? "opacity-70" : ""
                        }`}
                      >
                        <div className="min-w-0 flex-1 space-y-1.5">
                          <div className="flex flex-wrap items-center gap-2 text-xs">
                            <span className="inline-flex max-w-full items-center rounded-md bg-[var(--loom-surface-subtle)] px-2 py-1 font-medium text-[var(--loom-text)]">
                              <span className="truncate">{scopeSummary}</span>
                            </span>

                            <span
                              className={`inline-flex shrink-0 items-center ${
                                paused
                                  ? "text-[var(--loom-text-muted)]"
                                  : "text-[var(--loom-accent-text)]"
                              }`}
                            >
                              {route.direction === "bidirectional" ? (
                                <ArrowLeftRight className="h-3.5 w-3.5" />
                              ) : paused ? (
                                <Pause className="h-3.5 w-3.5" />
                              ) : (
                                <ArrowRight className="h-3.5 w-3.5" />
                              )}
                            </span>

                            <span className="inline-flex max-w-full items-center rounded-md bg-[var(--loom-surface-subtle)] px-2 py-1 font-medium text-[var(--loom-text)]">
                              <span className="truncate">
                                {tgtDevice} · {tgtSummary}
                              </span>
                            </span>
                          </div>

                          <div className="flex flex-wrap items-center gap-2">
                            <span
                              className={`inline-flex items-center rounded-full px-2 py-0.5 text-[11px] font-medium ${
                                paused
                                  ? "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)]"
                                  : "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                              }`}
                            >
                              {strategyLabel}
                            </span>

                            {missingWsId && (
                              <span className="inline-flex flex-wrap items-center gap-1.5 rounded-full bg-[var(--loom-warn-soft)] px-2.5 py-0.5 text-[11px] text-[var(--loom-warn)]">
                                <AlertTriangle className="h-3 w-3 shrink-0" />
                                <span>{t("sync.routeMissingDirInline")}</span>
                                <button
                                  type="button"
                                  onClick={() => onBindWorkspace(missingWsId)}
                                  className="inline-flex cursor-pointer items-center gap-1 font-semibold underline underline-offset-2 hover:opacity-80"
                                >
                                  <FolderOpen className="h-3 w-3" />
                                  <span>{t("sync.bindDirNow")}</span>
                                </button>
                              </span>
                            )}
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-1">
                          <ActionButton
                            size="sm"
                            variant="ghost"
                            disabled={busy}
                            className="min-h-[44px] sm:min-h-[32px]"
                            onClick={() => onEditRoute(route)}
                          >
                            <Pencil className="h-3.5 w-3.5" />
                            <span>{t("common.edit")}</span>
                          </ActionButton>
                          <ActionButton
                            size="sm"
                            variant="ghost"
                            disabled={busy}
                            className="min-h-[44px] sm:min-h-[32px]"
                            onClick={() => onTogglePause(route)}
                          >
                            {paused ? (
                              <Play className="h-3.5 w-3.5 text-[var(--loom-success)]" />
                            ) : (
                              <Pause className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                            )}
                            <span>{paused ? t("devices.resumeBtn") : t("devices.pauseBtn")}</span>
                          </ActionButton>
                          <ActionButton
                            size="sm"
                            variant="ghost"
                            disabled={busy}
                            aria-label={t("routes.deleteBtn")}
                            className="min-h-[44px] min-w-[44px] sm:min-h-[32px] sm:min-w-[32px]"
                            onClick={() => onDeleteRoute(route)}
                          >
                            <Trash2 className="h-3.5 w-3.5 text-[var(--loom-text-muted)] hover:text-[var(--loom-danger)]" />
                          </ActionButton>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}
