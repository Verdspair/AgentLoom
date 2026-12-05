import {
  ArrowLeft,
  Bot,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Cpu,
  FileCode2,
  FileUp,
  Folder,
  FolderOpen,
  FolderSearch,
  MessageSquare,
  Play,
  Plus,
  Save,
  ShieldCheck,
  SlidersHorizontal,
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
  useDiscoverLocalAppsMutation,
  useDryRunAdapterMutation,
  usePeerAdapterTemplatesQuery,
  usePrepareWorkspaceEnvMutation,
  usePreviewAppScopeMutation,
  useSaveAdapterMutation,
  useSyncNowMutation,
  useUpdateAdapterScopeMutation,
  useUpdateWorkspaceMappingMutation,
  useUpdateWorkspaceSyncModeMutation,
  useValidateAdapterMutation,
  useWorkspaceEnvDiffMutation,
  useWorkspacesQuery
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { formatBytes, formatRelativeIso } from "../lib/format";
import {
  localizeDaemonMessage,
  localizeSyncScope,
  useI18n,
  type MessageKey,
  type ResolvedLocale
} from "../lib/i18n";
import { canPickNativeDirectory, pickNativeDirectory } from "../lib/nativeDialog";
import {
  DEFAULT_MANUAL_ADAPTER_YAML,
  getAgentSetupPrompt,
  SAMPLE_EXTERNAL_RECIPE_YAML
} from "../lib/prompts";
import {
  extractFormFromYaml,
  patchYamlWithForm,
  type AdapterFormModel
} from "../lib/yamlBridge";
import { useConsoleStore, type SourcesTab } from "../store/consoleStore";
import type {
  AdapterSummary,
  AdapterSyncScope,
  AppScopePreviewResponse,
  DiscoveredLocalApp,
  DryRunResponse,
  PreviewWorkspaceGroup,
  SharedAdapterTemplate,
  ValidateAdapterResponse,
  WorkspaceEnvDiffResponse,
  WorkspaceRecord,
  WorkspaceSyncMode
} from "../types/loom";

type WizardStep = "pick_app" | "choose_scope" | "manual_yaml";
type AdvancedSetupTab = "ai" | "yaml";
type EditorView = "form" | "yaml";

const STANDALONE_GROUP_KEY = "__standalone__";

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
  const clientRuntime = useMemo(() => detectClientRuntime(), []);
  const canPickDir = clientRuntime.supportsNativeFolderPicker && canPickNativeDirectory();
  const pushToast = useConsoleStore((s) => s.pushToast);
  const initialTab = useConsoleStore((s) => s.sourcesInitialTab);
  const sourcesOpenWizard = useConsoleStore((s) => s.sourcesOpenWizard);
  const consumeSourcesOpenWizard = useConsoleStore((s) => s.consumeSourcesOpenWizard);

  const [activeTab, setActiveTab] = useState<SourcesTab>(initialTab);
  const [addingAgent, setAddingAgent] = useState(false);
  const [wizardStep, setWizardStep] = useState<WizardStep>("pick_app");
  const [showAdvancedSetup, setShowAdvancedSetup] = useState(false);
  const [advancedTab, setAdvancedTab] = useState<AdvancedSetupTab>("ai");
  const [editorView, setEditorView] = useState<EditorView>("form");

  const [discoveredApps, setDiscoveredApps] = useState<DiscoveredLocalApp[] | null>(null);
  const [manualDirPath, setManualDirPath] = useState("");
  const [loadingPreviewTarget, setLoadingPreviewTarget] = useState<string | null>(null);

  const [scopePreview, setScopePreview] = useState<AppScopePreviewResponse | null>(null);
  const [editingScopeAdapterId, setEditingScopeAdapterId] = useState<string | null>(null);
  const [scopeDisplayName, setScopeDisplayName] = useState("");
  const [scopePolicy, setScopePolicy] = useState<"all" | "selected">("all");
  const [selectedWorkspaces, setSelectedWorkspaces] = useState<string[]>([]);
  const [selectedSessions, setSelectedSessions] = useState<string[]>([]);
  const [includeStandalone, setIncludeStandalone] = useState(true);
  const [expandedPreviewGroups, setExpandedPreviewGroups] = useState<Record<string, boolean>>({});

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

  useEffect(() => {
    if (sourcesOpenWizard) {
      setActiveTab("agents");
      setAddingAgent(true);
      setWizardStep("pick_app");
      setEditingScopeAdapterId(null);
      setShowAdvancedSetup(false);
      setScopePreview(null);
      setValidateRes(null);
      setEditorDryRun(null);
      consumeSourcesOpenWizard();
    }
  }, [sourcesOpenWizard, consumeSourcesOpenWizard]);

  const { data: adaptersData } = useAdaptersQuery();
  const { data: sharedTemplatesData } = usePeerAdapterTemplatesQuery();
  const { data: workspacesData } = useWorkspacesQuery();

  const discoverLocalAppsMutation = useDiscoverLocalAppsMutation();
  const previewScopeMutation = usePreviewAppScopeMutation();
  const updateScopeMutation = useUpdateAdapterScopeMutation();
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

  const handleCloseWizard = () => {
    setAddingAgent(false);
    setEditingScopeAdapterId(null);
    setScopePreview(null);
    setShowAdvancedSetup(false);
    setValidateRes(null);
    setEditorDryRun(null);
  };

  const handleStartAddAgent = () => {
    setWizardStep("pick_app");
    setEditingScopeAdapterId(null);
    setShowAdvancedSetup(false);
    setScopePreview(null);
    setValidateRes(null);
    setEditorDryRun(null);
    setAddingAgent(true);
  };

  const handleFindLocalApps = async () => {
    try {
      const res = await discoverLocalAppsMutation.mutateAsync();
      setDiscoveredApps(res.apps ?? []);
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "en" ? "Discovery failed" : "寻找本机应用失败",
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : t("common.retry")
      });
    }
  };

  const initializeScopeState = (
    preview: AppScopePreviewResponse,
    preferredName?: string,
    existingScope?: AdapterSyncScope
  ) => {
    setScopePreview(preview);
    setScopeDisplayName(
      existingScope?.displayName?.trim() ||
        preferredName?.trim() ||
        preview.suggestedDisplayName ||
        preview.suggestedAdapterId
    );
    if (existingScope && existingScope.mode === "selected") {
      setScopePolicy("selected");
      setSelectedWorkspaces([...existingScope.includeWorkspaces]);
      setSelectedSessions([...existingScope.includeSessions]);
      setIncludeStandalone(Boolean(existingScope.includeStandalone));
    } else {
      setScopePolicy("all");
      setSelectedWorkspaces(preview.workspaces.map((ws) => ws.workspaceId));
      setSelectedSessions([]);
      setIncludeStandalone(preview.standaloneSessions.length > 0);
    }
    setExpandedPreviewGroups({});
  };

  const handlePreviewAndOpenScope = async (
    directoryPath: string,
    options?: {
      preferredDisplayName?: string;
      existingAdapter?: AdapterSummary;
      targetKey?: string;
    }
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
      const existing = options?.existingAdapter;
      setEditingScopeAdapterId(existing ? existing.id : null);
      initializeScopeState(
        preview,
        options?.preferredDisplayName ?? existing?.displayName,
        existing?.syncScope
      );
      setWizardStep("choose_scope");
      setAddingAgent(true);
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

  const handleReusePeerTemplate = (tpl: SharedAdapterTemplate) => {
    handleYamlEdit(tpl.configYaml);
    setEditorAgentDataDir("");
    setEditingScopeAdapterId(null);
    setScopePreview(null);
    setEditorView("yaml");
    setWizardStep("manual_yaml");
    setAddingAgent(true);
    pushToast({
      tone: "info",
      title: t("sources.reusedToastTitle", { id: tpl.id }),
      detail: t("sources.reusedToastDetail")
    });
  };

  const getBaselineSelectedSets = () => {
    if (!scopePreview) {
      return {
        wsSet: new Set<string>(),
        sessSet: new Set<string>(),
        standaloneFlag: false
      };
    }
    if (scopePolicy === "all") {
      return {
        wsSet: new Set(scopePreview.workspaces.map((ws) => ws.workspaceId)),
        sessSet: new Set<string>(),
        standaloneFlag: scopePreview.standaloneSessions.length > 0
      };
    }
    return {
      wsSet: new Set(selectedWorkspaces),
      sessSet: new Set(selectedSessions),
      standaloneFlag: includeStandalone
    };
  };

  const handleSelectPolicy = (nextPolicy: "all" | "selected") => {
    if (nextPolicy === "selected" && scopePolicy === "all" && scopePreview) {
      if (
        selectedWorkspaces.length === 0 &&
        selectedSessions.length === 0 &&
        !includeStandalone
      ) {
        setSelectedWorkspaces(scopePreview.workspaces.map((ws) => ws.workspaceId));
        setSelectedSessions([]);
        setIncludeStandalone(scopePreview.standaloneSessions.length > 0);
      }
    }
    setScopePolicy(nextPolicy);
  };

  const handleToggleWorkspace = (ws: PreviewWorkspaceGroup) => {
    const { wsSet, sessSet, standaloneFlag } = getBaselineSelectedSets();
    const isChecked =
      wsSet.has(ws.workspaceId) ||
      (ws.sessions.length > 0 && ws.sessions.every((sess) => sessSet.has(sess.sessionId)));
    for (const sess of ws.sessions) {
      sessSet.delete(sess.sessionId);
    }
    if (isChecked) {
      wsSet.delete(ws.workspaceId);
    } else {
      wsSet.add(ws.workspaceId);
    }
    setScopePolicy("selected");
    setSelectedWorkspaces([...wsSet]);
    setSelectedSessions([...sessSet]);
    setIncludeStandalone(standaloneFlag);
  };

  const handleToggleWorkspaceSession = (ws: PreviewWorkspaceGroup, sessionId: string) => {
    const { wsSet, sessSet, standaloneFlag } = getBaselineSelectedSets();
    if (wsSet.has(ws.workspaceId)) {
      wsSet.delete(ws.workspaceId);
      for (const sess of ws.sessions) {
        if (sess.sessionId !== sessionId) {
          sessSet.add(sess.sessionId);
        }
      }
    } else {
      if (sessSet.has(sessionId)) {
        sessSet.delete(sessionId);
      } else {
        sessSet.add(sessionId);
      }
      if (ws.sessions.length > 0 && ws.sessions.every((sess) => sessSet.has(sess.sessionId))) {
        wsSet.add(ws.workspaceId);
        for (const sess of ws.sessions) {
          sessSet.delete(sess.sessionId);
        }
      }
    }
    setScopePolicy("selected");
    setSelectedWorkspaces([...wsSet]);
    setSelectedSessions([...sessSet]);
    setIncludeStandalone(standaloneFlag);
  };

  const handleToggleStandaloneGroup = () => {
    if (!scopePreview) {
      return;
    }
    const { wsSet, sessSet, standaloneFlag } = getBaselineSelectedSets();
    const isChecked =
      standaloneFlag ||
      (scopePreview.standaloneSessions.length > 0 &&
        scopePreview.standaloneSessions.every((sess) => sessSet.has(sess.sessionId)));
    for (const sess of scopePreview.standaloneSessions) {
      sessSet.delete(sess.sessionId);
    }
    setScopePolicy("selected");
    setSelectedWorkspaces([...wsSet]);
    setSelectedSessions([...sessSet]);
    setIncludeStandalone(!isChecked);
  };

  const handleToggleStandaloneSession = (sessionId: string) => {
    if (!scopePreview) {
      return;
    }
    const { wsSet, sessSet, standaloneFlag } = getBaselineSelectedSets();
    const standaloneList = scopePreview.standaloneSessions;
    let nextStandalone = standaloneFlag;
    if (standaloneFlag) {
      nextStandalone = false;
      for (const sess of standaloneList) {
        if (sess.sessionId !== sessionId) {
          sessSet.add(sess.sessionId);
        }
      }
    } else {
      if (sessSet.has(sessionId)) {
        sessSet.delete(sessionId);
      } else {
        sessSet.add(sessionId);
      }
      if (
        standaloneList.length > 0 &&
        standaloneList.every((sess) => sessSet.has(sess.sessionId))
      ) {
        nextStandalone = true;
        for (const sess of standaloneList) {
          sessSet.delete(sess.sessionId);
        }
      }
    }
    setScopePolicy("selected");
    setSelectedWorkspaces([...wsSet]);
    setSelectedSessions([...sessSet]);
    setIncludeStandalone(nextStandalone);
  };

  const togglePreviewGroup = (groupKey: string) => {
    setExpandedPreviewGroups((prev) => ({
      ...prev,
      [groupKey]: !prev[groupKey]
    }));
  };

  const handleSaveScopeStep = async () => {
    if (!scopePreview) {
      return;
    }
    const displayName =
      scopeDisplayName.trim() ||
      scopePreview.suggestedDisplayName ||
      scopePreview.suggestedAdapterId;
    const syncScope: AdapterSyncScope =
      scopePolicy === "all"
        ? {
            mode: "all",
            includeWorkspaces: [],
            includeSessions: [],
            includeStandalone: true,
            displayName
          }
        : {
            mode: "selected",
            includeWorkspaces: selectedWorkspaces,
            includeSessions: selectedSessions,
            includeStandalone,
            displayName
          };

    try {
      if (editingScopeAdapterId) {
        await updateScopeMutation.mutateAsync({
          adapterId: editingScopeAdapterId,
          scope: syncScope
        });
        handleCloseWizard();
        void syncNowMutation.mutateAsync().catch(() => {});
        pushToast({
          tone: "success",
          title: t("sources.scopeSaved", { name: displayName })
        });
      } else {
        await saveAdapterMutation.mutateAsync({
          configYaml: scopePreview.suggestedYaml,
          agentDataDir: scopePreview.dataDir,
          displayName,
          syncScope
        });
        handleCloseWizard();
        void syncNowMutation.mutateAsync().catch(() => {});
        pushToast({
          tone: "success",
          title: t("sessions.savedAndSyncing", { id: displayName })
        });
      }
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : locale === "en"
              ? "Validation failed"
              : "配置保存未通过"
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
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : t("common.retry")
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
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : t("common.retry")
      });
    }
  };

  const handleSaveEditor = async () => {
    try {
      const saved = await saveAdapterMutation.mutateAsync({
        configYaml: editorYaml,
        agentDataDir: editorAgentDataDir.trim() || undefined
      });
      handleCloseWizard();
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
            ? localizeDaemonMessage(err.message, locale)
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
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : t("common.retry")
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
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : t("common.retry")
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
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : t("common.retry")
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
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : t("common.retry")
      });
    }
  };

  const activeEnvWorkspace =
    workspaces.find((w) => w.id === envModalWorkspace?.id) ?? envModalWorkspace;

  const isSavingScope = updateScopeMutation.isPending || saveAdapterMutation.isPending;

  const renderSharedTemplatesSection = () => {
    if (sharedTemplates.length === 0) {
      return null;
    }
    return (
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
                onClick={() => handleReusePeerTemplate(tpl)}
              >
                <span>{t("sources.reuseBtn")}</span>
              </ActionButton>
            </div>
          ))}
        </div>
      </div>
    );
  };

  const renderManualFolderPicker = () => (
    <div className="space-y-2.5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
      <div className="text-xs font-medium text-[var(--loom-text-muted)]">
        {t("sources.orPickFolder")}
      </div>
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
            disabled={previewScopeMutation.isPending || manualDirPath.trim().length === 0}
            onClick={() =>
              void handlePreviewAndOpenScope(manualDirPath, { targetKey: "__manual__" })
            }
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

  const renderAiSetupPanel = () => (
    <div className="space-y-4">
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
          onCopied={() => pushToast({ tone: "success", title: t("sources.copiedPrompt") })}
        />
        <ActionButton
          variant="secondary"
          onClick={() => {
            setEditorView("yaml");
            setAdvancedTab("yaml");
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
                      onChange={(e) => handleFormPatch({ sessionIdPointer: e.target.value })}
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
                  onChange={(e) => handleFormPatch({ sqlitePathSegments: e.target.value })}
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
                  onChange={(e) => handleFormPatch({ workspaceIncludeGlob: e.target.value })}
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
            {saveAdapterMutation.isPending ? t("common.saving") : t("sources.saveApply")}
          </span>
        </ActionButton>
      </div>
    </div>
  );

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
                handleCloseWizard();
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
          <div className="flex flex-wrap items-center gap-2.5 sm:gap-3">
            {(wizardStep === "pick_app" || wizardStep === "choose_scope") && (
              <div className="flex items-center gap-1.5 text-xs">
                <span
                  className={`rounded-full px-2.5 py-1 font-medium transition-colors ${
                    wizardStep === "pick_app"
                      ? "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                      : "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)]"
                  }`}
                >
                  {t("sources.wizardStep1")}
                </span>
                <ChevronRight className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                <span
                  className={`rounded-full px-2.5 py-1 font-medium transition-colors ${
                    wizardStep === "choose_scope"
                      ? "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                      : "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)]"
                  }`}
                >
                  {t("sources.wizardStep2")}
                </span>
              </div>
            )}

            <ActionButton variant="ghost" size="sm" onClick={handleCloseWizard}>
              <ArrowLeft className="h-3.5 w-3.5" />
              <span>{t("sources.backToList")}</span>
            </ActionButton>
          </div>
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
                {adapters.map((item) => {
                  const isAllScope = !item.syncScope || item.syncScope.mode === "all";
                  const scopeBadgeLabel = isAllScope
                    ? t("sources.scopeBadgeAll")
                    : t("sources.scopeBadgeSelected", {
                        workspaces: item.syncScope?.includeWorkspaces.length ?? 0,
                        sessions: item.syncScope?.includeSessions.length ?? 0
                      });
                  const isLoadingScope =
                    previewScopeMutation.isPending && loadingPreviewTarget === `adapter:${item.id}`;
                  return (
                    <div
                      key={item.id}
                      className="flex flex-wrap items-center justify-between gap-4 px-4 py-3.5 sm:px-5 sm:py-4"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <StatusDot tone={item.state === "active" ? "success" : "warn"} />
                          <span className="truncate text-[14px] font-medium text-[var(--loom-text)]">
                            {item.displayName}
                          </span>
                          {item.displayName !== item.id && (
                            <span className="truncate font-mono text-[11.5px] text-[var(--loom-text-muted)]">
                              {item.id}
                            </span>
                          )}
                          <span
                            className={`inline-flex shrink-0 items-center rounded-full px-2 py-0.5 text-[11px] font-medium ${
                              isAllScope
                                ? "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-secondary)]"
                                : "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                            }`}
                          >
                            {scopeBadgeLabel}
                          </span>
                        </div>
                        <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 pl-4 text-xs text-[var(--loom-text-muted)]">
                          <span>
                            {t("sources.sourceCountMeta", {
                              count: item.sourceCount,
                              time: formatRelativeTime(item.updatedAt, locale)
                            })}
                          </span>
                          {item.dataDir && (
                            <span className="max-w-full truncate font-mono text-[11.5px] opacity-80">
                              · {item.dataDir}
                            </span>
                          )}
                        </div>
                      </div>

                      <div className="flex flex-wrap items-center gap-1">
                        {item.dataDir && (
                          <ActionButton
                            size="sm"
                            variant="secondary"
                            disabled={previewScopeMutation.isPending}
                            onClick={() =>
                              void handlePreviewAndOpenScope(item.dataDir as string, {
                                existingAdapter: item,
                                targetKey: `adapter:${item.id}`
                              })
                            }
                          >
                            <SlidersHorizontal className="h-3.5 w-3.5" />
                            <span>
                              {isLoadingScope ? t("sources.scanning") : t("sources.manageScope")}
                            </span>
                          </ActionButton>
                        )}
                        <ActionButton
                          size="sm"
                          variant="ghost"
                          onClick={() => {
                            handleYamlEdit(item.configYaml);
                            setEditorAgentDataDir(item.dataDir ?? "");
                            setEditingScopeAdapterId(null);
                            setScopePreview(null);
                            setEditorView("yaml");
                            setWizardStep("manual_yaml");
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
                  );
                })}
              </div>
            )}

            {renderSharedTemplatesSection()}
          </div>
        )}

        {activeTab === "agents" && addingAgent && wizardStep === "pick_app" && (
          <div className="mx-auto w-full max-w-4xl space-y-5 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
            {clientRuntime.isMobileClient ? (
              <>
                <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-4 py-3.5 text-[13px] leading-relaxed text-[var(--loom-text-secondary)]">
                  {t("sources.mobileWizardNotice")}
                </div>
                {renderSharedTemplatesSection()}
                {renderManualFolderPicker()}
              </>
            ) : (
              <>
                <div className="space-y-4 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
                  <div className="flex flex-wrap items-center justify-between gap-3">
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
                              const isLoading =
                                previewScopeMutation.isPending && loadingPreviewTarget === cardKey;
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
                                          <div className="truncate text-[14px] font-semibold text-[var(--loom-text)]">
                                            {app.displayName}
                                          </div>
                                          <div className="truncate font-mono text-[11.5px] text-[var(--loom-text-muted)]">
                                            {app.dataDir}
                                          </div>
                                        </div>
                                      </div>

                                      <span className="inline-flex shrink-0 items-center gap-1 rounded-lg bg-[var(--loom-surface-subtle)] px-2.5 py-1 text-xs font-medium text-[var(--loom-text-secondary)] transition-colors group-hover:bg-[var(--loom-accent-soft)] group-hover:text-[var(--loom-accent-text)]">
                                        <span>
                                          {isLoading
                                            ? t("sources.scanning")
                                            : t("sources.selectAppBtn")}
                                        </span>
                                        <ChevronRight className="h-3.5 w-3.5" />
                                      </span>
                                    </div>

                                    <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-[var(--loom-text-secondary)]">
                                      <span>
                                        {app.workspaceCount > 0
                                          ? t("sources.localAppStats", {
                                              workspaces: app.workspaceCount,
                                              sessions: app.sessionCount
                                            })
                                          : t("sources.localAppStatsStandalone", {
                                              sessions: app.sessionCount
                                            })}
                                      </span>
                                      {app.latestUpdatedAt && (
                                        <span className="text-[var(--loom-text-muted)]">
                                          · {formatRelativeTime(app.latestUpdatedAt, locale)}
                                        </span>
                                      )}
                                    </div>
                                  </div>

                                  {app.sampleWorkspaces.length > 0 && (
                                    <div className="flex flex-wrap gap-1.5">
                                      {app.sampleWorkspaces.map((wsName) => (
                                        <span
                                          key={wsName}
                                          className="max-w-full truncate rounded-md bg-[var(--loom-surface-subtle)] px-2 py-0.5 text-[11px] text-[var(--loom-text-muted)]"
                                        >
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
                {renderSharedTemplatesSection()}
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
                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      onClick={() => setAdvancedTab("ai")}
                      className={`inline-flex min-h-[36px] cursor-pointer items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs font-medium transition-colors ${
                        advancedTab === "ai"
                          ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                          : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)]"
                      }`}
                    >
                      <Bot className="h-3.5 w-3.5" />
                      <span>{t("sources.modeAi")}</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setAdvancedTab("yaml")}
                      className={`inline-flex min-h-[36px] cursor-pointer items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs font-medium transition-colors ${
                        advancedTab === "yaml"
                          ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                          : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)]"
                      }`}
                    >
                      <FileCode2 className="h-3.5 w-3.5" />
                      <span>{t("sources.modeYaml")}</span>
                    </button>
                  </div>

                  {advancedTab === "ai" ? renderAiSetupPanel() : renderYamlFormEditor()}
                </div>
              )}
            </section>
          </div>
        )}

        {activeTab === "agents" && addingAgent && wizardStep === "choose_scope" && scopePreview && (
          <div className="mx-auto w-full max-w-4xl space-y-5 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
            <div className="space-y-5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
              <div className="flex flex-col gap-3 border-b border-[var(--loom-border)] pb-4 sm:flex-row sm:items-end sm:justify-between">
                <div className="flex min-w-0 flex-1 flex-col gap-3 sm:flex-row sm:items-end">
                  {!editingScopeAdapterId && (
                    <ActionButton
                      size="sm"
                      variant="ghost"
                      onClick={() => setWizardStep("pick_app")}
                      className="self-start sm:self-auto"
                    >
                      <ArrowLeft className="h-3.5 w-3.5" />
                      <span>{t("sources.backToApps")}</span>
                    </ActionButton>
                  )}

                  <label className="min-w-0 flex-1 space-y-1">
                    <span className="text-xs font-medium text-[var(--loom-text-muted)]">
                      {t("sources.appDisplayName")}
                    </span>
                    <input
                      type="text"
                      value={scopeDisplayName}
                      onChange={(e) => setScopeDisplayName(e.target.value)}
                      className="h-9 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13.5px] font-medium text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none"
                    />
                  </label>
                </div>

                <div className="min-w-0 sm:max-w-xs sm:text-right">
                  <div className="text-[11px] font-medium text-[var(--loom-text-muted)]">
                    {t("sources.dataDirLabel")}
                  </div>
                  <div
                    title={scopePreview.dataDir}
                    className="truncate font-mono text-xs text-[var(--loom-text-secondary)]"
                  >
                    {scopePreview.dataDir}
                  </div>
                </div>
              </div>

              <div className="space-y-2.5">
                <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {t("sources.syncPolicyLabel")}
                </div>
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                  <label
                    className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3.5 py-2.5 transition-colors ${
                      scopePolicy === "all"
                        ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                        : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                    }`}
                  >
                    <input
                      type="radio"
                      name="adapter-sync-policy"
                      checked={scopePolicy === "all"}
                      onChange={() => handleSelectPolicy("all")}
                      className="accent-[var(--loom-accent)]"
                    />
                    <span className="min-w-0 flex-1 text-[13px] font-medium text-[var(--loom-text)]">
                      {t("sources.syncPolicyAll")}
                    </span>
                    <InfoTooltip text={t("sources.syncPolicyAllTip")} />
                  </label>

                  <label
                    className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3.5 py-2.5 transition-colors ${
                      scopePolicy === "selected"
                        ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                        : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                    }`}
                  >
                    <input
                      type="radio"
                      name="adapter-sync-policy"
                      checked={scopePolicy === "selected"}
                      onChange={() => handleSelectPolicy("selected")}
                      className="accent-[var(--loom-accent)]"
                    />
                    <span className="min-w-0 flex-1 text-[13px] font-medium text-[var(--loom-text)]">
                      {t("sources.syncPolicySelected")}
                    </span>
                    <InfoTooltip text={t("sources.syncPolicySelectedTip")} />
                  </label>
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

                {scopePreview.totalSessions === 0 ? (
                  <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-4 py-4 text-[13px] leading-relaxed text-[var(--loom-text-secondary)]">
                    {t("sources.previewEmpty")}
                  </div>
                ) : (
                  <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                    {scopePreview.workspaces.map((ws) => {
                      const isAll = scopePolicy === "all";
                      const wsChecked =
                        isAll ||
                        selectedWorkspaces.includes(ws.workspaceId) ||
                        (ws.sessions.length > 0 &&
                          ws.sessions.every((sess) =>
                            selectedSessions.includes(sess.sessionId)
                          ));
                      const checkedChildrenCount = wsChecked
                        ? ws.sessions.length
                        : ws.sessions.filter((sess) => selectedSessions.includes(sess.sessionId))
                            .length;
                      const wsIndeterminate =
                        !isAll &&
                        !wsChecked &&
                        checkedChildrenCount > 0 &&
                        checkedChildrenCount < ws.sessions.length;
                      const isExpanded = Boolean(expandedPreviewGroups[ws.workspaceId]);

                      return (
                        <div key={ws.workspaceId}>
                          <div className="flex min-h-[44px] items-center gap-2.5 px-3.5 py-2 transition-colors hover:bg-[var(--loom-surface-hover)] sm:px-4">
                            <input
                              type="checkbox"
                              checked={wsChecked}
                              ref={(el) => {
                                if (el) {
                                  el.indeterminate = wsIndeterminate;
                                }
                              }}
                              onChange={() => handleToggleWorkspace(ws)}
                              aria-label={ws.workspaceName}
                              className="h-4 w-4 shrink-0 cursor-pointer accent-[var(--loom-accent)]"
                            />
                            <button
                              type="button"
                              aria-expanded={isExpanded}
                              onClick={() => togglePreviewGroup(ws.workspaceId)}
                              className="flex min-h-[36px] min-w-0 flex-1 cursor-pointer items-center justify-between gap-2 text-left"
                            >
                              <div className="flex min-w-0 items-center gap-2">
                                <Folder className="h-4 w-4 shrink-0 text-[var(--loom-accent-text)]" />
                                <span className="truncate text-[13.5px] font-medium text-[var(--loom-text)]">
                                  {ws.workspaceName}
                                </span>
                                <span className="shrink-0 rounded-full bg-[var(--loom-surface-subtle)] px-2 py-0.5 text-[11px] font-medium text-[var(--loom-text-muted)]">
                                  {ws.sessionCount}
                                </span>
                              </div>
                              <div className="flex shrink-0 items-center gap-2 text-xs text-[var(--loom-text-muted)]">
                                {ws.latestUpdatedAt && (
                                  <span className="hidden sm:inline">
                                    {formatRelativeTime(ws.latestUpdatedAt, locale)}
                                  </span>
                                )}
                                {ws.sessions.length > 0 &&
                                  (isExpanded ? (
                                    <ChevronDown className="h-4 w-4" />
                                  ) : (
                                    <ChevronRight className="h-4 w-4" />
                                  ))}
                              </div>
                            </button>
                          </div>

                          {isExpanded && ws.sessions.length > 0 && (
                            <div className="divide-y divide-[var(--loom-border)]/70 border-t border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/30">
                              {ws.sessions.map((sess) => {
                                const sessChecked =
                                  wsChecked || selectedSessions.includes(sess.sessionId);
                                return (
                                  <label
                                    key={sess.sessionId}
                                    className="flex min-h-[44px] cursor-pointer items-center justify-between gap-3 py-2 pr-3.5 pl-9 transition-colors hover:bg-[var(--loom-surface-hover)] sm:pr-4 sm:pl-11"
                                  >
                                    <div className="flex min-w-0 items-center gap-2.5">
                                      <input
                                        type="checkbox"
                                        checked={sessChecked}
                                        onChange={() =>
                                          handleToggleWorkspaceSession(ws, sess.sessionId)
                                        }
                                        className="h-4 w-4 shrink-0 cursor-pointer accent-[var(--loom-accent)]"
                                      />
                                      <span className="truncate text-[13px] text-[var(--loom-text)]">
                                        {sess.title}
                                      </span>
                                    </div>
                                    <div className="flex shrink-0 items-center gap-2 text-[11.5px] text-[var(--loom-text-muted)]">
                                      <span>{t("sessions.turns", { count: sess.turnCount })}</span>
                                      {sess.updatedAt && (
                                        <span className="hidden sm:inline">
                                          · {formatRelativeTime(sess.updatedAt, locale)}
                                        </span>
                                      )}
                                    </div>
                                  </label>
                                );
                              })}
                            </div>
                          )}
                        </div>
                      );
                    })}

                    {scopePreview.standaloneSessions.length > 0 &&
                      (() => {
                        const isAll = scopePolicy === "all";
                        const standaloneList = scopePreview.standaloneSessions;
                        const standaloneChecked =
                          isAll ||
                          includeStandalone ||
                          (standaloneList.length > 0 &&
                            standaloneList.every((sess) =>
                              selectedSessions.includes(sess.sessionId)
                            ));
                        const checkedStandaloneCount = standaloneChecked
                          ? standaloneList.length
                          : standaloneList.filter((sess) =>
                              selectedSessions.includes(sess.sessionId)
                            ).length;
                        const standaloneIndeterminate =
                          !isAll &&
                          !standaloneChecked &&
                          checkedStandaloneCount > 0 &&
                          checkedStandaloneCount < standaloneList.length;
                        const isExpanded = Boolean(expandedPreviewGroups[STANDALONE_GROUP_KEY]);

                        return (
                          <div>
                            <div className="flex min-h-[44px] items-center gap-2.5 px-3.5 py-2 transition-colors hover:bg-[var(--loom-surface-hover)] sm:px-4">
                              <input
                                type="checkbox"
                                checked={standaloneChecked}
                                ref={(el) => {
                                  if (el) {
                                    el.indeterminate = standaloneIndeterminate;
                                  }
                                }}
                                onChange={handleToggleStandaloneGroup}
                                aria-label={t("sessions.standaloneGroup")}
                                className="h-4 w-4 shrink-0 cursor-pointer accent-[var(--loom-accent)]"
                              />
                              <button
                                type="button"
                                aria-expanded={isExpanded}
                                onClick={() => togglePreviewGroup(STANDALONE_GROUP_KEY)}
                                className="flex min-h-[36px] min-w-0 flex-1 cursor-pointer items-center justify-between gap-2 text-left"
                              >
                                <div className="flex min-w-0 items-center gap-2">
                                  <MessageSquare className="h-4 w-4 shrink-0 text-[var(--loom-text-secondary)]" />
                                  <span className="truncate text-[13.5px] font-medium text-[var(--loom-text)]">
                                    {t("sessions.standaloneGroup")}
                                  </span>
                                  <span className="shrink-0 rounded-full bg-[var(--loom-surface-subtle)] px-2 py-0.5 text-[11px] font-medium text-[var(--loom-text-muted)]">
                                    {standaloneList.length}
                                  </span>
                                </div>
                                {isExpanded ? (
                                  <ChevronDown className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
                                ) : (
                                  <ChevronRight className="h-4 w-4 shrink-0 text-[var(--loom-text-muted)]" />
                                )}
                              </button>
                            </div>

                            {isExpanded && (
                              <div className="divide-y divide-[var(--loom-border)]/70 border-t border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/30">
                                {standaloneList.map((sess) => {
                                  const sessChecked =
                                    standaloneChecked || selectedSessions.includes(sess.sessionId);
                                  return (
                                    <label
                                      key={sess.sessionId}
                                      className="flex min-h-[44px] cursor-pointer items-center justify-between gap-3 py-2 pr-3.5 pl-9 transition-colors hover:bg-[var(--loom-surface-hover)] sm:pr-4 sm:pl-11"
                                    >
                                      <div className="flex min-w-0 items-center gap-2.5">
                                        <input
                                          type="checkbox"
                                          checked={sessChecked}
                                          onChange={() =>
                                            handleToggleStandaloneSession(sess.sessionId)
                                          }
                                          className="h-4 w-4 shrink-0 cursor-pointer accent-[var(--loom-accent)]"
                                        />
                                        <span className="truncate text-[13px] text-[var(--loom-text)]">
                                          {sess.title}
                                        </span>
                                      </div>
                                      <div className="flex shrink-0 items-center gap-2 text-[11.5px] text-[var(--loom-text-muted)]">
                                        <span>
                                          {t("sessions.turns", { count: sess.turnCount })}
                                        </span>
                                        {sess.updatedAt && (
                                          <span className="hidden sm:inline">
                                            · {formatRelativeTime(sess.updatedAt, locale)}
                                          </span>
                                        )}
                                      </div>
                                    </label>
                                  );
                                })}
                              </div>
                            )}
                          </div>
                        );
                      })()}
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
                  disabled={isSavingScope}
                  onClick={() => void handleSaveScopeStep()}
                >
                  <Save className="h-3.5 w-3.5" />
                  <span>{isSavingScope ? t("common.saving") : t("sources.saveAndSync")}</span>
                </ActionButton>
              </div>
            </div>
          </div>
        )}

        {activeTab === "agents" && addingAgent && wizardStep === "manual_yaml" && (
          <div className="mx-auto w-full max-w-4xl space-y-4 px-4 py-5 sm:px-5 sm:py-6 lg:px-6">
            {scopePreview && !editingScopeAdapterId && (
              <div>
                <ActionButton
                  size="sm"
                  variant="ghost"
                  onClick={() => setWizardStep("choose_scope")}
                >
                  <ArrowLeft className="h-3.5 w-3.5" />
                  <span>{t("sources.wizardStep2")}</span>
                </ActionButton>
              </div>
            )}
            <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4 sm:p-5">
              {renderYamlFormEditor()}
            </div>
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
