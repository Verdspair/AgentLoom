import {
  AlertTriangle,
  Bot,
  Boxes,
  CheckCircle2,
  Code2,
  FileUp,
  FolderSearch,
  PlayCircle,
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
  useApplyAdapterMutation,
  useApproveDraftMutation,
  useDeleteAdapterMutation,
  useDryRunAdapterMutation,
  useInspectAdapterMutation,
  useValidateAdapterMutation
} from "../hooks/useLoomApi";
import { createOperationId, shortDigest } from "../lib/format";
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
  { id: "SqliteSliceBlock", title: "数据库安全切片", desc: "只读快照表列白名单，禁碰 WAL" },
  { id: "WorkspaceAssetBlock", title: "工作区与资产", desc: "普通文件、WIP 与全局 Skills/Rules" },
  { id: "AgentGraphBlock", title: "多代理关联图", desc: "父子代理任务树与产物引用" },
  { id: "UhlHandoffBlock", title: "统一进度接力", desc: "UHL v1 确定性投影与本机 MCP" }
];

type EntryMode = "ai" | "wizard" | "editor";

export function AdaptersModule() {
  const pushToast = useConsoleStore((s) => s.pushToast);

  const [entryMode, setEntryMode] = useState<EntryMode>("ai");
  const [expandedDraftId, setExpandedDraftId] = useState<string | null>(null);

  const [inspectPath, setInspectPath] = useState("/Users/alice/.demo-cli-agent");
  const [inspectResult, setInspectResult] = useState<InspectResponse | null>(null);
  const [selectedFindings, setSelectedFindings] = useState<string[]>([]);
  const [wizardDryRun, setWizardDryRun] = useState<DryRunResponse | null>(null);
  const [wizardHumanConfirmed, setWizardHumanConfirmed] = useState(false);

  const [editorYaml, setEditorYaml] = useState(DEFAULT_MANUAL_ADAPTER_YAML);
  const [formState, setFormState] = useState<AdapterFormModel>(
    () => extractFormFromYaml(DEFAULT_MANUAL_ADAPTER_YAML).model
  );
  const [yamlParseWarning, setYamlParseWarning] = useState<string | null>(null);
  const [validateRes, setValidateRes] = useState<ValidateAdapterResponse | null>(null);
  const [editorDryRun, setEditorDryRun] = useState<DryRunResponse | null>(null);
  const [editorHumanConfirmed, setEditorHumanConfirmed] = useState(false);
  const [externalImportNotice, setExternalImportNotice] = useState(false);

  const { data } = useAdaptersQuery();
  const inspectMutation = useInspectAdapterMutation();
  const validateMutation = useValidateAdapterMutation();
  const dryRunMutation = useDryRunAdapterMutation();
  const applyMutation = useApplyAdapterMutation();
  const approveDraftMutation = useApproveDraftMutation();
  const deleteMutation = useDeleteAdapterMutation();

  const handleYamlEdit = (nextYaml: string) => {
    setEditorYaml(nextYaml);
    setEditorDryRun(null);
    setEditorHumanConfirmed(false);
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
    setEditorHumanConfirmed(false);
  };

  const handleRunInspect = async () => {
    setWizardDryRun(null);
    setWizardHumanConfirmed(false);
    const res = await inspectMutation.mutateAsync(inspectPath);
    setInspectResult(res);
    setSelectedFindings(res.findings.map((f) => f.findingId));
  };

  const handleWizardDryRun = async () => {
    if (!inspectResult) {
      return;
    }
    const res = await dryRunMutation.mutateAsync({
      configYaml: inspectResult.suggestedYaml,
      baseRevision: null
    });
    setWizardDryRun(res);
    setWizardHumanConfirmed(false);
  };

  const handleWizardApply = async () => {
    if (!inspectResult || !wizardDryRun?.planId) {
      return;
    }
    try {
      const applied = await applyMutation.mutateAsync({
        planId: wizardDryRun.planId,
        configDigest: wizardDryRun.configDigest,
        baseRevision: wizardDryRun.baseRevision,
        configYaml: inspectResult.suggestedYaml,
        humanConfirmed: wizardHumanConfirmed,
        operationId: createOperationId("wizard_apply")
      });
      setWizardDryRun(null);
      setWizardHumanConfirmed(false);
      pushToast({
        tone: "success",
        title: `已批准并激活 Adapter：${applied.adapterId}`,
        detail: `修订摘要 ${shortDigest(applied.revision)}`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "应用失败",
        detail: err instanceof Error ? err.message : "需要人类确认并确保 Dry-Run 计划未过期"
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
    setEditorHumanConfirmed(false);
  };

  const handleApplyEditor = async () => {
    if (!editorDryRun?.planId) {
      return;
    }
    try {
      const applied = await applyMutation.mutateAsync({
        planId: editorDryRun.planId,
        configDigest: editorDryRun.configDigest,
        baseRevision: editorDryRun.baseRevision,
        configYaml: editorYaml,
        humanConfirmed: editorHumanConfirmed,
        operationId: createOperationId("editor_apply")
      });
      setEditorDryRun(null);
      setEditorHumanConfirmed(false);
      pushToast({
        tone: "success",
        title: `已激活 Adapter：${applied.adapterId}`,
        detail: `同源校验与人类批准流水线已完成。`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "激活被拒绝",
        detail: err instanceof Error ? err.message : "请重新运行 Dry-Run 后批准"
      });
    }
  };

  const handleApproveDraft = async (draftId: string) => {
    try {
      const applied = await approveDraftMutation.mutateAsync(draftId);
      pushToast({
        tone: "success",
        title: `草案已批准并生效：${applied.adapterId}`,
        detail: `修订 ${shortDigest(applied.revision)}`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "审批失败",
        detail: err instanceof Error ? err.message : "草案审批未通过"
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
      tone: "warn",
      title: "已载入外部示例配方至双模式编辑器",
      detail: "外部配方无额外权限，未直接启用；必须先通过校验、Dry-Run 与人工批准。"
    });
  };

  const adapters = data?.adapters ?? [];
  const drafts = data?.drafts ?? [];

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight sm:text-xl">Agent 适配中心</h1>
          <p className="text-xs text-[var(--loom-text-muted)]">
            零厂商绑定预设内核 · 通过 5 大正交积木与三条同源入口接入任意 CLI / IDE / 自研 Agent。
          </p>
        </div>
        <div className="flex items-center gap-2">
          <ToneBadge tone="neutral">已激活 Adapter: {adapters.length}</ToneBadge>
          <ToneBadge tone={data?.mcpStatus.ready ? "success" : "warn"} dot>
            loom mcp ({data?.mcpStatus.transport ?? "stdio"}): {data?.mcpStatus.ready ? "就绪" : "未就绪"}
          </ToneBadge>
        </div>
      </div>

      {adapters.length === 0 ? (
        <PanelCard
          title="零预设干净空态 · 自由组合 5 大正交通用积木"
          subtitle="内核不硬编码任何厂商目录或内置预设列表；所有三条入口共享同一套 Schema 校验、安全红线拦截、Dry-Run 与人类批准票据。"
        >
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-5">
            {ORTHOGONAL_BLOCKS.map((block) => (
              <div
                key={block.id}
                className="loom-surface-subtle rounded-xl p-3"
              >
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
          subtitle="修改任何采集拓扑均须重新执行 Dry-Run 与本机人类批准。"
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
            复制无隐私标准 Prompt 给你的 Agent，由其经本机 MCP 提交待审草案，人类复核后批准生效。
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
          <div className="mt-3 text-sm font-semibold">入口 ② 图形智能嗅探向导</div>
          <p className="mt-1 text-xs text-[var(--loom-text-muted)]">
            输入或选择目标目录，只读 inspect 自动标红凭据/WAL、标绿可采集投影，经 Dry-Run 后批准。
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
            可视化表单 ↔ YAML 源码双向无损同步（保注释），实时 validate / dry-run 与外部配方导入。
          </p>
        </button>
      </div>

      {entryMode === "ai" && (
        <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
          <div className="space-y-4 xl:col-span-5">
            <PanelCard
              title="无隐私标准协作提示词（对齐 adapter-schema.md）"
              subtitle="不含真实会话、物理路径、Token 或凭据；禁止 Agent 自动 apply。"
              actions={
                <CopyActionButton
                  variant="primary"
                  size="sm"
                  label="一键复制给 Agent"
                  text={AI_COLLAB_ADAPTER_PROMPT}
                  onCopied={() =>
                    pushToast({
                      tone: "success",
                      title: "已复制标准 AI 协作配置指令"
                    })
                  }
                />
              }
            >
              <pre className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 text-xs leading-relaxed whitespace-pre-wrap text-[var(--loom-text-secondary)]">
                {AI_COLLAB_ADAPTER_PROMPT}
              </pre>

              <div className="mt-4 space-y-2 rounded-xl bg-[var(--loom-surface-subtle)] p-3 text-xs">
                <div className="flex items-center justify-between">
                  <span className="font-semibold">本机 MCP 工具就绪状态</span>
                  <ToneBadge tone="success" dot>
                    按需 stdio · 零常驻端口
                  </ToneBadge>
                </div>
                <div className="flex items-center justify-between rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 py-1.5 font-mono text-[11px]">
                  <span>{data?.mcpStatus.commandTemplate ?? "loom mcp --stdio"}</span>
                  <CopyActionButton
                    text={data?.mcpStatus.commandTemplate ?? "loom mcp --stdio"}
                    label="复制命令"
                    size="sm"
                    variant="ghost"
                  />
                </div>
                <div className="flex flex-wrap gap-1.5 pt-1">
                  {(data?.mcpStatus.enabledTools ?? []).map((tool) => (
                    <ToneBadge key={tool} tone="neutral" className="font-mono text-[10px]">
                      {tool}
                    </ToneBadge>
                  ))}
                </div>
                {data?.mcpStatus.lastToolCallSummary && (
                  <p className="text-[11px] text-[var(--loom-text-muted)]">
                    最近调用：{data.mcpStatus.lastToolCallSummary}
                  </p>
                )}
              </div>
            </PanelCard>
          </div>

          <div className="xl:col-span-7">
            <PanelCard
              title={`待审配置草案队列 (${drafts.length})`}
              subtitle="来自 MCP propose_adapter，尚未生效；请核对红绿路径与风险差异后由人类批准 Apply。"
            >
              {drafts.length === 0 ? (
                <div className="rounded-2xl border border-dashed border-[var(--loom-border)] p-8 text-center text-xs text-[var(--loom-text-muted)]">
                  当前没有待审草案。你可以复制左侧指令给 Agent 生成草案，或切换到入口 ② / ③ 配置。
                </div>
              ) : (
                <div className="space-y-3">
                  {drafts.map((draft) => {
                    const expanded = expandedDraftId === draft.draftId;
                    return (
                      <div
                        key={draft.draftId}
                        className="rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/65 p-4 text-xs"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="font-mono text-sm font-semibold">
                              {draft.adapterId}
                            </span>
                            <ToneBadge tone="warn">待人工批准</ToneBadge>
                            <span className="font-mono text-[11px] text-[var(--loom-text-muted)]">
                              planId: {draft.planId}
                            </span>
                          </div>
                          <div className="flex flex-wrap gap-1">
                            {draft.blocks.map((block) => (
                              <ToneBadge key={block} tone="accent" className="font-mono text-[10px]">
                                {block}
                              </ToneBadge>
                            ))}
                          </div>
                        </div>

                        <div className="mt-3 grid grid-cols-1 gap-2.5 md:grid-cols-2">
                          <div className="rounded-xl border border-[var(--loom-success)]/25 bg-[var(--loom-success-soft)] p-2.5">
                            <div className="flex items-center gap-1.5 font-semibold text-[var(--loom-success)]">
                              <ShieldCheck className="h-3.5 w-3.5" />
                              <span>绿标允许投影范围</span>
                            </div>
                            <ul className="mt-1.5 space-y-1 font-mono text-[11px] text-[var(--loom-text-secondary)]">
                              {draft.allowedSelectors.map((sel) => (
                                <li key={sel}>• {sel}</li>
                              ))}
                            </ul>
                          </div>

                          <div className="rounded-xl border border-[var(--loom-danger)]/25 bg-[var(--loom-danger-soft)] p-2.5">
                            <div className="flex items-center gap-1.5 font-semibold text-[var(--loom-danger)]">
                              <ShieldAlert className="h-3.5 w-3.5" />
                              <span>红标已自动拦截类别</span>
                            </div>
                            <ul className="mt-1.5 space-y-1 text-[11px] text-[var(--loom-text-secondary)]">
                              {draft.deniedCategories.map((cat) => (
                                <li key={cat}>• {cat}</li>
                              ))}
                            </ul>
                          </div>
                        </div>

                        <div className="mt-3 space-y-1">
                          <div className="font-medium text-[var(--loom-text)]">
                            Dry-Run 变更风险摘要
                          </div>
                          <div className="flex flex-wrap gap-1.5">
                            {draft.changes.map((chg) => (
                              <ToneBadge
                                key={chg.pointer}
                                tone={chg.risk === "ordinary" ? "neutral" : "warn"}
                                className="font-mono text-[10px]"
                              >
                                {chg.action} {chg.pointer} ({chg.risk})
                              </ToneBadge>
                            ))}
                          </div>
                        </div>

                        {expanded && (
                          <div className="mt-3">
                            <YamlCodeEditor
                              value={draft.configYaml}
                              readOnly
                              heightClass="h-56"
                            />
                          </div>
                        )}

                        <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-[var(--loom-border)] pt-3">
                          <ActionButton
                            size="sm"
                            variant="ghost"
                            onClick={() =>
                              setExpandedDraftId(expanded ? null : draft.draftId)
                            }
                          >
                            <span>{expanded ? "收起完整 YAML" : "展开完整 YAML 审阅"}</span>
                          </ActionButton>
                          <div className="flex items-center gap-2">
                            <ActionButton
                              size="sm"
                              variant="danger"
                              onClick={() => void handleDeleteAdapter(draft.draftId)}
                            >
                              <span>拒绝并丢弃</span>
                            </ActionButton>
                            <ActionButton
                              size="sm"
                              variant="primary"
                              disabled={approveDraftMutation.isPending}
                              onClick={() => void handleApproveDraft(draft.draftId)}
                            >
                              <CheckCircle2 className="h-3.5 w-3.5" />
                              <span>批准并应用到本机</span>
                            </ActionButton>
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </PanelCard>
          </div>
        </div>
      )}

      {entryMode === "wizard" && (
        <PanelCard
          title="入口 ② 图形智能嗅探向导（inspect → 勾选投影 → dry-run → 批准应用）"
          subtitle="只读探测目标目录，绝不输出真实聊天正文、绝对路径或凭据样例。"
        >
          <div className="space-y-4 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <input
                type="text"
                value={inspectPath}
                onChange={(e) => setInspectPath(e.target.value)}
                placeholder="输入虚构或已授权 Agent 数据目录，例如 /Users/alice/.demo-cli-agent"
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
                <span>示例 SQLite 混库目录</span>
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
                        绿标结构发现（勾选要纳入的投影）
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
                      红标已拦截高危类别（硬拒绝，不可放宽）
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
                      setEntryMode("editor");
                    }}
                  >
                    <Code2 className="h-3.5 w-3.5" />
                    <span>转入双模式编辑器微调</span>
                  </ActionButton>
                  <ActionButton
                    variant="primary"
                    disabled={selectedFindings.length === 0 || dryRunMutation.isPending}
                    onClick={() => void handleWizardDryRun()}
                  >
                    <PlayCircle className="h-3.5 w-3.5" />
                    <span>执行 Dry-Run 差异预演</span>
                  </ActionButton>
                </div>

                {wizardDryRun && (
                  <div className="space-y-3 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-4">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="font-semibold">
                        Dry-Run 预演通过 · planId:{" "}
                        <code className="font-mono">{wizardDryRun.planId}</code>
                      </div>
                      <ToneBadge tone="success">
                        摘要 {shortDigest(wizardDryRun.configDigest)}
                      </ToneBadge>
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {wizardDryRun.changes.map((chg) => (
                        <ToneBadge key={chg.pointer} tone="warn" className="font-mono text-[10px]">
                          {chg.action} {chg.pointer} ({chg.risk})
                        </ToneBadge>
                      ))}
                    </div>
                    <label className="flex cursor-pointer items-center gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-2.5">
                      <input
                        type="checkbox"
                        checked={wizardHumanConfirmed}
                        onChange={(e) => setWizardHumanConfirmed(e.target.checked)}
                        className="accent-[var(--loom-accent)]"
                      />
                      <span>我已核对绿标采集投影与红标硬拦截结果，签发本机人类批准票据并应用。</span>
                    </label>
                    <div className="flex justify-end">
                      <ActionButton
                        variant="primary"
                        disabled={!wizardHumanConfirmed || applyMutation.isPending}
                        onClick={() => void handleWizardApply()}
                      >
                        <CheckCircle2 className="h-3.5 w-3.5" />
                        <span>批准并激活 Adapter</span>
                      </ActionButton>
                    </div>
                  </div>
                )}
              </div>
            )}
          </div>
        </PanelCard>
      )}

      {entryMode === "editor" && (
        <PanelCard
          title="入口 ③ 手动双模式编辑器（可视化表单 ↔ CodeMirror 6 YAML 双向无损同步）"
          subtitle="底层通过 eemeli/yaml 文档树局部更新，切换编辑时完整保留你的 # 注释与键顺序。"
          actions={
            <div className="flex flex-wrap items-center gap-2">
              <ActionButton size="sm" variant="secondary" onClick={handleImportExternalRecipe}>
                <FileUp className="h-3.5 w-3.5" />
                <span>导入可选外部配方</span>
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
                variant="primary"
                disabled={dryRunMutation.isPending}
                onClick={() => void handleDryRunEditor()}
              >
                <PlayCircle className="h-3.5 w-3.5" />
                <span>Dry-Run 预演</span>
              </ActionButton>
            </div>
          }
        >
          {externalImportNotice && (
            <div className="mb-3 flex items-center gap-2 rounded-xl border border-[var(--loom-warn)]/35 bg-[var(--loom-warn-soft)] px-3 py-2 text-xs text-[var(--loom-warn)]">
              <AlertTriangle className="h-4 w-4 shrink-0" />
              <span>
                当前已载入外部示例配方（<strong>非官方绑定预设</strong>，未自动生效）。必须通过 Schema 校验、红线拦截、Dry-Run 与人工批准后才能启用。
              </span>
            </div>
          )}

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
                    <span className="text-[11px] text-[var(--loom-text-muted)]">精确数据库相对路径（禁 WAL）</span>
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
                  ? `Schema 与安全红线校验通过 · configDigest: ${shortDigest(validateRes.configDigest ?? "")}`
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
                    ? `Dry-Run 计划已生成 · planId: ${editorDryRun.planId}`
                    : "Dry-Run 已被安全规则或校验阻断"}
                </div>
                <ToneBadge tone={editorDryRun.planId ? "success" : "danger"}>
                  {editorDryRun.planId ? "可批准提交" : "阻断"}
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
              {editorDryRun.planId && (
                <>
                  <div className="flex flex-wrap gap-1.5">
                    {editorDryRun.changes.map((chg) => (
                      <ToneBadge key={chg.pointer} tone="warn" className="font-mono text-[10px]">
                        {chg.action} {chg.pointer} ({chg.risk})
                      </ToneBadge>
                    ))}
                  </div>
                  <label className="flex cursor-pointer items-center gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-2.5">
                    <input
                      type="checkbox"
                      checked={editorHumanConfirmed}
                      onChange={(e) => setEditorHumanConfirmed(e.target.checked)}
                      className="accent-[var(--loom-accent)]"
                    />
                    <span>我已审查上述 Dry-Run 差异，确认由本机签发人类批准票据并激活该 Adapter。</span>
                  </label>
                  <div className="flex justify-end">
                    <ActionButton
                      variant="primary"
                      disabled={!editorHumanConfirmed || applyMutation.isPending}
                      onClick={() => void handleApplyEditor()}
                    >
                      <CheckCircle2 className="h-3.5 w-3.5" />
                      <span>批准并 Apply</span>
                    </ActionButton>
                  </div>
                </>
              )}
            </div>
          )}
        </PanelCard>
      )}
    </div>
  );
}
