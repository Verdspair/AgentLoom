import {
  ArrowLeft,
  Check,
  FileUp,
  FolderOpen,
  FolderSearch,
  Play,
  Plus,
  Save,
  Trash2
} from "lucide-react";
import { useEffect, useState } from "react";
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
  useUpdateWorkspaceMappingMutation,
  useUpdateWorkspaceSyncModeMutation,
  useValidateAdapterMutation,
  useWorkspaceEnvDiffMutation,
  useWorkspacesQuery
} from "../hooks/useLoomApi";
import { formatBytes, formatRelativeIso } from "../lib/format";
import { useI18n, type MessageKey, type ResolvedLocale } from "../lib/i18n";
import { canPickNativeDirectory, pickNativeDirectory } from "../lib/nativeDialog";
import {
  AI_COLLAB_ADAPTER_PROMPT,
  DEFAULT_MANUAL_ADAPTER_YAML,
  SAMPLE_EXTERNAL_RECIPE_YAML
} from "../lib/prompts";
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
type EditorView = "yaml" | "form";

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
  if (locale === "zh-CN") {
    return formatRelativeIso(iso);
  }
  const parsed = Date.parse(iso);
  if (Number.isNaN(parsed)) {
    return iso;
  }
  const diffSec = Math.max(0, Math.floor((Date.now() - parsed) / 1000));
  if (diffSec < 60) {
    return `${diffSec}s ago`;
  }
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) {
    return `${diffMin}m ago`;
  }
  const diffHours = Math.floor(diffMin / 60);
  if (diffHours < 24) {
    return `${diffHours}h ago`;
  }
  const diffDays = Math.floor(diffHours / 24);
  return `${diffDays}d ago`;
}

export function SourcesModule() {
  const { locale, t } = useI18n();
  const pushToast = useConsoleStore((s) => s.pushToast);
  const initialTab = useConsoleStore((s) => s.sourcesInitialTab);

  const [activeTab, setActiveTab] = useState<SourcesTab>(initialTab);
  const [addingAgent, setAddingAgent] = useState(false);
  const [addMode, setAddMode] = useState<AgentAddMode>("auto");
  const [editorView, setEditorView] = useState<EditorView>("yaml");

  const [inspectPath, setInspectPath] = useState("/Users/alice/.demo-cli-agent");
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

  const [editingMappingKey, setEditingMappingKey] = useState<string | null>(null);
  const canPickDir = canPickNativeDirectory();
  const [editingMappingValue, setEditingMappingValue] = useState("");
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

  const aiCollabPrompt =
    locale === "en"
      ? [
          "Please generate an AgentLoom adapter configuration (YAML) for my local agent data directory.",
          "Use loom mcp to inspect the directory structure and fields first, keep only session logs or chat tables, and skip credentials, cookies, tokens, and active -wal/-shm files.",
          "Output only the ready-to-use YAML so I can paste and save it in AgentLoom."
        ].join("\n")
      : AI_COLLAB_ADAPTER_PROMPT;

  const handleYamlEdit = (nextYaml: string) => {
    setEditorYaml(nextYaml);
    setEditorDryRun(null);
    const extracted = extractFormFromYaml(nextYaml);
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
    setEditorDryRun(null);
  };

  const handleRunInspect = async () => {
    try {
      const res = await inspectMutation.mutateAsync(inspectPath);
      setInspectResult(res);
      setSelectedFindings(res.findings.map((f) => f.findingId));
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Scan failed" : "扫描失败",
        detail:
          err instanceof Error
            ? err.message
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
        agentDataDir: inspectPath
      });
      setAddingAgent(false);
      setInspectResult(null);
      pushToast({
        tone: "success",
        title: t("sources.savedToast", { id: saved.adapterId })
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
    const res = await validateMutation.mutateAsync({
      configYaml: editorYaml,
      baseRevision: null
    });
    setValidateRes(res);
  };

  const handleDryRunEditor = async () => {
    const res = await dryRunMutation.mutateAsync({
      configYaml: editorYaml,
      baseRevision: null
    });
    setEditorDryRun(res);
  };

  const handleSaveEditor = async () => {
    try {
      const saved = await saveAdapterMutation.mutateAsync({
        configYaml: editorYaml,
        agentDataDir: editorAgentDataDir || undefined
      });
      setValidateRes(null);
      setEditorDryRun(null);
      setAddingAgent(false);
      pushToast({
        tone: "success",
        title: t("sources.savedToast", { id: saved.adapterId })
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
    await deleteAdapterMutation.mutateAsync(id);
    pushToast({
      tone: "info",
      title: t("sources.deletedToast", { id })
    });
  };

  const handleSaveMapping = async (workspaceId: string, deviceId: string) => {
    await updateMappingMutation.mutateAsync({
      workspaceId,
      deviceId,
      physicalRoot: editingMappingValue
    });
    setEditingMappingKey(null);
    pushToast({
      tone: "success",
      title: locale === "en" ? "Workspace path updated" : "已更新项目路径"
    });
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
    const res = await prepareEnvMutation.mutateAsync({ workspaceId, envId });
    setEnvLogs((prev) => ({ ...prev, [`${workspaceId}:${envId}`]: res.logs }));
    pushToast({
      tone: "success",
      title: locale === "en" ? `${toolchain} ready` : `${toolchain} 准备完成`
    });
  };

  const activeEnvWorkspace =
    workspaces.find((w) => w.id === envModalWorkspace?.id) ?? envModalWorkspace;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-5 py-2 lg:px-6">
        <div className="flex items-center gap-4">
          <h1 className="text-[18px] font-semibold tracking-tight">{t("sources.title")}</h1>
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
              { value: "projects", label: t("sources.tabProjects") },
              { value: "skills", label: t("sources.tabSkills") }
            ]}
          />
        </div>

        {activeTab === "agents" && !addingAgent && (
          <ActionButton
            variant="primary"
            size="sm"
            onClick={() => {
              setAddMode("auto");
              setAddingAgent(true);
            }}
          >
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
          <div className="mx-auto w-full max-w-4xl space-y-6 px-5 py-6 lg:px-6">
            {adapters.length === 0 ? (
              <EmptyState
                message={t("sources.emptyAgents")}
                action={
                  <ActionButton
                    variant="primary"
                    onClick={() => {
                      setAddMode("auto");
                      setAddingAgent(true);
                    }}
                  >
                    <Plus className="h-3.5 w-3.5" />
                    <span>{t("sources.addAgent")}</span>
                  </ActionButton>
                }
              />
            ) : (
              <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                {adapters.map((item) => (
                  <div
                    key={item.id}
                    className="flex flex-wrap items-center justify-between gap-4 px-5 py-4"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-2.5">
                        <StatusDot tone={item.state === "active" ? "success" : "warn"} />
                        <span className="text-[14px] font-medium text-[var(--loom-text)]">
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
                <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                  {sharedTemplates.map((tpl) => (
                    <div
                      key={`${tpl.fromPeerId}-${tpl.id}`}
                      className="flex flex-wrap items-center justify-between gap-4 px-5 py-3.5"
                    >
                      <div className="min-w-0">
                        <div className="text-[14px] font-medium text-[var(--loom-text)]">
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
          <div className="mx-auto w-full max-w-4xl space-y-6 px-5 py-6 lg:px-6">
            <SegmentedControl
              value={addMode}
              onChange={setAddMode}
              options={[
                { value: "auto", label: t("sources.modeAuto") },
                { value: "ai", label: t("sources.modeAi") },
                { value: "yaml", label: t("sources.modeYaml") }
              ]}
            />

            {addMode === "auto" && (
              <div className="space-y-5">
                <div className="flex flex-wrap items-center gap-2.5">
                  <input
                    type="text"
                    value={inspectPath}
                    onChange={(e) => setInspectPath(e.target.value)}
                    placeholder={t("sources.inspectPlaceholder")}
                    className="h-9 min-w-[220px] flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                  />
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
                      <span>{t("common.chooseFolder")}</span>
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

                {inspectResult && (
                  <div className="space-y-4">
                    <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                      {inspectResult.findings.map((finding) => {
                        const checked = selectedFindings.includes(finding.findingId);
                        return (
                          <label
                            key={finding.findingId}
                            className="flex cursor-pointer items-start gap-3 px-4 py-3.5"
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
                              <div className="mt-1 space-y-0.5 font-mono text-xs text-[var(--loom-text-muted)]">
                                {finding.safeSelectors.map((sel) => (
                                  <div key={sel}>{sel}</div>
                                ))}
                              </div>
                            </div>
                          </label>
                        );
                      })}
                    </div>

                    {inspectResult.deniedCategories.length > 0 && (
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

                    <div className="flex items-center justify-end gap-2">
                      <ActionButton
                        variant="secondary"
                        onClick={() => {
                          handleYamlEdit(inspectResult.suggestedYaml);
                          setEditorAgentDataDir(inspectPath);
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
              <div className="space-y-5">
                <div className="flex items-center gap-1.5 text-[13.5px] font-medium text-[var(--loom-text)]">
                  <span>{t("sources.aiPromptTitle")}</span>
                  <InfoTooltip
                    text={
                      locale === "en"
                        ? "Send this prompt to any AI assistant, then paste the generated YAML in the YAML tab."
                        : "把下方提示词发给任意 AI 助手生成配置，再切换到 YAML 页粘贴保存。"
                    }
                  />
                </div>

                <pre className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-4 text-[13px] leading-relaxed whitespace-pre-wrap text-[var(--loom-text)]">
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
                  <ActionButton variant="secondary" onClick={() => setAddMode("yaml")}>
                    <span>{locale === "en" ? "Paste YAML" : "去粘贴 YAML"}</span>
                  </ActionButton>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--loom-border)] px-4 py-3 text-[13px]">
                  <div className="flex flex-wrap items-center gap-3">
                    <span className="text-[var(--loom-text-muted)]">
                      {locale === "en" ? "MCP Command" : "MCP 启动命令"}
                    </span>
                    <code className="font-mono text-xs text-[var(--loom-text)]">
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
              <div className="space-y-4">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <SegmentedControl
                    size="sm"
                    value={editorView}
                    onChange={setEditorView}
                    options={[
                      { value: "yaml", label: t("sources.viewYaml") },
                      { value: "form", label: t("sources.viewForm") }
                    ]}
                  />

                  <div className="flex flex-wrap items-center gap-2">
                    <ActionButton
                      size="sm"
                      variant="ghost"
                      onClick={() => handleYamlEdit(SAMPLE_EXTERNAL_RECIPE_YAML)}
                    >
                      <FileUp className="h-3.5 w-3.5" />
                      <span>{locale === "en" ? "Example" : "示例"}</span>
                    </ActionButton>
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

                <div className="flex flex-wrap items-center gap-2">
                  <input
                    type="text"
                    value={editorAgentDataDir}
                    onChange={(e) => setEditorAgentDataDir(e.target.value)}
                    placeholder={t("sources.editorDirPlaceholder")}
                    className="h-9 min-w-[220px] flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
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
                      <span>{t("common.chooseFolder")}</span>
                    </ActionButton>
                  )}
                </div>

                {editorView === "yaml" ? (
                  <div className="space-y-2">
                    <YamlCodeEditor value={editorYaml} onChange={handleYamlEdit} heightClass="h-96" />
                    {yamlParseWarning && (
                      <p className="text-xs text-[var(--loom-danger)]">{yamlParseWarning}</p>
                    )}
                  </div>
                ) : (
                  <div className="space-y-4 rounded-xl border border-[var(--loom-border)] p-5 text-[13px]">
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                      <label className="space-y-1.5">
                        <span className="text-xs text-[var(--loom-text-muted)]">
                          {locale === "en" ? "Adapter ID" : "名称标识"}
                        </span>
                        <input
                          value={formState.id}
                          onChange={(e) => handleFormPatch({ id: e.target.value })}
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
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
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px]"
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
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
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
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px]"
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
                                className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                              />
                            </label>
                            <label className="space-y-1.5">
                              <span className="text-xs text-[var(--loom-text-muted)]">
                                {locale === "en" ? "Text Pointer" : "正文内容字段"}
                              </span>
                              <input
                                value={formState.textPointer}
                                onChange={(e) => handleFormPatch({ textPointer: e.target.value })}
                                className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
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
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {locale === "en" ? "Table Name" : "数据表名"}
                          </span>
                          <input
                            value={formState.sqliteTableName}
                            onChange={(e) => handleFormPatch({ sqliteTableName: e.target.value })}
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {locale === "en" ? "Key Column" : "主键列"}
                          </span>
                          <input
                            value={formState.sqliteKeyColumn}
                            onChange={(e) => handleFormPatch({ sqliteKeyColumn: e.target.value })}
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">
                            {locale === "en" ? "Text Column" : "正文列"}
                          </span>
                          <input
                            value={formState.sqliteTextColumn}
                            onChange={(e) => handleFormPatch({ sqliteTextColumn: e.target.value })}
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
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
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                          />
                        </label>
                        <label className="flex cursor-pointer items-center gap-2 text-[13px]">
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
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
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
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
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
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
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
              </div>
            )}
          </div>
        )}

        {activeTab === "projects" && (
          <div className="mx-auto w-full max-w-4xl space-y-5 px-5 py-6 lg:px-6">
            {workspaces.length === 0 ? (
              <EmptyState message={t("sources.noProjects")} />
            ) : (
              workspaces.map((ws) => {
                const currentMode: WorkspaceSyncMode = ws.syncMode ?? "history_only";
                return (
                  <section
                    key={ws.id}
                    className="overflow-hidden rounded-xl border border-[var(--loom-border)]"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-5 py-3.5">
                      <div className="flex items-center gap-2.5">
                        <h2 className="text-[15px] font-semibold text-[var(--loom-text)]">
                          {ws.name}
                        </h2>
                        <span className="font-mono text-xs text-[var(--loom-text-muted)]">
                          {ws.defaultBranch}
                        </span>
                      </div>

                      <div className="flex flex-wrap items-center gap-2.5">
                        <div className="flex items-center gap-1 text-xs text-[var(--loom-text-muted)]">
                          <span>{t("sources.syncModeLabel")}</span>
                          <InfoTooltip text={t("sources.syncModeTip")} />
                        </div>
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
                        <ActionButton
                          size="sm"
                          variant="secondary"
                          disabled={envDiffMutation.isPending}
                          onClick={() => void handleOpenEnvModal(ws)}
                        >
                          <span>{t("sources.envDiff")}</span>
                        </ActionButton>
                      </div>
                    </div>

                    <div className="divide-y divide-[var(--loom-border)]">
                      {ws.mappings.map((mapping) => {
                        const rowKey = `${ws.id}:${mapping.deviceId}`;
                        const isEditing = editingMappingKey === rowKey;
                        return (
                          <div
                            key={rowKey}
                            className="flex flex-wrap items-center justify-between gap-3 px-5 py-3 text-[13px]"
                          >
                            <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-4 gap-y-1">
                              <div className="flex w-40 shrink-0 items-center gap-2">
                                <StatusDot tone={mapping.verified ? "success" : "warn"} />
                                <span className="truncate font-medium text-[var(--loom-text)]">
                                  {mapping.deviceName}
                                </span>
                                <span className="text-xs text-[var(--loom-text-muted)]">
                                  {platformText(mapping.platform, t)}
                                </span>
                              </div>

                              {isEditing ? (
                                <input
                                  value={editingMappingValue}
                                  onChange={(e) => setEditingMappingValue(e.target.value)}
                                  className="h-8 min-w-[220px] flex-1 rounded-lg border border-[var(--loom-accent)] bg-[var(--loom-surface)] px-2.5 font-mono text-xs focus:outline-none"
                                />
                              ) : (
                                <span className="truncate font-mono text-xs text-[var(--loom-text-secondary)]">
                                  {mapping.physicalRoot}
                                </span>
                              )}
                            </div>

                            {isEditing ? (
                              <div className="flex items-center gap-1.5">
                                {canPickDir && (
                                  <ActionButton
                                    size="sm"
                                    variant="secondary"
                                    onClick={async () => {
                                      const dir = await pickNativeDirectory(
                                        t("common.chooseFolder")
                                      );
                                      if (dir) {
                                        setEditingMappingValue(dir);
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
                                  disabled={updateMappingMutation.isPending}
                                  onClick={() => void handleSaveMapping(ws.id, mapping.deviceId)}
                                >
                                  <span>{t("common.save")}</span>
                                </ActionButton>
                                <ActionButton
                                  size="sm"
                                  variant="ghost"
                                  onClick={() => setEditingMappingKey(null)}
                                >
                                  <span>{t("common.cancel")}</span>
                                </ActionButton>
                              </div>
                            ) : (
                              <ActionButton
                                size="sm"
                                variant="ghost"
                                onClick={() => {
                                  setEditingMappingKey(rowKey);
                                  setEditingMappingValue(mapping.physicalRoot);
                                }}
                              >
                                <span>{t("common.edit")}</span>
                              </ActionButton>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  </section>
                );
              })
            )}
          </div>
        )}

        {activeTab === "skills" && (
          <div className="mx-auto w-full max-w-4xl px-5 py-6 lg:px-6">
            {globalAssets.length === 0 ? (
              <EmptyState message={t("sources.noSkills")} />
            ) : (
              <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
                {globalAssets.map((pack) => (
                  <div
                    key={pack.id}
                    className="flex flex-col justify-between gap-4 rounded-xl border border-[var(--loom-border)] p-4"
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
                      <div className="mt-2 font-mono text-[14px] font-medium text-[var(--loom-text)]">
                        {pack.name}
                      </div>
                    </div>
                    <div className="text-xs text-[var(--loom-text-muted)]">
                      {locale === "en"
                        ? `${pack.itemCount} item(s) · ${pack.syncScope}`
                        : `${pack.itemCount} 项 · ${pack.syncScope}`}
                    </div>
                  </div>
                ))}
              </div>
            )}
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
                      className="flex items-center justify-between px-3.5 py-2.5 text-xs"
                    >
                      <span className="font-mono text-[var(--loom-text)]">{lf.relativePath}</span>
                      <span className="text-[var(--loom-text-muted)]">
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
                        <div>
                          <div className="flex items-center gap-2.5">
                            <StatusDot tone={meta.tone} />
                            <span className="font-medium text-[var(--loom-text)]">
                              {env.toolchain}
                            </span>
                            <span className="text-xs text-[var(--loom-text-muted)]">
                              {meta.label}
                            </span>
                          </div>
                          <div className="mt-1 pl-4 font-mono text-xs text-[var(--loom-text-muted)]">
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
