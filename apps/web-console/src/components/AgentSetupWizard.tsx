import {
  AlertTriangle,
  ArrowLeft,
  Bot,
  ChevronDown,
  ChevronRight,
  Cpu,
  FileUp,
  FolderOpen,
  FolderSearch,
  Save,
  ShieldCheck
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  useDiscoverLocalAppsMutation,
  useDryRunAdapterMutation,
  usePreviewAppScopeMutation,
  useSaveAdapterMutation,
  useSyncNowMutation,
  useUpdateAdapterScopeMutation,
  useValidateAdapterMutation
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { formatRelativeIso } from "../lib/format";
import { localizeDaemonMessage, useI18n } from "../lib/i18n";
import { canPickNativeDirectory, pickNativeDirectory } from "../lib/nativeDialog";
import {
  DEFAULT_MANUAL_ADAPTER_YAML,
  getAgentSetupPrompt,
  SAMPLE_EXTERNAL_RECIPE_YAML
} from "../lib/prompts";
import {
  createAllFlowRule,
  isZeroSelectionFlowRule,
  stripPrefix,
  withPrefix
} from "../lib/routeHelpers";
import {
  extractFormFromYaml,
  patchYamlWithForm,
  type AdapterFormModel
} from "../lib/yamlBridge";
import { useConsoleStore } from "../store/consoleStore";
import type {
  AdapterSummary,
  AdapterSyncScope,
  AppScopePreviewResponse,
  CatalogSummaryApp,
  DirectedFlowRule,
  DiscoveredLocalApp,
  DryRunResponse,
  SharedAdapterTemplate,
  ValidateAdapterResponse
} from "../types/loom";
import { ActionButton, CopyActionButton, InfoTooltip, SegmentedControl } from "./StatusPrimitives";
import { SyncScopePicker } from "./SyncScopePicker";
import { YamlCodeEditor } from "./YamlCodeEditor";

export type AgentWizardStep = "pick_app" | "choose_scope" | "manual_yaml";
type EditorView = "form" | "yaml";

export type AgentWizardInitial =
  | { kind: "add" }
  | { kind: "scope"; preview: AppScopePreviewResponse; existingAdapter?: AdapterSummary }
  | { kind: "yaml"; configYaml: string; agentDataDir: string };

export function AiAssistRow() {
  const { locale, t } = useI18n();
  const pushToast = useConsoleStore((s) => s.pushToast);
  const [showPreview, setShowPreview] = useState(false);
  const aiCollabPrompt = getAgentSetupPrompt(locale);

  return (
    <div className="space-y-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div className="flex min-w-0 items-center gap-2 text-[13.5px] font-medium text-[var(--loom-text)]">
          <Bot className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
          <span className="truncate">{t("sources.aiPromptTitle")}</span>
          <InfoTooltip text={t("sources.aiAssistTip")} />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <ActionButton variant="ghost" size="sm" onClick={() => setShowPreview((p) => !p)}>
            <span>{showPreview ? t("sources.aiAssistHide") : t("sources.aiAssistPreview")}</span>
          </ActionButton>
          <CopyActionButton
            variant="secondary"
            size="sm"
            label={t("sources.copyPrompt")}
            copiedLabel={t("sources.copiedPrompt")}
            text={aiCollabPrompt}
            onCopied={() => pushToast({ tone: "success", title: t("sources.copiedPrompt") })}
          />
        </div>
      </div>
      {showPreview && (
        <pre className="overflow-x-auto rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3.5 text-xs leading-relaxed whitespace-pre-wrap text-[var(--loom-text-secondary)]">
          {aiCollabPrompt}
        </pre>
      )}
    </div>
  );
}

export function SharedTemplatesList({
  templates,
  onReuse
}: {
  templates: SharedAdapterTemplate[];
  onReuse: (tpl: SharedAdapterTemplate) => void;
}) {
  const { t } = useI18n();
  if (templates.length === 0) {
    return null;
  }
  return (
    <div className="space-y-2.5">
      <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--loom-text-muted)]">
        <span>{t("sources.sharedTitle", { count: templates.length })}</span>
        <InfoTooltip text={t("sources.sharedTip")} />
      </div>
      <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
        {templates.map((tpl) => (
          <div
            key={`${tpl.fromPeerId}-${tpl.id}`}
            className="flex flex-wrap items-center justify-between gap-4 px-4 py-3.5 sm:px-5"
          >
            <div className="min-w-0">
              <div className="truncate text-[14px] font-medium text-[var(--loom-text)]">{tpl.id}</div>
              <div className="mt-0.5 text-xs text-[var(--loom-text-muted)]">
                {t("sources.sharedMeta", { peer: tpl.fromPeerName, count: tpl.sourceCount })}
              </div>
            </div>
            <ActionButton size="sm" variant="secondary" onClick={() => onReuse(tpl)}>
              <span>{t("sources.reuseBtn")}</span>
            </ActionButton>
          </div>
        ))}
      </div>
    </div>
  );
}

export interface AgentSetupWizardProps {
  initial: AgentWizardInitial;
  sharedTemplates: SharedAdapterTemplate[];
  mcpCommandTemplate: string;
  onStepChange: (step: AgentWizardStep) => void;
  onClose: () => void;
}

const INPUT_MONO_CLS =
  "h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none";

function buildFlowRuleFromScope(adapterId: string, existingScope?: AdapterSyncScope): DirectedFlowRule {
  if (existingScope && existingScope.mode === "selected") {
    return {
      enabled: true,
      mode: "selected",
      includeAdapters: [],
      includeWorkspaces: existingScope.includeWorkspaces.map((id) => withPrefix(adapterId, id)),
      includeStandaloneAdapters: existingScope.includeStandalone ? [adapterId] : [],
      includeSessions: existingScope.includeSessions.map((id) => withPrefix(adapterId, id))
    };
  }
  return createAllFlowRule();
}

export function AgentSetupWizard({
  initial,
  sharedTemplates,
  mcpCommandTemplate,
  onStepChange,
  onClose
}: AgentSetupWizardProps) {
  const { locale, t } = useI18n();
  const pushToast = useConsoleStore((s) => s.pushToast);
  const clientRuntime = useMemo(() => detectClientRuntime(), []);
  const canPickDir = clientRuntime.supportsNativeFolderPicker && canPickNativeDirectory();

  const discoverLocalAppsMutation = useDiscoverLocalAppsMutation();
  const previewScopeMutation = usePreviewAppScopeMutation();
  const updateScopeMutation = useUpdateAdapterScopeMutation();
  const validateMutation = useValidateAdapterMutation();
  const dryRunMutation = useDryRunAdapterMutation();
  const saveAdapterMutation = useSaveAdapterMutation();
  const syncNowMutation = useSyncNowMutation();

  const [wizardStep, setWizardStepState] = useState<AgentWizardStep>(() =>
    initial.kind === "scope" ? "choose_scope" : initial.kind === "yaml" ? "manual_yaml" : "pick_app"
  );
  const [showAdvancedSetup, setShowAdvancedSetup] = useState(false);
  const [editorView, setEditorView] = useState<EditorView>(() =>
    initial.kind === "yaml" ? "yaml" : "form"
  );

  const [discoveredApps, setDiscoveredApps] = useState<DiscoveredLocalApp[] | null>(null);
  const [manualDirPath, setManualDirPath] = useState("");
  const [loadingPreviewTarget, setLoadingPreviewTarget] = useState<string | null>(null);

  const [scopePreview, setScopePreview] = useState<AppScopePreviewResponse | null>(() =>
    initial.kind === "scope" ? initial.preview : null
  );
  const [editingScopeAdapterId, setEditingScopeAdapterId] = useState<string | null>(() =>
    initial.kind === "scope" ? initial.existingAdapter?.id ?? null : null
  );
  const [scopeDisplayName, setScopeDisplayName] = useState(() =>
    initial.kind === "scope"
      ? initial.existingAdapter?.syncScope?.displayName?.trim() ||
        initial.existingAdapter?.displayName?.trim() ||
        initial.preview.suggestedDisplayName ||
        initial.preview.suggestedAdapterId
      : ""
  );
  const [wizardFlowRule, setWizardFlowRule] = useState<DirectedFlowRule>(() =>
    initial.kind === "scope"
      ? buildFlowRuleFromScope(initial.preview.suggestedAdapterId, initial.existingAdapter?.syncScope)
      : createAllFlowRule()
  );

  const initialYaml = initial.kind === "yaml" ? initial.configYaml : DEFAULT_MANUAL_ADAPTER_YAML;
  const [editorYaml, setEditorYaml] = useState(initialYaml);
  const [editorAgentDataDir, setEditorAgentDataDir] = useState(() =>
    initial.kind === "yaml" ? initial.agentDataDir : ""
  );
  const [formState, setFormState] = useState<AdapterFormModel>(
    () => extractFormFromYaml(initialYaml, locale).model
  );
  const [yamlParseWarning, setYamlParseWarning] = useState<string | null>(
    () => extractFormFromYaml(initialYaml, locale).parseError
  );
  const [validateRes, setValidateRes] = useState<ValidateAdapterResponse | null>(null);
  const [editorDryRun, setEditorDryRun] = useState<DryRunResponse | null>(null);

  const setWizardStep = useCallback(
    (next: AgentWizardStep) => {
      setWizardStepState(next);
      onStepChange(next);
    },
    [onStepChange]
  );

  useEffect(() => {
    onStepChange(wizardStep);
  }, [onStepChange, wizardStep]);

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

  const handlePreviewAndOpenScope = async (
    directoryPath: string,
    options?: { preferredDisplayName?: string; targetKey?: string }
  ) => {
    const trimmed = directoryPath.trim();
    if (!trimmed) {
      pushToast({
        tone: "warn",
        title: locale === "en" ? "Select or enter a folder first" : "请先选择或输入目录路径"
      });
      return;
    }
    const targetKey = options?.targetKey ?? trimmed;
    setLoadingPreviewTarget(targetKey);
    try {
      const preview = await previewScopeMutation.mutateAsync(trimmed);
      setEditingScopeAdapterId(null);
      setScopePreview(preview);
      setScopeDisplayName(
        options?.preferredDisplayName?.trim() ||
          preview.suggestedDisplayName ||
          preview.suggestedAdapterId
      );
      setWizardFlowRule(createAllFlowRule());
      setWizardStep("choose_scope");
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Failed to scan folder" : "读取目录失败",
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : locale === "en"
              ? "Verify the folder path is valid"
              : "请确认目录路径有效"
      });
    } finally {
      setLoadingPreviewTarget((current) => (current === targetKey ? null : current));
    }
  };

  const handleFindLocalApps = async () => {
    try {
      const res = await discoverLocalAppsMutation.mutateAsync();
      setDiscoveredApps(res.apps ?? []);
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Discovery failed" : "寻找本机应用失败",
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const handleReusePeerTemplate = (tpl: SharedAdapterTemplate) => {
    handleYamlEdit(tpl.configYaml);
    setEditorAgentDataDir("");
    setEditingScopeAdapterId(null);
    setScopePreview(null);
    setEditorView("yaml");
    setWizardStep("manual_yaml");
    pushToast({
      tone: "info",
      title: t("sources.reusedToastTitle", { id: tpl.id }),
      detail: t("sources.reusedToastDetail")
    });
  };

  const previewAsApp = useMemo<CatalogSummaryApp | null>(() => {
    if (!scopePreview) {
      return null;
    }
    const allTimestamps = [
      ...scopePreview.workspaces.map((ws) => ws.latestUpdatedAt),
      ...scopePreview.standaloneSessions.map((s) => s.updatedAt)
    ].filter(Boolean);
    const latestUpdatedAt = allTimestamps.sort((a, b) => Date.parse(b) - Date.parse(a))[0] ?? "";
    return {
      adapterId: scopePreview.suggestedAdapterId,
      displayName:
        scopeDisplayName.trim() ||
        scopePreview.suggestedDisplayName ||
        scopePreview.suggestedAdapterId,
      sessionCount: scopePreview.totalSessions,
      latestUpdatedAt,
      workspaces: scopePreview.workspaces.map((ws) => ({
        workspaceId: ws.workspaceId,
        workspaceName: ws.workspaceName,
        sessionCount: ws.sessionCount,
        latestUpdatedAt: ws.latestUpdatedAt,
        sessions: ws.sessions.map((s) => ({
          sessionRef: s.sessionId,
          recordId: s.sessionId,
          title: s.title,
          workspaceId: s.workspaceId,
          isStandalone: false,
          updatedAt: s.updatedAt
        }))
      })),
      standaloneSessions: scopePreview.standaloneSessions.map((s) => ({
        sessionRef: s.sessionId,
        recordId: s.sessionId,
        title: s.title,
        workspaceId: s.workspaceId,
        isStandalone: true,
        updatedAt: s.updatedAt
      }))
    };
  }, [scopeDisplayName, scopePreview]);

  const isWizardZeroSelection = scopePreview
    ? isZeroSelectionFlowRule(wizardFlowRule, scopePreview.suggestedAdapterId)
    : false;

  const handleSelectPolicy = (nextPolicy: "all" | "selected") => {
    if (nextPolicy === "all") {
      setWizardFlowRule(createAllFlowRule());
      return;
    }
    setWizardFlowRule((prev) => {
      if (prev.mode === "selected") {
        return prev;
      }
      if (!scopePreview) {
        return { ...createAllFlowRule(), mode: "selected" };
      }
      const adapterId = scopePreview.suggestedAdapterId;
      return {
        enabled: true,
        mode: "selected",
        includeAdapters: [],
        includeWorkspaces: scopePreview.workspaces.map((ws) => withPrefix(adapterId, ws.workspaceId)),
        includeStandaloneAdapters: scopePreview.standaloneSessions.length > 0 ? [adapterId] : [],
        includeSessions: []
      };
    });
  };

  const handleSaveScopeStep = async () => {
    if (!scopePreview || isWizardZeroSelection) {
      return;
    }
    const displayName =
      scopeDisplayName.trim() ||
      scopePreview.suggestedDisplayName ||
      scopePreview.suggestedAdapterId;
    const adapterId = scopePreview.suggestedAdapterId;
    const appNodeChecked = wizardFlowRule.includeAdapters.includes(adapterId);
    const syncScope: AdapterSyncScope =
      wizardFlowRule.mode === "all"
        ? {
            mode: "all",
            includeWorkspaces: [],
            includeSessions: [],
            includeStandalone: true,
            displayName
          }
        : appNodeChecked
          ? {
              mode: "selected",
              includeWorkspaces: scopePreview.workspaces.map((ws) => ws.workspaceId),
              includeSessions: [],
              includeStandalone: scopePreview.standaloneSessions.length > 0,
              displayName
            }
          : {
              mode: "selected",
              includeWorkspaces: wizardFlowRule.includeWorkspaces.map((v) => stripPrefix(adapterId, v)),
              includeSessions: wizardFlowRule.includeSessions.map((v) => stripPrefix(adapterId, v)),
              includeStandalone: wizardFlowRule.includeStandaloneAdapters.includes(adapterId),
              displayName
            };

    try {
      if (editingScopeAdapterId) {
        await updateScopeMutation.mutateAsync({ adapterId: editingScopeAdapterId, scope: syncScope });
        onClose();
        void syncNowMutation.mutateAsync().catch(() => {});
        pushToast({ tone: "success", title: t("sources.scopeSaved", { name: displayName }) });
      } else {
        await saveAdapterMutation.mutateAsync({
          configYaml: scopePreview.suggestedYaml,
          agentDataDir: scopePreview.dataDir,
          displayName,
          syncScope
        });
        onClose();
        void syncNowMutation.mutateAsync().catch(() => {});
        pushToast({ tone: "success", title: t("sessions.savedAndSyncing", { id: displayName }) });
      }
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const handleValidateEditor = async () => {
    try {
      setValidateRes(await validateMutation.mutateAsync({ configYaml: editorYaml, baseRevision: null }));
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Validation failed" : "校验失败",
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const handleDryRunEditor = async () => {
    try {
      setEditorDryRun(await dryRunMutation.mutateAsync({ configYaml: editorYaml, baseRevision: null }));
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Dry run failed" : "预演失败",
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const handleSaveEditor = async () => {
    try {
      const saved = await saveAdapterMutation.mutateAsync({
        configYaml: editorYaml,
        agentDataDir: editorAgentDataDir.trim() || undefined
      });
      onClose();
      void syncNowMutation.mutateAsync().catch(() => {});
      pushToast({ tone: "success", title: t("sessions.savedAndSyncing", { id: saved.adapterId }) });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const isSavingScope = updateScopeMutation.isPending || saveAdapterMutation.isPending;

  const renderManualFolderPicker = () => (
    <div className="space-y-2.5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
      <div className="text-xs font-medium text-[var(--loom-text-muted)]">{t("sources.orPickFolder")}</div>
      <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center">
        <input
          type="text"
          value={manualDirPath}
          onChange={(e) => setManualDirPath(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !previewScopeMutation.isPending) {
              e.preventDefault();
              void handlePreviewAndOpenScope(manualDirPath, { targetKey: "__manual__" });
            }
          }}
          placeholder={t("sources.inspectPlaceholder")}
          className="h-10 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
        />
        <div className="flex flex-wrap items-center gap-2">
          {canPickDir && (
            <ActionButton
              variant="secondary"
              onClick={async () => {
                const dir = await pickNativeDirectory(t("common.chooseFolder"));
                if (dir) {
                  setManualDirPath(dir);
                }
              }}
            >
              <FolderOpen className="h-3.5 w-3.5" />
              <span>{t("common.choose")}</span>
            </ActionButton>
          )}
          <ActionButton
            variant={clientRuntime.isMobileClient ? "primary" : "secondary"}
            disabled={previewScopeMutation.isPending || !manualDirPath.trim()}
            onClick={() => void handlePreviewAndOpenScope(manualDirPath, { targetKey: "__manual__" })}
          >
            <span>
              {loadingPreviewTarget === "__manual__" && previewScopeMutation.isPending
                ? t("sources.scanning")
                : t("sources.selectAppBtn")}
            </span>
            <ChevronRight className="h-3.5 w-3.5" />
          </ActionButton>
        </div>
      </div>
    </div>
  );

  const renderYamlFormEditor = () => (
    <div className="space-y-4">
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
        <ActionButton size="sm" variant="ghost" onClick={() => handleYamlEdit(SAMPLE_EXTERNAL_RECIPE_YAML)}>
          <FileUp className="h-3.5 w-3.5" />
          <span>{locale === "en" ? "Example" : "示例"}</span>
        </ActionButton>
      </div>

      {editorView === "yaml" ? (
        <div className="space-y-2">
          <YamlCodeEditor value={editorYaml} onChange={handleYamlEdit} heightClass="h-96" />
          {yamlParseWarning && <p className="text-xs text-[var(--loom-danger)]">{yamlParseWarning}</p>}
        </div>
      ) : (
        <div className="space-y-4 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/35 p-4 text-[13px] sm:p-5">
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <label className="space-y-1.5">
              <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Adapter ID" : "名称标识"}</span>
              <input value={formState.id} onChange={(e) => handleFormPatch({ id: e.target.value })} className={INPUT_MONO_CLS} />
            </label>
            <label className="space-y-1.5">
              <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Source Kind" : "数据来源类型"}</span>
              <select
                value={formState.sourceKind}
                onChange={(e) => handleFormPatch({ sourceKind: e.target.value as AdapterFormModel["sourceKind"] })}
                className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
              >
                <option value="textLog">{locale === "en" ? "Session Log (JSONL / Text)" : "会话日志 (JSONL / 文本)"}</option>
                <option value="sqliteSlice">{locale === "en" ? "SQLite Database" : "SQLite 数据库"}</option>
                <option value="workspaceAssets">{locale === "en" ? "Workspace Files & Rules" : "项目文件与规则"}</option>
              </select>
            </label>
          </div>

          {formState.sourceKind === "textLog" && (
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <label className="space-y-1.5">
                <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "File Glob Pattern" : "文件匹配路径"}</span>
                <input value={formState.globPattern} onChange={(e) => handleFormPatch({ globPattern: e.target.value })} className={INPUT_MONO_CLS} />
              </label>
              <label className="space-y-1.5">
                <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Encoding" : "格式"}</span>
                <select
                  value={formState.textEncoding}
                  onChange={(e) => handleFormPatch({ textEncoding: e.target.value as "jsonl" | "utf8-lines" })}
                  className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                >
                  <option value="jsonl">JSONL</option>
                  <option value="utf8-lines">{locale === "en" ? "Plain Text Lines" : "纯文本逐行"}</option>
                </select>
              </label>
              {formState.textEncoding === "jsonl" && (
                <>
                  <label className="space-y-1.5">
                    <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Session ID Pointer" : "会话 ID 字段"}</span>
                    <input value={formState.sessionIdPointer} onChange={(e) => handleFormPatch({ sessionIdPointer: e.target.value })} className={INPUT_MONO_CLS} />
                  </label>
                  <label className="space-y-1.5">
                    <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Text Pointer" : "正文内容字段"}</span>
                    <input value={formState.textPointer} onChange={(e) => handleFormPatch({ textPointer: e.target.value })} className={INPUT_MONO_CLS} />
                  </label>
                </>
              )}
            </div>
          )}

          {formState.sourceKind === "sqliteSlice" && (
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
              <label className="space-y-1.5 sm:col-span-3">
                <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Database Path" : "数据库文件路径"}</span>
                <input value={formState.sqlitePathSegments} onChange={(e) => handleFormPatch({ sqlitePathSegments: e.target.value })} className={INPUT_MONO_CLS} />
              </label>
              <label className="space-y-1.5">
                <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Table Name" : "数据表名"}</span>
                <input value={formState.sqliteTableName} onChange={(e) => handleFormPatch({ sqliteTableName: e.target.value })} className={INPUT_MONO_CLS} />
              </label>
              <label className="space-y-1.5">
                <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Key Column" : "主键列"}</span>
                <input value={formState.sqliteKeyColumn} onChange={(e) => handleFormPatch({ sqliteKeyColumn: e.target.value })} className={INPUT_MONO_CLS} />
              </label>
              <label className="space-y-1.5">
                <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Text Column" : "正文列"}</span>
                <input value={formState.sqliteTextColumn} onChange={(e) => handleFormPatch({ sqliteTextColumn: e.target.value })} className={INPUT_MONO_CLS} />
              </label>
            </div>
          )}

          {formState.sourceKind === "workspaceAssets" && (
            <div className="space-y-3">
              <label className="block space-y-1.5">
                <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Include Glob" : "包含路径"}</span>
                <input value={formState.workspaceIncludeGlob} onChange={(e) => handleFormPatch({ workspaceIncludeGlob: e.target.value })} className={INPUT_MONO_CLS} />
              </label>
              <label className="flex cursor-pointer items-center gap-2 text-[13px] text-[var(--loom-text)]">
                <input type="checkbox" checked={formState.gitWip} onChange={(e) => handleFormPatch({ gitWip: e.target.checked })} className="accent-[var(--loom-accent)]" />
                <span>{locale === "en" ? "Include uncommitted Git changes" : "包含未提交的 Git 改动"}</span>
              </label>
            </div>
          )}

          <div className="grid grid-cols-1 gap-4 border-t border-[var(--loom-border)] pt-4 sm:grid-cols-3">
            <label className="space-y-1.5">
              <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Max Record Size (bytes)" : "单条大小上限 (字节)"}</span>
              <input type="number" min={1024} max={1048576} value={formState.maxRecordBytes} onChange={(e) => handleFormPatch({ maxRecordBytes: Number(e.target.value) || 65536 })} className={INPUT_MONO_CLS} />
            </label>
            <label className="space-y-1.5">
              <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Max Scan Files" : "最多扫描文件数"}</span>
              <input type="number" min={1} max={100000} value={formState.maxScanFiles} onChange={(e) => handleFormPatch({ maxScanFiles: Number(e.target.value) || 10000 })} className={INPUT_MONO_CLS} />
            </label>
            <label className="space-y-1.5">
              <span className="text-xs text-[var(--loom-text-muted)]">{locale === "en" ? "Rollback Snapshots" : "保留快照份数"}</span>
              <input type="number" min={1} max={1000} value={formState.rollbackSnapshots} onChange={(e) => handleFormPatch({ rollbackSnapshots: Number(e.target.value) || 10 })} className={INPUT_MONO_CLS} />
            </label>
          </div>
        </div>
      )}

      {validateRes && (
        <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-4 py-3 text-xs">
          <div className={validateRes.valid ? "font-medium text-[var(--loom-success)]" : "font-medium text-[var(--loom-danger)]"}>
            {validateRes.valid
              ? locale === "en" ? "Validation passed" : "校验通过"
              : locale === "en" ? `Found ${validateRes.issues.length} issue(s)` : `发现 ${validateRes.issues.length} 处配置问题`}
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
          <div className={editorDryRun.planId ? "font-medium text-[var(--loom-success)]" : "font-medium text-[var(--loom-danger)]"}>
            {editorDryRun.planId
              ? locale === "en" ? "Dry run passed, ready to save" : "预演通过，可以保存"
              : locale === "en" ? "Dry run failed" : "预演未通过"}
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
        <ActionButton size="sm" variant="secondary" disabled={validateMutation.isPending} onClick={() => void handleValidateEditor()}>
          <span>{t("sources.validate")}</span>
        </ActionButton>
        <ActionButton size="sm" variant="secondary" disabled={dryRunMutation.isPending} onClick={() => void handleDryRunEditor()}>
          <span>{t("sources.dryRun")}</span>
        </ActionButton>
        <ActionButton size="sm" variant="primary" disabled={saveAdapterMutation.isPending || Boolean(yamlParseWarning)} onClick={() => void handleSaveEditor()}>
          <Save className="h-3.5 w-3.5" />
          <span>{saveAdapterMutation.isPending ? t("common.saving") : t("sources.saveApply")}</span>
        </ActionButton>
      </div>
    </div>
  );

  if (wizardStep === "choose_scope" && scopePreview) {
    return (
      <div className="mx-auto w-full max-w-4xl space-y-5 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
        <div className="space-y-5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
          <div className="flex flex-col gap-3 border-b border-[var(--loom-border)] pb-4 sm:flex-row sm:items-end sm:justify-between">
            <div className="flex min-w-0 flex-1 flex-col gap-3 sm:flex-row sm:items-end">
              {!editingScopeAdapterId && (
                <ActionButton size="sm" variant="ghost" onClick={() => setWizardStep("pick_app")} className="self-start sm:self-auto">
                  <ArrowLeft className="h-3.5 w-3.5" />
                  <span>{t("sources.backToApps")}</span>
                </ActionButton>
              )}
              <label className="min-w-0 flex-1 space-y-1">
                <span className="text-xs font-medium text-[var(--loom-text-muted)]">{t("sources.appDisplayName")}</span>
                <input
                  type="text"
                  value={scopeDisplayName}
                  onChange={(e) => setScopeDisplayName(e.target.value)}
                  className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13.5px] font-medium text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                />
              </label>
            </div>
            <div className="min-w-0 sm:max-w-xs sm:text-right">
              <div className="text-[11px] font-medium text-[var(--loom-text-muted)]">{t("sources.dataDirLabel")}</div>
              <div title={scopePreview.dataDir} className="truncate font-mono text-xs text-[var(--loom-text-secondary)]">
                {scopePreview.dataDir}
              </div>
            </div>
          </div>

          <div className="space-y-2.5">
            <div className="text-xs font-medium text-[var(--loom-text-muted)]">{t("sources.syncPolicyLabel")}</div>
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              {(
                [
                  { mode: "all" as const, label: t("sources.syncPolicyAll"), tip: t("sources.syncPolicyAllTip") },
                  { mode: "selected" as const, label: t("sources.syncPolicySelected"), tip: t("sources.syncPolicySelectedTip") }
                ]
              ).map((opt) => (
                <label
                  key={opt.mode}
                  className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3.5 py-2.5 transition-colors ${
                    wizardFlowRule.mode === opt.mode
                      ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                      : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                  }`}
                >
                  <input
                    type="radio"
                    name="adapter-sync-policy"
                    checked={wizardFlowRule.mode === opt.mode}
                    onChange={() => handleSelectPolicy(opt.mode)}
                    className="accent-[var(--loom-accent)]"
                  />
                  <span className="min-w-0 flex-1 text-[13px] font-medium text-[var(--loom-text)]">{opt.label}</span>
                  <InfoTooltip text={opt.tip} />
                </label>
              ))}
            </div>
          </div>

          <div className="space-y-2.5">
            <div className="text-xs font-medium text-[var(--loom-text-muted)]">
              {t("sources.previewSummary", {
                workspaces: scopePreview.workspaces.length,
                standalone: scopePreview.standaloneSessions.length,
                total: scopePreview.totalSessions
              })}
            </div>
            {previewAsApp && (
              <SyncScopePicker
                apps={[previewAsApp]}
                rule={wizardFlowRule}
                onChange={setWizardFlowRule}
                hideAppHeaderWhenSingle
                emptyMessage={t("sources.previewEmpty")}
                maxHeightClass="max-h-[340px]"
              />
            )}
            {isWizardZeroSelection && (
              <div className="flex items-start gap-2 rounded-xl border border-[var(--loom-warn)]/40 bg-[var(--loom-warn-soft)] px-3.5 py-2.5 text-xs text-[var(--loom-warn)]">
                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                <span>{t("routes.zeroSelectionWarn")}</span>
              </div>
            )}
          </div>

          {scopePreview.deniedCategories.length > 0 && (
            <div className="flex items-center gap-2 rounded-lg bg-[var(--loom-surface-subtle)]/60 px-3 py-2 text-xs text-[var(--loom-text-muted)]">
              <ShieldCheck className="h-4 w-4 shrink-0 text-[var(--loom-success)]" />
              <span>
                {locale === "en"
                  ? "Login credentials, tokens, cookies, and active SQLite lock files were automatically excluded."
                  : "已自动跳过登录凭据、Token、Cookie 与活跃的 SQLite 锁文件，不会离开本机。"}
              </span>
            </div>
          )}

          <div className="flex flex-wrap items-center justify-end gap-2 border-t border-[var(--loom-border)] pt-4">
            {!editingScopeAdapterId && (
              <ActionButton
                variant="secondary"
                onClick={() => {
                  handleYamlEdit(scopePreview.suggestedYaml);
                  setEditorAgentDataDir(scopePreview.dataDir);
                  setEditorView("yaml");
                  setWizardStep("manual_yaml");
                }}
              >
                <span>{t("sources.editYaml")}</span>
              </ActionButton>
            )}
            <ActionButton
              variant="primary"
              disabled={isSavingScope || isWizardZeroSelection}
              onClick={() => void handleSaveScopeStep()}
            >
              <Save className="h-3.5 w-3.5" />
              <span>{isSavingScope ? t("common.saving") : t("sources.saveAndSync")}</span>
            </ActionButton>
          </div>
        </div>
      </div>
    );
  }

  if (wizardStep === "manual_yaml") {
    return (
      <div className="mx-auto w-full max-w-4xl space-y-4 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
        {scopePreview && !editingScopeAdapterId && (
          <div>
            <ActionButton size="sm" variant="ghost" onClick={() => setWizardStep("choose_scope")}>
              <ArrowLeft className="h-3.5 w-3.5" />
              <span>{t("sources.wizardStep2")}</span>
            </ActionButton>
          </div>
        )}
        <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
          {renderYamlFormEditor()}
        </div>
      </div>
    );
  }

  return (
    <div className="mx-auto w-full max-w-4xl space-y-5 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
      {clientRuntime.isMobileClient ? (
        <>
          <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-4 py-3.5 text-[13px] leading-relaxed text-[var(--loom-text-secondary)]">
            {t("sources.mobileWizardNotice")}
          </div>
          <SharedTemplatesList templates={sharedTemplates} onReuse={handleReusePeerTemplate} />
          {renderManualFolderPicker()}
          <AiAssistRow />
        </>
      ) : (
        <>
          <div className="space-y-4 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
            <div className="flex items-center gap-2">
              <ActionButton
                variant="primary"
                disabled={discoverLocalAppsMutation.isPending}
                onClick={() => void handleFindLocalApps()}
              >
                <FolderSearch className="h-4 w-4" />
                <span>
                  {discoverLocalAppsMutation.isPending
                    ? t("sources.findingLocalApps")
                    : t("sources.findLocalApps")}
                </span>
              </ActionButton>
              <InfoTooltip text={t("sources.findLocalAppsTip")} />
            </div>

            {discoveredApps !== null && (
              <div className="space-y-3 border-t border-[var(--loom-border)] pt-4">
                {discoveredApps.length === 0 ? (
                  <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-4 py-3.5 text-[13px] leading-relaxed text-[var(--loom-text-secondary)]">
                    {t("sources.noLocalAppsFound")}
                  </div>
                ) : (
                  <>
                    <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                      {t("sources.foundLocalAppsCount", { count: discoveredApps.length })}
                    </div>
                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                      {discoveredApps.map((app) => {
                        const cardKey = `app:${app.appId}:${app.dataDir}`;
                        const isLoading = previewScopeMutation.isPending && loadingPreviewTarget === cardKey;
                        return (
                          <button
                            key={cardKey}
                            type="button"
                            disabled={previewScopeMutation.isPending}
                            onClick={() =>
                              void handlePreviewAndOpenScope(app.dataDir, {
                                preferredDisplayName: app.displayName,
                                targetKey: cardKey
                              })
                            }
                            className="group flex min-h-[44px] cursor-pointer flex-col justify-between gap-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 text-left transition-all hover:border-[var(--loom-accent)] hover:bg-[var(--loom-surface-hover)] disabled:cursor-wait disabled:opacity-70"
                          >
                            <div className="space-y-2">
                              <div className="flex items-start justify-between gap-2">
                                <div className="flex min-w-0 items-center gap-2.5">
                                  <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]">
                                    <Cpu className="h-4 w-4" />
                                  </span>
                                  <div className="min-w-0">
                                    <div className="truncate text-[14px] font-semibold text-[var(--loom-text)]">{app.displayName}</div>
                                    <div className="truncate font-mono text-[11.5px] text-[var(--loom-text-muted)]">{app.dataDir}</div>
                                  </div>
                                </div>
                                <span className="inline-flex shrink-0 items-center gap-1 rounded-lg bg-[var(--loom-surface-subtle)] px-2.5 py-1 text-xs font-medium text-[var(--loom-text-secondary)] group-hover:bg-[var(--loom-accent-soft)] group-hover:text-[var(--loom-accent-text)]">
                                  <span>{isLoading ? t("sources.scanning") : t("sources.selectAppBtn")}</span>
                                  <ChevronRight className="h-3.5 w-3.5" />
                                </span>
                              </div>
                              <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-[var(--loom-text-secondary)]">
                                <span>
                                  {app.workspaceCount > 0
                                    ? t("sources.localAppStats", { workspaces: app.workspaceCount, sessions: app.sessionCount })
                                    : t("sources.localAppStatsStandalone", { sessions: app.sessionCount })}
                                </span>
                                {app.latestUpdatedAt && (
                                  <span className="text-[var(--loom-text-muted)]">
                                    · {formatRelativeIso(app.latestUpdatedAt, locale)}
                                  </span>
                                )}
                              </div>
                            </div>
                            {app.sampleWorkspaces.length > 0 && (
                              <div className="flex flex-wrap gap-1.5">
                                {app.sampleWorkspaces.map((wsName) => (
                                  <span key={wsName} className="max-w-full truncate rounded-md bg-[var(--loom-surface-subtle)] px-2 py-0.5 text-[11px] text-[var(--loom-text-muted)]">
                                    {wsName}
                                  </span>
                                ))}
                              </div>
                            )}
                          </button>
                        );
                      })}
                    </div>
                  </>
                )}
              </div>
            )}
          </div>

          {renderManualFolderPicker()}
          <AiAssistRow />
          <SharedTemplatesList templates={sharedTemplates} onReuse={handleReusePeerTemplate} />
        </>
      )}

      <section className="overflow-hidden rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
        <button
          type="button"
          aria-expanded={showAdvancedSetup}
          onClick={() => setShowAdvancedSetup((prev) => !prev)}
          className="flex min-h-[44px] w-full cursor-pointer items-center justify-between gap-3 px-4 py-3 text-left transition-colors hover:bg-[var(--loom-surface-hover)] sm:px-5"
        >
          <div className="flex min-w-0 items-center gap-2">
            {showAdvancedSetup ? (
              <ChevronDown className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
            ) : (
              <ChevronRight className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
            )}
            <span className="text-[13px] font-medium text-[var(--loom-text-secondary)]">
              {t("sources.advancedSetupToggle")}
            </span>
          </div>
        </button>
        {showAdvancedSetup && (
          <div className="space-y-4 border-t border-[var(--loom-border)] p-4 sm:p-5">
            {renderYamlFormEditor()}
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-4 py-3 text-[13px]">
              <div className="flex min-w-0 flex-wrap items-center gap-2.5">
                <span className="text-xs text-[var(--loom-text-muted)]">
                  {locale === "en" ? "MCP Command" : "MCP 启动命令"}
                </span>
                <code className="truncate font-mono text-xs text-[var(--loom-text)]">{mcpCommandTemplate}</code>
              </div>
              <CopyActionButton
                text={mcpCommandTemplate}
                label={t("common.copy")}
                copiedLabel={t("common.copied")}
                size="sm"
                variant="ghost"
              />
            </div>
          </div>
        )}
      </section>
    </div>
  );
}
