import {
  AlertTriangle,
  Bot,
  Boxes,
  CheckCircle2,
  Code2,
  FileUp,
  FolderSearch,
  PlayCircle,
  Save,
  ShieldAlert,
  ShieldCheck,
  Trash2
} from "lucide-react";
import { useState } from "react";
import {
  ActionButton,
  CopyActionButton,
  PanelCard,
  ToneBadge
} from "../components/StatusPrimitives";
import { YamlCodeEditor } from "../components/YamlCodeEditor";
import {
  useAdaptersQuery,
  useDeleteAdapterMutation,
  useDryRunAdapterMutation,
  useInspectAdapterMutation,
  useSaveAdapterMutation,
  useValidateAdapterMutation
} from "../hooks/useLoomApi";
import { shortDigest } from "../lib/format";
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
import { useConsoleStore } from "../store/consoleStore";
import type {
  DryRunResponse,
  InspectResponse,
  OrthogonalBlockId,
  ValidateAdapterResponse
} from "../types/loom";

const ORTHOGONAL_BLOCKS: Array<{ id: OrthogonalBlockId; title: string; desc: string }> = [
  { id: "TextLogBlock", title: "文本/日志流", desc: "JSONL 与逐行日志安全过滤采集" },
  { id: "SqliteSliceBlock", title: "数据库安全切片", desc: "只读快照表列白名单，跳过活跃 WAL" },
  { id: "WorkspaceAssetBlock", title: "工作区与资产", desc: "普通文件、WIP 与全局 Skills/Rules" },
  { id: "AgentGraphBlock", title: "多代理关联图", desc: "父子代理任务树与产物引用" },
  { id: "UhlHandoffBlock", title: "统一进度接力", desc: "UHL v1 确定性投影与本机 MCP" }
];

type EntryMode = "ai" | "wizard" | "editor";

export function AdaptersModule() {
  const pushToast = useConsoleStore((s) => s.pushToast);

  const [entryMode, setEntryMode] = useState<EntryMode>("ai");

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
  const [externalImportNotice, setExternalImportNotice] = useState(false);

  const { data } = useAdaptersQuery();
  const inspectMutation = useInspectAdapterMutation();
  const validateMutation = useValidateAdapterMutation();
  const dryRunMutation = useDryRunAdapterMutation();
  const saveMutation = useSaveAdapterMutation();
  const deleteMutation = useDeleteAdapterMutation();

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
    const updatedYaml = patchYamlWithForm(editorYaml, nextForm);
    setEditorYaml(updatedYaml);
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
        title: "目录嗅探失败",
        detail: err instanceof Error ? err.message : "请确认目录路径有效且可读"
      });
    }
  };

  const handleWizardSaveDirect = async () => {
    if (!inspectResult) {
      return;
    }
    try {
      const saved = await saveMutation.mutateAsync({
        configYaml: inspectResult.suggestedYaml,
        agentDataDir: inspectPath
      });
      pushToast({
        tone: "success",
        title: `已保存并立即生效：${saved.adapterId}`,
        detail: `修订 ${shortDigest(saved.revision)}，下一次同步自动开始采集。`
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

  const handleSaveEditorDirect = async () => {
    try {
      const saved = await saveMutation.mutateAsync({
        configYaml: editorYaml,
        agentDataDir: editorAgentDataDir || undefined
      });
      setEditorDryRun(null);
      setValidateRes(null);
      pushToast({
        tone: "success",
        title: `已保存并立即生效：${saved.adapterId}`,
        detail: `修订 ${shortDigest(saved.revision)}，无需审批票据。`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "保存失败",
        detail: err instanceof Error ? err.message : "请先修复 YAML 校验错误"
      });
    }
  };

  const handleDeleteAdapter = async (id: string) => {
    await deleteMutation.mutateAsync(id);
    pushToast({
      tone: "info",
      title: `已移除 Adapter：${id}`,
      detail: "不会删除任何本地历史项目文件。"
    });
  };

  const handleImportExternalRecipe = () => {
    handleYamlEdit(SAMPLE_EXTERNAL_RECIPE_YAML);
    setExternalImportNotice(true);
    setEntryMode("editor");
    pushToast({
      tone: "info",
      title: "已载入外部示例配方至双模式编辑器",
      detail: "核对路径与规则后，点击「保存并生效」即可激活。"
    });
  };

  const adapters = data?.adapters ?? [];

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight sm:text-xl">Agent 适配中心</h1>
          <p className="text-xs text-[var(--loom-text-muted)]">
            零厂商绑定预设 · 通过 AI 协作、目录嗅探或双模式编辑器编写规则，一键「保存并生效」。
          </p>
        </div>
        <div className="flex items-center gap-2">
          <ToneBadge tone="neutral">已激活 Adapter: {adapters.length}</ToneBadge>
          <ToneBadge tone={data?.mcpStatus.ready ? "success" : "warn"} dot>
            loom mcp ({data?.mcpStatus.transport ?? "stdio"}):{" "}
            {data?.mcpStatus.ready ? "就绪" : "未就绪"}
          </ToneBadge>
        </div>
      </div>

      {adapters.length === 0 ? (
        <PanelCard
          title="零预设干净空态 · 自由组合 5 大正交通用积木"
          subtitle="内核不硬编码任何厂商目录；直接配置你的 Agent 规则，点击「保存并生效」即可开始采集同步。"
        >
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-5">
            {ORTHOGONAL_BLOCKS.map((block) => (
              <div key={block.id} className="loom-surface-subtle rounded-xl p-3">
                <div className="flex items-center gap-1.5 font-mono text-[11px] font-semibold text-[var(--loom-accent-text)]">
                  <Boxes className="h-3.5 w-3.5" />
                  <span>{block.id}</span>
                </div>
                <div className="mt-1 text-xs font-medium text-[var(--loom-text)]">
                  {block.title}
                </div>
                <p className="mt-0.5 text-[11px] text-[var(--loom-text-muted)]">{block.desc}</p>
              </div>
            ))}
          </div>
        </PanelCard>
      ) : (
        <PanelCard
          title={`已激活的 Adapter (${adapters.length})`}
          subtitle="可直接载入编辑器修改并一键保存更新，或按需卸载。"
        >
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            {adapters.map((item) => (
              <div
                key={item.id}
                className="loom-surface-subtle flex flex-col justify-between gap-3 rounded-xl p-3.5"
              >
                <div>
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <span className="font-mono text-sm font-semibold">{item.id}</span>
                      <ToneBadge tone="success" dot>
                        {item.state}
                      </ToneBadge>
                    </div>
                    <ActionButton
                      size="sm"
                      variant="ghost"
                      onClick={() => void handleDeleteAdapter(item.id)}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-[var(--loom-danger)]" />
                      <span>卸载</span>
                    </ActionButton>
                  </div>
                  <div className="mt-2 flex flex-wrap gap-1.5">
                    {item.blocks.map((block) => (
                      <ToneBadge key={block} tone="accent" className="font-mono text-[10px]">
                        {block}
                      </ToneBadge>
                    ))}
                  </div>
                  <div className="mt-2 font-mono text-[11px] text-[var(--loom-text-muted)]">
                    修订：{shortDigest(item.revision)} · 指纹：{shortDigest(item.fingerprint)}
                  </div>
                </div>
                <div className="flex justify-end">
                  <ActionButton
                    size="sm"
                    variant="secondary"
                    onClick={() => {
                      handleYamlEdit(item.configYaml);
                      setEntryMode("editor");
                    }}
                  >
                    <Code2 className="h-3.5 w-3.5" />
                    <span>载入双模式编辑器修改</span>
                  </ActionButton>
                </div>
              </div>
            ))}
          </div>
        </PanelCard>
      )}

      <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
        <button
          type="button"
          onClick={() => setEntryMode("ai")}
          className={`cursor-pointer rounded-2xl border p-4 text-left transition-all ${
            entryMode === "ai"
              ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)]/50 ring-1 ring-[var(--loom-accent)]"
              : "loom-surface hover:border-[var(--loom-border-strong)]"
          }`}
        >
          <div className="flex items-center justify-between">
            <span className="flex h-8 w-8 items-center justify-center rounded-xl bg-[var(--loom-accent-soft)] text-[var(--loom-accent)]">
              <Bot className="h-4 w-4" />
            </span>
            <ToneBadge tone="accent">推荐</ToneBadge>
          </div>
          <div className="mt-3 text-sm font-semibold">入口 ① AI 协作一键配置</div>
          <p className="mt-1 text-xs text-[var(--loom-text-muted)]">
            一键复制简化 Prompt 并配合本机 loom mcp，让你的 AI 帮你生成 Adapter YAML 规则。
          </p>
        </button>

        <button
          type="button"
          onClick={() => setEntryMode("wizard")}
          className={`cursor-pointer rounded-2xl border p-4 text-left transition-all ${
            entryMode === "wizard"
              ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)]/50 ring-1 ring-[var(--loom-accent)]"
              : "loom-surface hover:border-[var(--loom-border-strong)]"
          }`}
        >
          <div className="flex items-center justify-between">
            <span className="flex h-8 w-8 items-center justify-center rounded-xl bg-[var(--loom-info-soft)] text-[var(--loom-info)]">
              <FolderSearch className="h-4 w-4" />
            </span>
            <ToneBadge tone="info">可视化向导</ToneBadge>
          </div>
          <div className="mt-3 text-sm font-semibold">入口 ② 目录只读嗅探向导</div>
          <p className="mt-1 text-xs text-[var(--loom-text-muted)]">
            输入目标目录执行只读 inspect，自动过滤凭据与 WAL，一键「保存并生效」。
          </p>
        </button>

        <button
          type="button"
          onClick={() => setEntryMode("editor")}
          className={`cursor-pointer rounded-2xl border p-4 text-left transition-all ${
            entryMode === "editor"
              ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)]/50 ring-1 ring-[var(--loom-accent)]"
              : "loom-surface hover:border-[var(--loom-border-strong)]"
          }`}
        >
          <div className="flex items-center justify-between">
            <span className="flex h-8 w-8 items-center justify-center rounded-xl bg-[var(--loom-success-soft)] text-[var(--loom-success)]">
              <Code2 className="h-4 w-4" />
            </span>
            <ToneBadge tone="neutral">CodeMirror 6</ToneBadge>
          </div>
          <div className="mt-3 text-sm font-semibold">入口 ③ 手动双模式编辑器</div>
          <p className="mt-1 text-xs text-[var(--loom-text-muted)]">
            表单 ↔ YAML 源码双向无损同步，实时校验并直接「保存并生效」。
          </p>
        </button>
      </div>

      {entryMode === "ai" && (
        <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
          <div className="xl:col-span-6">
            <PanelCard
              title="简化版 AI 协作配置提示词"
              subtitle="直接复制发给你的编码 Agent，生成后粘贴到双模式编辑器一键保存即可生效。"
              actions={
                <CopyActionButton
                  variant="primary"
                  size="sm"
                  label="一键复制给 Agent"
                  text={AI_COLLAB_ADAPTER_PROMPT}
                  onCopied={() =>
                    pushToast({
                      tone: "success",
                      title: "已复制 AI 协作配置指令"
                    })
                  }
                />
              }
            >
              <pre className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 text-xs leading-relaxed whitespace-pre-wrap text-[var(--loom-text-secondary)]">
                {AI_COLLAB_ADAPTER_PROMPT}
              </pre>
            </PanelCard>
          </div>

          <div className="xl:col-span-6">
            <PanelCard
              title="本机 loom mcp 工具接入"
              subtitle="按需 stdio 方式接入任意支持 MCP 的客户端，零常驻额外端口。"
            >
              <div className="space-y-3 text-xs">
                <div className="flex items-center justify-between">
                  <span className="font-semibold">启动命令</span>
                  <ToneBadge tone="success" dot>
                    stdio 就绪
                  </ToneBadge>
                </div>
                <div className="flex items-center justify-between rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2 font-mono text-[11px]">
                  <span>{data?.mcpStatus.commandTemplate ?? "loom mcp --mode adapter"}</span>
                  <CopyActionButton
                    text={data?.mcpStatus.commandTemplate ?? "loom mcp --mode adapter"}
                    label="复制命令"
                    size="sm"
                    variant="ghost"
                  />
                </div>
                <div>
                  <div className="mb-1.5 text-[11px] text-[var(--loom-text-muted)]">可用 MCP 工具</div>
                  <div className="flex flex-wrap gap-1.5">
                    {(data?.mcpStatus.enabledTools ?? []).map((tool) => (
                      <ToneBadge key={tool} tone="neutral" className="font-mono text-[10px]">
                        {tool}
                      </ToneBadge>
                    ))}
                  </div>
                </div>
                <div className="flex justify-end border-t border-[var(--loom-border)] pt-3">
                  <ActionButton size="sm" variant="primary" onClick={() => setEntryMode("editor")}>
                    <Code2 className="h-3.5 w-3.5" />
                    <span>前往双模式编辑器粘贴并保存</span>
                  </ActionButton>
                </div>
              </div>
            </PanelCard>
          </div>
        </div>
      )}

      {entryMode === "wizard" && (
        <PanelCard
          title="入口 ② 目录只读嗅探向导（inspect → 一键保存并生效）"
          subtitle="只读探测目标目录结构，自动排除登录凭据与活跃 WAL，无需审批票据即可保存激活。"
        >
          <div className="space-y-4 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <input
                type="text"
                value={inspectPath}
                onChange={(e) => setInspectPath(e.target.value)}
                placeholder="输入 Agent 数据目录，例如 /Users/alice/.demo-cli-agent"
                className="min-w-[260px] flex-1 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2 font-mono text-xs focus:border-[var(--loom-accent)] focus:outline-none"
              />
              <ActionButton
                variant="secondary"
                size="sm"
                onClick={() => setInspectPath("/Users/alice/.demo-cli-agent")}
              >
                <span>示例 JSONL 目录</span>
              </ActionButton>
              <ActionButton
                variant="secondary"
                size="sm"
                onClick={() => setInspectPath("/Users/alice/.demo-ide-db")}
              >
                <span>示例 SQLite 目录</span>
              </ActionButton>
              <ActionButton
                variant="primary"
                disabled={inspectMutation.isPending}
                onClick={() => void handleRunInspect()}
              >
                <FolderSearch className="h-3.5 w-3.5" />
                <span>{inspectMutation.isPending ? "嗅探中..." : "执行只读 Inspect"}</span>
              </ActionButton>
            </div>

            {inspectResult && (
              <div className="space-y-4">
                <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
                  <div className="rounded-2xl border border-[var(--loom-success)]/30 bg-[var(--loom-success-soft)]/60 p-3.5">
                    <div className="mb-2 flex items-center justify-between">
                      <span className="flex items-center gap-1.5 font-semibold text-[var(--loom-success)]">
                        <ShieldCheck className="h-4 w-4" />
                        可采集结构发现
                      </span>
                      <span className="font-mono text-[10px] text-[var(--loom-text-muted)]">
                        {inspectResult.inspectionId}
                      </span>
                    </div>
                    <div className="space-y-2">
                      {inspectResult.findings.map((finding) => {
                        const checked = selectedFindings.includes(finding.findingId);
                        return (
                          <label
                            key={finding.findingId}
                            className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-2.5"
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
                              className="mt-0.5 accent-[var(--loom-accent)]"
                            />
                            <div className="min-w-0 flex-1">
                              <div className="flex flex-wrap items-center gap-1.5">
                                <span className="font-mono font-semibold">{finding.kind}</span>
                                <ToneBadge tone="accent" className="font-mono text-[10px]">
                                  {finding.recommendedBlock}
                                </ToneBadge>
                                <ToneBadge tone="neutral">置信度: {finding.confidence}</ToneBadge>
                              </div>
                              <div className="mt-1 space-y-0.5 font-mono text-[11px] text-[var(--loom-text-secondary)]">
                                {finding.safeSelectors.map((sel) => (
                                  <div key={sel}>• {sel}</div>
                                ))}
                              </div>
                            </div>
                          </label>
                        );
                      })}
                    </div>
                  </div>

                  <div className="rounded-2xl border border-[var(--loom-danger)]/30 bg-[var(--loom-danger-soft)]/60 p-3.5">
                    <div className="mb-2 flex items-center gap-1.5 font-semibold text-[var(--loom-danger)]">
                      <ShieldAlert className="h-4 w-4" />
                      默认自动排除项
                    </div>
                    <div className="space-y-2">
                      {inspectResult.deniedCategories.map((denied) => (
                        <div
                          key={denied.category}
                          className="rounded-xl border border-[var(--loom-danger)]/20 bg-[var(--loom-surface)] p-2.5"
                        >
                          <div className="font-mono font-semibold text-[var(--loom-danger)]">
                            {denied.category}
                          </div>
                          <p className="mt-0.5 text-[11px] text-[var(--loom-text-secondary)]">
                            {denied.reason}
                          </p>
                        </div>
                      ))}
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2">
                  <ActionButton
                    variant="secondary"
                    onClick={() => {
                      handleYamlEdit(inspectResult.suggestedYaml);
                      setEditorAgentDataDir(inspectPath);
                      setEntryMode("editor");
                    }}
                  >
                    <Code2 className="h-3.5 w-3.5" />
                    <span>转入双模式编辑器微调</span>
                  </ActionButton>
                  <ActionButton
                    variant="primary"
                    disabled={selectedFindings.length === 0 || saveMutation.isPending}
                    onClick={() => void handleWizardSaveDirect()}
                  >
                    <CheckCircle2 className="h-3.5 w-3.5" />
                    <span>{saveMutation.isPending ? "保存中..." : "保存并生效"}</span>
                  </ActionButton>
                </div>
              </div>
            )}
          </div>
        </PanelCard>
      )}

      {entryMode === "editor" && (
        <PanelCard
          title="入口 ③ 手动双模式编辑器（表单 ↔ CodeMirror 6 YAML 双向同步）"
          subtitle="点击「保存并生效」直接通过后端校验并立即激活，无需审批票据。"
          actions={
            <div className="flex flex-wrap items-center gap-2">
              <ActionButton size="sm" variant="secondary" onClick={handleImportExternalRecipe}>
                <FileUp className="h-3.5 w-3.5" />
                <span>导入示例配方</span>
              </ActionButton>
              <ActionButton
                size="sm"
                variant="secondary"
                disabled={validateMutation.isPending}
                onClick={() => void handleValidateEditor()}
              >
                <span>Validate 校验</span>
              </ActionButton>
              <ActionButton
                size="sm"
                variant="secondary"
                disabled={dryRunMutation.isPending}
                onClick={() => void handleDryRunEditor()}
              >
                <PlayCircle className="h-3.5 w-3.5" />
                <span>Dry-Run 预览</span>
              </ActionButton>
              <ActionButton
                size="sm"
                variant="primary"
                disabled={saveMutation.isPending || Boolean(yamlParseWarning)}
                onClick={() => void handleSaveEditorDirect()}
              >
                <Save className="h-3.5 w-3.5" />
                <span>{saveMutation.isPending ? "保存中..." : "保存并生效"}</span>
              </ActionButton>
            </div>
          }
        >
          {externalImportNotice && (
            <div className="mb-3 flex items-center gap-2 rounded-xl border border-[var(--loom-info)]/35 bg-[var(--loom-info-soft)] px-3 py-2 text-xs text-[var(--loom-info)]">
              <AlertTriangle className="h-4 w-4 shrink-0" />
              <span>已载入外部示例配方，请核对逻辑根与字段映射后点击「保存并生效」。</span>
            </div>
          )}

          <div className="mb-4 flex flex-wrap items-center gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-2.5 text-xs">
            <span className="shrink-0 font-medium text-[var(--loom-text-secondary)]">
              Agent 数据目录（可选）：
            </span>
            <input
              type="text"
              value={editorAgentDataDir}
              onChange={(e) => setEditorAgentDataDir(e.target.value)}
              placeholder="留空则沿用已绑定目录，或填写例如 /Users/alice/.demo-cli-agent"
              className="min-w-[240px] flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 py-1 font-mono text-xs focus:border-[var(--loom-accent)] focus:outline-none"
            />
          </div>

          <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
            <div className="space-y-3 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55 p-3.5 text-xs xl:col-span-5">
              <div className="font-semibold text-[var(--loom-text)]">可视化积木表单</div>

              <div className="grid grid-cols-2 gap-2.5">
                <label className="space-y-1">
                  <span className="text-[11px] text-[var(--loom-text-muted)]">Adapter ID (slug)</span>
                  <input
                    value={formState.id}
                    onChange={(e) => handleFormPatch({ id: e.target.value })}
                    className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 py-1.5 font-mono text-xs"
                  />
                </label>

                <label className="space-y-1">
                  <span className="text-[11px] text-[var(--loom-text-muted)]">逻辑根 ID</span>
                  <input
                    value={formState.rootId}
                    onChange={(e) => handleFormPatch({ rootId: e.target.value })}
                    className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 py-1.5 font-mono text-xs"
                  />
                </label>
              </div>

              <div className="grid grid-cols-2 gap-2.5">
                <label className="space-y-1">
                  <span className="text-[11px] text-[var(--loom-text-muted)]">来源别名</span>
                  <input
                    value={formState.sourceId}
                    onChange={(e) => handleFormPatch({ sourceId: e.target.value })}
                    className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 py-1.5 font-mono text-xs"
                  />
                </label>

                <label className="space-y-1">
                  <span className="text-[11px] text-[var(--loom-text-muted)]">主积木类型</span>
                  <select
                    value={formState.sourceKind}
                    onChange={(e) =>
                      handleFormPatch({
                        sourceKind: e.target.value as AdapterFormModel["sourceKind"]
                      })
                    }
                    className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 py-1.5 text-xs"
                  >
                    <option value="textLog">TextLogBlock (textLog)</option>
                    <option value="sqliteSlice">SqliteSliceBlock (sqliteSlice)</option>
                    <option value="workspaceAssets">WorkspaceAssetBlock (workspaceAssets)</option>
                  </select>
                </label>
              </div>

              {formState.sourceKind === "textLog" && (
                <div className="space-y-2.5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-3">
                  <div className="grid grid-cols-2 gap-2">
                    <label className="space-y-1">
                      <span className="text-[11px] text-[var(--loom-text-muted)]">编码格式</span>
                      <select
                        value={formState.textEncoding}
                        onChange={(e) =>
                          handleFormPatch({
                            textEncoding: e.target.value as "jsonl" | "utf8-lines"
                          })
                        }
                        className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1 text-xs"
                      >
                        <option value="jsonl">jsonl</option>
                        <option value="utf8-lines">utf8-lines</option>
                      </select>
                    </label>
                    <label className="space-y-1">
                      <span className="text-[11px] text-[var(--loom-text-muted)]">相对 Glob</span>
                      <input
                        value={formState.globPattern}
                        onChange={(e) => handleFormPatch({ globPattern: e.target.value })}
                        className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1 font-mono text-xs"
                      />
                    </label>
                  </div>
                  {formState.textEncoding === "jsonl" && (
                    <div className="grid grid-cols-2 gap-2">
                      <label className="space-y-1">
                        <span className="text-[11px] text-[var(--loom-text-muted)]">sessionId Pointer</span>
                        <input
                          value={formState.sessionIdPointer}
                          onChange={(e) => handleFormPatch({ sessionIdPointer: e.target.value })}
                          className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1 font-mono text-xs"
                        />
                      </label>
                      <label className="space-y-1">
                        <span className="text-[11px] text-[var(--loom-text-muted)]">text Pointer</span>
                        <input
                          value={formState.textPointer}
                          onChange={(e) => handleFormPatch({ textPointer: e.target.value })}
                          className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1 font-mono text-xs"
                        />
                      </label>
                    </div>
                  )}
                </div>
              )}

              {formState.sourceKind === "sqliteSlice" && (
                <div className="space-y-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-3">
                  <label className="block space-y-1">
                    <span className="text-[11px] text-[var(--loom-text-muted)]">精确数据库相对路径（跳过 WAL）</span>
                    <input
                      value={formState.sqlitePathSegments}
                      onChange={(e) => handleFormPatch({ sqlitePathSegments: e.target.value })}
                      className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1 font-mono text-xs"
                    />
                  </label>
                  <div className="grid grid-cols-2 gap-2">
                    <label className="space-y-1">
                      <span className="text-[11px] text-[var(--loom-text-muted)]">白名单表名</span>
                      <input
                        value={formState.sqliteTableName}
                        onChange={(e) => handleFormPatch({ sqliteTableName: e.target.value })}
                        className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1 font-mono text-xs"
                      />
                    </label>
                    <label className="space-y-1">
                      <span className="text-[11px] text-[var(--loom-text-muted)]">主键列</span>
                      <input
                        value={formState.sqliteKeyColumn}
                        onChange={(e) => handleFormPatch({ sqliteKeyColumn: e.target.value })}
                        className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1 font-mono text-xs"
                      />
                    </label>
                  </div>
                </div>
              )}

              {formState.sourceKind === "workspaceAssets" && (
                <div className="space-y-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-3">
                  <label className="block space-y-1">
                    <span className="text-[11px] text-[var(--loom-text-muted)]">Include Glob</span>
                    <input
                      value={formState.workspaceIncludeGlob}
                      onChange={(e) => handleFormPatch({ workspaceIncludeGlob: e.target.value })}
                      className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1 font-mono text-xs"
                    />
                  </label>
                  <label className="flex cursor-pointer items-center gap-2 pt-1">
                    <input
                      type="checkbox"
                      checked={formState.gitWip}
                      onChange={(e) => handleFormPatch({ gitWip: e.target.checked })}
                      className="accent-[var(--loom-accent)]"
                    />
                    <span>启用 Git Worktree WIP 检查点采集</span>
                  </label>
                </div>
              )}

              <div className="grid grid-cols-3 gap-2">
                <label className="space-y-1">
                  <span className="text-[11px] text-[var(--loom-text-muted)]">单条上限 (B)</span>
                  <input
                    type="number"
                    min={1024}
                    max={1048576}
                    value={formState.maxRecordBytes}
                    onChange={(e) =>
                      handleFormPatch({ maxRecordBytes: Number(e.target.value) || 65536 })
                    }
                    className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2 py-1 font-mono text-xs"
                  />
                </label>
                <label className="space-y-1">
                  <span className="text-[11px] text-[var(--loom-text-muted)]">扫描上限</span>
                  <input
                    type="number"
                    min={1}
                    max={100000}
                    value={formState.maxScanFiles}
                    onChange={(e) =>
                      handleFormPatch({ maxScanFiles: Number(e.target.value) || 10000 })
                    }
                    className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2 py-1 font-mono text-xs"
                  />
                </label>
                <label className="space-y-1">
                  <span className="text-[11px] text-[var(--loom-text-muted)]">保留快照数</span>
                  <input
                    type="number"
                    min={1}
                    max={1000}
                    value={formState.rollbackSnapshots}
                    onChange={(e) =>
                      handleFormPatch({ rollbackSnapshots: Number(e.target.value) || 10 })
                    }
                    className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2 py-1 font-mono text-xs"
                  />
                </label>
              </div>

              <div className="flex flex-wrap gap-4 pt-1">
                <label className="flex cursor-pointer items-center gap-2">
                  <input
                    type="checkbox"
                    checked={formState.graphEnabled}
                    onChange={(e) => handleFormPatch({ graphEnabled: e.target.checked })}
                    className="accent-[var(--loom-accent)]"
                  />
                  <span>AgentGraphBlock</span>
                </label>
                <label className="flex cursor-pointer items-center gap-2">
                  <input
                    type="checkbox"
                    checked={formState.handoffEnabled}
                    onChange={(e) => handleFormPatch({ handoffEnabled: e.target.checked })}
                    className="accent-[var(--loom-accent)]"
                  />
                  <span>UhlHandoffBlock</span>
                </label>
              </div>
            </div>

            <div className="space-y-2 xl:col-span-7">
              <div className="flex items-center justify-between text-xs">
                <span className="font-semibold">CodeMirror 6 YAML 源码（实时同步左侧表单）</span>
                {yamlParseWarning ? (
                  <ToneBadge tone="danger">YAML 语法错误</ToneBadge>
                ) : (
                  <ToneBadge tone="success">CST 同步正常</ToneBadge>
                )}
              </div>
              <YamlCodeEditor value={editorYaml} onChange={handleYamlEdit} heightClass="h-80" />
              {yamlParseWarning && (
                <p className="text-xs text-[var(--loom-danger)]">{yamlParseWarning}</p>
              )}
            </div>
          </div>

          {validateRes && (
            <div
              className={`mt-4 rounded-xl border p-3 text-xs ${
                validateRes.valid
                  ? "border-[var(--loom-success)]/30 bg-[var(--loom-success-soft)]"
                  : "border-[var(--loom-danger)]/30 bg-[var(--loom-danger-soft)]"
              }`}
            >
              <div className="font-semibold">
                {validateRes.valid
                  ? `Schema 校验通过 · configDigest: ${shortDigest(validateRes.configDigest ?? "")}`
                  : `校验未通过（发现 ${validateRes.issues.length} 项问题）`}
              </div>
              {validateRes.issues.length > 0 && (
                <ul className="mt-1.5 space-y-1">
                  {validateRes.issues.map((issue, idx) => (
                    <li key={`${issue.code}-${idx}`} className="font-mono text-[11px]">
                      [{issue.code}] {issue.pointer ? `${issue.pointer}: ` : ""}
                      {issue.message}
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )}

          {editorDryRun && (
            <div className="mt-4 space-y-3 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-4 text-xs">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="font-semibold">
                  {editorDryRun.planId
                    ? `Dry-Run 预览通过 · 摘要 ${shortDigest(editorDryRun.configDigest)}`
                    : "Dry-Run 发现阻断项"}
                </div>
                <ToneBadge tone={editorDryRun.planId ? "success" : "danger"}>
                  {editorDryRun.planId ? "可直接保存生效" : "需修复"}
                </ToneBadge>
              </div>
              {editorDryRun.issues.length > 0 && (
                <ul className="space-y-1 text-[var(--loom-danger)]">
                  {editorDryRun.issues.map((issue, idx) => (
                    <li key={`${issue.code}-${idx}`}>
                      [{issue.code}] {issue.message}
                    </li>
                  ))}
                </ul>
              )}
              {editorDryRun.changes.length > 0 && (
                <div className="flex flex-wrap gap-1.5">
                  {editorDryRun.changes.map((chg) => (
                    <ToneBadge key={chg.pointer} tone="neutral" className="font-mono text-[10px]">
                      {chg.action} {chg.pointer}
                    </ToneBadge>
                  ))}
                </div>
              )}
              {editorDryRun.planId && (
                <div className="flex justify-end">
                  <ActionButton
                    variant="primary"
                    disabled={saveMutation.isPending}
                    onClick={() => void handleSaveEditorDirect()}
                  >
                    <Save className="h-3.5 w-3.5" />
                    <span>保存并生效</span>
                  </ActionButton>
                </div>
              )}
            </div>
          )}
        </PanelCard>
      )}
    </div>
  );
}
