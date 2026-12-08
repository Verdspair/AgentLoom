import {
  AlertTriangle,
  ArrowLeftRight,
  ArrowRight,
  FolderOpen,
  Info,
  Pause,
  Save,
  Smartphone,
  Sparkles,
  Trash2,
  X
} from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  useCreateRouteMutation,
  useDeleteRouteMutation,
  useSyncNowMutation,
  useUpdateRouteMutation
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { formatRelativeIso } from "../lib/format";
import { localizeDaemonMessage, useI18n } from "../lib/i18n";
import { canPickNativeDirectory, pickNativeDirectory } from "../lib/nativeDialog";
import {
  createAllFlowRule,
  formatRouteScopeSummary,
  formatRouteTargetSummary,
  isInvalidFolderName,
  isMobilePlatform,
  stripPrefix,
  withPrefix
} from "../lib/routeHelpers";
import { useConsoleStore } from "../store/consoleStore";
import type {
  AiConsolidateMode,
  DeliveryMode,
  DeviceAppCatalog,
  DirectedFlowRule,
  MissingWorkspaceAction,
  OverwriteStrategy,
  RouteDirection,
  RouteScopeMode,
  RouteTargetKind,
  SyncRoute,
  SyncRouteUpsert,
  WorkspaceTargetMode
} from "../types/loom";
import { ActionButton, InfoTooltip } from "./StatusPrimitives";
import { SyncScopePicker } from "./SyncScopePicker";

export interface SyncRoutePreset {
  sourceDeviceId?: string;
  sourceAdapterId?: string;
  sourceWorkspaceId?: string;
  sourceStandalone?: boolean;
  targetDeviceId?: string;
  defaultTargetKind?: RouteTargetKind;
}

export interface SyncRouteModalProps {
  open: boolean;
  editingRoute: SyncRoute | null;
  preset?: SyncRoutePreset | null;
  catalogs: DeviceAppCatalog[];
  localDeviceId: string;
  onClose: () => void;
}

interface RouteDraft {
  sourceDeviceId: string;
  sourceAdapterId: string;
  customSourceAdapterId: string;
  scopeMode: RouteScopeMode;
  scopeRule: DirectedFlowRule;
  targetDeviceId: string;
  targetKind: RouteTargetKind;
  targetAdapterSelect: string;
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

const CUSTOM_ADAPTER = "__custom__";
const SELECT_CLS =
  "h-11 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9";
const INPUT_MONO_CLS =
  "h-11 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9";

const serializePreset = (p?: SyncRoutePreset | null) =>
  p
    ? `${p.sourceDeviceId ?? ""}|${p.sourceAdapterId ?? ""}|${p.sourceWorkspaceId ?? ""}|${p.sourceStandalone ? 1 : 0}|${p.targetDeviceId ?? ""}|${p.defaultTargetKind ?? ""}`
    : "";

function buildInitialDraft(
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
      sourceAdapterId: srcKnown ? editingRoute.source.adapterId : CUSTOM_ADAPTER,
      customSourceAdapterId: srcKnown ? "" : editingRoute.source.adapterId,
      scopeMode: editingRoute.source.scopeMode,
      scopeRule:
        editingRoute.source.scopeMode === "selected"
          ? {
              enabled: true,
              mode: "selected",
              includeAdapters: [],
              includeWorkspaces: editingRoute.source.includeWorkspaces.map((id) => withPrefix(editingRoute.source.adapterId, id)),
              includeStandaloneAdapters: editingRoute.source.includeStandalone ? [editingRoute.source.adapterId] : [],
              includeSessions: editingRoute.source.includeSessions.map((id) => withPrefix(editingRoute.source.adapterId, id))
            }
          : createAllFlowRule(),
      targetDeviceId: tgtDev,
      targetKind: resolvedKind,
      targetAdapterSelect: tgtKnown ? tgtAdapter : tgtAdapter ? CUSTOM_ADAPTER : tgtCat?.apps[0]?.adapterId ?? CUSTOM_ADAPTER,
      customTargetAdapterId: tgtAdapter && !tgtKnown ? tgtAdapter : "",
      workspaceMode: editingRoute.target.workspaceMode,
      targetWorkspacePath: editingRoute.target.targetWorkspacePath ?? "",
      newWorkspaceName: editingRoute.target.newWorkspaceName ?? "",
      direction: disallowBidir && editingRoute.direction === "bidirectional" ? "one_way" : editingRoute.direction,
      writeMode: resolvedKind === "library" ? "library_only" : editingRoute.writeMode === "library_only" ? "new_copy" : editingRoute.writeMode,
      overwriteStrategy: editingRoute.overwriteStrategy,
      baselineDeviceId: editingRoute.baselineDeviceId ?? srcDev,
      aiConsolidateMode: editingRoute.aiConsolidateMode,
      missingWorkspaceAction: editingRoute.missingWorkspaceAction
    };
  }

  const srcDev = preset?.sourceDeviceId || defaultLocal?.deviceId || "";
  const srcCat = catalogs.find((c) => c.deviceId === srcDev) ?? defaultLocal;
  const initSrcAdapter = preset?.sourceAdapterId || srcCat?.apps[0]?.adapterId || CUSTOM_ADAPTER;
  const srcKnown = Boolean(srcCat?.apps.some((a) => a.adapterId === initSrcAdapter));
  const effSrcAdapter = initSrcAdapter === CUSTOM_ADAPTER ? "" : initSrcAdapter;
  const hasPresetScope = Boolean((preset?.sourceWorkspaceId || preset?.sourceStandalone) && effSrcAdapter);
  const tgtDev = preset?.targetDeviceId || (srcDev === defaultLocal?.deviceId ? defaultRemote?.deviceId : defaultLocal?.deviceId) || srcDev;
  const tgtCat = catalogs.find((c) => c.deviceId === tgtDev);
  const tgtMobile = isMobilePlatform(tgtCat?.platform);
  const initTargetKind: RouteTargetKind =
    !tgtMobile && preset?.defaultTargetKind === "adapter" ? "adapter" : "library";
  const sameDevice = Boolean(srcDev) && srcDev === tgtDev;
  const firstTgtApp = sameDevice
    ? tgtCat?.apps.find((a) => a.adapterId !== effSrcAdapter)?.adapterId ?? CUSTOM_ADAPTER
    : tgtCat?.apps.find((a) => a.adapterId === effSrcAdapter)?.adapterId ??
      tgtCat?.apps[0]?.adapterId ??
      CUSTOM_ADAPTER;

  return {
    sourceDeviceId: srcDev,
    sourceAdapterId: srcKnown ? initSrcAdapter : CUSTOM_ADAPTER,
    customSourceAdapterId: srcKnown ? "" : effSrcAdapter,
    scopeMode: hasPresetScope ? "selected" : "all",
    scopeRule: hasPresetScope
      ? {
          enabled: true,
          mode: "selected",
          includeAdapters: [],
          includeWorkspaces: preset?.sourceWorkspaceId ? [withPrefix(effSrcAdapter, preset.sourceWorkspaceId)] : [],
          includeStandaloneAdapters: preset?.sourceStandalone ? [effSrcAdapter] : [],
          includeSessions: []
        }
      : createAllFlowRule(),
    targetDeviceId: tgtDev,
    targetKind: initTargetKind,
    targetAdapterSelect: firstTgtApp,
    customTargetAdapterId: firstTgtApp === CUSTOM_ADAPTER && !sameDevice ? effSrcAdapter : "",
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

function NoticeBox({
  tone,
  icon,
  children
}: {
  tone: "warn" | "info" | "neutral";
  icon: ReactNode;
  children: ReactNode;
}) {
  const cls =
    tone === "warn"
      ? "border-[var(--loom-warn)]/40 bg-[var(--loom-warn-soft)] text-[var(--loom-warn)]"
      : tone === "info"
        ? "border-[var(--loom-info)]/30 bg-[var(--loom-info-soft)] text-[var(--loom-text-secondary)]"
        : "border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/70 text-[var(--loom-text-secondary)]";
  return (
    <div className={`flex items-start gap-2 rounded-xl border px-3.5 py-2.5 text-xs leading-relaxed ${cls}`}>
      {icon}
      <span>{children}</span>
    </div>
  );
}

function OptionCard({
  active,
  disabled,
  onClick,
  title,
  description,
  tooltip
}: {
  active: boolean;
  disabled?: boolean;
  onClick: () => void;
  title: ReactNode;
  description?: string;
  tooltip?: string;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className={`flex min-h-[44px] cursor-pointer flex-col items-start justify-center gap-0.5 rounded-xl border px-3.5 py-2.5 text-left transition-colors disabled:cursor-not-allowed disabled:opacity-45 ${
        active
          ? "border-[var(--loom-accent)] bg-[var(--loom-selection)] text-[var(--loom-text)]"
          : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)]"
      }`}
    >
      <div className="flex w-full items-center justify-between gap-2">
        <span className="text-[13px] font-medium text-[var(--loom-text)]">{title}</span>
        {tooltip && <InfoTooltip text={tooltip} />}
      </div>
      {description && <span className="text-xs text-[var(--loom-text-muted)]">{description}</span>}
    </button>
  );
}

const PILL_LAYOUT_CLS = {
  wrap: "flex flex-wrap items-center gap-1.5",
  grid2: "grid grid-cols-1 gap-2 sm:grid-cols-2",
  grid3: "grid grid-cols-1 gap-2 sm:grid-cols-3",
  grid4: "grid grid-cols-2 gap-2 sm:grid-cols-4"
} as const;

const PILL_TONE_CLS = {
  accent: [
    "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]",
    "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)]"
  ],
  surface: [
    "border-[var(--loom-accent)] bg-[var(--loom-surface)] text-[var(--loom-text)] shadow-2xs",
    "border-[var(--loom-border)] bg-transparent text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface)]"
  ],
  subtle: [
    "border-[var(--loom-accent)] bg-[var(--loom-surface)] text-[var(--loom-text)]",
    "border-transparent text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface)]"
  ],
  selection: [
    "border-[var(--loom-accent)] bg-[var(--loom-selection)] text-[var(--loom-text)]",
    "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)]"
  ]
} as const;

function ChoicePillGroup<T extends string>({
  options,
  value,
  onChange,
  layout = "wrap",
  tone = "accent"
}: {
  options: Array<{ id: T; label: string; icon?: ReactNode }>;
  value: T;
  onChange: (next: T) => void;
  layout?: keyof typeof PILL_LAYOUT_CLS;
  tone?: keyof typeof PILL_TONE_CLS;
}) {
  const [activeCls, idleCls] = PILL_TONE_CLS[tone];
  const shapeCls =
    tone === "selection"
      ? "flex min-h-[44px] items-center justify-center gap-1.5 rounded-xl px-3 py-2 sm:min-h-[38px]"
      : layout === "grid4"
        ? "min-h-[44px] rounded-lg px-2.5 py-2 sm:min-h-[36px]"
        : "min-h-[44px] rounded-lg px-3 py-1 sm:min-h-[34px]";
  return (
    <div className={PILL_LAYOUT_CLS[layout]}>
      {options.map((opt) => (
        <button
          key={opt.id}
          type="button"
          onClick={() => onChange(opt.id)}
          className={`cursor-pointer border text-xs font-medium transition-colors ${shapeCls} ${value === opt.id ? activeCls : idleCls}`}
        >
          {opt.icon}
          <span>{opt.label}</span>
        </button>
      ))}
    </div>
  );
}

function DirPickerField({
  label,
  value,
  placeholder,
  canPick,
  chooseTitle,
  pickLabel,
  onChange
}: {
  label: string;
  value: string;
  placeholder: string;
  canPick: boolean;
  chooseTitle: string;
  pickLabel: string;
  onChange: (next: string) => void;
}) {
  return (
    <div className="space-y-1.5">
      <span className="text-xs text-[var(--loom-text-muted)]">{label}</span>
      <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
        <input type="text" value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} className={INPUT_MONO_CLS} />
        {canPick && (
          <ActionButton
            size="sm"
            variant="secondary"
            className="min-h-[44px] sm:min-h-[36px]"
            onClick={async () => {
              const dir = await pickNativeDirectory(chooseTitle);
              if (dir) {
                onChange(dir);
              }
            }}
          >
            <FolderOpen className="h-3.5 w-3.5" />
            <span>{pickLabel}</span>
          </ActionButton>
        )}
      </div>
    </div>
  );
}

export function SyncRouteModal({ open, editingRoute, preset, catalogs, localDeviceId, onClose }: SyncRouteModalProps) {
  const { locale, t } = useI18n();
  const pushToast = useConsoleStore((s) => s.pushToast);
  const canPickDir = useMemo(() => detectClientRuntime().supportsNativeFolderPicker && canPickNativeDirectory(), []);

  const createRouteMutation = useCreateRouteMutation();
  const updateRouteMutation = useUpdateRouteMutation();
  const deleteRouteMutation = useDeleteRouteMutation();
  const syncNowMutation = useSyncNowMutation();

  const [draft, setDraft] = useState<RouteDraft>(() => buildInitialDraft(catalogs, localDeviceId, editingRoute, preset));
  const [sourceExpanded, setSourceExpanded] = useState<boolean>(() => !preset?.sourceAdapterId || Boolean(editingRoute));
  const patch = (next: Partial<RouteDraft>) => setDraft((prev) => ({ ...prev, ...next }));

  const latestPropsRef = useRef({ catalogs, editingRoute, preset });
  latestPropsRef.current = { catalogs, editingRoute, preset };
  const initTrackerRef = useRef({ open: false, routeId: null as string | null, presetKey: "" });

  const editingRouteId = editingRoute?.routeId ?? null;
  const presetKey = serializePreset(preset);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  useEffect(() => {
    if (!open) {
      initTrackerRef.current.open = false;
      return;
    }
    const prev = initTrackerRef.current;
    if (!prev.open || prev.routeId !== editingRouteId || prev.presetKey !== presetKey) {
      initTrackerRef.current = { open: true, routeId: editingRouteId, presetKey };
      const latest = latestPropsRef.current;
      setDraft(buildInitialDraft(latest.catalogs, localDeviceId, latest.editingRoute, latest.preset));
      setSourceExpanded(!latest.preset?.sourceAdapterId || Boolean(latest.editingRoute));
    }
  }, [editingRouteId, localDeviceId, open, presetKey]);

  const sourceCatalog = useMemo(() => catalogs.find((c) => c.deviceId === draft.sourceDeviceId) ?? null, [catalogs, draft.sourceDeviceId]);
  const targetCatalog = useMemo(() => catalogs.find((c) => c.deviceId === draft.targetDeviceId) ?? null, [catalogs, draft.targetDeviceId]);
  const effSourceAdapter = draft.sourceAdapterId === CUSTOM_ADAPTER ? draft.customSourceAdapterId.trim() : draft.sourceAdapterId.trim();
  const effTargetAdapter =
    draft.targetKind === "adapter"
      ? draft.targetAdapterSelect === CUSTOM_ADAPTER
        ? draft.customTargetAdapterId.trim()
        : draft.targetAdapterSelect.trim()
      : "";
  const sourceApp = useMemo(() => sourceCatalog?.apps.find((a) => a.adapterId === effSourceAdapter) ?? null, [effSourceAdapter, sourceCatalog]);

  const isSameDevice = Boolean(draft.sourceDeviceId) && draft.sourceDeviceId === draft.targetDeviceId;
  const isTargetMobile = isMobilePlatform(targetCatalog?.platform);
  const isTargetLocal = Boolean(draft.targetDeviceId) && draft.targetDeviceId === localDeviceId;
  const canBidirectional = !isSameDevice && !isTargetMobile && draft.targetKind === "adapter";
  const isSameDeviceSameApp = isSameDevice && draft.targetKind === "adapter" && Boolean(effSourceAdapter) && effSourceAdapter === effTargetAdapter;
  const isCrossApp = draft.targetKind === "adapter" && Boolean(effSourceAdapter) && Boolean(effTargetAdapter) && effSourceAdapter !== effTargetAdapter;

  const resolvedScope = useMemo(() => {
    if (draft.scopeMode !== "selected") {
      return { includeWorkspaces: [] as string[], includeStandalone: true, includeSessions: [] as string[], total: 1 };
    }
    if (draft.scopeRule.includeAdapters.includes(effSourceAdapter) && sourceApp) {
      const wsIds = sourceApp.workspaces.map((ws) => ws.workspaceId);
      const hasStandalone = sourceApp.standaloneSessions.length > 0;
      return { includeWorkspaces: wsIds, includeStandalone: hasStandalone, includeSessions: [] as string[], total: wsIds.length + (hasStandalone ? 1 : 0) };
    }
    const wsIds = draft.scopeRule.includeWorkspaces.map((id) => stripPrefix(effSourceAdapter, id));
    const sessIds = draft.scopeRule.includeSessions.map((id) => stripPrefix(effSourceAdapter, id));
    const incStandalone = draft.scopeRule.includeStandaloneAdapters.includes(effSourceAdapter);
    return { includeWorkspaces: wsIds, includeStandalone: incStandalone, includeSessions: sessIds, total: wsIds.length + sessIds.length + (incStandalone ? 1 : 0) };
  }, [draft.scopeMode, draft.scopeRule, effSourceAdapter, sourceApp]);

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

  const draftTarget = useMemo<SyncRoute["target"]>(() => {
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
        draft.targetKind === "adapter" && (draft.workspaceMode === "specific_dir" || draft.workspaceMode === "new_dir")
          ? trimmedPath || null
          : null,
      newWorkspaceName: draft.targetKind === "adapter" && draft.workspaceMode === "new_dir" ? trimmedNewName || null : null
    };
  }, [draft.newWorkspaceName, draft.targetDeviceId, draft.targetKind, draft.targetWorkspacePath, draft.workspaceMode, editingRoute, effTargetAdapter]);

  const isZeroSelection = draft.scopeMode === "selected" && resolvedScope.total === 0;
  const dirInvalid =
    draft.targetKind === "adapter" &&
    ((draft.workspaceMode === "specific_dir" && !draft.targetWorkspacePath.trim()) ||
      (draft.workspaceMode === "new_dir" && (!draft.targetWorkspacePath.trim() || isInvalidFolderName(draft.newWorkspaceName))));

  const canSave =
    Boolean(draft.sourceDeviceId) &&
    Boolean(effSourceAdapter) &&
    Boolean(draft.targetDeviceId) &&
    (draft.targetKind === "library" || Boolean(effTargetAdapter)) &&
    !isSameDeviceSameApp &&
    !isZeroSelection &&
    !dirInvalid &&
    !createRouteMutation.isPending &&
    !updateRouteMutation.isPending;

  const handleSourceDeviceChange = (nextDeviceId: string) => {
    const nextCat = catalogs.find((c) => c.deviceId === nextDeviceId);
    patch({
      sourceDeviceId: nextDeviceId,
      sourceAdapterId: nextCat?.apps[0]?.adapterId ?? CUSTOM_ADAPTER,
      customSourceAdapterId: "",
      scopeMode: "all",
      scopeRule: createAllFlowRule(),
      direction: nextDeviceId === draft.targetDeviceId && draft.direction === "bidirectional" ? "one_way" : draft.direction,
      baselineDeviceId: draft.baselineDeviceId === draft.sourceDeviceId ? nextDeviceId : draft.baselineDeviceId
    });
  };

  const handleTargetDeviceChange = (nextDeviceId: string) => {
    const nextCat = catalogs.find((c) => c.deviceId === nextDeviceId);
    const mobile = isMobilePlatform(nextCat?.platform);
    const nextKind: RouteTargetKind = mobile ? "library" : draft.targetKind;
    const disallowBidir = nextDeviceId === draft.sourceDeviceId || mobile || nextKind === "library";
    const nextApp = nextCat?.apps.find((a) => a.adapterId === effSourceAdapter)?.adapterId ?? nextCat?.apps[0]?.adapterId ?? CUSTOM_ADAPTER;
    patch({
      targetDeviceId: nextDeviceId,
      targetKind: nextKind,
      writeMode: mobile ? "library_only" : draft.writeMode,
      direction: disallowBidir && draft.direction === "bidirectional" ? "one_way" : draft.direction,
      targetAdapterSelect: nextApp,
      customTargetAdapterId: nextApp === CUSTOM_ADAPTER ? draft.customTargetAdapterId : "",
      baselineDeviceId: draft.baselineDeviceId !== draft.sourceDeviceId && draft.baselineDeviceId !== nextDeviceId ? draft.sourceDeviceId : draft.baselineDeviceId
    });
  };

  const handleScopeModeChange = (nextMode: RouteScopeMode) => {
    if (nextMode === "all") {
      patch({ scopeMode: "all", scopeRule: createAllFlowRule() });
      return;
    }
    patch({
      scopeMode: "selected",
      scopeRule: {
        enabled: true,
        mode: "selected",
        includeAdapters: [],
        includeWorkspaces: sourceApp ? sourceApp.workspaces.map((ws) => withPrefix(sourceApp.adapterId, ws.workspaceId)) : [],
        includeStandaloneAdapters: sourceApp && sourceApp.standaloneSessions.length > 0 ? [sourceApp.adapterId] : [],
        includeSessions: []
      }
    });
  };

  const scopeSummaryText = useMemo(() => formatRouteScopeSummary({ source: draftSource }, catalogs, t), [catalogs, draftSource, t]);
  const targetSummaryText = useMemo(() => formatRouteTargetSummary({ target: draftTarget }, catalogs, t), [catalogs, draftTarget, t]);

  const handleSave = async () => {
    if (!canSave) {
      return;
    }
    const effectiveWriteMode: DeliveryMode =
      draft.targetKind === "library" ? "library_only" : draft.writeMode === "library_only" ? "new_copy" : draft.writeMode;
    const payload: SyncRouteUpsert = {
      name: editingRoute?.name ?? null,
      source: draftSource,
      target: draftTarget,
      direction: !canBidirectional && draft.direction === "bidirectional" ? "one_way" : draft.direction,
      writeMode: effectiveWriteMode,
      overwriteStrategy: draft.overwriteStrategy,
      baselineDeviceId:
        effectiveWriteMode === "overwrite" && draft.overwriteStrategy === "baseline_device"
          ? draft.baselineDeviceId || draft.sourceDeviceId
          : null,
      aiConsolidateMode: draft.aiConsolidateMode,
      missingWorkspaceAction: draft.missingWorkspaceAction
    };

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
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const handleDelete = async () => {
    if (!editingRoute) {
      return;
    }
    try {
      await deleteRouteMutation.mutateAsync(editingRoute.routeId);
      pushToast({ tone: "info", title: t("routes.deletedToast") });
      onClose();
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("routes.deleteFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  if (!open) {
    return null;
  }

  const srcDevName = sourceCatalog?.deviceName ?? (draft.sourceDeviceId || "...");
  const srcAppName = sourceApp?.displayName ?? (effSourceAdapter || "...");
  const tgtDevName = targetCatalog?.deviceName ?? (draft.targetDeviceId || "...");
  const baselineChoices = [
    { id: draft.sourceDeviceId, label: srcDevName },
    ...(draft.targetDeviceId && draft.targetDeviceId !== draft.sourceDeviceId ? [{ id: draft.targetDeviceId, label: tgtDevName }] : [])
  ];
  const directionChoices: Array<{ id: RouteDirection; label: string; icon: ReactNode }> = [
    ...(canBidirectional ? [{ id: "bidirectional" as const, label: t("routes.dirBidirectional"), icon: <ArrowLeftRight className="h-3.5 w-3.5" /> }] : []),
    { id: "one_way", label: t("routes.dirOneWay"), icon: <ArrowRight className="h-3.5 w-3.5" /> },
    { id: "paused", label: t("routes.dirPaused"), icon: <Pause className="h-3.5 w-3.5" /> }
  ];

  return (
    <div className="fixed inset-0 z-50 flex items-end justify-center bg-black/45 p-0 backdrop-blur-[2px] sm:items-center sm:p-4" onClick={onClose}>
      <div className="loom-surface flex h-[100dvh] w-full flex-col overflow-hidden rounded-none shadow-xl sm:h-auto sm:max-h-[90vh] sm:max-w-2xl sm:rounded-xl" onClick={(e) => e.stopPropagation()}>
        <div className="shrink-0 space-y-3 border-b border-[var(--loom-border)] px-4 py-4 sm:px-6">
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-2">
              <h3 className="text-base font-semibold text-[var(--loom-text)]">
                {editingRoute ? t("routes.modalEditTitle") : t("routes.modalCreateTitle")}
              </h3>
              <InfoTooltip text={t("routes.lwwSyncTip")} />
            </div>
            <button
              type="button"
              onClick={onClose}
              aria-label={t("common.close")}
              className="flex h-11 w-11 cursor-pointer items-center justify-center rounded-lg text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)] sm:h-8 sm:w-8"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/65 px-3 py-2.5 text-xs">
            <span className="inline-flex max-w-full items-center rounded-lg bg-[var(--loom-surface)] px-2.5 py-1 font-medium text-[var(--loom-text)] shadow-2xs">
              <span className="truncate">{srcDevName} · {srcAppName} · {scopeSummaryText}</span>
            </span>
            <span className="inline-flex shrink-0 items-center px-1 text-[var(--loom-accent-text)]">
              {draft.direction === "bidirectional" ? (
                <ArrowLeftRight className="h-3.5 w-3.5" />
              ) : draft.direction === "paused" ? (
                <Pause className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
              ) : (
                <ArrowRight className="h-3.5 w-3.5" />
              )}
            </span>
            <span className="inline-flex max-w-full items-center rounded-lg bg-[var(--loom-surface)] px-2.5 py-1 font-medium text-[var(--loom-text)] shadow-2xs">
              <span className="truncate">{tgtDevName} · {targetSummaryText}</span>
            </span>
          </div>
        </div>

        <div className="loom-scrollbar flex-1 space-y-6 overflow-y-auto px-4 py-5 sm:px-6">
          <section className="space-y-3">
            <div className="flex items-center justify-between gap-2">
              <div className="text-xs font-semibold tracking-wide text-[var(--loom-text-muted)]">{t("routes.section1Title")}</div>
              {!sourceExpanded && (
                <button
                  type="button"
                  onClick={() => setSourceExpanded(true)}
                  className="text-xs font-medium text-[var(--loom-accent-text)] hover:underline"
                >
                  {t("common.edit")}
                </button>
              )}
            </div>

            {!sourceExpanded ? (
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-3 py-2.5 text-xs text-[var(--loom-text)]">
                <span className="font-medium">{srcDevName} · {srcAppName} · {scopeSummaryText}</span>
              </div>
            ) : (
            <>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className="space-y-1.5">
                <span className="text-xs text-[var(--loom-text-muted)]">{t("routes.sourceDeviceLabel")}</span>
                <select value={draft.sourceDeviceId} onChange={(e) => handleSourceDeviceChange(e.target.value)} className={SELECT_CLS}>
                  {catalogs.map((cat) => (
                    <option key={cat.deviceId} value={cat.deviceId}>
                      {cat.deviceName}{cat.isLocal ? ` (${t("devices.localDeviceFallback")})` : ""}{!cat.online ? ` · ${t("devices.offline")}` : ""}
                    </option>
                  ))}
                </select>
              </label>

              <label className="space-y-1.5">
                <span className="text-xs text-[var(--loom-text-muted)]">{t("routes.sourceAppLabel")}</span>
                <select
                  value={draft.sourceAdapterId}
                  onChange={(e) =>
                    patch({
                      sourceAdapterId: e.target.value,
                      customSourceAdapterId: e.target.value === CUSTOM_ADAPTER ? draft.customSourceAdapterId : "",
                      scopeMode: "all",
                      scopeRule: createAllFlowRule()
                    })
                  }
                  className={SELECT_CLS}
                >
                  {(sourceCatalog?.apps ?? []).map((app) => (
                    <option key={app.adapterId} value={app.adapterId}>
                      {app.displayName} ({app.sessionCount})
                    </option>
                  ))}
                  <option value={CUSTOM_ADAPTER}>{t("routes.customAdapterOption")}</option>
                </select>
              </label>
            </div>

            {draft.sourceAdapterId === CUSTOM_ADAPTER && (
              <input
                type="text"
                value={draft.customSourceAdapterId}
                onChange={(e) => patch({ customSourceAdapterId: e.target.value })}
                placeholder={t("routes.customAdapterPlaceholder")}
                className={`${INPUT_MONO_CLS} w-full`}
              />
            )}

            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <OptionCard active={draft.scopeMode === "all"} onClick={() => handleScopeModeChange("all")} title={t("routes.scopeAllOption")} tooltip={t("sources.syncPolicyAllTip")} />
              <OptionCard active={draft.scopeMode === "selected"} onClick={() => handleScopeModeChange("selected")} title={t("routes.scopeSelectedOption")} tooltip={t("sources.syncPolicySelectedTip")} />
            </div>

            {draft.scopeMode === "selected" && (
              <div className="space-y-2.5">
                {sourceApp ? (
                  <SyncScopePicker
                    apps={[sourceApp]}
                    rule={draft.scopeRule}
                    onChange={(scopeRule) => patch({ scopeRule })}
                    hideAppHeaderWhenSingle
                    emptyMessage={t("routes.emptySourceCatalog")}
                    maxHeightClass="max-h-[260px]"
                  />
                ) : (
                  <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-4 py-3 text-xs text-[var(--loom-text-muted)]">
                    {t("routes.emptySourceCatalog")}
                  </div>
                )}
                {isZeroSelection && (
                  <NoticeBox tone="warn" icon={<AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />}>
                    {t("routes.zeroSelectionWarn")}
                  </NoticeBox>
                )}
              </div>
            )}
            </>
            )}
          </section>

          <section className="space-y-3 border-t border-[var(--loom-border)] pt-5">
            <div className="text-xs font-semibold tracking-wide text-[var(--loom-text-muted)]">{t("routes.section2Title")}</div>

            <label className="block space-y-1.5">
              <span className="text-xs text-[var(--loom-text-muted)]">{t("routes.targetDeviceLabel")}</span>
              <select value={draft.targetDeviceId} onChange={(e) => handleTargetDeviceChange(e.target.value)} className={SELECT_CLS}>
                {catalogs.map((cat) => (
                  <option key={cat.deviceId} value={cat.deviceId}>
                    {cat.deviceName}
                    {cat.deviceId === draft.sourceDeviceId ? ` (${t("routes.sameDeviceCrossApp")})` : ""}
                    {cat.isLocal && cat.deviceId !== draft.sourceDeviceId ? ` (${t("devices.localDeviceFallback")})` : ""}
                    {!cat.online ? ` · ${t("devices.offline")}` : ""}
                  </option>
                ))}
              </select>
            </label>

            {isTargetMobile && (
              <NoticeBox tone="neutral" icon={<Smartphone className="mt-0.5 h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />}>
                {t("routes.mobileLockedNotice")}
              </NoticeBox>
            )}

            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <OptionCard
                active={draft.targetKind === "library"}
                onClick={() => patch({ targetKind: "library", writeMode: "library_only", direction: draft.direction === "bidirectional" ? "one_way" : draft.direction })}
                title={t("routes.targetKindLibrary")}
                description={t("routes.targetKindLibraryDesc")}
              />
              <OptionCard
                active={draft.targetKind === "adapter"}
                disabled={isTargetMobile}
                onClick={() => patch({ targetKind: "adapter", writeMode: draft.writeMode === "library_only" ? "new_copy" : draft.writeMode })}
                title={t("routes.targetKindAdapter")}
                description={t("routes.targetKindAdapterDesc")}
              />
            </div>

            {draft.targetKind === "adapter" && (
              <div className="space-y-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/40 p-3.5">
                <label className="block space-y-1.5">
                  <span className="text-xs text-[var(--loom-text-muted)]">{t("routes.targetAppLabel")}</span>
                  <select value={draft.targetAdapterSelect} onChange={(e) => patch({ targetAdapterSelect: e.target.value })} className={SELECT_CLS}>
                    {(targetCatalog?.apps ?? []).map((app) => (
                      <option key={app.adapterId} value={app.adapterId}>
                        {app.displayName} ({app.sessionCount})
                      </option>
                    ))}
                    <option value={CUSTOM_ADAPTER}>{t("routes.customAdapterOption")}</option>
                  </select>
                </label>

                {draft.targetAdapterSelect === CUSTOM_ADAPTER && (
                  <input
                    type="text"
                    value={draft.customTargetAdapterId}
                    onChange={(e) => patch({ customTargetAdapterId: e.target.value })}
                    placeholder={t("routes.customAdapterPlaceholder")}
                    className={`${INPUT_MONO_CLS} w-full`}
                  />
                )}

                {isSameDeviceSameApp && (
                  <NoticeBox tone="warn" icon={<AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />}>
                    {t("routes.sameDeviceSameAppWarn")}
                  </NoticeBox>
                )}

                <div className="space-y-2">
                  <span className="text-xs text-[var(--loom-text-muted)]">{t("routes.workspaceModeLabel")}</span>
                  <ChoicePillGroup<WorkspaceTargetMode>
                    layout="grid4"
                    tone="surface"
                    value={draft.workspaceMode}
                    onChange={(workspaceMode) => patch({ workspaceMode })}
                    options={[
                      { id: "auto_match", label: t("routes.wsAutoMatch") },
                      { id: "specific_dir", label: t("routes.wsSpecificDir") },
                      { id: "new_dir", label: t("routes.wsNewDir") },
                      { id: "standalone", label: t("routes.wsStandalone") }
                    ]}
                  />
                </div>

                {draft.workspaceMode === "specific_dir" && (
                  <DirPickerField
                    label={t("routes.specificDirLabel")}
                    value={draft.targetWorkspacePath}
                    placeholder={t("routes.specificDirPlaceholder")}
                    canPick={isTargetLocal && canPickDir}
                    chooseTitle={t("common.chooseFolder")}
                    pickLabel={t("common.pickDir")}
                    onChange={(targetWorkspacePath) => patch({ targetWorkspacePath })}
                  />
                )}

                {draft.workspaceMode === "new_dir" && (
                  <div className="space-y-2.5">
                    <DirPickerField
                      label={t("routes.newDirParentLabel")}
                      value={draft.targetWorkspacePath}
                      placeholder={t("routes.newDirParentPlaceholder")}
                      canPick={isTargetLocal && canPickDir}
                      chooseTitle={t("common.chooseFolder")}
                      pickLabel={t("common.pickDir")}
                      onChange={(targetWorkspacePath) => patch({ targetWorkspacePath })}
                    />
                    <label className="block space-y-1.5">
                      <span className="text-xs text-[var(--loom-text-muted)]">{t("routes.newDirNameLabel")}</span>
                      <input
                        type="text"
                        value={draft.newWorkspaceName}
                        onChange={(e) => patch({ newWorkspaceName: e.target.value })}
                        placeholder={t("routes.newDirNamePlaceholder")}
                        className={`${INPUT_MONO_CLS} w-full`}
                      />
                    </label>
                    {draft.newWorkspaceName.trim().length > 0 && isInvalidFolderName(draft.newWorkspaceName) && (
                      <p className="text-xs text-[var(--loom-danger)]">{t("routes.newDirNameInvalid")}</p>
                    )}
                  </div>
                )}
              </div>
            )}
          </section>

          <section className="space-y-3 border-t border-[var(--loom-border)] pt-5">
            <div className="text-xs font-semibold tracking-wide text-[var(--loom-text-muted)]">{t("routes.section3Title")}</div>

            <div className="space-y-1.5">
              <span className="text-xs text-[var(--loom-text-muted)]">{t("routes.directionLabel")}</span>
              <ChoicePillGroup<RouteDirection>
                layout={canBidirectional ? "grid3" : "grid2"}
                tone="selection"
                value={draft.direction}
                onChange={(direction) => patch({ direction })}
                options={directionChoices}
              />
            </div>

            {draft.targetKind === "adapter" && (
              <div className="space-y-3 pt-1">
                {isCrossApp && (
                  <NoticeBox tone="info" icon={<Info className="mt-0.5 h-4 w-4 shrink-0 text-[var(--loom-info)]" />}>
                    {t("routes.crossAppSafetyNote")}
                  </NoticeBox>
                )}

                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  <OptionCard active={draft.writeMode === "new_copy"} onClick={() => patch({ writeMode: "new_copy" })} title={t("routes.writeModeNewCopy")} description={t("routes.writeModeNewCopyDesc")} />
                  <OptionCard active={draft.writeMode === "overwrite"} onClick={() => patch({ writeMode: "overwrite" })} title={t("routes.writeModeOverwrite")} description={t("routes.writeModeOverwriteDesc")} />
                </div>

                {draft.writeMode === "overwrite" && (
                  <div className="space-y-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/40 p-3.5">
                    <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                      <OptionCard
                        active={draft.overwriteStrategy === "baseline_device"}
                        onClick={() => patch({ overwriteStrategy: "baseline_device" })}
                        title={t("delivery.strategyBaseline")}
                        tooltip={t("delivery.baselineDeviceTip")}
                      />
                      <OptionCard
                        active={draft.overwriteStrategy === "ai_consolidate"}
                        onClick={() => patch({ overwriteStrategy: "ai_consolidate" })}
                        title={
                          <span className="inline-flex items-center gap-1.5">
                            <Sparkles className="h-3.5 w-3.5 text-[var(--loom-accent-text)]" />
                            <span>{t("delivery.strategyAi")}</span>
                          </span>
                        }
                        tooltip={t("delivery.aiModeTip")}
                      />
                    </div>

                    {draft.overwriteStrategy === "baseline_device" ? (
                      <div className="flex flex-wrap items-center gap-2 text-xs">
                        <span className="text-[var(--loom-text-muted)]">{t("delivery.baselineDeviceLabel")}</span>
                        <ChoicePillGroup value={draft.baselineDeviceId || draft.sourceDeviceId} onChange={(baselineDeviceId) => patch({ baselineDeviceId })} options={baselineChoices} />
                      </div>
                    ) : (
                      <ChoicePillGroup<AiConsolidateMode>
                        value={draft.aiConsolidateMode}
                        onChange={(aiConsolidateMode) => patch({ aiConsolidateMode })}
                        options={[
                          { id: "discuss_first", label: t("routes.aiDiscussFirst") },
                          { id: "auto", label: t("routes.aiAuto") }
                        ]}
                      />
                    )}
                  </div>
                )}

                <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/35 px-3.5 py-2.5 text-xs">
                  <span className="text-[var(--loom-text-muted)]">{t("routes.missingWsLabel")}</span>
                  <ChoicePillGroup<MissingWorkspaceAction>
                    tone="subtle"
                    value={draft.missingWorkspaceAction}
                    onChange={(missingWorkspaceAction) => patch({ missingWorkspaceAction })}
                    options={[
                      { id: "wait_mapping", label: t("routes.missingWsWait") },
                      { id: "write_handoff", label: t("routes.missingWsHandoff") }
                    ]}
                  />
                </div>
              </div>
            )}
          </section>
        </div>

        <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-t border-[var(--loom-border)] bg-[var(--loom-surface)] px-4 py-3.5 sm:px-6">
          <div className="flex flex-wrap items-center gap-2.5">
            {editingRoute && (
              <>
                <ActionButton size="sm" variant="danger" disabled={deleteRouteMutation.isPending} className="min-h-[44px] sm:min-h-[34px]" onClick={() => void handleDelete()}>
                  <Trash2 className="h-3.5 w-3.5" />
                  <span>{t("routes.deleteBtn")}</span>
                </ActionButton>
                {editingRoute.stamp.updatedAtMs > 0 && (
                  <span className="text-[11px] text-[var(--loom-text-muted)]">
                    {t("routes.lastUpdated", {
                      device: editingRoute.stamp.updatedByName || editingRoute.stamp.updatedBy,
                      time: formatRelativeIso(new Date(editingRoute.stamp.updatedAtMs).toISOString(), locale)
                    })}
                  </span>
                )}
              </>
            )}
          </div>

          <div className="flex items-center gap-2">
            <ActionButton variant="secondary" className="min-h-[44px] sm:min-h-[36px]" onClick={onClose}>
              <span>{t("common.cancel")}</span>
            </ActionButton>
            <ActionButton variant="primary" disabled={!canSave} className="min-h-[44px] sm:min-h-[36px]" onClick={() => void handleSave()}>
              <Save className="h-3.5 w-3.5" />
              <span>{createRouteMutation.isPending || updateRouteMutation.isPending ? t("common.saving") : t("routes.saveAndSync")}</span>
            </ActionButton>
          </div>
        </div>
      </div>
    </div>
  );
}
