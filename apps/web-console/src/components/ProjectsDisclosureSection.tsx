import { Check, ChevronDown, ChevronRight, ChevronUp, FolderOpen, Play } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import {
  usePrepareWorkspaceEnvMutation,
  useUpdateWorkspaceMappingMutation,
  useUpdateWorkspaceSyncModeMutation,
  useWorkspaceEnvDiffMutation,
  useWorkspacesQuery
} from "../hooks/useLoomApi";
import { formatBytes } from "../lib/format";
import { localizeDaemonMessage, localizeSyncScope, useI18n, type ResolvedLocale } from "../lib/i18n";
import { pickNativeDirectory } from "../lib/nativeDialog";
import { platformLabel } from "../lib/routeHelpers";
import { useConsoleStore } from "../store/consoleStore";
import type {
  WorkspaceEnvDiffResponse,
  WorkspaceRecord,
  WorkspaceSyncMode
} from "../types/loom";
import {
  ActionButton,
  InfoTooltip,
  ModalDialog,
  SegmentedControl,
  StatusDot
} from "./StatusPrimitives";

function envStatusMeta(
  status: string,
  locale: ResolvedLocale
): { label: string; tone: "success" | "warn" | "neutral" } {
  if (status === "matched") {
    return { label: locale === "en" ? "Matched" : "一致", tone: "success" };
  }
  if (status === "drifted") {
    return { label: locale === "en" ? "Drifted" : "有差异", tone: "warn" };
  }
  if (status === "missing") {
    return { label: locale === "en" ? "Missing" : "未安装", tone: "warn" };
  }
  return { label: locale === "en" ? "Optional" : "可选", tone: "neutral" };
}

export function ProjectsDisclosureSection({
  localDeviceId,
  canPickDir,
  forceExpand,
  onConsumedForceExpand,
  focusWorkspaceId,
  onConsumedFocusWorkspace
}: {
  localDeviceId: string;
  canPickDir: boolean;
  forceExpand: boolean;
  onConsumedForceExpand: () => void;
  focusWorkspaceId?: string | null;
  onConsumedFocusWorkspace?: () => void;
}) {
  const { locale, t } = useI18n();
  const pushToast = useConsoleStore((s) => s.pushToast);
  const { data: workspacesData } = useWorkspacesQuery();
  const updateMappingMutation = useUpdateWorkspaceMappingMutation();
  const updateSyncModeMutation = useUpdateWorkspaceSyncModeMutation();
  const envDiffMutation = useWorkspaceEnvDiffMutation();
  const prepareEnvMutation = usePrepareWorkspaceEnvMutation();

  const [disclosureOpen, setDisclosureOpen] = useState(false);
  const [highlightedWsId, setHighlightedWsId] = useState<string | null>(null);
  const [expandedWorkspaces, setExpandedWorkspaces] = useState<Record<string, boolean>>({});
  const [mappingDrafts, setMappingDrafts] = useState<Record<string, string>>({});
  const [savingMappingKey, setSavingMappingKey] = useState<string | null>(null);
  const [envModalWorkspace, setEnvModalWorkspace] = useState<WorkspaceRecord | null>(null);
  const [envDiffData, setEnvDiffData] = useState<WorkspaceEnvDiffResponse | null>(null);
  const [envLogs, setEnvLogs] = useState<Record<string, string[]>>({});
  const sectionRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (forceExpand) {
      setDisclosureOpen(true);
      onConsumedForceExpand();
      setTimeout(() => {
        sectionRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
      }, 60);
    }
  }, [forceExpand, onConsumedForceExpand]);

  useEffect(() => {
    if (!focusWorkspaceId) {
      return;
    }
    setDisclosureOpen(true);
    setHighlightedWsId(focusWorkspaceId);
    onConsumedFocusWorkspace?.();
  }, [focusWorkspaceId, onConsumedFocusWorkspace]);

  useEffect(() => {
    if (!highlightedWsId) {
      return;
    }
    const scrollTimer = setTimeout(() => {
      sectionRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
    }, 60);
    const clearTimer = setTimeout(() => {
      setHighlightedWsId(null);
    }, 3000);
    return () => {
      clearTimeout(scrollTimer);
      clearTimeout(clearTimer);
    };
  }, [highlightedWsId]);

  const workspaces = workspacesData?.workspaces ?? [];
  const unmappedWorkspaces = workspaces.filter((ws) => ws.missingLocalMapping);
  const mappedWorkspaces = workspaces.filter((ws) => !ws.missingLocalMapping);
  const globalAssets = workspacesData?.globalAssets ?? [];
  const activeEnvWorkspace =
    workspaces.find((w) => w.id === envModalWorkspace?.id) ?? envModalWorkspace;

  const handleSaveMapping = async (workspaceId: string, deviceId: string, physicalRoot: string) => {
    const rowKey = `${workspaceId}:${deviceId}`;
    setSavingMappingKey(rowKey);
    try {
      await updateMappingMutation.mutateAsync({
        workspaceId,
        deviceId,
        physicalRoot: physicalRoot.trim()
      });
      setMappingDrafts((prev) => {
        const next = { ...prev };
        delete next[rowKey];
        return next;
      });
      pushToast({
        tone: "success",
        title: locale === "en" ? "Workspace path updated" : "已更新项目路径"
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    } finally {
      setSavingMappingKey((curr) => (curr === rowKey ? null : curr));
    }
  };

  const handleChangeSyncMode = async (workspaceId: string, syncMode: WorkspaceSyncMode) => {
    try {
      await updateSyncModeMutation.mutateAsync({ workspaceId, syncMode });
      const labels: Record<WorkspaceSyncMode, string> = {
        history_only: t("sources.modeHistoryOnly"),
        diff_aware: t("sources.modeDiffAware"),
        local_prepare: t("sources.modeLocalPrepare")
      };
      pushToast({
        tone: "success",
        title:
          locale === "en"
            ? `${workspaceId}: ${labels[syncMode]}`
            : `${workspaceId} 已设为「${labels[syncMode]}」`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Update failed" : "切换失败",
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const handleOpenEnvModal = async (ws: WorkspaceRecord) => {
    setEnvModalWorkspace(ws);
    setEnvDiffData(null);
    try {
      const res = await envDiffMutation.mutateAsync(ws.id);
      setEnvDiffData(res);
    } catch (err) {
      pushToast({
        tone: "warn",
        title: locale === "en" ? "Failed to load environment diff" : "无法读取环境差异",
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : locale === "en"
              ? "Configure a local workspace path first"
              : "请先配置本机路径"
      });
    }
  };

  const handlePrepareEnv = async (workspaceId: string, envId: string, toolchain: string) => {
    try {
      const res = await prepareEnvMutation.mutateAsync({ workspaceId, envId });
      setEnvLogs((prev) => ({ ...prev, [`${workspaceId}:${envId}`]: res.logs }));
      pushToast({
        tone: "success",
        title: locale === "en" ? `${toolchain} ready` : `${toolchain} 准备完成`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Prepare failed" : "环境预览失败",
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  return (
    <div ref={sectionRef}>
      <section className="overflow-hidden rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
        <button
          type="button"
          aria-expanded={disclosureOpen}
          onClick={() => setDisclosureOpen((prev) => !prev)}
          className="flex min-h-[44px] w-full cursor-pointer items-center justify-between gap-3 px-4 py-3 text-left transition-colors hover:bg-[var(--loom-surface-hover)] sm:px-5"
        >
          <div className="flex min-w-0 items-center gap-2.5">
            {disclosureOpen ? (
              <ChevronDown className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
            ) : (
              <ChevronRight className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
            )}
            <span className="truncate text-[13.5px] font-medium text-[var(--loom-text-secondary)]">
              {t("sources.projectsDisclosureTitle")}
            </span>
          </div>
          <span className="shrink-0 rounded-full bg-[var(--loom-surface-subtle)] px-2 py-0.5 text-xs font-medium text-[var(--loom-text-muted)]">
            {workspaces.length + globalAssets.length}
          </span>
        </button>

        {disclosureOpen && (
          <div className="space-y-4 border-t border-[var(--loom-border)] p-4 sm:p-5">
            {unmappedWorkspaces.length > 0 && (
              <div className="overflow-hidden rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/35">
                <div className="flex items-center gap-2 border-b border-[var(--loom-border)] px-4 py-2.5">
                  <StatusDot tone="warn" />
                  <h3 className="min-w-0 truncate text-xs font-semibold text-[var(--loom-text-secondary)]">
                    {t("sources.unmappedTitle", { count: unmappedWorkspaces.length })}
                  </h3>
                  <InfoTooltip text={t("sources.unmappedTip")} />
                </div>

                <div className="divide-y divide-[var(--loom-border)]">
                  {unmappedWorkspaces.map((ws) => {
                    const rowKey = `${ws.id}:${localDeviceId}`;
                    const draftPath = mappingDrafts[rowKey] ?? "";
                    const isSaving = savingMappingKey === rowKey;
                    const isHighlighted = highlightedWsId === ws.id;
                    const originDevices =
                      ws.originDevices && ws.originDevices.length > 0
                        ? ws.originDevices
                        : ws.mappings.map((m) => m.deviceName);
                    return (
                      <div
                        key={ws.id}
                        className={`space-y-2.5 px-4 py-3.5 transition-colors ${
                          isHighlighted ? "bg-[var(--loom-accent-soft)]/50" : ""
                        }`}
                      >
                        <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
                          <span className="truncate text-[13.5px] font-semibold text-[var(--loom-text)]">
                            {ws.name}
                          </span>
                          {ws.repoFingerprint && (
                            <span
                              title={ws.repoFingerprint}
                              className="max-w-[180px] truncate rounded-md bg-[var(--loom-surface)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--loom-text-muted)]"
                            >
                              {ws.repoFingerprint}
                            </span>
                          )}
                          {originDevices.length > 0 && (
                            <span className="text-xs text-[var(--loom-text-muted)]">
                              {t("sources.unmappedFrom", { devices: originDevices.join(", ") })}
                            </span>
                          )}
                        </div>

                        <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
                          <input
                            type="text"
                            value={draftPath}
                            placeholder={t("common.chooseFolder")}
                            onChange={(e) =>
                              setMappingDrafts((prev) => ({ ...prev, [rowKey]: e.target.value }))
                            }
                            onKeyDown={(e) => {
                              if (e.key === "Enter" && draftPath.trim() && !isSaving) {
                                void handleSaveMapping(ws.id, localDeviceId, draftPath);
                              }
                            }}
                            className="h-11 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-8.5 sm:px-2.5"
                          />
                          <div className="flex shrink-0 items-center gap-1.5">
                            {canPickDir && (
                              <ActionButton
                                size="sm"
                                variant="secondary"
                                className="min-h-[44px] sm:min-h-[34px]"
                                onClick={async () => {
                                  const dir = await pickNativeDirectory(t("common.chooseFolder"));
                                  if (dir) {
                                    setMappingDrafts((prev) => ({ ...prev, [rowKey]: dir }));
                                  }
                                }}
                              >
                                <FolderOpen className="h-3.5 w-3.5" />
                                <span>{t("common.pickDir")}</span>
                              </ActionButton>
                            )}
                            <ActionButton
                              size="sm"
                              variant="primary"
                              disabled={!draftPath.trim() || isSaving}
                              className="min-h-[44px] sm:min-h-[34px]"
                              onClick={() => void handleSaveMapping(ws.id, localDeviceId, draftPath)}
                            >
                              <span>{isSaving ? t("common.saving") : t("sources.bindLocalDir")}</span>
                            </ActionButton>
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}

            {mappedWorkspaces.length === 0 && unmappedWorkspaces.length === 0 ? (
              <p className="py-3 text-center text-xs text-[var(--loom-text-muted)]">
                {t("sources.noProjects")}
              </p>
            ) : (
              mappedWorkspaces.length > 0 && (
                <div className="space-y-3">
                  {mappedWorkspaces.map((ws) => {
                    const currentMode: WorkspaceSyncMode = ws.syncMode ?? "history_only";
                    const isExpanded = Boolean(expandedWorkspaces[ws.id]);
                    return (
                      <div
                        key={ws.id}
                        className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]"
                      >
                        <div className="flex flex-col gap-3 px-4 py-3 lg:flex-row lg:items-center lg:justify-between">
                          <div className="flex min-w-0 flex-wrap items-center gap-2">
                            <span className="truncate text-[14px] font-semibold text-[var(--loom-text)]">
                              {ws.name}
                            </span>
                            <span className="shrink-0 font-mono text-xs text-[var(--loom-text-muted)]">
                              {ws.defaultBranch}
                            </span>
                            {ws.repoFingerprint && (
                              <span
                                title={ws.repoFingerprint}
                                className="max-w-[160px] truncate rounded-md bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--loom-text-muted)]"
                              >
                                {ws.repoFingerprint}
                              </span>
                            )}
                          </div>

                          <div className="flex flex-wrap items-center gap-2">
                            <div className="max-w-full overflow-x-auto">
                              <SegmentedControl
                                size="sm"
                                value={currentMode}
                                onChange={(mode) => void handleChangeSyncMode(ws.id, mode)}
                                options={[
                                  { value: "history_only", label: t("sources.modeHistoryOnly") },
                                  { value: "diff_aware", label: t("sources.modeDiffAware") },
                                  { value: "local_prepare", label: t("sources.modeLocalPrepare") }
                                ]}
                              />
                            </div>
                            <InfoTooltip text={t("sources.syncModeTip")} />
                            <ActionButton
                              size="sm"
                              variant="ghost"
                              onClick={() =>
                                setExpandedWorkspaces((prev) => ({
                                  ...prev,
                                  [ws.id]: !prev[ws.id]
                                }))
                              }
                            >
                              <span>
                                {isExpanded
                                  ? t("sources.collapseProject")
                                  : t("sources.customizeProject")}
                              </span>
                              {isExpanded ? (
                                <ChevronUp className="h-3.5 w-3.5" />
                              ) : (
                                <ChevronDown className="h-3.5 w-3.5" />
                              )}
                            </ActionButton>
                          </div>
                        </div>

                        {isExpanded && (
                          <div className="border-t border-[var(--loom-border)]">
                            <div className="divide-y divide-[var(--loom-border)]">
                              {ws.mappings.map((mapping) => {
                                const rowKey = `${ws.id}:${mapping.deviceId}`;
                                const draftValue = mappingDrafts[rowKey] ?? mapping.physicalRoot;
                                const isDirty = draftValue !== mapping.physicalRoot;
                                const isSaving = savingMappingKey === rowKey;
                                return (
                                  <div
                                    key={rowKey}
                                    className="flex flex-col gap-2.5 px-4 py-3 text-[13px] md:flex-row md:items-center md:justify-between"
                                  >
                                    <div className="flex w-full shrink-0 items-center gap-2 md:w-44">
                                      <StatusDot tone={mapping.verified ? "success" : "warn"} />
                                      <span className="truncate font-medium text-[var(--loom-text)]">
                                        {mapping.deviceName}
                                      </span>
                                      <span className="shrink-0 text-xs text-[var(--loom-text-muted)]">
                                        {platformLabel(mapping.platform, t)}
                                      </span>
                                    </div>
                                    <div className="flex min-w-0 flex-1 flex-col gap-2 sm:flex-row sm:items-center">
                                      <input
                                        type="text"
                                        value={draftValue}
                                        onChange={(e) =>
                                          setMappingDrafts((prev) => ({
                                            ...prev,
                                            [rowKey]: e.target.value
                                          }))
                                        }
                                        onKeyDown={(e) => {
                                          if (
                                            e.key === "Enter" &&
                                            isDirty &&
                                            draftValue.trim() &&
                                            !isSaving
                                          ) {
                                            void handleSaveMapping(ws.id, mapping.deviceId, draftValue);
                                          }
                                        }}
                                        className="h-8 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                                      />
                                      <div className="flex shrink-0 items-center gap-1.5">
                                        {canPickDir && (
                                          <ActionButton
                                            size="sm"
                                            variant="secondary"
                                            onClick={async () => {
                                              const dir = await pickNativeDirectory(
                                                t("common.chooseFolder")
                                              );
                                              if (dir) {
                                                setMappingDrafts((prev) => ({ ...prev, [rowKey]: dir }));
                                              }
                                            }}
                                          >
                                            <FolderOpen className="h-3.5 w-3.5" />
                                            <span>{t("common.pickDir")}</span>
                                          </ActionButton>
                                        )}
                                        <ActionButton
                                          size="sm"
                                          variant={isDirty ? "primary" : "secondary"}
                                          disabled={!isDirty || !draftValue.trim() || isSaving}
                                          onClick={() =>
                                            void handleSaveMapping(ws.id, mapping.deviceId, draftValue)
                                          }
                                        >
                                          <span>{isSaving ? t("common.saving") : t("common.save")}</span>
                                        </ActionButton>
                                      </div>
                                    </div>
                                  </div>
                                );
                              })}
                            </div>

                            {currentMode !== "history_only" && (
                              <div className="space-y-3 rounded-b-xl border-t border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/40 px-4 py-3.5">
                                <div className="flex flex-wrap items-center justify-between gap-2.5">
                                  <div className="flex flex-wrap items-center gap-3">
                                    <span className="text-xs font-medium text-[var(--loom-text-muted)]">
                                      {locale === "en" ? "Environment" : "运行环境"}
                                    </span>
                                    {currentMode === "diff_aware" && ws.environments.length > 0 && (
                                      <div className="flex flex-wrap items-center gap-2.5">
                                        {ws.environments.map((env) => {
                                          const meta = envStatusMeta(env.localStatus, locale);
                                          return (
                                            <StatusDot
                                              key={env.id}
                                              tone={meta.tone}
                                              label={`${env.toolchain} · ${meta.label}`}
                                              className="text-xs"
                                            />
                                          );
                                        })}
                                      </div>
                                    )}
                                  </div>
                                  <ActionButton
                                    size="sm"
                                    variant="secondary"
                                    disabled={envDiffMutation.isPending}
                                    onClick={() => void handleOpenEnvModal(ws)}
                                  >
                                    <span>{t("sources.envDiff")}</span>
                                  </ActionButton>
                                </div>

                                {currentMode === "local_prepare" && ws.environments.length > 0 && (
                                  <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                                    {ws.environments.map((env) => {
                                      const meta = envStatusMeta(env.localStatus, locale);
                                      const logs = envLogs[`${ws.id}:${env.id}`];
                                      return (
                                        <div key={env.id} className="space-y-2.5 px-4 py-3">
                                          <div className="flex flex-wrap items-center justify-between gap-3">
                                            <div className="min-w-0">
                                              <div className="flex items-center gap-2">
                                                <StatusDot tone={meta.tone} />
                                                <span className="text-[13px] font-medium text-[var(--loom-text)]">
                                                  {env.toolchain}
                                                </span>
                                                <span className="text-xs text-[var(--loom-text-muted)]">
                                                  {meta.label}
                                                </span>
                                              </div>
                                              <div className="mt-0.5 truncate pl-4 font-mono text-xs text-[var(--loom-text-muted)]">
                                                {env.commandPreview}
                                              </div>
                                            </div>
                                            <ActionButton
                                              size="sm"
                                              variant={
                                                env.localStatus === "matched" ? "secondary" : "primary"
                                              }
                                              disabled={prepareEnvMutation.isPending}
                                              onClick={() =>
                                                void handlePrepareEnv(ws.id, env.id, env.toolchain)
                                              }
                                            >
                                              {env.localStatus === "matched" ? (
                                                <>
                                                  <Check className="h-3.5 w-3.5" />
                                                  <span>{locale === "en" ? "Re-check" : "重新检查"}</span>
                                                </>
                                              ) : (
                                                <>
                                                  <Play className="h-3.5 w-3.5" />
                                                  <span>{t("sources.envPrepare")}</span>
                                                </>
                                              )}
                                            </ActionButton>
                                          </div>
                                          {logs && logs.length > 0 && (
                                            <div className="rounded-lg bg-[var(--loom-surface-subtle)] p-2.5 font-mono text-xs text-[var(--loom-text-secondary)]">
                                              {logs.map((line, i) => (
                                                <div key={i}>{line}</div>
                                              ))}
                                            </div>
                                          )}
                                        </div>
                                      );
                                    })}
                                  </div>
                                )}
                              </div>
                            )}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              )
            )}

            <div className="space-y-2.5 border-t border-[var(--loom-border)] pt-4">
              <div className="flex items-center justify-between text-xs font-medium text-[var(--loom-text-muted)]">
                <span>{t("sources.skillsSectionTitle")}</span>
                <span>{globalAssets.length}</span>
              </div>
              {globalAssets.length === 0 ? (
                <p className="py-3 text-center text-xs text-[var(--loom-text-muted)]">
                  {t("sources.noSkills")}
                </p>
              ) : (
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
                  {globalAssets.map((pack) => (
                    <div
                      key={pack.id}
                      className="flex flex-col justify-between gap-2.5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/35 p-3.5"
                    >
                      <div>
                        <div className="flex items-center justify-between gap-2 text-xs text-[var(--loom-text-muted)]">
                          <span>{pack.category}</span>
                          <StatusDot
                            tone={pack.status === "synced" ? "success" : "warn"}
                            label={
                              pack.status === "synced"
                                ? pack.version
                                : locale === "en"
                                  ? "Pending"
                                  : "待同步"
                            }
                          />
                        </div>
                        <div className="mt-1.5 truncate font-mono text-[13px] font-medium text-[var(--loom-text)]">
                          {pack.name}
                        </div>
                      </div>
                      <div className="text-xs text-[var(--loom-text-muted)]">
                        {locale === "en"
                          ? `${pack.itemCount} item(s) · ${localizeSyncScope(pack.syncScope, locale)}`
                          : `${pack.itemCount} 项 · ${localizeSyncScope(pack.syncScope, locale)}`}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}
      </section>

      <ModalDialog
        open={Boolean(activeEnvWorkspace)}
        title={
          activeEnvWorkspace
            ? `${t("sources.envDiff")} · ${activeEnvWorkspace.name}`
            : t("sources.envDiff")
        }
        onClose={() => {
          setEnvModalWorkspace(null);
          setEnvDiffData(null);
        }}
        maxWidthClass="max-w-2xl"
      >
        {activeEnvWorkspace && (
          <div className="space-y-5 text-[13px]">
            {envDiffData && envDiffData.localFingerprint.lockfiles.length > 0 && (
              <div className="space-y-2">
                <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {locale === "en"
                    ? `Local Lockfiles (${envDiffData.localFingerprint.os}/${envDiffData.localFingerprint.arch})`
                    : `本机依赖清单 (${envDiffData.localFingerprint.os}/${envDiffData.localFingerprint.arch})`}
                </div>
                <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                  {envDiffData.localFingerprint.lockfiles.map((lf) => (
                    <div
                      key={`${lf.ecosystem}-${lf.relativePath}`}
                      className="flex items-center justify-between gap-3 px-3.5 py-2.5 text-xs"
                    >
                      <span className="truncate font-mono text-[var(--loom-text)]">
                        {lf.relativePath}
                      </span>
                      <span className="shrink-0 text-[var(--loom-text-muted)]">
                        {lf.ecosystem} · {formatBytes(lf.bytes)}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            )}

            <div className="space-y-2">
              <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                {locale === "en" ? "Toolchains" : "工具链状态"}
              </div>
              <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                {activeEnvWorkspace.environments.map((env) => {
                  const meta = envStatusMeta(env.localStatus, locale);
                  const logs = envLogs[`${activeEnvWorkspace.id}:${env.id}`];
                  return (
                    <div key={env.id} className="space-y-2.5 px-4 py-3.5">
                      <div className="flex flex-wrap items-center justify-between gap-3">
                        <div className="min-w-0">
                          <div className="flex items-center gap-2.5">
                            <StatusDot tone={meta.tone} />
                            <span className="font-medium text-[var(--loom-text)]">
                              {env.toolchain}
                            </span>
                            <span className="text-xs text-[var(--loom-text-muted)]">
                              {meta.label}
                            </span>
                          </div>
                          <div className="mt-1 truncate pl-4 font-mono text-xs text-[var(--loom-text-muted)]">
                            {env.commandPreview}
                          </div>
                        </div>
                        <ActionButton
                          size="sm"
                          variant={env.localStatus === "matched" ? "secondary" : "primary"}
                          disabled={prepareEnvMutation.isPending}
                          onClick={() =>
                            void handlePrepareEnv(activeEnvWorkspace.id, env.id, env.toolchain)
                          }
                        >
                          {env.localStatus === "matched" ? (
                            <>
                              <Check className="h-3.5 w-3.5" />
                              <span>{locale === "en" ? "Re-check" : "重新检查"}</span>
                            </>
                          ) : (
                            <>
                              <Play className="h-3.5 w-3.5" />
                              <span>{t("sources.envPrepare")}</span>
                            </>
                          )}
                        </ActionButton>
                      </div>
                      {logs && logs.length > 0 && (
                        <div className="rounded-lg bg-[var(--loom-surface-subtle)] p-3 font-mono text-xs text-[var(--loom-text-secondary)]">
                          {logs.map((line, i) => (
                            <div key={i}>{line}</div>
                          ))}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>
          </div>
        )}
      </ModalDialog>
    </div>
  );
}
