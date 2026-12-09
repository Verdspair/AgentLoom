import {
  AlertTriangle,
  ArrowLeftRight,
  ArrowRight,
  FolderOpen,
  Pause,
  Plus,
  Save,
  Trash2,
  X
} from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  useCreateRouteMutation,
  useDeleteRouteMutation,
  useRefreshRoutesMutation,
  useSyncNowMutation,
  useUpdateRouteMutation
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { formatRelativeIso } from "../lib/format";
import { localizeDaemonMessage, useI18n } from "../lib/i18n";
import { canPickNativeDirectory, pickNativeDirectory } from "../lib/nativeDialog";
import {
  applyScopeModeChange,
  applySourceAdapterChange,
  applySourceDeviceChange,
  applyTargetAdapterChange,
  applyTargetDeviceChange,
  applyTargetKindChange,
  buildInitialRouteDraft,
  buildRouteDraftTarget,
  buildRouteUpsertPayload,
  formatRouteScopeSummary,
  formatRouteTargetSummary,
  formatTargetDeviceOptionLabel,
  getSelectableTargetApps,
  isInvalidFolderName,
  isMobilePlatform,
  isOnlyStandaloneRouteSource,
  resolveRouteDraftScope,
  serializeRoutePreset,
  type RouteDraft,
  type SyncRoutePreset
} from "../lib/routeHelpers";
import { useConsoleStore } from "../store/consoleStore";
import type {
  AiConsolidateMode,
  DeviceAppCatalog,
  MissingWorkspaceAction,
  RouteDirection,
  RouteScopeMode,
  RouteTargetKind,
  SyncRoute,
  WorkspaceTargetMode
} from "../types/loom";
import { ActionButton, InfoTooltip, SegmentedControl } from "./StatusPrimitives";
import { SyncScopePicker } from "./SyncScopePicker";

export type { SyncRoutePreset };

export interface SyncRouteModalProps {
  open: boolean;
  editingRoute: SyncRoute | null;
  preset?: SyncRoutePreset | null;
  catalogs: DeviceAppCatalog[];
  localDeviceId: string;
  onRequestAddLocalApp?: (options?: { autoDiscover?: boolean }) => void;
  disableEscape?: boolean;
  onClose: () => void;
}

type CalibrationChoice = "source" | "target" | "ai";
type CrossAppHandoffChoice = "handoff_file" | "ai_consolidate";

const SELECT_CLS =
  "h-11 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9";
const INPUT_MONO_CLS =
  "h-11 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9";

function FieldBlock({ label, tip, right, children }: { label: string; tip?: string; right?: ReactNode; children: ReactNode }) {
  return (
    <div className="space-y-2">
      <div className="flex items-center justify-between gap-2">
        <span className="inline-flex items-center gap-1.5 text-xs font-medium text-[var(--loom-text-muted)]">
          <span>{label}</span>
          {tip && <InfoTooltip text={tip} />}
        </span>
        {right}
      </div>
      {children}
    </div>
  );
}

function DirPickerField({
  label,
  tip,
  value,
  placeholder,
  canPick,
  chooseTitle,
  pickLabel,
  onChange
}: {
  label: string;
  tip?: string;
  value: string;
  placeholder: string;
  canPick: boolean;
  chooseTitle: string;
  pickLabel: string;
  onChange: (next: string) => void;
}) {
  return (
    <FieldBlock label={label} tip={tip}>
      <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center">
        <input type="text" value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} className={INPUT_MONO_CLS} />
        {canPick && (
          <ActionButton
            size="sm"
            variant="secondary"
            className="min-h-[44px] sm:min-h-9"
            onClick={async () => {
              const dir = await pickNativeDirectory(chooseTitle);
              if (dir) onChange(dir);
            }}
          >
            <FolderOpen className="h-3.5 w-3.5" />
            <span>{pickLabel}</span>
          </ActionButton>
        )}
      </div>
    </FieldBlock>
  );
}

export function SyncRouteModal({
  open,
  editingRoute,
  preset,
  catalogs,
  localDeviceId,
  onRequestAddLocalApp,
  disableEscape = false,
  onClose
}: SyncRouteModalProps) {
  const { locale, t } = useI18n();
  const pushToast = useConsoleStore((s) => s.pushToast);
  const canPickDir = useMemo(() => detectClientRuntime().supportsNativeFolderPicker && canPickNativeDirectory(), []);

  const createRouteMutation = useCreateRouteMutation();
  const updateRouteMutation = useUpdateRouteMutation();
  const deleteRouteMutation = useDeleteRouteMutation();
  const refreshRoutesMutation = useRefreshRoutesMutation();
  const syncNowMutation = useSyncNowMutation();

  const [draft, setDraft] = useState<RouteDraft>(() => buildInitialRouteDraft(catalogs, localDeviceId, editingRoute, preset));
  const [sourceExpanded, setSourceExpanded] = useState<boolean>(() => !preset?.sourceAdapterId || Boolean(editingRoute));
  const patch = (next: Partial<RouteDraft>) => setDraft((prev) => ({ ...prev, ...next }));

  const latestPropsRef = useRef({ catalogs, editingRoute, preset });
  latestPropsRef.current = { catalogs, editingRoute, preset };
  const refreshRoutesRef = useRef(refreshRoutesMutation.mutateAsync);
  refreshRoutesRef.current = refreshRoutesMutation.mutateAsync;
  const initTrackerRef = useRef({ open: false, routeId: null as string | null, presetKey: "" });
  const prevTargetAppsRef = useRef({ deviceId: "", appIds: [] as string[] });
  const awaitingNewLocalAppRef = useRef(false);
  const prevDisableEscapeRef = useRef(disableEscape);

  const editingRouteId = editingRoute?.routeId ?? null;
  const presetKey = serializeRoutePreset(preset);

  useEffect(() => {
    if (!open || disableEscape) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [disableEscape, open, onClose]);

  useEffect(() => {
    if (!open) {
      initTrackerRef.current.open = false;
      awaitingNewLocalAppRef.current = false;
      prevTargetAppsRef.current = { deviceId: "", appIds: [] };
      return;
    }
    const prev = initTrackerRef.current;
    const justOpened = !prev.open;
    if (justOpened || prev.routeId !== editingRouteId || prev.presetKey !== presetKey) {
      initTrackerRef.current = { open: true, routeId: editingRouteId, presetKey };
      const latest = latestPropsRef.current;
      const nextDraft = buildInitialRouteDraft(latest.catalogs, localDeviceId, latest.editingRoute, latest.preset);
      setDraft(nextDraft);
      setSourceExpanded(!latest.preset?.sourceAdapterId || Boolean(latest.editingRoute));
      const initTgtCat = latest.catalogs.find((c) => c.deviceId === nextDraft.targetDeviceId);
      prevTargetAppsRef.current = { deviceId: nextDraft.targetDeviceId, appIds: (initTgtCat?.apps ?? []).map((a) => a.adapterId) };
      awaitingNewLocalAppRef.current = false;
    }
    if (justOpened) {
      void refreshRoutesRef.current().catch(() => {});
    }
  }, [editingRouteId, localDeviceId, open, presetKey]);

  const sourceCatalog = useMemo(() => catalogs.find((c) => c.deviceId === draft.sourceDeviceId) ?? null, [catalogs, draft.sourceDeviceId]);
  const targetCatalog = useMemo(() => catalogs.find((c) => c.deviceId === draft.targetDeviceId) ?? null, [catalogs, draft.targetDeviceId]);
  const effSourceAdapter = draft.manualSourceAdapter ? draft.customSourceAdapterId.trim() : draft.sourceAdapterId.trim();
  const effTargetAdapter =
    draft.targetKind === "adapter" ? (draft.manualTargetAdapter ? draft.customTargetAdapterId.trim() : draft.targetAdapterId.trim()) : "";
  const sourceApp = useMemo(() => sourceCatalog?.apps.find((a) => a.adapterId === effSourceAdapter) ?? null, [effSourceAdapter, sourceCatalog]);
  const sourceApps = useMemo(() => sourceCatalog?.apps ?? [], [sourceCatalog]);
  const targetApps = useMemo(() => targetCatalog?.apps ?? [], [targetCatalog]);

  const isSameDevice = Boolean(draft.sourceDeviceId) && draft.sourceDeviceId === draft.targetDeviceId;
  const isTargetMobile = isMobilePlatform(targetCatalog?.platform);
  const isTargetLocal = Boolean(draft.targetDeviceId) && draft.targetDeviceId === localDeviceId;
  const canBidirectional = !isSameDevice && !isTargetMobile && draft.targetKind === "adapter";
  const isSameDeviceSameApp =
    isSameDevice && draft.targetKind === "adapter" && Boolean(effSourceAdapter) && effSourceAdapter === effTargetAdapter;

  const selectableTargetApps = useMemo(
    () => getSelectableTargetApps(targetCatalog, isSameDevice, effSourceAdapter),
    [effSourceAdapter, isSameDevice, targetCatalog]
  );
  const hasValidSourceApp =
    Boolean(effSourceAdapter) &&
    (draft.manualSourceAdapter || sourceApps.some((a) => a.adapterId === effSourceAdapter));
  const hasValidTargetApp =
    draft.targetKind === "adapter" &&
    !isSameDeviceSameApp &&
    Boolean(effTargetAdapter) &&
    (draft.manualTargetAdapter || selectableTargetApps.some((a) => a.adapterId === effTargetAdapter));
  const isCrossApp = draft.targetKind === "adapter" && hasValidTargetApp && Boolean(effSourceAdapter) && effSourceAdapter !== effTargetAdapter;

  useEffect(() => {
    const wasDisabled = prevDisableEscapeRef.current;
    prevDisableEscapeRef.current = disableEscape;
    if (!open || !wasDisabled || disableEscape || !awaitingNewLocalAppRef.current) {
      return;
    }
    const timer = window.setTimeout(() => {
      awaitingNewLocalAppRef.current = false;
    }, 1500);
    return () => window.clearTimeout(timer);
  }, [disableEscape, open]);

  useEffect(() => {
    if (!open || draft.manualSourceAdapter) {
      return;
    }
    const sourceStillValid =
      Boolean(draft.sourceAdapterId) &&
      sourceApps.some((a) => a.adapterId === draft.sourceAdapterId);
    if (sourceStillValid) {
      return;
    }
    const nextSourceId = sourceApps[0]?.adapterId ?? "";
    if (nextSourceId === draft.sourceAdapterId) {
      return;
    }
    setDraft((d) => {
      if (
        d.sourceDeviceId !== draft.sourceDeviceId ||
        d.sourceAdapterId !== draft.sourceAdapterId ||
        d.manualSourceAdapter
      ) {
        return d;
      }
      return applySourceAdapterChange(d, nextSourceId, targetCatalog);
    });
  }, [draft.manualSourceAdapter, draft.sourceAdapterId, draft.sourceDeviceId, open, sourceApps, targetCatalog]);

  useEffect(() => {
    if (!open || !awaitingNewLocalAppRef.current) {
      return;
    }
    if (!isTargetLocal || draft.targetKind !== "adapter") {
      return;
    }
    const prev = prevTargetAppsRef.current;
    if (prev.deviceId !== draft.targetDeviceId) {
      awaitingNewLocalAppRef.current = false;
      return;
    }
    const currentIds = selectableTargetApps.map((a) => a.adapterId);
    const added = currentIds.filter((id) => !prev.appIds.includes(id));
    if (added.length > 0) {
      const picked = isSameDevice
        ? added[0]
        : (added.find((id) => id === effSourceAdapter) ?? added[0]);
      if (picked) {
        awaitingNewLocalAppRef.current = false;
        prevTargetAppsRef.current = {
          deviceId: draft.targetDeviceId,
          appIds: targetApps.map((a) => a.adapterId)
        };
        setDraft((d) => {
          if (d.targetDeviceId !== draft.targetDeviceId || d.targetKind !== "adapter") {
            return d;
          }
          return applyTargetAdapterChange(d, picked, effSourceAdapter);
        });
      }
    }
  }, [draft.targetDeviceId, draft.targetKind, effSourceAdapter, isSameDevice, isTargetLocal, open, selectableTargetApps, targetApps]);

  useEffect(() => {
    if (!open || draft.targetKind !== "adapter" || draft.manualTargetAdapter) {
      return;
    }
    const targetStillValid =
      Boolean(draft.targetAdapterId) &&
      selectableTargetApps.some((a) => a.adapterId === draft.targetAdapterId);
    if (targetStillValid) {
      return;
    }
    const nextTargetId =
      selectableTargetApps.find((a) => a.adapterId === effSourceAdapter)?.adapterId ??
      selectableTargetApps[0]?.adapterId ??
      "";
    if (nextTargetId === draft.targetAdapterId) {
      return;
    }
    setDraft((d) => {
      if (
        d.sourceDeviceId !== draft.sourceDeviceId ||
        d.sourceAdapterId !== draft.sourceAdapterId ||
        d.manualSourceAdapter !== draft.manualSourceAdapter ||
        d.customSourceAdapterId !== draft.customSourceAdapterId ||
        d.targetDeviceId !== draft.targetDeviceId ||
        d.targetKind !== "adapter" ||
        d.manualTargetAdapter ||
        d.targetAdapterId !== draft.targetAdapterId
      ) {
        return d;
      }
      return applyTargetAdapterChange(d, nextTargetId, effSourceAdapter);
    });
  }, [
    draft.customSourceAdapterId,
    draft.manualSourceAdapter,
    draft.manualTargetAdapter,
    draft.sourceAdapterId,
    draft.sourceDeviceId,
    draft.targetAdapterId,
    draft.targetDeviceId,
    draft.targetKind,
    effSourceAdapter,
    open,
    selectableTargetApps
  ]);

  const resolvedScope = useMemo(
    () => resolveRouteDraftScope(draft.scopeMode, draft.scopeRule, effSourceAdapter, sourceApp),
    [draft.scopeMode, draft.scopeRule, effSourceAdapter, sourceApp]
  );

  const draftSource = useMemo<SyncRoute["source"]>(
    () => ({
      deviceId: draft.sourceDeviceId,
      adapterId: effSourceAdapter,
      scopeMode: draft.scopeMode,
      includeWorkspaces: draft.scopeMode === "selected" ? resolvedScope.includeWorkspaces : [],
      includeStandalone: draft.scopeMode === "selected" ? resolvedScope.includeStandalone : true,
      includeSessions: draft.scopeMode === "selected" ? resolvedScope.includeSessions : []
    }),
    [draft.scopeMode, draft.sourceDeviceId, effSourceAdapter, resolvedScope]
  );

  const isOnlyStandalone = useMemo(() => isOnlyStandaloneRouteSource(draftSource, sourceApp), [draftSource, sourceApp]);
  const draftTarget = useMemo(() => buildRouteDraftTarget(draft, effTargetAdapter, editingRoute), [draft, editingRoute, effTargetAdapter]);
  const scopeSummaryText = useMemo(() => formatRouteScopeSummary({ source: draftSource }, catalogs, t), [catalogs, draftSource, t]);
  const targetSummaryText = useMemo(() => formatRouteTargetSummary({ target: draftTarget }, catalogs, t), [catalogs, draftTarget, t]);

  const isZeroSelection = draft.scopeMode === "selected" && resolvedScope.total === 0;
  const dirInvalid =
    draft.targetKind === "adapter" &&
    hasValidTargetApp &&
    ((draft.workspaceMode === "specific_dir" && !draft.targetWorkspacePath.trim()) ||
      (draft.workspaceMode === "new_dir" && (!draft.targetWorkspacePath.trim() || isInvalidFolderName(draft.newWorkspaceName))));

  const canSave =
    Boolean(draft.sourceDeviceId) &&
    hasValidSourceApp &&
    Boolean(draft.targetDeviceId) &&
    (draft.targetKind === "library" || hasValidTargetApp) &&
    !isZeroSelection &&
    !dirInvalid &&
    !createRouteMutation.isPending &&
    !updateRouteMutation.isPending;

  const handleRequestAddLocalApp = (autoDiscover: boolean) => {
    if (!onRequestAddLocalApp) return;
    prevTargetAppsRef.current = {
      deviceId: draft.targetDeviceId,
      appIds: targetApps.map((a) => a.adapterId)
    };
    awaitingNewLocalAppRef.current = true;
    onRequestAddLocalApp({ autoDiscover });
  };

  const handleSave = async () => {
    if (!canSave) return;
    const payload = buildRouteUpsertPayload(draft, draftSource, draftTarget, canBidirectional, editingRoute);
    try {
      if (editingRoute) {
        await updateRouteMutation.mutateAsync({ routeId: editingRoute.routeId, payload });
      } else {
        await createRouteMutation.mutateAsync(payload);
      }
      void syncNowMutation.mutateAsync().catch(() => {});
      pushToast({ tone: "success", title: editingRoute ? t("routes.savedToast") : t("routes.createdToast") });
      onClose();
    } catch (err) {
      pushToast({ tone: "danger", title: t("settings.saveFailed"), detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry") });
    }
  };

  const handleDelete = async () => {
    if (!editingRoute) return;
    try {
      await deleteRouteMutation.mutateAsync(editingRoute.routeId);
      pushToast({ tone: "info", title: t("routes.deletedToast") });
      onClose();
    } catch (err) {
      pushToast({ tone: "danger", title: t("routes.deleteFailed"), detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry") });
    }
  };

  if (!open) return null;

  const srcDevName = sourceCatalog?.deviceName ?? (draft.sourceDeviceId || "...");
  const srcAppName = sourceApp?.displayName ?? (effSourceAdapter || "...");
  const tgtDevName = targetCatalog?.deviceName ?? (draft.targetDeviceId || "...");
  const effectiveWriteSegment: "new_copy" | "overwrite" = draft.writeMode === "overwrite" ? "overwrite" : "new_copy";
  const crossAppHandoffValue: CrossAppHandoffChoice =
    draft.writeMode === "overwrite" && draft.overwriteStrategy === "ai_consolidate" ? "ai_consolidate" : "handoff_file";
  const directionOptions: Array<{ value: RouteDirection; label: string }> = [
    ...(canBidirectional ? [{ value: "bidirectional" as const, label: t("routes.dirBidirectional") }] : []),
    { value: "one_way", label: t("routes.dirOneWay") },
    { value: "paused", label: t("routes.dirPaused") }
  ];
  const calibrationValue: CalibrationChoice =
    draft.overwriteStrategy === "ai_consolidate"
      ? "ai"
      : draft.baselineDeviceId && draft.baselineDeviceId === draft.targetDeviceId && draft.targetDeviceId !== draft.sourceDeviceId
        ? "target"
        : "source";
  const calibrationOptions: Array<{ value: CalibrationChoice; label: string }> = [
    { value: "source", label: t("routes.calibrateByDevice", { device: srcDevName }) },
    ...(draft.targetDeviceId && draft.targetDeviceId !== draft.sourceDeviceId
      ? [{ value: "target" as const, label: t("routes.calibrateByDevice", { device: tgtDevName }) }]
      : []),
    { value: "ai", label: t("routes.handoffAiOption") }
  ];

  const workspaceModeTip =
    draft.workspaceMode === "auto_match"
      ? t("routes.wsAutoMatchTip")
      : draft.workspaceMode === "specific_dir"
        ? t("routes.wsSpecificDirTip")
        : draft.workspaceMode === "new_dir"
          ? t("routes.wsNewDirTip")
          : t("routes.wsStandaloneTip");

  const targetPlatform = (targetCatalog?.platform ?? "").toLowerCase();
  const remoteDirPlaceholder =
    targetPlatform === "windows"
      ? t("routes.remoteDirPlaceholderWin")
      : targetPlatform === "macos"
        ? t("routes.remoteDirPlaceholderMac")
        : t("routes.remoteDirPlaceholderLinux");

  return (
    <div className="fixed inset-0 z-50 flex items-end justify-center bg-black/45 p-0 backdrop-blur-[2px] sm:items-center sm:p-4" onClick={onClose}>
      <div className="loom-surface flex h-[100dvh] w-full flex-col overflow-hidden rounded-none shadow-xl sm:h-auto sm:max-h-[88vh] sm:max-w-2xl sm:rounded-xl" onClick={(e) => e.stopPropagation()}>
        <div className="shrink-0 space-y-3 border-b border-[var(--loom-border)] px-5 py-4 sm:px-6">
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-1.5">
              <h3 className="text-[15px] font-semibold text-[var(--loom-text)]">{editingRoute ? t("routes.modalEditTitle") : t("routes.modalCreateTitle")}</h3>
              <InfoTooltip text={t("routes.lwwSyncTip")} />
            </div>
            <button type="button" onClick={onClose} aria-label={t("common.close")} className="flex h-11 w-11 cursor-pointer items-center justify-center rounded-lg text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)] sm:h-8 sm:w-8">
              <X className="h-4 w-4" />
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/65 px-4 py-3 text-xs">
            <div className="flex min-w-0 items-center gap-2">
              <span className="shrink-0 rounded-md border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2 py-0.5 text-xs font-medium text-[var(--loom-text-muted)]">
                {t("routes.previewSourceTag")}
              </span>
              <span title={`${srcDevName} · ${srcAppName} · ${scopeSummaryText}`} className="truncate font-medium text-[var(--loom-text)]">
                {srcDevName} · {srcAppName} · {scopeSummaryText}
              </span>
              <button
                type="button"
                onClick={() => setSourceExpanded((v) => !v)}
                className="shrink-0 cursor-pointer rounded-md px-1.5 py-0.5 text-xs font-medium text-[var(--loom-accent-text)] transition-colors hover:bg-[var(--loom-accent-soft)]"
              >
                {sourceExpanded ? t("common.done") : t("routes.changeSourceBtn")}
              </button>
            </div>
            <span className="inline-flex shrink-0 items-center text-[var(--loom-text-muted)]">
              {draft.direction === "bidirectional" ? (
                <ArrowLeftRight className="h-3.5 w-3.5 text-[var(--loom-accent-text)]" />
              ) : draft.direction === "paused" ? (
                <Pause className="h-3.5 w-3.5" />
              ) : (
                <ArrowRight className="h-3.5 w-3.5 text-[var(--loom-accent-text)]" />
              )}
            </span>
            <div className="flex min-w-0 items-center gap-2">
              <span className="shrink-0 rounded-md bg-[var(--loom-accent-soft)] px-2 py-0.5 text-xs font-medium text-[var(--loom-accent-text)]">
                {t("routes.previewTargetTag")}
              </span>
              <span title={`${tgtDevName} · ${targetSummaryText}`} className="truncate font-medium text-[var(--loom-text)]">
                {tgtDevName} · {targetSummaryText}
              </span>
            </div>
          </div>
        </div>

        <div className="loom-scrollbar flex-1 divide-y divide-[var(--loom-border)] overflow-y-auto px-5 sm:px-6">
          {sourceExpanded && (
            <div className="space-y-4 py-5">
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <FieldBlock label={t("routes.sourceDeviceLabel")}>
                  <select value={draft.sourceDeviceId} onChange={(e) => setDraft((d) => applySourceDeviceChange(d, e.target.value, catalogs))} className={SELECT_CLS}>
                    {catalogs.map((cat) => (
                      <option key={cat.deviceId} value={cat.deviceId}>
                        {cat.deviceName}{cat.isLocal ? ` (${t("devices.localDeviceFallback")})` : ""}{!cat.online ? ` · ${t("devices.offline")}` : ""}
                      </option>
                    ))}
                  </select>
                </FieldBlock>

                <FieldBlock
                  label={t("routes.sourceAppLabel")}
                  right={
                    sourceApps.length > 0 ? (
                      <button type="button" onClick={() => patch({ manualSourceAdapter: !draft.manualSourceAdapter })} className="cursor-pointer text-xs text-[var(--loom-text-muted)] hover:text-[var(--loom-text)]">
                        {draft.manualSourceAdapter ? t("routes.manualAdapterCancel") : t("routes.manualAdapterToggle")}
                      </button>
                    ) : undefined
                  }
                >
                  {draft.manualSourceAdapter || sourceApps.length === 0 ? (
                    <input type="text" value={draft.customSourceAdapterId} onChange={(e) => patch({ manualSourceAdapter: true, customSourceAdapterId: e.target.value })} placeholder={t("routes.customAdapterPlaceholder")} className={`${INPUT_MONO_CLS} w-full`} />
                  ) : (
                    <select value={draft.sourceAdapterId} onChange={(e) => setDraft((d) => applySourceAdapterChange(d, e.target.value, targetCatalog))} className={SELECT_CLS}>
                      {sourceApps.map((app) => (
                        <option key={app.adapterId} value={app.adapterId}>{app.displayName} ({app.sessionCount})</option>
                      ))}
                    </select>
                  )}
                </FieldBlock>
              </div>

              <FieldBlock label={t("routes.scopeLabel")} tip={t("sources.syncPolicySelectedTip")}>
                <SegmentedControl<RouteScopeMode>
                  size="sm"
                  fullWidth
                  value={draft.scopeMode}
                  onChange={(m) => setDraft((d) => applyScopeModeChange(d, m, sourceApp))}
                  options={[{ value: "all", label: t("routes.scopeAllOption") }, { value: "selected", label: t("routes.scopeSelectedOption") }]}
                />
              </FieldBlock>

              {draft.scopeMode === "selected" && (
                <div className="space-y-2.5">
                  {sourceApp ? (
                    <SyncScopePicker apps={[sourceApp]} rule={draft.scopeRule} onChange={(scopeRule) => patch({ scopeRule })} hideAppHeaderWhenSingle emptyMessage={t("routes.emptySourceCatalog")} maxHeightClass="max-h-[220px]" />
                  ) : (
                    <p className="text-xs text-[var(--loom-text-muted)]">{t("routes.emptySourceCatalog")}</p>
                  )}
                  {isZeroSelection && (
                    <div className="flex items-start gap-2 text-xs text-[var(--loom-warn)]">
                      <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                      <span>{t("routes.zeroSelectionWarn")}</span>
                    </div>
                  )}
                </div>
              )}
            </div>
          )}

          <div className="space-y-4 py-5">
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <FieldBlock label={t("routes.targetDeviceLabel")}>
                <select
                  value={draft.targetDeviceId}
                  onChange={(e) => {
                    awaitingNewLocalAppRef.current = false;
                    setDraft((d) => applyTargetDeviceChange(d, e.target.value, effSourceAdapter, catalogs));
                  }}
                  className={SELECT_CLS}
                >
                  {catalogs.map((cat) => (
                    <option key={cat.deviceId} value={cat.deviceId}>
                      {formatTargetDeviceOptionLabel(cat, draft.sourceDeviceId, effSourceAdapter, draft.targetKind, t)}
                    </option>
                  ))}
                </select>
              </FieldBlock>

              <FieldBlock label={t("routes.targetKindLabel")} tip={isTargetMobile ? t("routes.mobileLockedNotice") : undefined}>
                <SegmentedControl<RouteTargetKind>
                  size="sm"
                  fullWidth
                  value={draft.targetKind}
                  onChange={(nextKind) => {
                    awaitingNewLocalAppRef.current = false;
                    setDraft((d) => applyTargetKindChange(d, nextKind, effSourceAdapter, targetCatalog));
                  }}
                  options={[{ value: "library", label: t("routes.targetKindLibrary") }, { value: "adapter", label: t("routes.targetKindAdapter"), disabled: isTargetMobile }]}
                />
              </FieldBlock>
            </div>

            {draft.targetKind === "adapter" && (
              <FieldBlock
                label={t("routes.targetAppLabel")}
                right={
                  <button
                    type="button"
                    onClick={() => {
                      awaitingNewLocalAppRef.current = false;
                      patch({ manualTargetAdapter: !draft.manualTargetAdapter });
                    }}
                    className="cursor-pointer text-xs text-[var(--loom-text-muted)] hover:text-[var(--loom-text)]"
                  >
                    {draft.manualTargetAdapter ? t("routes.manualAdapterCancel") : t("routes.manualAdapterToggle")}
                  </button>
                }
              >
                <div className="space-y-3">
                  {selectableTargetApps.length > 0 && (
                    <div className="flex flex-wrap items-center gap-2">
                      {selectableTargetApps.map((app) => {
                        const selected = !draft.manualTargetAdapter && draft.targetAdapterId === app.adapterId;
                        return (
                          <button
                            key={app.adapterId}
                            type="button"
                            onClick={() => {
                              awaitingNewLocalAppRef.current = false;
                              setDraft((d) => applyTargetAdapterChange(d, app.adapterId, effSourceAdapter));
                            }}
                            className={`inline-flex min-h-[44px] cursor-pointer items-center gap-1.5 rounded-lg border px-3.5 py-1.5 text-xs font-medium transition-colors sm:min-h-[34px] ${
                              selected
                                ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                                : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text)] hover:bg-[var(--loom-surface-subtle)]"
                            }`}
                          >
                            <span>{app.displayName}</span>
                            {app.sessionCount > 0 && (
                              <span className="text-xs text-[var(--loom-text-muted)]">{app.sessionCount}</span>
                            )}
                          </button>
                        );
                      })}
                      {isTargetLocal && onRequestAddLocalApp && (
                        <button type="button" onClick={() => handleRequestAddLocalApp(false)} className="inline-flex min-h-[44px] cursor-pointer items-center gap-1 rounded-lg border border-dashed border-[var(--loom-border-strong)] px-3.5 py-1.5 text-xs font-medium text-[var(--loom-text-secondary)] transition-colors hover:border-[var(--loom-accent)] hover:text-[var(--loom-text)] sm:min-h-[34px]">
                          <Plus className="h-3.5 w-3.5" />
                          <span>{t("routes.addLocalAppInline")}</span>
                        </button>
                      )}
                    </div>
                  )}

                  {selectableTargetApps.length === 0 && !draft.manualTargetAdapter && (
                    <div className="flex flex-wrap items-center justify-between gap-3.5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55 px-4 py-3.5 text-xs leading-relaxed">
                      <div className="min-w-0 flex-1 space-y-1">
                        {isSameDevice && targetApps.length > 0 ? (
                          <div className="text-[var(--loom-text-secondary)]">
                            {isTargetLocal
                              ? t("routes.sameDeviceNeedSecondApp", { device: tgtDevName, app: srcAppName })
                              : t("routes.remoteSameDeviceNeedSecondApp", { device: tgtDevName, app: srcAppName })}
                          </div>
                        ) : (
                          <>
                            <div className="font-medium text-[var(--loom-text)]">
                              {t("routes.targetNoApps", { device: tgtDevName })}
                            </div>
                            {!isTargetLocal && (
                              <div className="text-[var(--loom-text-muted)]">
                                {t("routes.targetRemoteAutoAppear", { device: tgtDevName })}
                              </div>
                            )}
                          </>
                        )}
                      </div>
                      {isTargetLocal && onRequestAddLocalApp ? (
                        <ActionButton size="sm" variant="secondary" className="min-h-[44px] shrink-0 sm:min-h-[34px]" onClick={() => handleRequestAddLocalApp(true)}>
                          <Plus className="h-3.5 w-3.5" />
                          <span>{t("routes.scanAndAddLocalApp")}</span>
                        </ActionButton>
                      ) : !isTargetLocal && !isSameDevice ? (
                        <ActionButton
                          size="sm"
                          variant="secondary"
                          className="min-h-[44px] shrink-0 sm:min-h-[34px]"
                          onClick={() => {
                            awaitingNewLocalAppRef.current = false;
                            setDraft((d) => applyTargetKindChange(d, "library", effSourceAdapter, targetCatalog));
                          }}
                        >
                          <span>{t("routes.switchToLibraryBtn")}</span>
                        </ActionButton>
                      ) : null}
                    </div>
                  )}

                  {draft.manualTargetAdapter && (
                    <input type="text" value={draft.customTargetAdapterId} onChange={(e) => patch({ customTargetAdapterId: e.target.value })} placeholder={t("routes.customAdapterPlaceholder")} className={`${INPUT_MONO_CLS} w-full`} />
                  )}

                  {isSameDeviceSameApp && (
                    <div className="flex items-start gap-2 text-xs text-[var(--loom-warn)]">
                      <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                      <span>{t("routes.sameDeviceSameAppWarn")}</span>
                    </div>
                  )}
                </div>
              </FieldBlock>
            )}
          </div>

          {draft.targetKind === "library" && (
            <div className="flex flex-wrap items-center justify-between gap-3 py-5">
              <span className="text-xs font-medium text-[var(--loom-text-muted)]">{t("routes.statusLabel")}</span>
              <SegmentedControl<"one_way" | "paused">
                size="sm"
                value={draft.direction === "paused" ? "paused" : "one_way"}
                onChange={(direction) => patch({ direction })}
                options={[{ value: "one_way", label: t("routes.statusEnabled") }, { value: "paused", label: t("routes.dirPaused") }]}
              />
            </div>
          )}

          {draft.targetKind === "adapter" && hasValidTargetApp && (
            <>
              <div className="space-y-4 py-5">
                <FieldBlock label={t("routes.workspaceModeLabel")} tip={workspaceModeTip}>
                  <SegmentedControl<WorkspaceTargetMode>
                    size="sm"
                    fullWidth
                    value={draft.workspaceMode}
                    onChange={(workspaceMode) => patch({ workspaceMode })}
                    options={[
                      { value: "auto_match", label: t("routes.wsAutoMatch") },
                      { value: "specific_dir", label: t("routes.wsSpecificDir") },
                      { value: "new_dir", label: t("routes.wsNewDir") },
                      { value: "standalone", label: t("routes.wsStandalone") }
                    ]}
                  />
                </FieldBlock>

                {draft.workspaceMode === "auto_match" && !isOnlyStandalone && (
                  <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
                    <span className="inline-flex items-center gap-1.5 text-xs font-medium text-[var(--loom-text-muted)]">
                      <span>{t("routes.missingWsLabel")}</span>
                      <InfoTooltip text={t("routes.missingWsTip")} />
                    </span>
                    <SegmentedControl<MissingWorkspaceAction>
                      size="sm"
                      value={draft.missingWorkspaceAction}
                      onChange={(missingWorkspaceAction) => patch({ missingWorkspaceAction })}
                      options={[{ value: "wait_mapping", label: t("routes.missingWsWait") }, { value: "write_handoff", label: t("routes.missingWsHandoff") }]}
                    />
                  </div>
                )}

                {draft.workspaceMode === "specific_dir" && (
                  <DirPickerField
                    label={t("routes.specificDirLabel")}
                    value={draft.targetWorkspacePath}
                    placeholder={isTargetLocal ? t("routes.specificDirPlaceholder") : remoteDirPlaceholder}
                    canPick={isTargetLocal && canPickDir}
                    chooseTitle={t("common.chooseFolder")}
                    pickLabel={t("common.pickDir")}
                    onChange={(targetWorkspacePath) => patch({ targetWorkspacePath })}
                  />
                )}

                {draft.workspaceMode === "new_dir" && (
                  <div className="space-y-3.5">
                    <DirPickerField
                      label={t("routes.newDirParentLabel")}
                      tip={!isTargetLocal ? t("routes.newDirRemoteTip", { device: tgtDevName }) : undefined}
                      value={draft.targetWorkspacePath}
                      placeholder={isTargetLocal ? t("routes.newDirParentPlaceholder") : remoteDirPlaceholder}
                      canPick={isTargetLocal && canPickDir}
                      chooseTitle={t("common.chooseFolder")}
                      pickLabel={t("common.pickDir")}
                      onChange={(targetWorkspacePath) => patch({ targetWorkspacePath })}
                    />
                    <FieldBlock label={t("routes.newDirNameLabel")}>
                      <input type="text" value={draft.newWorkspaceName} onChange={(e) => patch({ newWorkspaceName: e.target.value })} placeholder={t("routes.newDirNamePlaceholder")} className={`${INPUT_MONO_CLS} w-full`} />
                    </FieldBlock>
                    {draft.newWorkspaceName.trim().length > 0 && isInvalidFolderName(draft.newWorkspaceName) && (
                      <p className="text-xs text-[var(--loom-danger)]">{t("routes.newDirNameInvalid")}</p>
                    )}
                  </div>
                )}
              </div>

              <div className="space-y-4 py-5">
                {isCrossApp ? (
                  <>
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                      <FieldBlock label={t("routes.directionLabel")}>
                        <SegmentedControl<RouteDirection> size="sm" fullWidth value={draft.direction} onChange={(direction) => patch({ direction })} options={directionOptions} />
                      </FieldBlock>

                      <FieldBlock label={t("routes.handoffModeLabel")} tip={t("routes.crossAppSafetyNote")}>
                        <SegmentedControl<CrossAppHandoffChoice>
                          size="sm"
                          fullWidth
                          value={crossAppHandoffValue}
                          onChange={(choice) =>
                            choice === "ai_consolidate"
                              ? patch({ writeMode: "overwrite", overwriteStrategy: "ai_consolidate" })
                              : patch({ writeMode: "new_copy" })
                          }
                          options={[{ value: "handoff_file", label: t("routes.handoffFileOption") }, { value: "ai_consolidate", label: t("routes.handoffAiOption") }]}
                        />
                      </FieldBlock>
                    </div>

                    {crossAppHandoffValue === "ai_consolidate" && (
                      <FieldBlock label={t("routes.aiModeLabel")} tip={t("delivery.aiModeTip")}>
                        <SegmentedControl<AiConsolidateMode>
                          size="sm"
                          fullWidth
                          value={draft.aiConsolidateMode}
                          onChange={(aiConsolidateMode) => patch({ aiConsolidateMode })}
                          options={[{ value: "discuss_first", label: t("routes.aiDiscussFirst") }, { value: "auto", label: t("routes.aiAuto") }]}
                        />
                      </FieldBlock>
                    )}
                  </>
                ) : (
                  <>
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                      <FieldBlock label={t("routes.directionLabel")}>
                        <SegmentedControl<RouteDirection> size="sm" fullWidth value={draft.direction} onChange={(direction) => patch({ direction })} options={directionOptions} />
                      </FieldBlock>

                      <FieldBlock label={t("routes.writeModeLabel")}>
                        <SegmentedControl<"new_copy" | "overwrite">
                          size="sm"
                          fullWidth
                          value={effectiveWriteSegment}
                          onChange={(writeMode) => patch({ writeMode })}
                          options={[{ value: "new_copy", label: t("routes.writeModeNewCopy") }, { value: "overwrite", label: t("routes.writeModeOverwrite") }]}
                        />
                      </FieldBlock>
                    </div>

                    {draft.writeMode === "overwrite" && (
                      <div className="space-y-4">
                        <FieldBlock label={t("routes.overwriteStrategyLabel")} tip={calibrationValue === "ai" ? t("delivery.aiModeTip") : t("delivery.baselineDeviceTip")}>
                          <SegmentedControl<CalibrationChoice>
                            size="sm"
                            fullWidth
                            value={calibrationValue}
                            onChange={(choice) =>
                              choice === "ai"
                                ? patch({ overwriteStrategy: "ai_consolidate" })
                                : patch({ overwriteStrategy: "baseline_device", baselineDeviceId: choice === "target" ? draft.targetDeviceId : draft.sourceDeviceId })
                            }
                            options={calibrationOptions}
                          />
                        </FieldBlock>

                        {calibrationValue === "ai" && (
                          <FieldBlock label={t("routes.aiModeLabel")} tip={t("delivery.aiModeTip")}>
                            <SegmentedControl<AiConsolidateMode>
                              size="sm"
                              fullWidth
                              value={draft.aiConsolidateMode}
                              onChange={(aiConsolidateMode) => patch({ aiConsolidateMode })}
                              options={[{ value: "discuss_first", label: t("routes.aiDiscussFirst") }, { value: "auto", label: t("routes.aiAuto") }]}
                            />
                          </FieldBlock>
                        )}
                      </div>
                    )}
                  </>
                )}
              </div>
            </>
          )}
        </div>

        <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-t border-[var(--loom-border)] bg-[var(--loom-surface)] px-5 py-4 sm:px-6">
          <div className="flex flex-wrap items-center gap-2.5">
            {editingRoute && (
              <>
                <ActionButton size="sm" variant="danger" disabled={deleteRouteMutation.isPending} className="min-h-[44px] sm:min-h-[34px]" onClick={() => void handleDelete()}>
                  <Trash2 className="h-3.5 w-3.5" />
                  <span>{t("routes.deleteBtn")}</span>
                </ActionButton>
                {editingRoute.stamp.updatedAtMs > 0 && (
                  <span className="text-xs text-[var(--loom-text-muted)]">
                    {t("routes.lastUpdated", {
                      device: editingRoute.stamp.updatedByName || editingRoute.stamp.updatedBy,
                      time: formatRelativeIso(new Date(editingRoute.stamp.updatedAtMs).toISOString(), locale)
                    })}
                  </span>
                )}
              </>
            )}
          </div>

          <div className="flex items-center gap-2.5">
            <ActionButton variant="secondary" className="min-h-[44px] sm:min-h-9" onClick={onClose}>
              <span>{t("common.cancel")}</span>
            </ActionButton>
            <ActionButton variant="primary" disabled={!canSave} className="min-h-[44px] sm:min-h-9" onClick={() => void handleSave()}>
              <Save className="h-3.5 w-3.5" />
              <span>{createRouteMutation.isPending || updateRouteMutation.isPending ? t("common.saving") : t("routes.saveAndSync")}</span>
            </ActionButton>
          </div>
        </div>
      </div>
    </div>
  );
}
