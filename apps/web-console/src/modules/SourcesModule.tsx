import {
  ArrowLeft,
  Bot,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  FileCode2,
  FileUp,
  FolderOpen,
  FolderSearch,
  Play,
  Plus,
  Save,
  Trash2
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import {
  ActionButton,
  CopyActionButton,
  EmptyState,
  InfoTooltip,
  ModalDialog,
  SegmentedControl,
  StatusDot
} from "../components/StatusPrimitives";
import { YamlCodeEditor } from "../components/YamlCodeEditor";
import {
  useAdaptersQuery,
  useDeleteAdapterMutation,
  useDryRunAdapterMutation,
  useInspectAdapterMutation,
  usePeerAdapterTemplatesQuery,
  usePrepareWorkspaceEnvMutation,
  useSaveAdapterMutation,
  useSyncNowMutation,
  useUpdateWorkspaceMappingMutation,
  useUpdateWorkspaceSyncModeMutation,
  useValidateAdapterMutation,
  useWorkspaceEnvDiffMutation,
  useWorkspacesQuery
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { formatBytes, formatRelativeIso } from "../lib/format";
import { localizeDaemonMessage, localizeSyncScope, useI18n, type MessageKey, type ResolvedLocale } from "../lib/i18n";
import { getAgentSetupPrompt } from "../lib/prompts";
import { canPickNativeDirectory, pickNativeDirectory } from "../lib/nativeDialog";
import { DEFAULT_MANUAL_ADAPTER_YAML, SAMPLE_EXTERNAL_RECIPE_YAML } from "../lib/prompts";
import {
  extractFormFromYaml,
  patchYamlWithForm,
  type AdapterFormModel
} from "../lib/yamlBridge";
import { useConsoleStore, type SourcesTab } from "../store/consoleStore";
import type {
  DryRunResponse,
  InspectFinding,
  InspectResponse,
  ValidateAdapterResponse,
  WorkspaceEnvDiffResponse,
  WorkspaceRecord,
  WorkspaceSyncMode
} from "../types/loom";

type AgentAddMode = "auto" | "ai" | "yaml";
type EditorView = "form" | "yaml";

function findingKindLabel(kind: InspectFinding["kind"], locale: ResolvedLocale): string {
  switch (kind) {
    case "textLog":
      return locale === "en" ? "Session Logs" : "会话日志";
    case "sqliteSlice":
      return locale === "en" ? "SQLite Database" : "数据库记录";
    case "workspaceAssets":
      return locale === "en" ? "Workspace Files" : "项目文件";
    default:
      return locale === "en" ? "Other Data" : "其他数据";
  }
}

function platformText(platform: string, t: (key: MessageKey) => string): string {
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
      return "Termux";
    case "ios":
      return t("platform.ios");
    case "unknown":
      return t("platform.unknown");
    default:
      return platform;
  }
}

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

function formatRelativeTime(iso: string, locale: ResolvedLocale): string {
  return formatRelativeIso(iso, locale);
}

export function SourcesModule() {
  const { locale, t } = useI18n();
  const runtime = useMemo(() => detectClientRuntime(), []);
  const canPickDir = runtime.supportsNativeFolderPicker && canPickNativeDirectory();
  const pushToast = useConsoleStore((s) => s.pushToast);
  const initialTab = useConsoleStore((s) => s.sourcesInitialTab);

  const [activeTab, setActiveTab] = useState<SourcesTab>(initialTab);
  const [addingAgent, setAddingAgent] = useState(false);
  const [addMode, setAddMode] = useState<AgentAddMode>("auto");
  const [editorView, setEditorView] = useState<EditorView>("form");

  const [inspectPath, setInspectPath] = useState("");
  const [inspectResult, setInspectResult] = useState<InspectResponse | null>(null);
  const [selectedFindings, setSelectedFindings] = useState<string[]>([]);

  const [editorYaml, setEditorYaml] = useState(DEFAULT_MANUAL_ADAPTER_YAML);
  const [editorAgentDataDir, setEditorAgentDataDir] = useState("");
  const [formState, setFormState] = useState<AdapterFormModel>(
    () => extractFormFromYaml(DEFAULT_MANUAL_ADAPTER_YAML).model
  );
  const [yamlParseWarning, setYamlParseWarning] = useState<string | null>(null);
  const [validateRes, setValidateRes] = useState<ValidateAdapterResponse | null>(null);
  const [editorDryRun, setEditorDryRun] = useState<DryRunResponse | null>(null);

  const [expandedWorkspaces, setExpandedWorkspaces] = useState<Record<string, boolean>>({});
  const [mappingDrafts, setMappingDrafts] = useState<Record<string, string>>({});
  const [savingMappingKey, setSavingMappingKey] = useState<string | null>(null);
  const [skillsExpanded, setSkillsExpanded] = useState(false);

  const [envModalWorkspace, setEnvModalWorkspace] = useState<WorkspaceRecord | null>(null);
  const [envDiffData, setEnvDiffData] = useState<WorkspaceEnvDiffResponse | null>(null);
  const [envLogs, setEnvLogs] = useState<Record<string, string[]>>({});

  useEffect(() => {
    setActiveTab(initialTab);
  }, [initialTab]);

  const { data: adaptersData } = useAdaptersQuery();
  const { data: sharedTemplatesData } = usePeerAdapterTemplatesQuery();
  const { data: workspacesData } = useWorkspacesQuery();

  const inspectMutation = useInspectAdapterMutation();
  const validateMutation = useValidateAdapterMutation();
  const dryRunMutation = useDryRunAdapterMutation();
  const saveAdapterMutation = useSaveAdapterMutation();
  const syncNowMutation = useSyncNowMutation();
  const deleteAdapterMutation = useDeleteAdapterMutation();

  const updateMappingMutation = useUpdateWorkspaceMappingMutation();
  const updateSyncModeMutation = useUpdateWorkspaceSyncModeMutation();
  const envDiffMutation = useWorkspaceEnvDiffMutation();
  const prepareEnvMutation = usePrepareWorkspaceEnvMutation();

  const adapters = adaptersData?.adapters ?? [];
  const sharedTemplates = (sharedTemplatesData?.templates ?? []).filter(
    (tpl) => !adapters.some((local) => local.id === tpl.id)
  );
  const workspaces = workspacesData?.workspaces ?? [];
  const globalAssets = workspacesData?.globalAssets ?? [];

  const aiCollabPrompt = getAgentSetupPrompt(locale);

  const handleYamlEdit = (nextYaml: string) => {
    setEditorYaml(nextYaml);
    setValidateRes(null);
    setEditorDryRun(null);
    const extracted = extractFormFromYaml(nextYaml, locale);
    setYamlParseWarning(extracted.parseError);
    if (!extracted.parseError) {
      setFormState(extracted.model);
    }
  };

  const handleFormPatch = (patch: Partial<AdapterFormModel>) => {
    const nextForm = { ...formState, ...patch };
    setFormState(nextForm);
    setEditorYaml(patchYamlWithForm(editorYaml, nextForm));
    setYamlParseWarning(null);
    setValidateRes(null);
    setEditorDryRun(null);
  };

  const handleStartAddAgent = () => {
    setAddMode("auto");
    setValidateRes(null);
    setEditorDryRun(null);
    setAddingAgent(true);
  };

  const handleRunInspect = async () => {
    const trimmed = inspectPath.trim();
    if (!trimmed) {
      pushToast({
        tone: "warn",
        title: locale === "en" ? "Select or enter a folder first" : "请先选择或输入目录路径"
      });
      return;
    }
    try {
      const res = await inspectMutation.mutateAsync(trimmed);
      setInspectResult(res);
      setSelectedFindings((res.findings ?? []).map((f) => f.findingId));
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Scan failed" : "扫描失败",
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : locale === "en"
              ? "Verify the directory path is valid"
              : "请确认目录路径有效"
      });
    }
  };

  const handleWizardSave = async () => {
    if (!inspectResult) {
      return;
    }
    try {
      const saved = await saveAdapterMutation.mutateAsync({
        configYaml: inspectResult.suggestedYaml,
        agentDataDir: inspectPath.trim() || undefined
      });
      setAddingAgent(false);
      setInspectResult(null);
      void syncNowMutation.mutateAsync().catch(() => {});
      pushToast({
        tone: "success",
        title: t("sessions.savedAndSyncing", { id: saved.adapterId })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail:
          err instanceof Error
            ? err.message
            : locale === "en"
              ? "Validation failed"
              : "配置校验未通过"
      });
    }
  };

  const handleValidateEditor = async () => {
    try {
      const res = await validateMutation.mutateAsync({
        configYaml: editorYaml,
        baseRevision: null
      });
      setValidateRes(res);
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Validation failed" : "校验失败",
        detail: err instanceof Error ? err.message : t("common.retry")
      });
    }
  };

  const handleDryRunEditor = async () => {
    try {
      const res = await dryRunMutation.mutateAsync({
        configYaml: editorYaml,
        baseRevision: null
      });
      setEditorDryRun(res);
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Dry run failed" : "预演失败",
        detail: err instanceof Error ? err.message : t("common.retry")
      });
    }
  };

  const handleSaveEditor = async () => {
    try {
      const saved = await saveAdapterMutation.mutateAsync({
        configYaml: editorYaml,
        agentDataDir: editorAgentDataDir.trim() || undefined
      });
      setValidateRes(null);
      setEditorDryRun(null);
      setAddingAgent(false);
      void syncNowMutation.mutateAsync().catch(() => {});
      pushToast({
        tone: "success",
        title: t("sessions.savedAndSyncing", { id: saved.adapterId })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail:
          err instanceof Error
            ? err.message
            : locale === "en"
              ? "Fix configuration errors first"
              : "请修复配置错误"
      });
    }
  };

  const handleDeleteAdapter = async (id: string) => {
    try {
      await deleteAdapterMutation.mutateAsync(id);
      pushToast({
        tone: "info",
        title: t("sources.deletedToast", { id })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Delete failed" : "移除失败",
        detail: err instanceof Error ? err.message : t("common.retry")
      });
    }
  };

  const toggleWorkspaceExpanded = (workspaceId: string) => {
    setExpandedWorkspaces((prev) => ({
      ...prev,
      [workspaceId]: !prev[workspaceId]
    }));
  };

  const handleSaveMapping = async (
    workspaceId: string,
    deviceId: string,
    physicalRoot: string
  ) => {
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
        detail: err instanceof Error ? err.message : t("common.retry")
      });
    } finally {
      setSavingMappingKey((current) => (current === rowKey ? null : current));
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
        detail: err instanceof Error ? err.message : t("common.retry")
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
            ? err.message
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
        detail: err instanceof Error ? err.message : t("common.retry")
      });
    }
  };

  const activeEnvWorkspace =
    workspaces.find((w) => w.id === envModalWorkspace?.id) ?? envModalWorkspace;

  const modeChoices: Array<{
    id: AgentAddMode;
    title: string;
    description: string;
    badge?: string;
    icon: typeof FolderSearch;
  }> = [
    {
      id: "auto",
      title: t("sources.modeAuto"),
      description: t("sources.modeAutoDesc"),
      badge: t("sources.recommendedBadge"),
      icon: FolderSearch
    },
    {
      id: "ai",
      title: t("sources.modeAi"),
      description: t("sources.modeAiDesc"),
      icon: Bot
    },
    {
      id: "yaml",
      title: t("sources.modeYaml"),
      description: t("sources.modeYamlDesc"),
      icon: FileCode2
    }
  ];

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-4 py-2.5 sm:px-5 lg:px-6">
        <div className="flex flex-wrap items-center gap-3 sm:gap-4">
          <h1 className="text-[18px] font-semibold tracking-tight text-[var(--loom-text)]">
            {t("sources.title")}
          </h1>
          <SegmentedControl
            size="sm"
            value={activeTab}
            onChange={(next) => {
              setActiveTab(next);
              if (next !== "agents") {
                setAddingAgent(false);
              }
            }}
            options={[
              { value: "agents", label: t("sources.tabAgents") },
              { value: "projects", label: t("sources.tabProjects") }
            ]}
          />
        </div>

        {activeTab === "agents" && !addingAgent && (
          <ActionButton variant="primary" size="sm" onClick={handleStartAddAgent}>
            <Plus className="h-3.5 w-3.5" />
            <span>{t("sources.addAgent")}</span>
          </ActionButton>
        )}

        {activeTab === "agents" && addingAgent && (
          <ActionButton variant="ghost" size="sm" onClick={() => setAddingAgent(false)}>
            <ArrowLeft className="h-3.5 w-3.5" />
            <span>{t("sources.backToList")}</span>
          </ActionButton>
        )}
      </div>

      <div className="loom-scrollbar flex-1 overflow-y-auto">
        {activeTab === "agents" && !addingAgent && (
          <div className="mx-auto w-full max-w-4xl space-y-6 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
            {adapters.length === 0 ? (
              <EmptyState
                message={t("sources.emptyAgents")}
                action={
                  <ActionButton variant="primary" onClick={handleStartAddAgent}>
                    <Plus className="h-3.5 w-3.5" />
                    <span>{t("sources.addAgent")}</span>
                  </ActionButton>
                }
              />
            ) : (
              <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                {adapters.map((item) => (
                  <div
                    key={item.id}
                    className="flex flex-wrap items-center justify-between gap-4 px-4 py-3.5 sm:px-5 sm:py-4"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-2.5">
                        <StatusDot tone={item.state === "active" ? "success" : "warn"} />
                        <span className="truncate text-[14px] font-medium text-[var(--loom-text)]">
                          {item.displayName}
                        </span>
                      </div>
                      <div className="mt-1 pl-4 text-xs text-[var(--loom-text-muted)]">
                        {t("sources.sourceCountMeta", {
                          count: item.sourceCount,
                          time: formatRelativeTime(item.updatedAt, locale)
                        })}
                      </div>
                    </div>

                    <div className="flex items-center gap-1">
                      <ActionButton
                        size="sm"
                        variant="ghost"
                        onClick={() => {
                          handleYamlEdit(item.configYaml);
                          setEditorAgentDataDir("");
                          setAddMode("yaml");
                          setEditorView("yaml");
                          setAddingAgent(true);
                        }}
                      >
                        <span>{t("common.edit")}</span>
                      </ActionButton>
                      <ActionButton
                        size="sm"
                        variant="ghost"
                        aria-label={`${t("common.delete")} ${item.id}`}
                        disabled={deleteAdapterMutation.isPending}
                        onClick={() => void handleDeleteAdapter(item.id)}
                      >
                        <Trash2 className="h-3.5 w-3.5 text-[var(--loom-text-muted)] hover:text-[var(--loom-danger)]" />
                      </ActionButton>
                    </div>
                  </div>
                ))}
              </div>
            )}

            {sharedTemplates.length > 0 && (
              <div className="space-y-2.5">
                <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--loom-text-muted)]">
                  <span>{t("sources.sharedTitle", { count: sharedTemplates.length })}</span>
                  <InfoTooltip text={t("sources.sharedTip")} />
                </div>
                <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                  {sharedTemplates.map((tpl) => (
                    <div
                      key={`${tpl.fromPeerId}-${tpl.id}`}
                      className="flex flex-wrap items-center justify-between gap-4 px-4 py-3.5 sm:px-5"
                    >
                      <div className="min-w-0">
                        <div className="truncate text-[14px] font-medium text-[var(--loom-text)]">
                          {tpl.id}
                        </div>
                        <div className="mt-0.5 text-xs text-[var(--loom-text-muted)]">
                          {t("sources.sharedMeta", {
                            peer: tpl.fromPeerName,
                            count: tpl.sourceCount
                          })}
                        </div>
                      </div>
                      <ActionButton
                        size="sm"
                        variant="secondary"
                        onClick={() => {
                          handleYamlEdit(tpl.configYaml);
                          setEditorAgentDataDir("");
                          setAddMode("yaml");
                          setEditorView("yaml");
                          setAddingAgent(true);
                          pushToast({
                            tone: "info",
                            title: t("sources.reusedToastTitle", { id: tpl.id }),
                            detail: t("sources.reusedToastDetail")
                          });
                        }}
                      >
                        <span>{t("sources.reuseBtn")}</span>
                      </ActionButton>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        )}

        {activeTab === "agents" && addingAgent && (
          <div className="mx-auto w-full max-w-4xl space-y-6 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              {modeChoices.map((choice) => {
                const Icon = choice.icon;
                const selected = addMode === choice.id;
                return (
                  <button
                    key={choice.id}
                    type="button"
                    aria-pressed={selected}
                    onClick={() => setAddMode(choice.id)}
                    className={`flex cursor-pointer flex-col items-start gap-2 rounded-xl border p-4 text-left transition-all ${
                      selected
                        ? "border-[var(--loom-accent)] bg-[var(--loom-selection)] shadow-2xs"
                        : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:border-[var(--loom-border-strong)] hover:bg-[var(--loom-surface-hover)]"
                    }`}
                  >
                    <div className="flex w-full items-center justify-between gap-2">
                      <span
                        className={`inline-flex h-8 w-8 items-center justify-center rounded-lg ${
                          selected
                            ? "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                            : "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-secondary)]"
                        }`}
                      >
                        <Icon className="h-4 w-4" />
                      </span>
                      {choice.badge && (
                        <span className="rounded-full bg-[var(--loom-accent-soft)] px-2 py-0.5 text-[11px] font-medium text-[var(--loom-accent-text)]">
                          {choice.badge}
                        </span>
                      )}
                    </div>
                    <div className="space-y-1">
                      <div className="text-[14px] font-semibold text-[var(--loom-text)]">
                        {choice.title}
                      </div>
                      <p className="text-xs leading-relaxed text-[var(--loom-text-secondary)]">
                        {choice.description}
                      </p>
                    </div>
                  </button>
                );
              })}
            </div>

            {addMode === "auto" && (
              <div className="space-y-5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
                <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center">
                  <input
                    type="text"
                    value={inspectPath}
                    onChange={(e) => setInspectPath(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && !inspectMutation.isPending) {
                        e.preventDefault();
                        void handleRunInspect();
                      }
                    }}
                    placeholder={t("sources.inspectPlaceholder")}
                    className="h-9 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
                  />
                  <div className="flex flex-wrap items-center gap-2">
                    {canPickDir && (
                      <ActionButton
                        variant="secondary"
                        onClick={async () => {
                          const dir = await pickNativeDirectory(t("common.chooseFolder"));
                          if (dir) {
                            setInspectPath(dir);
                          }
                        }}
                      >
                        <FolderOpen className="h-3.5 w-3.5" />
                        <span>{t("common.choose")}</span>
                      </ActionButton>
                    )}
                    <ActionButton
                      variant="primary"
                      disabled={inspectMutation.isPending}
                      onClick={() => void handleRunInspect()}
                    >
                      <FolderSearch className="h-3.5 w-3.5" />
                      <span>
                        {inspectMutation.isPending ? t("sources.scanning") : t("sources.scan")}
                      </span>
                    </ActionButton>
                  </div>
                </div>

                {inspectResult && (
                  <div className="space-y-4">
                    {(inspectResult.findings ?? []).length === 0 ? (
                      <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/60 px-4 py-4 text-[13px] text-[var(--loom-text-secondary)]">
                        {locale === "en"
                          ? "No recognizable session logs or databases were found in this folder. Try picking a more specific subfolder, or switch to Let AI Configure."
                          : "暂未在该目录发现可识别的会话日志或数据库文件，可尝试选择更具体的子目录，或改用「让 AI 帮配」。"}
                      </div>
                    ) : (
                      <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                        {(inspectResult.findings ?? []).map((finding) => {
                          const checked = selectedFindings.includes(finding.findingId);
                          const selectors = Array.isArray(finding.safeSelectors)
                            ? finding.safeSelectors
                            : [];
                          return (
                            <label
                              key={finding.findingId}
                              className="flex cursor-pointer items-start gap-3 px-4 py-3.5 transition-colors hover:bg-[var(--loom-surface-subtle)]/60"
                            >
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={(e) => {
                                  if (e.target.checked) {
                                    setSelectedFindings([...selectedFindings, finding.findingId]);
                                  } else {
                                    setSelectedFindings(
                                      selectedFindings.filter((id) => id !== finding.findingId)
                                    );
                                  }
                                }}
                                className="mt-1 accent-[var(--loom-accent)]"
                              />
                              <div className="min-w-0 flex-1">
                                <div className="text-[13.5px] font-medium text-[var(--loom-text)]">
                                  {findingKindLabel(finding.kind, locale)}
                                </div>
                                {selectors.length > 0 && (
                                  <div className="mt-1 space-y-0.5 font-mono text-xs text-[var(--loom-text-muted)]">
                                    {selectors.map((sel) => (
                                      <div key={sel} className="truncate">
                                        {sel}
                                      </div>
                                    ))}
                                  </div>
                                )}
                              </div>
                            </label>
                          );
                        })}
                      </div>
                    )}

                    {(inspectResult.deniedCategories ?? []).length > 0 && (
                      <div className="flex items-center gap-1.5 text-xs text-[var(--loom-text-muted)]">
                        <span>
                          {locale === "en"
                            ? `Skipped ${inspectResult.deniedCategories.length} sensitive or locked categories`
                            : `已自动跳过 ${inspectResult.deniedCategories.length} 类敏感或锁定文件`}
                        </span>
                        <InfoTooltip
                          text={
                            locale === "en"
                              ? "Login credentials, tokens, cookies, and active SQLite -wal/-shm locks are excluded automatically."
                              : "自动排除登录凭据、Token、Cookie 与活跃的 SQLite -wal/-shm 锁文件。"
                          }
                        />
                      </div>
                    )}

                    <div className="flex flex-wrap items-center justify-end gap-2 border-t border-[var(--loom-border)] pt-4">
                      <ActionButton
                        variant="secondary"
                        onClick={() => {
                          handleYamlEdit(inspectResult.suggestedYaml);
                          setEditorAgentDataDir(inspectPath);
                          setEditorView("yaml");
                          setAddMode("yaml");
                        }}
                      >
                        <span>{locale === "en" ? "Edit YAML" : "源码微调"}</span>
                      </ActionButton>
                      <ActionButton
                        variant="primary"
                        disabled={selectedFindings.length === 0 || saveAdapterMutation.isPending}
                        onClick={() => void handleWizardSave()}
                      >
                        <Save className="h-3.5 w-3.5" />
                        <span>
                          {saveAdapterMutation.isPending
                            ? t("common.saving")
                            : t("sources.saveSelected")}
                        </span>
                      </ActionButton>
                    </div>
                  </div>
                )}
              </div>
            )}

            {addMode === "ai" && (
              <div className="space-y-5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
                <div className="flex items-center gap-1.5 text-[13.5px] font-medium text-[var(--loom-text)]">
                  <span>{t("sources.aiPromptTitle")}</span>
                  <InfoTooltip
                    text={
                      locale === "en"
                        ? "Send this prompt to any AI coding assistant to configure via loom inspect / loom adapter apply, or paste the generated YAML manually."
                        : "将提示词发给任意 AI 编程助手，可通过 loom inspect / loom adapter apply 自动配置，或切换到 YAML 页粘贴保存。"
                    }
                  />
                </div>

                <pre className="overflow-x-auto rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-4 text-[13px] leading-relaxed whitespace-pre-wrap text-[var(--loom-text)]">
                  {aiCollabPrompt}
                </pre>

                <div className="flex flex-wrap items-center gap-2">
                  <CopyActionButton
                    variant="primary"
                    size="md"
                    label={t("sources.copyPrompt")}
                    copiedLabel={t("sources.copiedPrompt")}
                    text={aiCollabPrompt}
                    onCopied={() =>
                      pushToast({ tone: "success", title: t("sources.copiedPrompt") })
                    }
                  />
                  <ActionButton
                    variant="secondary"
                    onClick={() => {
                      setEditorView("yaml");
                      setAddMode("yaml");
                    }}
                  >
                    <span>{locale === "en" ? "Paste YAML" : "去粘贴 YAML"}</span>
                  </ActionButton>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-4 py-3 text-[13px]">
                  <div className="flex min-w-0 flex-wrap items-center gap-2.5">
                    <span className="text-xs text-[var(--loom-text-muted)]">
                      {locale === "en" ? "MCP Command" : "MCP 启动命令"}
                    </span>
                    <code className="truncate font-mono text-xs text-[var(--loom-text)]">
                      {adaptersData?.mcpStatus.commandTemplate ?? "loom mcp --mode adapter"}
                    </code>
                  </div>
                  <CopyActionButton
                    text={adaptersData?.mcpStatus.commandTemplate ?? "loom mcp --mode adapter"}
                    label={t("common.copy")}
                    copiedLabel={t("common.copied")}
                    size="sm"
                    variant="ghost"
                  />
                </div>
              </div>
            )}

            {addMode === "yaml" && (
              <div className="space-y-4 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
                <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
                  <input
                    type="text"
                    value={editorAgentDataDir}
                    onChange={(e) => setEditorAgentDataDir(e.target.value)}
                    placeholder={t("sources.editorDirPlaceholder")}
                    className="h-9 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
                  />
                  {canPickDir && (
                    <ActionButton
                      size="sm"
                      variant="secondary"
                      onClick={async () => {
                        const dir = await pickNativeDirectory(t("common.chooseFolder"));
                        if (dir) {
                          setEditorAgentDataDir(dir);
                        }
                      }}
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      <span>{t("common.choose")}</span>
                    </ActionButton>
                  )}
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3">
                  <SegmentedControl
                    size="sm"
                    value={editorView}
                    onChange={setEditorView}
                    options={[
                      { value: "form", label: t("sources.viewForm") },
                      { value: "yaml", label: t("sources.viewYaml") }
                    ]}
                  />

                  <ActionButton
                    size="sm"
                    variant="ghost"
                    onClick={() => handleYamlEdit(SAMPLE_EXTERNAL_RECIPE_YAML)}
                  >
                    <FileUp className="h-3.5 w-3.5" />
                    <span>{locale === "en" ? "Example" : "示例"}</span>
                  </ActionButton>
                </div>

                {editorView === "yaml" ? (
                  <div className="space-y-2">
                    <YamlCodeEditor value={editorYaml} onChange={handleYamlEdit} heightClass="h-96" />
                    {yamlParseWarning && (
                      <p className="text-xs text-[var(--loom-danger)]">{yamlParseWarning}</p>
                    )}
                  </div>
                ) : (
                  <div className="space-y-4 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/35 p-4 text-[13px] sm:p-5">
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                      <label className="space-y-1.5">
                        <span className="text-xs text-[var(--loom-text-muted)]">
                          {locale === "en" ? "Adapter ID" : "名称标识"}
                        </span>
                        <input
                          value={formState.id}
                          onChange={(e) => handleFormPatch({ id: e.target.value })}
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                        />
                      </label>
                      <label className="space-y-1.5">
                        <span className="text-xs text-[var(--loom-text-muted)]">
                          {locale === "en" ? "Source Kind" : "数据来源类型"}
                        </span>
                        <select
                          value={formState.sourceKind}
                          onChange={(e) =>
                            handleFormPatch({
                              sourceKind: e.target.value as AdapterFormModel["sourceKind"]
                            })
                          }
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                        >
                          <option value="textLog">
                            {locale === "en" ? "Session Log (JSONL / Text)" : "会话日志 (JSONL / 文本)"}
                          </option>
                          <option value="sqliteSlice">
                            {locale === "en" ? "SQLite Database" : "SQLite 数据库"}
                          </option>
                          <option value="workspaceAssets">
                            {locale === "en" ? "Workspace Files & Rules" : "项目文件与规则"}
                          </option>
                        </select>
                      </label>
                    </div>

                    {formState.sourceKind === "textLog" && (
                      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {locale === "en" ? "File Glob Pattern" : "文件匹配路径"}
                          </span>
                          <input
                            value={formState.globPattern}
                            onChange={(e) => handleFormPatch({ globPattern: e.target.value })}
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {locale === "en" ? "Encoding" : "格式"}
                          </span>
                          <select
                            value={formState.textEncoding}
                            onChange={(e) =>
                              handleFormPatch({
                                textEncoding: e.target.value as "jsonl" | "utf8-lines"
                              })
                            }
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                          >
                            <option value="jsonl">JSONL</option>
                            <option value="utf8-lines">
                              {locale === "en" ? "Plain Text Lines" : "纯文本逐行"}
                            </option>
                          </select>
                        </label>
                        {formState.textEncoding === "jsonl" && (
                          <>
                            <label className="space-y-1.5">
                              <span className="text-xs text-[var(--loom-text-muted)]">
                                {locale === "en" ? "Session ID Pointer" : "会话 ID 字段"}
                              </span>
                              <input
                                value={formState.sessionIdPointer}
                                onChange={(e) =>
                                  handleFormPatch({ sessionIdPointer: e.target.value })
                                }
                                className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                              />
                            </label>
                            <label className="space-y-1.5">
                              <span className="text-xs text-[var(--loom-text-muted)]">
                                {locale === "en" ? "Text Pointer" : "正文内容字段"}
                              </span>
                              <input
                                value={formState.textPointer}
                                onChange={(e) => handleFormPatch({ textPointer: e.target.value })}
                                className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                              />
                            </label>
                          </>
                        )}
                      </div>
                    )}

                    {formState.sourceKind === "sqliteSlice" && (
                      <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
                        <label className="space-y-1.5 sm:col-span-3">
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {locale === "en" ? "Database Path" : "数据库文件路径"}
                          </span>
                          <input
                            value={formState.sqlitePathSegments}
                            onChange={(e) =>
                              handleFormPatch({ sqlitePathSegments: e.target.value })
                            }
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {locale === "en" ? "Table Name" : "数据表名"}
                          </span>
                          <input
                            value={formState.sqliteTableName}
                            onChange={(e) => handleFormPatch({ sqliteTableName: e.target.value })}
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {locale === "en" ? "Key Column" : "主键列"}
                          </span>
                          <input
                            value={formState.sqliteKeyColumn}
                            onChange={(e) => handleFormPatch({ sqliteKeyColumn: e.target.value })}
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {locale === "en" ? "Text Column" : "正文列"}
                          </span>
                          <input
                            value={formState.sqliteTextColumn}
                            onChange={(e) => handleFormPatch({ sqliteTextColumn: e.target.value })}
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                          />
                        </label>
                      </div>
                    )}

                    {formState.sourceKind === "workspaceAssets" && (
                      <div className="space-y-3">
                        <label className="block space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {locale === "en" ? "Include Glob" : "包含路径"}
                          </span>
                          <input
                            value={formState.workspaceIncludeGlob}
                            onChange={(e) =>
                              handleFormPatch({ workspaceIncludeGlob: e.target.value })
                            }
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                          />
                        </label>
                        <label className="flex cursor-pointer items-center gap-2 text-[13px] text-[var(--loom-text)]">
                          <input
                            type="checkbox"
                            checked={formState.gitWip}
                            onChange={(e) => handleFormPatch({ gitWip: e.target.checked })}
                            className="accent-[var(--loom-accent)]"
                          />
                          <span>
                            {locale === "en"
                              ? "Include uncommitted Git changes"
                              : "包含未提交的 Git 改动"}
                          </span>
                        </label>
                      </div>
                    )}

                    <div className="grid grid-cols-1 gap-4 border-t border-[var(--loom-border)] pt-4 sm:grid-cols-3">
                      <label className="space-y-1.5">
                        <span className="text-xs text-[var(--loom-text-muted)]">
                          {locale === "en" ? "Max Record Size (bytes)" : "单条大小上限 (字节)"}
                        </span>
                        <input
                          type="number"
                          min={1024}
                          max={1048576}
                          value={formState.maxRecordBytes}
                          onChange={(e) =>
                            handleFormPatch({ maxRecordBytes: Number(e.target.value) || 65536 })
                          }
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                        />
                      </label>
                      <label className="space-y-1.5">
                        <span className="text-xs text-[var(--loom-text-muted)]">
                          {locale === "en" ? "Max Scan Files" : "最多扫描文件数"}
                        </span>
                        <input
                          type="number"
                          min={1}
                          max={100000}
                          value={formState.maxScanFiles}
                          onChange={(e) =>
                            handleFormPatch({ maxScanFiles: Number(e.target.value) || 10000 })
                          }
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                        />
                      </label>
                      <label className="space-y-1.5">
                        <span className="text-xs text-[var(--loom-text-muted)]">
                          {locale === "en" ? "Rollback Snapshots" : "保留快照份数"}
                        </span>
                        <input
                          type="number"
                          min={1}
                          max={1000}
                          value={formState.rollbackSnapshots}
                          onChange={(e) =>
                            handleFormPatch({ rollbackSnapshots: Number(e.target.value) || 10 })
                          }
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                        />
                      </label>
                    </div>
                  </div>
                )}

                {validateRes && (
                  <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-4 py-3 text-xs">
                    <div
                      className={
                        validateRes.valid
                          ? "font-medium text-[var(--loom-success)]"
                          : "font-medium text-[var(--loom-danger)]"
                      }
                    >
                      {validateRes.valid
                        ? locale === "en"
                          ? "Validation passed"
                          : "校验通过"
                        : locale === "en"
                          ? `Found ${validateRes.issues.length} issue(s)`
                          : `发现 ${validateRes.issues.length} 处配置问题`}
                    </div>
                    {validateRes.issues.length > 0 && (
                      <ul className="mt-2 space-y-1 text-[var(--loom-text-secondary)]">
                        {validateRes.issues.map((issue, idx) => (
                          <li key={`${issue.code}-${idx}`}>
                            {issue.pointer ? `${issue.pointer}: ` : ""}
                            {issue.message}
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                )}

                {editorDryRun && (
                  <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-4 py-3 text-xs">
                    <div
                      className={
                        editorDryRun.planId
                          ? "font-medium text-[var(--loom-success)]"
                          : "font-medium text-[var(--loom-danger)]"
                      }
                    >
                      {editorDryRun.planId
                        ? locale === "en"
                          ? "Dry run passed, ready to save"
                          : "预演通过，可以保存"
                        : locale === "en"
                          ? "Dry run failed"
                          : "预演未通过"}
                    </div>
                    {editorDryRun.issues.length > 0 && (
                      <ul className="mt-2 space-y-1 text-[var(--loom-danger)]">
                        {editorDryRun.issues.map((issue, idx) => (
                          <li key={`${issue.code}-${idx}`}>{issue.message}</li>
                        ))}
                      </ul>
                    )}
                  </div>
                )}

                <div className="flex flex-wrap items-center justify-end gap-2 border-t border-[var(--loom-border)] pt-4">
                  <ActionButton
                    size="sm"
                    variant="secondary"
                    disabled={validateMutation.isPending}
                    onClick={() => void handleValidateEditor()}
                  >
                    <span>{t("sources.validate")}</span>
                  </ActionButton>
                  <ActionButton
                    size="sm"
                    variant="secondary"
                    disabled={dryRunMutation.isPending}
                    onClick={() => void handleDryRunEditor()}
                  >
                    <span>{t("sources.dryRun")}</span>
                  </ActionButton>
                  <ActionButton
                    size="sm"
                    variant="primary"
                    disabled={saveAdapterMutation.isPending || Boolean(yamlParseWarning)}
                    onClick={() => void handleSaveEditor()}
                  >
                    <Save className="h-3.5 w-3.5" />
                    <span>
                      {saveAdapterMutation.isPending
                        ? t("common.saving")
                        : t("sources.saveApply")}
                    </span>
                  </ActionButton>
                </div>
              </div>
            )}
          </div>
        )}

        {activeTab === "projects" && (
          <div className="mx-auto w-full max-w-4xl space-y-5 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
            {workspaces.length === 0 ? (
              <EmptyState message={t("sources.noProjects")} />
            ) : (
              <div className="space-y-3.5">
                {workspaces.map((ws) => {
                  const currentMode: WorkspaceSyncMode = ws.syncMode ?? "history_only";
                  const isExpanded = Boolean(expandedWorkspaces[ws.id]);
                  return (
                    <section
                      key={ws.id}
                      className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]"
                    >
                      <div className="flex flex-col gap-3 px-4 py-3.5 sm:px-5 lg:flex-row lg:items-center lg:justify-between">
                        <div className="flex min-w-0 items-center gap-2.5">
                          <h2 className="truncate text-[15px] font-semibold text-[var(--loom-text)]">
                            {ws.name}
                          </h2>
                          <span className="shrink-0 font-mono text-xs text-[var(--loom-text-muted)]">
                            {ws.defaultBranch}
                          </span>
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
                            onClick={() => toggleWorkspaceExpanded(ws.id)}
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
                                  className="flex flex-col gap-2.5 px-4 py-3 text-[13px] sm:px-5 md:flex-row md:items-center md:justify-between"
                                >
                                  <div className="flex w-full shrink-0 items-center gap-2 md:w-44">
                                    <StatusDot tone={mapping.verified ? "success" : "warn"} />
                                    <span className="truncate font-medium text-[var(--loom-text)]">
                                      {mapping.deviceName}
                                    </span>
                                    <span className="shrink-0 text-xs text-[var(--loom-text-muted)]">
                                      {platformText(mapping.platform, t)}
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
                                          draftValue.trim().length > 0 &&
                                          !isSaving
                                        ) {
                                          void handleSaveMapping(
                                            ws.id,
                                            mapping.deviceId,
                                            draftValue
                                          );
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
                                              setMappingDrafts((prev) => ({
                                                ...prev,
                                                [rowKey]: dir
                                              }));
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
                                        disabled={
                                          !isDirty ||
                                          draftValue.trim().length === 0 ||
                                          isSaving
                                        }
                                        onClick={() =>
                                          void handleSaveMapping(
                                            ws.id,
                                            mapping.deviceId,
                                            draftValue
                                          )
                                        }
                                      >
                                        <span>
                                          {isSaving ? t("common.saving") : t("common.save")}
                                        </span>
                                      </ActionButton>
                                    </div>
                                  </div>
                                </div>
                              );
                            })}
                          </div>

                          {currentMode !== "history_only" && (
                            <div className="space-y-3 rounded-b-xl border-t border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/40 px-4 py-3.5 sm:px-5">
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
                                              env.localStatus === "matched"
                                                ? "secondary"
                                                : "primary"
                                            }
                                            disabled={prepareEnvMutation.isPending}
                                            onClick={() =>
                                              void handlePrepareEnv(ws.id, env.id, env.toolchain)
                                            }
                                          >
                                            {env.localStatus === "matched" ? (
                                              <>
                                                <Check className="h-3.5 w-3.5" />
                                                <span>
                                                  {locale === "en" ? "Re-check" : "重新检查"}
                                                </span>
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
                    </section>
                  );
                })}
              </div>
            )}

            <section className="overflow-hidden rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
              <button
                type="button"
                aria-expanded={skillsExpanded}
                onClick={() => setSkillsExpanded((prev) => !prev)}
                className="flex w-full cursor-pointer items-center justify-between gap-3 px-4 py-3.5 text-left transition-colors hover:bg-[var(--loom-surface-hover)] sm:px-5"
              >
                <div className="flex min-w-0 items-center gap-2.5">
                  {skillsExpanded ? (
                    <ChevronDown className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
                  ) : (
                    <ChevronRight className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
                  )}
                  <span className="truncate text-[13.5px] font-medium text-[var(--loom-text)]">
                    {t("sources.skillsSectionTitle")}
                  </span>
                </div>
                <span className="shrink-0 rounded-full bg-[var(--loom-surface-subtle)] px-2 py-0.5 text-xs font-medium text-[var(--loom-text-muted)]">
                  {globalAssets.length}
                </span>
              </button>

              {skillsExpanded && (
                <div className="border-t border-[var(--loom-border)] p-4 sm:p-5">
                  {globalAssets.length === 0 ? (
                    <p className="py-6 text-center text-xs text-[var(--loom-text-muted)]">
                      {t("sources.noSkills")}
                    </p>
                  ) : (
                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
                      {globalAssets.map((pack) => (
                        <div
                          key={pack.id}
                          className="flex flex-col justify-between gap-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/35 p-4"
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
                            <div className="mt-2 truncate font-mono text-[13.5px] font-medium text-[var(--loom-text)]">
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
              )}
            </section>
          </div>
        )}
      </div>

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
