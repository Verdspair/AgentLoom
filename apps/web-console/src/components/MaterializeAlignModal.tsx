import {
  AlertTriangle,
  Check,
  Download,
  FolderOpen,
  GitMerge,
  Sparkles
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  useConsolidateWorkspaceMutation,
  useMaterializeSessionMutation,
  useWorkspaceMultiDeviceQuery
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { formatRelativeIso } from "../lib/format";
import { localizeDaemonMessage, useI18n } from "../lib/i18n";
import { canPickNativeDirectory, pickNativeDirectory } from "../lib/nativeDialog";
import { useConsoleStore } from "../store/consoleStore";
import type {
  AdapterSummary,
  ConsolidateWorkspaceResponse,
  MaterializeSessionResponse,
  SessionRecord,
  WorkspaceRecord
} from "../types/loom";
import {
  ActionButton,
  CopyActionButton,
  InfoTooltip,
  ModalDialog
} from "./StatusPrimitives";

export type MaterializeModalTab = "single" | "align";

type MaterializeFormat = "native_jsonl" | "uhl_handoff";
type MaterializeOverwriteMode = "new_copy" | "overwrite";

export interface MaterializeAlignModalProps {
  open: boolean;
  session: SessionRecord | null;
  initialTab: MaterializeModalTab;
  isStandalone: boolean;
  scopeLabel: string;
  localDeviceId: string | null;
  workspaces: WorkspaceRecord[];
  adapters: AdapterSummary[];
  onClose: () => void;
  onOpenProjectMappings: () => void;
}

function parseTimestamp(iso: string): number {
  const parsed = Date.parse(iso);
  return Number.isNaN(parsed) ? 0 : parsed;
}

function computeDefaultMaterializeDir(
  session: SessionRecord,
  format: MaterializeFormat,
  localDeviceId: string | null,
  workspaces: WorkspaceRecord[],
  adapters: AdapterSummary[]
): string {
  const workspace = workspaces.find((ws) => ws.id === session.workspaceId);
  const localMapping = localDeviceId
    ? workspace?.mappings.find((m) => m.deviceId === localDeviceId)
    : undefined;
  const localRoot = localMapping?.physicalRoot?.trim() ?? "";
  const handoffDir = localRoot
    ? (() => {
        const trimmed = localRoot.replace(/[\\/]+$/, "");
        const sep = trimmed.includes("\\") && !trimmed.includes("/") ? "\\" : "/";
        return `${trimmed}${sep}.agentloom${sep}handoffs`;
      })()
    : "";
  if (format === "native_jsonl") {
    const localAdapter = adapters.find((a) => a.id === session.adapterId);
    const adapterDir = localAdapter?.dataDir?.trim() ?? "";
    return adapterDir || handoffDir;
  }
  return handoffDir;
}

export function MaterializeAlignModal({
  open,
  session,
  initialTab,
  isStandalone,
  scopeLabel,
  localDeviceId,
  workspaces,
  adapters,
  onClose,
  onOpenProjectMappings
}: MaterializeAlignModalProps) {
  const { locale, t } = useI18n();
  const pushToast = useConsoleStore((s) => s.pushToast);

  const clientRuntime = useMemo(() => detectClientRuntime(), []);
  const canPickDir = clientRuntime.supportsNativeFolderPicker && canPickNativeDirectory();

  const materializeMutation = useMaterializeSessionMutation();
  const consolidateMutation = useConsolidateWorkspaceMutation();

  const [activeTab, setActiveTab] = useState<MaterializeModalTab>("single");
  const [matFormat, setMatFormat] = useState<MaterializeFormat>("uhl_handoff");
  const [matOverwriteMode, setMatOverwriteMode] = useState<MaterializeOverwriteMode>("new_copy");
  const [matTargetDir, setMatTargetDir] = useState("");
  const [matTargetDirTouched, setMatTargetDirTouched] = useState(false);
  const [matFilename, setMatFilename] = useState("");
  const [matRewriteFrom, setMatRewriteFrom] = useState("");
  const [matRewriteTo, setMatRewriteTo] = useState("");
  const [matResult, setMatResult] = useState<MaterializeSessionResponse | null>(null);
  const [alignBaselineDeviceId, setAlignBaselineDeviceId] = useState("");
  const [alignResult, setAlignResult] = useState<ConsolidateWorkspaceResponse | null>(null);

  const latestContextRef = useRef({
    session,
    localDeviceId,
    workspaces,
    adapters
  });
  latestContextRef.current = {
    session,
    localDeviceId,
    workspaces,
    adapters
  };

  const effectiveTab: MaterializeModalTab = isStandalone ? "single" : activeTab;

  const sessionId = session?.id ?? null;

  useEffect(() => {
    if (!open || !sessionId) {
      return;
    }
    const ctx = latestContextRef.current;
    const currentSession = ctx.session;
    if (!currentSession) {
      return;
    }
    const workspace = ctx.workspaces.find((ws) => ws.id === currentSession.workspaceId);
    const localMapping = ctx.localDeviceId
      ? workspace?.mappings.find((m) => m.deviceId === ctx.localDeviceId)
      : undefined;
    const localRoot = localMapping?.physicalRoot?.trim() ?? "";
    const sourceMapping =
      currentSession.deviceId !== ctx.localDeviceId
        ? workspace?.mappings.find((m) => m.deviceId === currentSession.deviceId)
        : undefined;
    const sourceRoot =
      currentSession.sourceWorkspacePath?.trim() || sourceMapping?.physicalRoot?.trim() || "";
    const defaultFormat: MaterializeFormat = currentSession.hasRawNative
      ? "native_jsonl"
      : "uhl_handoff";

    setActiveTab(isStandalone ? "single" : initialTab);
    setMatFormat(defaultFormat);
    setMatOverwriteMode("new_copy");
    setMatTargetDir(
      computeDefaultMaterializeDir(
        currentSession,
        defaultFormat,
        ctx.localDeviceId,
        ctx.workspaces,
        ctx.adapters
      )
    );
    setMatTargetDirTouched(false);
    setMatRewriteFrom(sourceRoot && sourceRoot !== localRoot ? sourceRoot : "");
    setMatRewriteTo(localRoot);
    setMatFilename("");
    setMatResult(null);
    setAlignResult(null);
    setAlignBaselineDeviceId("");
  }, [initialTab, isStandalone, open, sessionId]);

  const { data: multiDeviceCtx, isLoading: multiDeviceLoading } =
    useWorkspaceMultiDeviceQuery(
      open && effectiveTab === "align" && session && !isStandalone
        ? session.workspaceId
        : null
    );

  useEffect(() => {
    if (!multiDeviceCtx || multiDeviceCtx.devices.length === 0) {
      return;
    }
    const devices = multiDeviceCtx.devices;
    if (alignBaselineDeviceId && devices.some((d) => d.deviceId === alignBaselineDeviceId)) {
      return;
    }
    const selectedMatch = session
      ? devices.find((d) => d.deviceId === session.deviceId)
      : undefined;
    const remoteSorted = [...devices]
      .filter((d) => d.deviceId !== multiDeviceCtx.localDeviceId)
      .sort((a, b) => parseTimestamp(b.latestUpdatedAt) - parseTimestamp(a.latestUpdatedAt));
    const preferred = selectedMatch ?? remoteSorted[0] ?? devices[0];
    if (preferred) {
      setAlignBaselineDeviceId(preferred.deviceId);
    }
  }, [alignBaselineDeviceId, multiDeviceCtx, session]);

  const resolveDefaultMaterializeDir = useCallback(
    (targetSession: SessionRecord, format: MaterializeFormat) =>
      computeDefaultMaterializeDir(targetSession, format, localDeviceId, workspaces, adapters),
    [adapters, localDeviceId, workspaces]
  );

  const handleSelectMatFormat = (nextFormat: MaterializeFormat) => {
    setMatFormat(nextFormat);
    if (!matTargetDirTouched && session) {
      setMatTargetDir(resolveDefaultMaterializeDir(session, nextFormat));
    }
  };

  const handleRunMaterialize = async () => {
    if (!session) {
      return;
    }
    try {
      const res = await materializeMutation.mutateAsync({
        sessionId: session.id,
        req: {
          targetDir: matTargetDir.trim() || undefined,
          filename: matFilename.trim() || undefined,
          rewriteFromPrefix: matRewriteFrom.trim() || undefined,
          rewriteToPrefix: matRewriteTo.trim() || undefined,
          format: matFormat,
          overwriteMode: matOverwriteMode
        }
      });
      setMatResult(res);
      pushToast({
        tone: "success",
        title: t("sessions.materializeSuccess"),
        detail: res.writtenPath ?? undefined
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("sessions.materializeFailed"),
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : t("sessions.materializeFailedDetail")
      });
    }
  };

  const handleRunConsolidateAi = async () => {
    if (!session || isStandalone) {
      return;
    }
    try {
      const res = await consolidateMutation.mutateAsync({
        workspaceId: session.workspaceId,
        req: {
          strategy: "ai_consolidate",
          aiMode: "auto",
          format: "uhl_handoff",
          overwriteMode: "overwrite"
        }
      });
      setAlignResult(res);
      pushToast({
        tone: "success",
        title: t("sessions.alignSuccess"),
        detail: res.writtenPaths[0]
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("sessions.alignFailed"),
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : t("sessions.materializeFailedDetail")
      });
    }
  };

  const handleRunConsolidateBaseline = async () => {
    if (!session || isStandalone || !alignBaselineDeviceId) {
      return;
    }
    try {
      const res = await consolidateMutation.mutateAsync({
        workspaceId: session.workspaceId,
        req: {
          strategy: "baseline_device",
          baselineDeviceId: alignBaselineDeviceId,
          format: "native_jsonl",
          overwriteMode: "overwrite"
        }
      });
      setAlignResult(res);
      pushToast({
        tone: "success",
        title: t("sessions.alignSuccess"),
        detail: res.writtenPaths[0]
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("sessions.alignFailed"),
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : t("sessions.materializeFailedDetail")
      });
    }
  };

  return (
    <ModalDialog
      open={open && Boolean(session)}
      title={
        effectiveTab === "align"
          ? t("sessions.materializeTabAlign")
          : t("sessions.materializeTitle")
      }
      onClose={onClose}
    >
      {session && (
        <div className="space-y-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="inline-flex items-center gap-0.5 rounded-lg bg-[var(--loom-surface-subtle)] p-0.5">
              <button
                type="button"
                onClick={() => setActiveTab("single")}
                className={`inline-flex cursor-pointer items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition-all ${
                  effectiveTab === "single"
                    ? "bg-[var(--loom-surface)] text-[var(--loom-text)] shadow-2xs"
                    : "text-[var(--loom-text-secondary)] hover:text-[var(--loom-text)]"
                }`}
              >
                <span>{t("sessions.materializeTabSingle")}</span>
              </button>
              <button
                type="button"
                disabled={isStandalone}
                aria-disabled={isStandalone}
                onClick={() => {
                  if (!isStandalone) {
                    setActiveTab("align");
                  }
                }}
                className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition-all ${
                  isStandalone
                    ? "cursor-not-allowed text-[var(--loom-text-muted)] opacity-45"
                    : effectiveTab === "align"
                      ? "cursor-pointer bg-[var(--loom-surface)] text-[var(--loom-text)] shadow-2xs"
                      : "cursor-pointer text-[var(--loom-text-secondary)] hover:text-[var(--loom-text)]"
                }`}
              >
                <span>{t("sessions.materializeTabAlign")}</span>
              </button>
            </div>
            <span className="truncate text-xs text-[var(--loom-text-muted)]">
              {session.agentLabel} · {scopeLabel}
            </span>
          </div>

          {effectiveTab === "single" ? (
            <div className="space-y-4">
              <div className="space-y-1.5">
                <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {t("sessions.formatLabel")}
                </div>
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  <button
                    type="button"
                    onClick={() => handleSelectMatFormat("native_jsonl")}
                    className={`flex min-h-[44px] cursor-pointer items-center justify-between gap-2 rounded-lg border px-3 py-2 text-left text-xs font-medium transition-colors ${
                      matFormat === "native_jsonl"
                        ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)] text-[var(--loom-text)]"
                        : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-subtle)]"
                    }`}
                  >
                    <span className="leading-snug">{t("sessions.formatNative")}</span>
                    {matFormat === "native_jsonl" && (
                      <Check className="h-3.5 w-3.5 shrink-0 text-[var(--loom-accent-text)]" />
                    )}
                  </button>
                  <button
                    type="button"
                    onClick={() => handleSelectMatFormat("uhl_handoff")}
                    className={`flex min-h-[44px] cursor-pointer items-center justify-between gap-2 rounded-lg border px-3 py-2 text-left text-xs font-medium transition-colors ${
                      matFormat === "uhl_handoff"
                        ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)] text-[var(--loom-text)]"
                        : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-subtle)]"
                    }`}
                  >
                    <span className="leading-snug">{t("sessions.formatHandoff")}</span>
                    {matFormat === "uhl_handoff" && (
                      <Check className="h-3.5 w-3.5 shrink-0 text-[var(--loom-accent-text)]" />
                    )}
                  </button>
                </div>
              </div>

              <div className="space-y-1.5">
                <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {t("sessions.writeModeLabel")}
                </div>
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  <button
                    type="button"
                    onClick={() => setMatOverwriteMode("new_copy")}
                    className={`flex min-h-[44px] cursor-pointer items-center justify-between gap-2 rounded-lg border px-3 py-2 text-left text-xs font-medium transition-colors ${
                      matOverwriteMode === "new_copy"
                        ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)] text-[var(--loom-text)]"
                        : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-subtle)]"
                    }`}
                  >
                    <span className="leading-snug">{t("sessions.writeModeNewCopy")}</span>
                    {matOverwriteMode === "new_copy" && (
                      <Check className="h-3.5 w-3.5 shrink-0 text-[var(--loom-accent-text)]" />
                    )}
                  </button>
                  <button
                    type="button"
                    onClick={() => setMatOverwriteMode("overwrite")}
                    className={`flex min-h-[44px] cursor-pointer items-center justify-between gap-2 rounded-lg border px-3 py-2 text-left text-xs font-medium transition-colors ${
                      matOverwriteMode === "overwrite"
                        ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)] text-[var(--loom-text)]"
                        : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-subtle)]"
                    }`}
                  >
                    <span className="leading-snug">{t("sessions.writeModeOverwrite")}</span>
                    {matOverwriteMode === "overwrite" && (
                      <Check className="h-3.5 w-3.5 shrink-0 text-[var(--loom-accent-text)]" />
                    )}
                  </button>
                </div>
              </div>

              <div className="space-y-1.5">
                <div className="flex items-center gap-1.5">
                  <label className="text-xs font-medium text-[var(--loom-text-muted)]">
                    {t("sessions.materializeTargetDir")}
                  </label>
                  <InfoTooltip text={t("sessions.materializeTargetDirTip")} />
                </div>
                <div className="flex items-center gap-2">
                  <input
                    type="text"
                    value={matTargetDir}
                    onChange={(e) => {
                      setMatTargetDirTouched(true);
                      setMatTargetDir(e.target.value);
                    }}
                    placeholder={t("sessions.materializeTargetPlaceholder")}
                    className="h-11 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9"
                  />
                  {canPickDir && (
                    <ActionButton
                      size="sm"
                      variant="secondary"
                      className="min-h-[44px] sm:min-h-9"
                      onClick={async () => {
                        const dir = await pickNativeDirectory(
                          t("sessions.materializeTargetDir")
                        );
                        if (dir) {
                          setMatTargetDirTouched(true);
                          setMatTargetDir(dir);
                        }
                      }}
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      <span>{t("common.choose")}</span>
                    </ActionButton>
                  )}
                </div>
              </div>

              <div className="space-y-1.5">
                <label className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {t("sessions.materializeFilename")}
                </label>
                <input
                  type="text"
                  value={matFilename}
                  onChange={(e) => setMatFilename(e.target.value)}
                  placeholder={t("sessions.materializeFilenamePlaceholder")}
                  className="h-11 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9"
                />
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <div className="flex min-h-4 items-center gap-1.5">
                    <label className="text-xs font-medium text-[var(--loom-text-muted)]">
                      {t("sessions.materializeFromPrefix")}
                    </label>
                    <InfoTooltip text={t("sessions.materializePathTip")} />
                  </div>
                  <input
                    type="text"
                    value={matRewriteFrom}
                    onChange={(e) => setMatRewriteFrom(e.target.value)}
                    placeholder="/Users/alice/project"
                    className="h-11 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9"
                  />
                </div>
                <div className="space-y-1.5">
                  <div className="flex min-h-4 items-center">
                    <label className="text-xs font-medium text-[var(--loom-text-muted)]">
                      {t("sessions.materializeToPrefix")}
                    </label>
                  </div>
                  <input
                    type="text"
                    value={matRewriteTo}
                    onChange={(e) => setMatRewriteTo(e.target.value)}
                    placeholder="E:\project"
                    className="h-11 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9"
                  />
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
                <ActionButton
                  variant="ghost"
                  className="min-h-[44px] sm:min-h-9"
                  onClick={onClose}
                >
                  <span>{t("common.cancel")}</span>
                </ActionButton>
                <ActionButton
                  variant="primary"
                  className="min-h-[44px] sm:min-h-9"
                  disabled={materializeMutation.isPending}
                  onClick={() => void handleRunMaterialize()}
                >
                  <Download className="h-3.5 w-3.5" />
                  <span>
                    {materializeMutation.isPending
                      ? t("sessions.materializeSubmitting")
                      : t("sessions.materializeSubmit")}
                  </span>
                </ActionButton>
              </div>

              {matResult?.writtenPath && (
                <div className="space-y-1.5 rounded-lg border border-[var(--loom-success)]/30 bg-[var(--loom-success-soft)]/50 p-3.5 text-xs text-[var(--loom-text-secondary)]">
                  <div className="break-all leading-relaxed">
                    {t("sessions.materializeWrittenPrefix")}
                    <code className="font-mono text-[var(--loom-text)]">
                      {matResult.writtenPath}
                    </code>
                    {t("sessions.materializeWrittenSuffix")}
                  </div>
                  {(matResult.snapshotId || matResult.rewrittenPaths > 0) && (
                    <div className="flex flex-wrap items-center gap-2 text-[11px] text-[var(--loom-text-muted)]">
                      {matResult.snapshotId && (
                        <span className="font-mono">{matResult.snapshotId}</span>
                      )}
                      {matResult.rewrittenPaths > 0 && (
                        <span>
                          {locale === "zh-CN"
                            ? `已改写 ${matResult.rewrittenPaths} 处路径`
                            : `${matResult.rewrittenPaths} path(s) rewritten`}
                        </span>
                      )}
                    </div>
                  )}
                </div>
              )}
            </div>
          ) : (
            <div className="space-y-4">
              {multiDeviceLoading ? (
                <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-4 py-6 text-center text-xs text-[var(--loom-text-muted)]">
                  {locale === "zh-CN" ? "加载中..." : "Loading..."}
                </div>
              ) : (
                <>
                  {!multiDeviceCtx?.localWorkspacePath && !isStandalone && (
                    <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[var(--loom-warn)]/35 bg-[var(--loom-warn-soft)] px-3.5 py-2.5 text-xs text-[var(--loom-warn)]">
                      <div className="flex min-w-0 items-center gap-2">
                        <AlertTriangle className="h-4 w-4 shrink-0" />
                        <span className="leading-snug">
                          {t("sessions.bindMissingDirPrompt")}
                        </span>
                      </div>
                      <button
                        type="button"
                        onClick={onOpenProjectMappings}
                        className="inline-flex min-h-[44px] shrink-0 cursor-pointer items-center rounded-lg border border-[var(--loom-warn)]/40 bg-[var(--loom-surface)] px-3 py-1 text-xs font-medium text-[var(--loom-warn)] transition-colors hover:bg-[var(--loom-surface-subtle)] sm:min-h-[28px]"
                      >
                        {t("sessions.bindMissingDirBtn")}
                      </button>
                    </div>
                  )}

                  <div className="space-y-2.5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/40 p-3.5">
                    <div className="text-xs font-medium text-[var(--loom-text-secondary)]">
                      {t("sessions.alignDevicesSummary", {
                        count: multiDeviceCtx?.devices.length ?? 0
                      })}
                    </div>
                    {(multiDeviceCtx?.devices.length ?? 0) > 0 && (
                      <div className="divide-y divide-[var(--loom-border)] rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                        {(multiDeviceCtx?.devices ?? []).map((device) => {
                          const isLocal = device.deviceId === multiDeviceCtx?.localDeviceId;
                          return (
                            <div
                              key={device.deviceId}
                              className="flex flex-col gap-1 px-3 py-2.5 sm:flex-row sm:items-center sm:justify-between sm:gap-3"
                            >
                              <div className="min-w-0 space-y-0.5">
                                <div className="flex flex-wrap items-center gap-1.5 text-[13px] font-medium text-[var(--loom-text)]">
                                  <span className="truncate">{device.deviceName}</span>
                                  {isLocal && (
                                    <span className="rounded bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--loom-text-secondary)]">
                                      {t("sessions.localDeviceBadge")}
                                    </span>
                                  )}
                                </div>
                                <div className="truncate font-mono text-[11px] text-[var(--loom-text-muted)]">
                                  {device.workspacePath
                                    ? device.workspacePath
                                    : locale === "zh-CN"
                                      ? "未绑定路径"
                                      : "Unmapped"}
                                </div>
                              </div>
                              <div className="flex shrink-0 items-center gap-2 text-xs text-[var(--loom-text-muted)]">
                                <span>
                                  {locale === "zh-CN"
                                    ? `${device.sessionCount} 个会话`
                                    : `${device.sessionCount} session(s)`}
                                </span>
                                <span>·</span>
                                <span>{formatRelativeIso(device.latestUpdatedAt, locale)}</span>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>

                  <div className="space-y-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4">
                    <div className="flex items-center gap-2">
                      <Sparkles className="h-4 w-4 shrink-0 text-[var(--loom-accent-text)]" />
                      <span className="text-[13.5px] font-medium text-[var(--loom-text)]">
                        {t("delivery.strategyAi")}
                      </span>
                      <InfoTooltip text={t("delivery.aiModeTip")} />
                    </div>
                    <div className="flex flex-wrap items-center gap-2">
                      {multiDeviceCtx && (
                        <CopyActionButton
                          variant="primary"
                          size="md"
                          label={t("sessions.alignCopyAiPrompt")}
                          copiedLabel={t("common.copied")}
                          text={
                            locale === "en"
                              ? multiDeviceCtx.aiDiscussPromptEn
                              : multiDeviceCtx.aiDiscussPromptZh
                          }
                          onCopied={() =>
                            pushToast({
                              tone: "success",
                              title: t("sessions.alignCopiedAiPrompt")
                            })
                          }
                        />
                      )}
                      <ActionButton
                        variant="secondary"
                        className="min-h-[44px] sm:min-h-9"
                        disabled={consolidateMutation.isPending}
                        onClick={() => void handleRunConsolidateAi()}
                      >
                        <Sparkles className="h-3.5 w-3.5" />
                        <span>
                          {consolidateMutation.isPending
                            ? t("sessions.materializeSubmitting")
                            : t("sessions.alignRunAiAuto")}
                        </span>
                      </ActionButton>
                    </div>
                  </div>

                  <div className="space-y-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4">
                    <div className="flex items-center gap-2">
                      <GitMerge className="h-4 w-4 shrink-0 text-[var(--loom-text-secondary)]" />
                      <span className="text-[13.5px] font-medium text-[var(--loom-text)]">
                        {t("delivery.strategyBaseline")}
                      </span>
                      <InfoTooltip text={t("delivery.baselineDeviceTip")} />
                    </div>
                    <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
                      <select
                        aria-label={t("delivery.baselineDeviceLabel")}
                        value={alignBaselineDeviceId}
                        onChange={(e) => setAlignBaselineDeviceId(e.target.value)}
                        disabled={(multiDeviceCtx?.devices.length ?? 0) === 0}
                        className="h-11 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none disabled:opacity-50 sm:h-9"
                      >
                        {(multiDeviceCtx?.devices ?? []).map((device) => (
                          <option key={device.deviceId} value={device.deviceId}>
                            {device.deviceName}
                            {device.deviceId === multiDeviceCtx?.localDeviceId
                              ? ` (${t("sessions.localDeviceBadge")})`
                              : ""}
                          </option>
                        ))}
                      </select>
                      <ActionButton
                        variant="secondary"
                        className="min-h-[44px] sm:min-h-9"
                        disabled={
                          consolidateMutation.isPending || !alignBaselineDeviceId
                        }
                        onClick={() => void handleRunConsolidateBaseline()}
                      >
                        <GitMerge className="h-3.5 w-3.5" />
                        <span>{t("sessions.alignRunBaseline")}</span>
                      </ActionButton>
                    </div>
                  </div>

                  {alignResult && (
                    <div className="space-y-2.5 rounded-xl border border-[var(--loom-success)]/30 bg-[var(--loom-success-soft)]/50 p-4 text-xs">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="inline-flex items-center gap-1.5 font-medium text-[var(--loom-success)]">
                          <Check className="h-3.5 w-3.5 shrink-0" />
                          <span>{t("sessions.alignSuccess")}</span>
                        </span>
                        <div className="flex flex-wrap items-center gap-2 text-[11px] text-[var(--loom-text-muted)]">
                          <span>
                            {locale === "zh-CN"
                              ? `快照 ${alignResult.snapshotIds.length} 份`
                              : `${alignResult.snapshotIds.length} snapshot(s)`}
                          </span>
                          {alignResult.rewrittenPaths > 0 && (
                            <span>
                              {locale === "zh-CN"
                                ? `路径改写 ${alignResult.rewrittenPaths} 处`
                                : `${alignResult.rewrittenPaths} path(s) rewritten`}
                            </span>
                          )}
                        </div>
                      </div>

                      {alignResult.writtenPaths.length > 0 && (
                        <div className="space-y-1">
                          {alignResult.writtenPaths.map((writtenPath) => (
                            <div
                              key={writtenPath}
                              className="break-all rounded-md bg-[var(--loom-surface)]/80 px-2.5 py-1.5 font-mono text-[11.5px] text-[var(--loom-text)]"
                            >
                              {writtenPath}
                            </div>
                          ))}
                        </div>
                      )}

                      {alignResult.summaryMarkdown && (
                        <pre className="loom-scrollbar max-h-40 overflow-auto rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] p-3 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap text-[var(--loom-text-secondary)]">
                          {alignResult.summaryMarkdown}
                        </pre>
                      )}
                    </div>
                  )}
                </>
              )}
            </div>
          )}
        </div>
      )}
    </ModalDialog>
  );
}
