import { ArrowLeftRight, ArrowRight, Pause, Pencil, Play, Plus, Trash2, X } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { useDeleteRouteMutation, useUpdateRouteMutation } from "../hooks/useLoomApi";
import { localizeDaemonMessage, useI18n } from "../lib/i18n";
import {
  formatRouteScopeSummary,
  formatRouteTargetSummary,
  formatRouteWriteStrategy,
  isMobilePlatform,
  resolveAppName,
  resolveDeviceName,
  toRouteUpsert
} from "../lib/routeHelpers";
import { useConsoleStore } from "../store/consoleStore";
import type { DeviceAppCatalog, RouteDirection, SyncRoute } from "../types/loom";
import { ActionButton, EmptyState } from "./StatusPrimitives";
import type { SyncRoutePreset } from "./SyncRouteModal";

export interface SyncRoutesListProps {
  routes: SyncRoute[];
  catalogs: DeviceAppCatalog[];
  filterDeviceId: string | null;
  onClearFilter: () => void;
  onCreateRoute: (preset?: SyncRoutePreset) => void;
  onEditRoute: (route: SyncRoute) => void;
}

export function SyncRoutesList({
  routes,
  catalogs,
  filterDeviceId,
  onClearFilter,
  onCreateRoute,
  onEditRoute
}: SyncRoutesListProps) {
  const { locale, t } = useI18n();
  const pushToast = useConsoleStore((s) => s.pushToast);
  const updateRouteMutation = useUpdateRouteMutation();
  const deleteRouteMutation = useDeleteRouteMutation();

  const [mutatingRouteId, setMutatingRouteId] = useState<string | null>(null);
  const pausedPrevDirRef = useRef<Record<string, RouteDirection>>({});

  const filteredRoutes = useMemo(() => {
    if (!filterDeviceId) {
      return routes;
    }
    return routes.filter(
      (r) => r.source.deviceId === filterDeviceId || r.target.deviceId === filterDeviceId
    );
  }, [filterDeviceId, routes]);

  const filterDeviceName = filterDeviceId ? resolveDeviceName(filterDeviceId, catalogs) : "";

  const handleToggleRoutePause = async (route: SyncRoute) => {
    const isPaused = route.direction === "paused";
    let nextDirection: RouteDirection;
    if (isPaused) {
      const targetCat = catalogs.find((c) => c.deviceId === route.target.deviceId);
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

  const handleDeleteRoute = async (routeId: string) => {
    setMutatingRouteId(routeId);
    try {
      await deleteRouteMutation.mutateAsync(routeId);
      pushToast({ tone: "info", title: t("routes.deletedToast") });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("routes.deleteFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    } finally {
      setMutatingRouteId((curr) => (curr === routeId ? null : curr));
    }
  };

  return (
    <div className="mx-auto w-full max-w-4xl space-y-4 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
      {filterDeviceId && (
        <div className="flex flex-wrap items-center gap-2">
          <span className="inline-flex items-center gap-1.5 rounded-full border border-[var(--loom-accent)]/35 bg-[var(--loom-accent-soft)] px-3 py-1 text-xs font-medium text-[var(--loom-accent-text)]">
            <span>{t("routes.filteredByDevice", { device: filterDeviceName })}</span>
            <button
              type="button"
              aria-label={t("common.close")}
              onClick={onClearFilter}
              className="cursor-pointer rounded-full p-0.5 hover:bg-[var(--loom-surface)]/50"
            >
              <X className="h-3 w-3" />
            </button>
          </span>
        </div>
      )}

      {filteredRoutes.length === 0 ? (
        <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
          <EmptyState
            message={
              filterDeviceId
                ? t("routes.emptyFiltered", { device: filterDeviceName })
                : t("routes.emptyDefault")
            }
            action={
              <ActionButton
                variant="primary"
                onClick={() =>
                  onCreateRoute(filterDeviceId ? { targetDeviceId: filterDeviceId } : undefined)
                }
              >
                <Plus className="h-3.5 w-3.5" />
                <span>{t("routes.newRouteBtn")}</span>
              </ActionButton>
            }
          />
        </div>
      ) : (
        <div className="space-y-3">
          {filteredRoutes.map((route) => {
            const paused = route.direction === "paused";
            const busy = mutatingRouteId === route.routeId;
            const srcDevice = resolveDeviceName(route.source.deviceId, catalogs);
            const srcApp = resolveAppName(route.source.deviceId, route.source.adapterId, catalogs);
            const srcScope = formatRouteScopeSummary(route, catalogs, t);
            const tgtDevice = resolveDeviceName(route.target.deviceId, catalogs);
            const tgtSummary = formatRouteTargetSummary(route, catalogs, t);
            const writeStrategy = formatRouteWriteStrategy(route, t);
            const dirLabel =
              route.direction === "bidirectional"
                ? t("routes.dirBidirectional")
                : paused
                  ? t("routes.dirPaused")
                  : t("routes.dirOneWay");

            return (
              <div
                key={route.routeId}
                className={`rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 transition-opacity ${
                  paused ? "opacity-75" : ""
                }`}
              >
                <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
                  <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2 text-xs">
                    <span className="inline-flex max-w-full items-center rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1.5 font-medium text-[var(--loom-text)]">
                      <span className="truncate">
                        {srcDevice} · {srcApp} · {srcScope}
                      </span>
                    </span>

                    <span
                      className={`inline-flex shrink-0 items-center gap-1 rounded-full px-2.5 py-1 font-medium ${
                        paused
                          ? "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)]"
                          : "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                      }`}
                    >
                      {route.direction === "bidirectional" ? (
                        <ArrowLeftRight className="h-3 w-3" />
                      ) : paused ? (
                        <Pause className="h-3 w-3" />
                      ) : (
                        <ArrowRight className="h-3 w-3" />
                      )}
                      <span>
                        {dirLabel} · {writeStrategy}
                      </span>
                    </span>

                    <span className="inline-flex max-w-full items-center rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1.5 font-medium text-[var(--loom-text)]">
                      <span className="truncate">
                        {tgtDevice} · {tgtSummary}
                      </span>
                    </span>
                  </div>

                  <div className="flex shrink-0 items-center gap-1">
                    <ActionButton
                      size="sm"
                      variant="ghost"
                      disabled={busy}
                      onClick={() => void handleToggleRoutePause(route)}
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
                      onClick={() => onEditRoute(route)}
                    >
                      <Pencil className="h-3.5 w-3.5" />
                      <span>{t("common.edit")}</span>
                    </ActionButton>
                    <ActionButton
                      size="sm"
                      variant="ghost"
                      disabled={busy}
                      aria-label={t("routes.deleteBtn")}
                      onClick={() => void handleDeleteRoute(route.routeId)}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-[var(--loom-text-muted)] hover:text-[var(--loom-danger)]" />
                    </ActionButton>
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
