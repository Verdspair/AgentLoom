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

function findingKindLabel(kind: InspectFinding["kind"]): string {
  switch (kind) {
    case "textLog":
      return "会话日志";
    case "sqliteSlice":
      return "数据库记录";
    case "workspaceAssets":
      return "项目文件";
    default:
      return "其他数据";
  }
}

function platformText(platform: string): string {
  switch (platform) {
    case "macos":
      return "macOS";
    case "windows":
      return "Windows";
    case "linux":
      return "Linux";
    case "wsl2":
      return "WSL2";
    case "android-apk":
      return "Android";
    case "android-termux":
      return "Termux";
    default:
      return platform;
  }
}

function envStatusMeta(status: string): { label: string; tone: "success" | "warn" | "neutral" } {
  if (status === "matched") {
    return { label: "一致", tone: "success" };
  }
  if (status === "drifted") {
    return { label: "有差异", tone: "warn" };
  }
  if (status === "missing") {
    return { label: "未安装", tone: "warn" };
  }
  return { label: "可选", tone: "neutral" };
}

export function SourcesModule() {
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
        title: "扫描失败",
        detail: err instanceof Error ? err.message : "请确认目录路径有效"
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
        title: `已添加 ${saved.adapterId}`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "保存失败",
        detail: err instanceof Error ? err.message : "配置校验未通过"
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
        title: `已保存 ${saved.adapterId}`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "保存失败",
        detail: err instanceof Error ? err.message : "请修复配置错误"
      });
    }
  };

  const handleDeleteAdapter = async (id: string) => {
    await deleteAdapterMutation.mutateAsync(id);
    pushToast({
      tone: "info",
      title: `已删除 ${id}`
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
      title: "已更新项目路径"
    });
  };

  const handleChangeSyncMode = async (workspaceId: string, syncMode: WorkspaceSyncMode) => {
    try {
      await updateSyncModeMutation.mutateAsync({ workspaceId, syncMode });
      const labels: Record<WorkspaceSyncMode, string> = {
        history_only: "仅会话",
        diff_aware: "含差异提示",
        local_prepare: "含本机准备"
      };
      pushToast({
        tone: "success",
        title: `${workspaceId} 已设为「${labels[syncMode]}」`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "切换失败",
        detail: err instanceof Error ? err.message : "请重试"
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
        title: "无法读取环境差异",
        detail: err instanceof Error ? err.message : "请先配置本机路径"
      });
    }
  };

  const handlePrepareEnv = async (workspaceId: string, envId: string, toolchain: string) => {
    const res = await prepareEnvMutation.mutateAsync({ workspaceId, envId });
    setEnvLogs((prev) => ({ ...prev, [`${workspaceId}:${envId}`]: res.logs }));
    pushToast({
      tone: "success",
      title: `${toolchain} 准备完成`
    });
  };

  const activeEnvWorkspace =
    workspaces.find((w) => w.id === envModalWorkspace?.id) ?? envModalWorkspace;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-5 py-2 lg:px-6">
        <div className="flex items-center gap-4">
          <h1 className="text-[18px] font-semibold tracking-tight">接入</h1>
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
              { value: "agents", label: "Agent" },
              { value: "projects", label: "项目" },
              { value: "skills", label: "通用技能" }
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
            <span>添加</span>
          </ActionButton>
        )}

        {activeTab === "agents" && addingAgent && (
          <ActionButton variant="ghost" size="sm" onClick={() => setAddingAgent(false)}>
            <ArrowLeft className="h-3.5 w-3.5" />
            <span>返回列表</span>
          </ActionButton>
        )}
      </div>

      <div className="loom-scrollbar flex-1 overflow-y-auto">
        {activeTab === "agents" && !addingAgent && (
          <div className="mx-auto w-full max-w-4xl space-y-6 px-5 py-6 lg:px-6">
            {adapters.length === 0 ? (
              <EmptyState
                message="还没有添加 Agent"
                action={
                  <ActionButton
                    variant="primary"
                    onClick={() => {
                      setAddMode("auto");
                      setAddingAgent(true);
                    }}
                  >
                    <Plus className="h-3.5 w-3.5" />
                    <span>添加 Agent</span>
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
                        {item.sourceCount} 个数据来源 · 更新于 {formatRelativeIso(item.updatedAt)}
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
                        <span>编辑</span>
                      </ActionButton>
                      <ActionButton
                        size="sm"
                        variant="ghost"
                        aria-label={`删除 ${item.id}`}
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
                <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                  从已连设备一键复用规则（{sharedTemplates.length}）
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
                          来自 {tpl.fromPeerName} · {tpl.sourceCount} 个数据来源（不含私密路径）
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
                            title: `已导入 ${tpl.id} 规则`,
                            detail: "填一下本机对应目录即可保存启用"
                          });
                        }}
                      >
                        <span>一键复用</span>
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
                { value: "auto", label: "自动识别" },
                { value: "ai", label: "让 Agent 帮配" },
                { value: "yaml", label: "YAML" }
              ]}
            />

            {addMode === "auto" && (
              <div className="space-y-5">
                <div className="flex flex-wrap items-center gap-2.5">
                  <input
                    type="text"
                    value={inspectPath}
                    onChange={(e) => setInspectPath(e.target.value)}
                    placeholder="选择或输入 Agent 数据目录路径"
                    className="h-9 min-w-[220px] flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                  />
                  {canPickDir && (
                    <ActionButton
                      variant="secondary"
                      onClick={async () => {
                        const dir = await pickNativeDirectory("选择 Agent 数据目录");
                        if (dir) {
                          setInspectPath(dir);
                        }
                      }}
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      <span>选择文件夹</span>
                    </ActionButton>
                  )}
                  <ActionButton
                    variant="primary"
                    disabled={inspectMutation.isPending}
                    onClick={() => void handleRunInspect()}
                  >
                    <FolderSearch className="h-3.5 w-3.5" />
                    <span>{inspectMutation.isPending ? "扫描中..." : "扫描"}</span>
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
                                {findingKindLabel(finding.kind)}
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
                      <p className="text-xs text-[var(--loom-text-muted)]">
                        已自动跳过 {inspectResult.deniedCategories.length} 类敏感或锁定文件（如登录凭据与活跃数据库锁）
                      </p>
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
                        <span>源码微调</span>
                      </ActionButton>
                      <ActionButton
                        variant="primary"
                        disabled={selectedFindings.length === 0 || saveAdapterMutation.isPending}
                        onClick={() => void handleWizardSave()}
                      >
                        <Save className="h-3.5 w-3.5" />
                        <span>{saveAdapterMutation.isPending ? "保存中..." : "保存"}</span>
                      </ActionButton>
                    </div>
                  </div>
                )}
              </div>
            )}

            {addMode === "ai" && (
              <div className="space-y-5">
                <p className="text-[13.5px] text-[var(--loom-text-secondary)]">
                  把下面的指令发给你的 Agent，让它帮你生成配置，再粘贴到 YAML 页保存即可。
                </p>

                <pre className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-4 text-[13px] leading-relaxed whitespace-pre-wrap text-[var(--loom-text)]">
                  {AI_COLLAB_ADAPTER_PROMPT}
                </pre>

                <div className="flex flex-wrap items-center gap-2">
                  <CopyActionButton
                    variant="primary"
                    size="md"
                    label="复制给 Agent"
                    text={AI_COLLAB_ADAPTER_PROMPT}
                    onCopied={() => pushToast({ tone: "success", title: "已复制指令" })}
                  />
                  <ActionButton variant="secondary" onClick={() => setAddMode("yaml")}>
                    <span>去粘贴 YAML</span>
                  </ActionButton>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--loom-border)] px-4 py-3 text-[13px]">
                  <div className="flex flex-wrap items-center gap-3">
                    <span className="text-[var(--loom-text-muted)]">MCP 启动命令</span>
                    <code className="font-mono text-xs text-[var(--loom-text)]">
                      {adaptersData?.mcpStatus.commandTemplate ?? "loom mcp --mode adapter"}
                    </code>
                  </div>
                  <CopyActionButton
                    text={adaptersData?.mcpStatus.commandTemplate ?? "loom mcp --mode adapter"}
                    label="复制"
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
                      { value: "yaml", label: "YAML 源码" },
                      { value: "form", label: "表单" }
                    ]}
                  />

                  <div className="flex flex-wrap items-center gap-2">
                    <ActionButton
                      size="sm"
                      variant="ghost"
                      onClick={() => handleYamlEdit(SAMPLE_EXTERNAL_RECIPE_YAML)}
                    >
                      <FileUp className="h-3.5 w-3.5" />
                      <span>示例</span>
                    </ActionButton>
                    <ActionButton
                      size="sm"
                      variant="secondary"
                      disabled={validateMutation.isPending}
                      onClick={() => void handleValidateEditor()}
                    >
                      <span>校验</span>
                    </ActionButton>
                    <ActionButton
                      size="sm"
                      variant="secondary"
                      disabled={dryRunMutation.isPending}
                      onClick={() => void handleDryRunEditor()}
                    >
                      <span>试运行</span>
                    </ActionButton>
                    <ActionButton
                      size="sm"
                      variant="primary"
                      disabled={saveAdapterMutation.isPending || Boolean(yamlParseWarning)}
                      onClick={() => void handleSaveEditor()}
                    >
                      <Save className="h-3.5 w-3.5" />
                      <span>{saveAdapterMutation.isPending ? "保存中..." : "保存"}</span>
                    </ActionButton>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <input
                    type="text"
                    value={editorAgentDataDir}
                    onChange={(e) => setEditorAgentDataDir(e.target.value)}
                    placeholder="数据目录（可选，留空沿用已有配置）"
                    className="h-9 min-w-[220px] flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
                  />
                  {canPickDir && (
                    <ActionButton
                      size="sm"
                      variant="secondary"
                      onClick={async () => {
                        const dir = await pickNativeDirectory("选择 Agent 数据目录");
                        if (dir) {
                          setEditorAgentDataDir(dir);
                        }
                      }}
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      <span>选择文件夹</span>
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
                        <span className="text-xs text-[var(--loom-text-muted)]">名称标识</span>
                        <input
                          value={formState.id}
                          onChange={(e) => handleFormPatch({ id: e.target.value })}
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                        />
                      </label>
                      <label className="space-y-1.5">
                        <span className="text-xs text-[var(--loom-text-muted)]">数据来源类型</span>
                        <select
                          value={formState.sourceKind}
                          onChange={(e) =>
                            handleFormPatch({
                              sourceKind: e.target.value as AdapterFormModel["sourceKind"]
                            })
                          }
                          className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px]"
                        >
                          <option value="textLog">会话日志 (JSONL / 文本)</option>
                          <option value="sqliteSlice">SQLite 数据库</option>
                          <option value="workspaceAssets">项目文件与规则</option>
                        </select>
                      </label>
                    </div>

                    {formState.sourceKind === "textLog" && (
                      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">文件匹配路径</span>
                          <input
                            value={formState.globPattern}
                            onChange={(e) => handleFormPatch({ globPattern: e.target.value })}
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">格式</span>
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
                            <option value="utf8-lines">纯文本逐行</option>
                          </select>
                        </label>
                        {formState.textEncoding === "jsonl" && (
                          <>
                            <label className="space-y-1.5">
                              <span className="text-xs text-[var(--loom-text-muted)]">会话 ID 字段</span>
                              <input
                                value={formState.sessionIdPointer}
                                onChange={(e) =>
                                  handleFormPatch({ sessionIdPointer: e.target.value })
                                }
                                className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                              />
                            </label>
                            <label className="space-y-1.5">
                              <span className="text-xs text-[var(--loom-text-muted)]">正文内容字段</span>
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
                          <span className="text-xs text-[var(--loom-text-muted)]">数据库文件路径</span>
                          <input
                            value={formState.sqlitePathSegments}
                            onChange={(e) =>
                              handleFormPatch({ sqlitePathSegments: e.target.value })
                            }
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">数据表名</span>
                          <input
                            value={formState.sqliteTableName}
                            onChange={(e) => handleFormPatch({ sqliteTableName: e.target.value })}
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">主键列</span>
                          <input
                            value={formState.sqliteKeyColumn}
                            onChange={(e) => handleFormPatch({ sqliteKeyColumn: e.target.value })}
                            className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-1.5">
                          <span className="text-xs text-[var(--loom-text-muted)]">正文列</span>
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
                          <span className="text-xs text-[var(--loom-text-muted)]">包含路径</span>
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
                          <span>包含未提交的 Git 改动</span>
                        </label>
                      </div>
                    )}

                    <div className="grid grid-cols-1 gap-4 border-t border-[var(--loom-border)] pt-4 sm:grid-cols-3">
                      <label className="space-y-1.5">
                        <span className="text-xs text-[var(--loom-text-muted)]">单条大小上限 (字节)</span>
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
                        <span className="text-xs text-[var(--loom-text-muted)]">最多扫描文件数</span>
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
                        <span className="text-xs text-[var(--loom-text-muted)]">保留快照份数</span>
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
                        ? "校验通过"
                        : `发现 ${validateRes.issues.length} 处配置问题`}
                    </div>
                    {validateRes.issues.length > 0 && (
                      <ul className="mt-2 space-y-1 text-[var(--loom-text-secondary)]">
                        {validateRes.issues.map((issue, idx) => (
                          <li key={`${issue.code}-${idx}`}>
                            {issue.pointer ? `${issue.pointer}：` : ""}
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
                      {editorDryRun.planId ? "试运行通过，可以保存" : "试运行未通过"}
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
              <EmptyState message="还没有同步的项目" />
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
                        <SegmentedControl
                          size="sm"
                          value={currentMode}
                          onChange={(mode) => void handleChangeSyncMode(ws.id, mode)}
                          options={[
                            { value: "history_only", label: "仅会话" },
                            { value: "diff_aware", label: "含差异提示" },
                            { value: "local_prepare", label: "含本机准备" }
                          ]}
                        />
                        <ActionButton
                          size="sm"
                          variant="secondary"
                          disabled={envDiffMutation.isPending}
                          onClick={() => void handleOpenEnvModal(ws)}
                        >
                          <span>检查环境</span>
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
                                  {platformText(mapping.platform)}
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
                                      const dir = await pickNativeDirectory("选择本地项目目录");
                                      if (dir) {
                                        setEditingMappingValue(dir);
                                      }
                                    }}
                                  >
                                    <FolderOpen className="h-3.5 w-3.5" />
                                    <span>选目录</span>
                                  </ActionButton>
                                )}
                                <ActionButton
                                  size="sm"
                                  variant="primary"
                                  disabled={updateMappingMutation.isPending}
                                  onClick={() => void handleSaveMapping(ws.id, mapping.deviceId)}
                                >
                                  <span>保存</span>
                                </ActionButton>
                                <ActionButton
                                  size="sm"
                                  variant="ghost"
                                  onClick={() => setEditingMappingKey(null)}
                                >
                                  <span>取消</span>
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
                                <span>编辑</span>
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
              <EmptyState message="还没有同步的通用技能或规则" />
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
                          label={pack.status === "synced" ? pack.version : "待同步"}
                        />
                      </div>
                      <div className="mt-2 font-mono text-[14px] font-medium text-[var(--loom-text)]">
                        {pack.name}
                      </div>
                    </div>
                    <div className="text-xs text-[var(--loom-text-muted)]">
                      {pack.itemCount} 项 · {pack.syncScope}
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
        title={activeEnvWorkspace ? `环境检查 · ${activeEnvWorkspace.name}` : "环境检查"}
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
                  本机依赖清单 ({envDiffData.localFingerprint.os}/{envDiffData.localFingerprint.arch})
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
              <div className="text-xs font-medium text-[var(--loom-text-muted)]">工具链状态</div>
              <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                {activeEnvWorkspace.environments.map((env) => {
                  const meta = envStatusMeta(env.localStatus);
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
                              <span>重新检查</span>
                            </>
                          ) : (
                            <>
                              <Play className="h-3.5 w-3.5" />
                              <span>本机准备</span>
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
