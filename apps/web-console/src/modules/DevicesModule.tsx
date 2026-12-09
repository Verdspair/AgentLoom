import {
  Activity, ArrowLeft, ArrowRight, CheckCircle2, ChevronDown, ChevronRight,
  List, MoreHorizontal, Network, Pause, Play, Plus, QrCode, Radar, RefreshCw,
  Share2, Trash2, XCircle
} from "lucide-react";
import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { QrCodeCard } from "../components/QrCodeCard";
import { ActionButton, CopyActionButton, InfoTooltip, ModalDialog, StatusDot } from "../components/StatusPrimitives";
import { TopologyCanvas } from "../components/TopologyCanvas";
import {
  useAddPeerMutation, useDiagnoseNetworkMutation,
  useDiscoverLanPeersMutation, useHealthQuery, useNetworkQuery, usePeersQuery,
  useRemovePeerMutation, useRoutesQuery, useSyncNowMutation, useUpdatePeerPolicyMutation
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { localizeDaemonMessage, localizeDiagnosticStep, useI18n, type MessageKey, type ResolvedLocale } from "../lib/i18n";
import { TERMUX_START_DAEMON_COMMAND } from "../lib/prompts";
import { computePeerEdgeDirection, countActiveSyncFlows, createAllFlowRule, platformLabel } from "../lib/routeHelpers";
import { useConsoleStore } from "../store/consoleStore";
import { loomTransport } from "../transport/loomTransport";
import type {
  CatalogSummaryApp, DiagnosticStepResult, DiscoveredLanPeer, PeerPolicyUpdateRequest, PeerSummary
} from "../types/loom";

type TranslateFn = (key: MessageKey, params?: Record<string, string | number>) => string;

function buildPolicyPayload(peer: PeerSummary, overrides: Partial<PeerPolicyUpdateRequest>): PeerPolicyUpdateRequest {
  const existing = peer.policy;
  return {
    direction: existing?.direction ?? "bidirectional",
    inbound: existing?.inbound ?? createAllFlowRule(),
    outbound: existing?.outbound ?? createAllFlowRule(),
    relayEnabled: existing?.relayEnabled ?? true,
    delivery: existing?.delivery,
    ...overrides
  };
}

function formatSharedAppsSummary(apps: CatalogSummaryApp[], locale: ResolvedLocale, t: TranslateFn): string {
  if (apps.length === 0) return t("devices.noSharedApps");
  const sep = locale === "zh-CN" ? "、" : ", ";
  const visible = apps
    .slice(0, 3)
    .map((app) => (app.sessionCount > 0 ? `${app.displayName} (${app.sessionCount})` : app.displayName));
  return t("devices.sharedAppsSummary", {
    apps: `${visible.join(sep)}${apps.length > 3 ? ` +${apps.length - 3}` : ""}`
  });
}

function DiagnosticStepsInline({
  steps,
  loading,
  onHide
}: {
  steps: DiagnosticStepResult[];
  loading: boolean;
  onHide: () => void;
}) {
  const { locale, t } = useI18n();
  return (
    <div className="space-y-3 rounded-b-xl border-t border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55 px-4 py-3.5">
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-medium text-[var(--loom-text-muted)]">
          {loading ? t("devices.diagnoseRunning") : null}
        </span>
        <ActionButton size="sm" variant="ghost" onClick={onHide}>
          <span>{t("devices.hideDiagnose")}</span>
        </ActionButton>
      </div>
      {!loading && steps.length === 0 ? (
        <p className="text-xs text-[var(--loom-text-muted)]">{t("devices.diagnoseEmpty")}</p>
      ) : (
        <div className="space-y-2.5">
          {steps.map((rawStep) => {
            const step = localizeDiagnosticStep(rawStep, locale);
            return (
              <div key={`${step.step}-${step.layerName}`} className="space-y-1">
                <div className="flex items-center gap-2 text-[13px] font-medium text-[var(--loom-text)]">
                  {step.status === "ok" ? (
                    <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-[var(--loom-success)]" />
                  ) : (
                    <XCircle className="h-3.5 w-3.5 shrink-0 text-[var(--loom-danger)]" />
                  )}
                  <span>{step.layerName}</span>
                </div>
                <p className="pl-5.5 text-xs text-[var(--loom-text-secondary)]">{step.detail}</p>
                {step.suggestion && <p className="pl-5.5 text-xs text-[var(--loom-warn)]">{step.suggestion}</p>}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

interface PeerCardActions {
  onManageFlows: () => void;
  onTogglePause: () => void;
  onToggleRelay: () => void;
  onDiagnose: () => void;
  onRemove: () => void;
  onHideDiag: () => void;
}

function PeerOverflowMenu({
  peer,
  isPaused,
  relayEnabled,
  busy,
  actions
}: {
  peer: PeerSummary;
  isPaused: boolean;
  relayEnabled: boolean;
  busy: { toggling: boolean; diagnosing: boolean; removing: boolean };
  actions: PeerCardActions;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: PointerEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) setOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const itemCls =
    "flex min-h-[44px] w-full cursor-pointer items-center gap-2.5 rounded-lg px-3 py-2 text-left text-[13px] text-[var(--loom-text)] transition-colors hover:bg-[var(--loom-surface-subtle)] disabled:cursor-not-allowed disabled:opacity-45 sm:min-h-[36px]";
  const trigger = (fn: () => void) => () => {
    setOpen(false);
    fn();
  };

  return (
    <div ref={menuRef} className="relative">
      <button
        type="button"
        aria-label={t("devices.moreActions")}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="inline-flex min-h-[44px] min-w-[44px] cursor-pointer items-center justify-center rounded-lg text-[var(--loom-text-muted)] transition-colors hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)] sm:min-h-[36px] sm:min-w-[36px]"
      >
        <MoreHorizontal className="h-4 w-4" />
      </button>
      {open && (
        <div
          role="menu"
          className="absolute right-0 top-full z-30 mt-1.5 min-w-[204px] rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-1.5 shadow-lg"
        >
          <button type="button" role="menuitem" disabled={busy.toggling} onClick={trigger(actions.onTogglePause)} className={itemCls}>
            {isPaused ? <Play className="h-3.5 w-3.5 shrink-0 text-[var(--loom-success)]" /> : <Pause className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />}
            <span>{isPaused ? t("devices.resumeBtn") : t("devices.pauseBtn")}</span>
          </button>
          <button type="button" role="menuitem" disabled={busy.toggling} onClick={trigger(actions.onToggleRelay)} className={itemCls}>
            <Share2 className={`h-3.5 w-3.5 shrink-0 ${relayEnabled ? "text-[var(--loom-accent-text)]" : "text-[var(--loom-text-muted)]"}`} />
            <span>{relayEnabled ? t("devices.relayOn") : t("devices.relayOff")}</span>
          </button>
          <button type="button" role="menuitem" disabled={busy.diagnosing} onClick={trigger(actions.onDiagnose)} className={itemCls}>
            <Activity className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
            <span>{busy.diagnosing ? t("devices.diagnoseRunning") : t("devices.diagnoseStart")}</span>
          </button>
          <div className="my-1 border-t border-[var(--loom-border)]" />
          <button
            type="button"
            role="menuitem"
            disabled={busy.removing}
            onClick={trigger(actions.onRemove)}
            className="flex min-h-[44px] w-full cursor-pointer items-center gap-2.5 rounded-lg px-3 py-2 text-left text-[13px] text-[var(--loom-danger)] transition-colors hover:bg-[var(--loom-danger-soft)] disabled:cursor-not-allowed disabled:opacity-45 sm:min-h-[36px]"
          >
            <Trash2 className="h-3.5 w-3.5 shrink-0" />
            <span className="truncate">{t("devices.removeAria", { name: peer.name })}</span>
          </button>
        </div>
      )}
    </div>
  );
}

function PeerCard({
  peer,
  sharedAppsText,
  activeFlowCount,
  isExpanded,
  steps,
  busy,
  actions
}: {
  peer: PeerSummary;
  sharedAppsText: string;
  activeFlowCount: number;
  isExpanded: boolean;
  steps: DiagnosticStepResult[];
  busy: { toggling: boolean; diagnosing: boolean; removing: boolean };
  actions: PeerCardActions;
}) {
  const { t } = useI18n();
  const isPaused = peer.policy?.direction === "paused";
  const relayEnabled = peer.policy?.relayEnabled ?? true;
  const isInbound = peer.online && peer.latencyMs === null && peer.compatibilityDetail === "Connected via inbound LAN sync";

  return (
    <div className="relative rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
      <div className="px-4 py-3.5">
        <div className="flex items-center justify-between gap-3">
          <div className="flex min-w-0 items-center gap-2.5">
            <StatusDot tone={isPaused ? "neutral" : peer.online ? "success" : "neutral"} />
            <span className="truncate text-[15px] font-semibold tracking-tight text-[var(--loom-text)]">{peer.name}</span>
            <span className="shrink-0 rounded-md bg-[var(--loom-surface-subtle)] px-2 py-0.5 text-xs font-medium text-[var(--loom-text-secondary)]">
              {platformLabel(peer.platform, t)}
            </span>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            <span
              title={peer.lastError ?? undefined}
              className={`inline-flex items-center gap-1 whitespace-nowrap rounded-full px-2.5 py-1 text-xs font-medium ${
                isPaused || !peer.online
                  ? "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)]"
                  : "bg-[var(--loom-success-soft)] text-[var(--loom-success)]"
              }`}
            >
              {isPaused ? (
                <span>{t("devices.pausedStatus")}</span>
              ) : peer.online ? (
                peer.latencyMs !== null ? (
                  <span>{t("devices.online")} · {peer.latencyMs} ms</span>
                ) : isInbound ? (
                  <>
                    <span>{t("devices.onlineInbound")}</span>
                    <InfoTooltip text={t("devices.onlineInboundTip")} align="right" />
                  </>
                ) : (
                  <span>{t("devices.online")}</span>
                )
              ) : (
                <span>{t("devices.offline")}</span>
              )}
            </span>
            <PeerOverflowMenu peer={peer} isPaused={isPaused} relayEnabled={relayEnabled} busy={busy} actions={actions} />
          </div>
        </div>

        <div className="mt-2 flex flex-wrap items-center gap-x-2 gap-y-1 pl-4 text-xs text-[var(--loom-text-muted)]">
          <span className="max-w-full shrink-0 overflow-x-auto whitespace-nowrap font-mono text-[var(--loom-text-secondary)]">
            {peer.baseUrl}
          </span>
          <span aria-hidden="true" className="text-[var(--loom-border-strong)]">·</span>
          <span className="min-w-0 truncate">{sharedAppsText}</span>
        </div>

        <div className="mt-3.5 flex flex-wrap items-center justify-between gap-2 border-t border-[var(--loom-border)]/70 pt-3">
          <span className="inline-flex items-center gap-1.5 text-xs font-medium text-[var(--loom-text-secondary)]">
            {isPaused ? (
              <>
                <Pause className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                <span className="text-[var(--loom-text-muted)]">{t("devices.pausedStatus")}</span>
              </>
            ) : (
              <span>{t("devices.activeFlowsCount", { count: activeFlowCount })}</span>
            )}
          </span>
          <ActionButton size="sm" variant="secondary" onClick={actions.onManageFlows} className="min-h-[44px] sm:min-h-0">
            <span>{t("devices.manageFlowsBtn")}</span>
            <ArrowRight className="h-3.5 w-3.5" />
          </ActionButton>
        </div>
      </div>

      {isExpanded && <DiagnosticStepsInline steps={steps} loading={busy.diagnosing} onHide={actions.onHideDiag} />}
    </div>
  );
}

function CopyCodeRow({
  title,
  tip,
  code,
  copyLabel,
  onCopied
}: {
  title: string;
  tip: string;
  code: string;
  copyLabel: string;
  onCopied: () => void;
}) {
  const { t } = useI18n();
  return (
    <div className="min-w-0 flex-1 space-y-2.5">
      <div className="flex items-center gap-1.5 text-[13px] font-medium text-[var(--loom-text)]">
        <span>{title}</span>
        <InfoTooltip text={tip} />
      </div>
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-[var(--loom-surface-subtle)] px-3 py-2">
        <code className="overflow-x-auto whitespace-nowrap font-mono text-xs text-[var(--loom-text)]">{code}</code>
        <CopyActionButton text={code} label={copyLabel} copiedLabel={t("common.copied")} size="sm" variant="secondary" onCopied={onCopied} />
      </div>
    </div>
  );
}

export function DevicesModule() {
  const { locale, t } = useI18n();
  const runtime = useMemo(() => detectClientRuntime(), []);
  const pushToast = useConsoleStore((s) => s.pushToast);
  const devicesView = useConsoleStore((s) => s.devicesView);
  const openDevicesView = useConsoleStore((s) => s.openDevicesView);
  const openRoutesForDevice = useConsoleStore((s) => s.openRoutesForDevice);
  const isTopologyView = !runtime.isMobileClient && devicesView === "topology";

  const [mobileQrOpen, setMobileQrOpen] = useState(false);
  const [addDeviceOpen, setAddDeviceOpen] = useState(false);
  const [selectedDeviceId, setSelectedDeviceId] = useState<string | null>(null);
  const [peerUrlInput, setPeerUrlInput] = useState("");
  const [peerNameInput, setPeerNameInput] = useState("");
  const [discoveredPeers, setDiscoveredPeers] = useState<DiscoveredLanPeer[]>([]);
  const [expandedPeerId, setExpandedPeerId] = useState<string | null>(null);
  const [diagnosingPeerId, setDiagnosingPeerId] = useState<string | null>(null);
  const [togglingPeerId, setTogglingPeerId] = useState<string | null>(null);
  const [peerDiagSteps, setPeerDiagSteps] = useState<Record<string, DiagnosticStepResult[]>>({});
  const [manualDiagOpen, setManualDiagOpen] = useState(false);
  const [diagTarget, setDiagTarget] = useState("");
  const [manualDiagnosing, setManualDiagnosing] = useState(false);
  const [manualDiagSteps, setManualDiagSteps] = useState<DiagnosticStepResult[]>([]);
  const autoDiscoveredRef = useRef(false);
  const peerUrlInputRef = useRef<HTMLInputElement>(null);

  const { data: health } = useHealthQuery();
  const { data: network } = useNetworkQuery();
  const { data: peersData } = usePeersQuery();
  const { data: routesData } = useRoutesQuery();
  const addPeerMutation = useAddPeerMutation();
  const removePeerMutation = useRemovePeerMutation();
  const updatePeerPolicyMutation = useUpdatePeerPolicyMutation();
  const discoverMutation = useDiscoverLanPeersMutation();
  const syncNowMutation = useSyncNowMutation();
  const diagnoseMutation = useDiagnoseNetworkMutation();

  const peers = peersData?.peers ?? [];
  const catalogs = routesData?.catalogs ?? [];
  const routes = useMemo(() => (routesData?.routes ?? []).filter((r) => !r.deleted), [routesData?.routes]);
  const devices = network?.devices ?? [];
  const localDeviceId = health?.deviceId ?? network?.localDeviceId ?? catalogs.find((c) => c.isLocal)?.deviceId ?? "";
  const localListenAddr = network?.localListenAddr ?? "http://127.0.0.1:18790";
  const alternateLanUrls = (network?.localLanUrls ?? []).filter((u) => u !== localListenAddr);
  const showAddCard = peers.length === 0 || addDeviceOpen;

  const effectiveEdges = useMemo(
    () =>
      (network?.edges ?? []).map((edge) => {
        const peerId = edge.source === localDeviceId ? edge.target : edge.source;
        const peer = peers.find((p) => p.id === peerId);
        const baseDirection = peer ? (peer.policy?.direction ?? "bidirectional") : (edge.direction ?? "bidirectional");
        return { ...edge, direction: computePeerEdgeDirection(localDeviceId, peerId, baseDirection, routes) };
      }),
    [localDeviceId, network?.edges, peers, routes]
  );

  useEffect(() => {
    if (!diagTarget && network?.diagnosticTarget) setDiagTarget(network.diagnosticTarget);
  }, [diagTarget, network?.diagnosticTarget]);

  useEffect(() => {
    if (autoDiscoveredRef.current || isTopologyView || loomTransport.isDemoMode() || peers.length > 0) return;
    autoDiscoveredRef.current = true;
    discoverMutation.mutateAsync().then((res) => {
      if (res.discovered.length > 0) setDiscoveredPeers(res.discovered);
    }).catch(() => {});
  }, [discoverMutation, isTopologyView, peers.length]);

  const reportError = (title: string, err: unknown, fallback: string) => {
    pushToast({ tone: "danger", title, detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : fallback });
  };

  const handleAddPeer = async (baseUrl: string, name?: string) => {
    const trimmed = baseUrl.trim();
    if (!trimmed) {
      pushToast({
        tone: "warn",
        title: locale === "zh-CN" ? "请输入设备地址" : "Enter a peer address",
        detail: locale === "zh-CN" ? "例如 http://192.0.2.10:18790" : "e.g. http://192.0.2.10:18790"
      });
      return;
    }
    try {
      const resolvedName = name?.trim() || trimmed;
      await addPeerMutation.mutateAsync({ baseUrl: trimmed, name: name?.trim() || undefined });
      await syncNowMutation.mutateAsync();
      setPeerUrlInput("");
      setPeerNameInput("");
      setAddDeviceOpen(false);
      pushToast({ tone: "success", title: t("devices.addedPeer", { name: resolvedName }) });
    } catch (err) {
      reportError(t("sessions.connectFailed"), err, locale === "zh-CN" ? "请检查地址格式" : "Check the address format");
    }
  };

  const handleUpdatePeerPolicy = async (
    peer: PeerSummary,
    overrides: Partial<PeerPolicyUpdateRequest>,
    successTitle: string,
    tone: "success" | "info"
  ) => {
    setTogglingPeerId(peer.id);
    try {
      await updatePeerPolicyMutation.mutateAsync({ peerId: peer.id, req: buildPolicyPayload(peer, overrides) });
      pushToast({ tone, title: successTitle });
    } catch (err) {
      reportError(t("settings.saveFailed"), err, t("common.retry"));
    } finally {
      setTogglingPeerId((curr) => (curr === peer.id ? null : curr));
    }
  };

  const handleRemovePeer = async (peerId: string, peerName: string) => {
    try {
      await removePeerMutation.mutateAsync(peerId);
      setExpandedPeerId((curr) => (curr === peerId ? null : curr));
      setPeerDiagSteps((prev) => {
        if (!(peerId in prev)) return prev;
        const next = { ...prev };
        delete next[peerId];
        return next;
      });
      pushToast({ tone: "info", title: t("devices.removedPeer", { name: peerName }) });
    } catch (err) {
      reportError(locale === "zh-CN" ? "移除失败" : "Remove failed", err, t("common.retry"));
    }
  };

  const handleDiscoverLan = async () => {
    try {
      const res = await discoverMutation.mutateAsync();
      setDiscoveredPeers(res.discovered);
      pushToast({
        tone: res.discovered.length > 0 ? "success" : "info",
        title: res.discovered.length > 0 ? t("devices.discoveredCount", { count: res.discovered.length }) : t("devices.discoveredNone")
      });
    } catch (err) {
      reportError(locale === "zh-CN" ? "发现失败" : "Discovery failed", err, locale === "zh-CN" ? "请检查局域网连接" : "Check your LAN connection");
    }
  };

  const handleTestPeer = async (peerId: string, baseUrl: string) => {
    setExpandedPeerId(peerId);
    setDiagnosingPeerId(peerId);
    try {
      const res = await diagnoseMutation.mutateAsync(baseUrl);
      setPeerDiagSteps((prev) => ({ ...prev, [peerId]: res.diagnosticSteps ?? [] }));
    } catch (err) {
      reportError(locale === "zh-CN" ? "检测失败" : "Check failed", err, locale === "zh-CN" ? "请检查地址格式" : "Check the address format");
    } finally {
      setDiagnosingPeerId((curr) => (curr === peerId ? null : curr));
    }
  };

  const handleManualDiagnoseSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const target = diagTarget.trim();
    if (!target) {
      pushToast({ tone: "warn", title: locale === "zh-CN" ? "请输入目标地址" : "Enter a target address" });
      return;
    }
    setManualDiagnosing(true);
    try {
      const res = await diagnoseMutation.mutateAsync(target);
      setManualDiagSteps(res.diagnosticSteps ?? []);
    } catch (err) {
      reportError(locale === "zh-CN" ? "检测失败" : "Check failed", err, locale === "zh-CN" ? "请检查地址格式" : "Check the address format");
    } finally {
      setManualDiagnosing(false);
    }
  };

  const handleSyncNow = async () => {
    try {
      const res = await syncNowMutation.mutateAsync();
      pushToast({
        tone: "success",
        title: t("sessions.syncDone"),
        detail: t("sessions.syncDetail", { pushed: res.pushedBundles, pulled: res.pulledBundles })
      });
    } catch (err) {
      reportError(t("sessions.syncFailed"), err, t("common.retry"));
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="shrink-0 border-b border-[var(--loom-border)]">
        <div
          className={`mx-auto flex min-h-14 w-full ${isTopologyView ? "max-w-5xl" : "max-w-4xl"} flex-wrap items-center justify-between gap-3 px-4 py-2 sm:px-5 lg:px-6`}
        >
          <h1 className="text-[18px] font-semibold tracking-tight">{t("devices.title")}</h1>
          <div className="flex flex-wrap items-center gap-2">
            {!runtime.isMobileClient && (
              <ActionButton variant="ghost" size="sm" onClick={() => openDevicesView(isTopologyView ? "list" : "topology")}>
                {isTopologyView ? <List className="h-3.5 w-3.5" /> : <Network className="h-3.5 w-3.5" />}
                <span>{isTopologyView ? t("devices.listBtn") : t("devices.topologyBtn")}</span>
              </ActionButton>
            )}
            <ActionButton
              variant={addDeviceOpen && peers.length > 0 && !isTopologyView ? "secondary" : "ghost"}
              size="sm"
              onClick={() => {
                if (isTopologyView) {
                  openDevicesView("list");
                  setAddDeviceOpen(true);
                } else if (peers.length === 0) {
                  peerUrlInputRef.current?.focus();
                } else {
                  setAddDeviceOpen((open) => !open);
                }
              }}
              className="min-h-[44px] sm:min-h-0"
            >
              <Plus className="h-3.5 w-3.5" />
              <span>{t("devices.addDeviceBtn")}</span>
            </ActionButton>
            <ActionButton
              variant="primary"
              size="sm"
              disabled={syncNowMutation.isPending}
              onClick={() => void handleSyncNow()}
              className="min-h-[44px] sm:min-h-0"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${syncNowMutation.isPending ? "animate-spin" : ""}`} />
              <span>{syncNowMutation.isPending ? t("common.syncing") : t("common.sync")}</span>
            </ActionButton>
          </div>
        </div>
      </div>

      <div className="loom-scrollbar flex-1 overflow-y-auto">
        {isTopologyView ? (
          <div className="mx-auto w-full max-w-5xl space-y-5 px-4 py-6 sm:px-5 lg:px-6">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <ActionButton size="sm" variant="ghost" onClick={() => openDevicesView("list")}>
                <ArrowLeft className="h-3.5 w-3.5" />
                <span>{t("devices.backToPeers")}</span>
              </ActionButton>
              <InfoTooltip text={t("devices.topologyClickHint")} align="right" />
            </div>
            <TopologyCanvas
              devices={devices}
              edges={effectiveEdges}
              selectedDeviceId={selectedDeviceId}
              onSelectDevice={setSelectedDeviceId}
              onOpenRoutesForDevice={(peerId) => openRoutesForDevice(peerId)}
            />
          </div>
        ) : (
          <div className="mx-auto w-full max-w-4xl space-y-6 px-4 py-6 sm:px-5 lg:px-6">
            <section className="space-y-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55 px-4 py-3">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2.5 gap-y-1 text-[13px]">
                  <span className="shrink-0 text-xs font-medium text-[var(--loom-text-muted)]">{t("devices.localAddr")}</span>
                  <code className="max-w-full overflow-x-auto whitespace-nowrap font-mono text-[13px] font-medium text-[var(--loom-text)]">
                    {localListenAddr}
                  </code>
                  <span className="shrink-0 text-xs text-[var(--loom-text-muted)]">
                    {network?.localDeviceName ?? t("devices.localDeviceFallback")}
                  </span>
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  <CopyActionButton
                    text={localListenAddr}
                    label={t("common.copy")}
                    copiedLabel={t("common.copied")}
                    size="sm"
                    variant="secondary"
                    onCopied={() => pushToast({ tone: "success", title: t("devices.copiedLocalAddr") })}
                  />
                  {!runtime.isMobileClient && (
                    <ActionButton variant="ghost" size="sm" onClick={() => setMobileQrOpen(true)}>
                      <QrCode className="h-3.5 w-3.5" />
                      <span>{t("devices.mobileBtn")}</span>
                    </ActionButton>
                  )}
                </div>
              </div>
              {alternateLanUrls.length > 0 && (
                <div className="flex flex-wrap items-center gap-1.5 pt-0.5 text-xs text-[var(--loom-text-muted)]">
                  <span>{t("devices.otherNics")}</span>
                  {alternateLanUrls.map((url) => (
                    <CopyActionButton
                      key={url}
                      text={url}
                      label={url.replace("http://", "").replace("https://", "")}
                      copiedLabel={t("common.copied")}
                      size="sm"
                      variant="ghost"
                      onCopied={() => pushToast({ tone: "success", title: t("devices.copiedUrl", { url }) })}
                    />
                  ))}
                </div>
              )}
            </section>

            {showAddCard && (
              <section className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4">
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    void handleAddPeer(peerUrlInput, peerNameInput);
                  }}
                  className="flex flex-col gap-2.5 sm:flex-row sm:flex-wrap sm:items-center"
                >
                  <input
                    ref={peerUrlInputRef}
                    type="text"
                    value={peerUrlInput}
                    onChange={(e) => setPeerUrlInput(e.target.value)}
                    placeholder={t("devices.peerAddrPlaceholder")}
                    className="h-11 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9 sm:min-w-[220px]"
                  />
                  <input
                    type="text"
                    value={peerNameInput}
                    onChange={(e) => setPeerNameInput(e.target.value)}
                    placeholder={t("devices.peerNamePlaceholder")}
                    className="h-11 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9 sm:w-40"
                  />
                  <div className="flex items-center gap-2">
                    <ActionButton
                      type="submit"
                      variant="primary"
                      disabled={addPeerMutation.isPending || syncNowMutation.isPending}
                      className="min-h-[44px] flex-1 sm:min-h-0 sm:flex-none"
                    >
                      <Plus className="h-3.5 w-3.5" />
                      <span>{addPeerMutation.isPending ? t("devices.connecting") : t("devices.connect")}</span>
                    </ActionButton>
                    <ActionButton
                      variant="secondary"
                      disabled={discoverMutation.isPending}
                      onClick={() => void handleDiscoverLan()}
                      className="min-h-[44px] flex-1 sm:min-h-0 sm:flex-none"
                    >
                      <Radar className={`h-3.5 w-3.5 ${discoverMutation.isPending ? "animate-spin" : ""}`} />
                      <span>{t("devices.discover")}</span>
                    </ActionButton>
                  </div>
                </form>

                {discoveredPeers.length > 0 && (
                  <div className="mt-4 space-y-2 border-t border-[var(--loom-border)] pt-3.5">
                    <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                      {t("devices.discoveredTitle", { count: discoveredPeers.length })}
                    </div>
                    <div className="divide-y divide-[var(--loom-border)] rounded-lg border border-[var(--loom-border)]">
                      {discoveredPeers.map((item) => {
                        const alreadyAdded = peers.some((p) => p.baseUrl === item.baseUrl);
                        return (
                          <div
                            key={`${item.baseUrl}-${item.instanceName}`}
                            className="flex flex-wrap items-center justify-between gap-3 px-3.5 py-2.5"
                          >
                            <div className="min-w-0 flex-1">
                              <div className="flex flex-wrap items-center gap-2 text-[13.5px] font-medium text-[var(--loom-text)]">
                                <span>{item.instanceName.split(".")[0]}</span>
                                {item.platform && (
                                  <span className="rounded-md bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 text-xs font-normal text-[var(--loom-text-secondary)]">
                                    {platformLabel(item.platform, t)}
                                  </span>
                                )}
                              </div>
                              <div className="overflow-x-auto whitespace-nowrap font-mono text-xs text-[var(--loom-text-muted)]">
                                {item.baseUrl}
                              </div>
                            </div>
                            <ActionButton
                              size="sm"
                              variant="secondary"
                              disabled={addPeerMutation.isPending}
                              onClick={() => void handleAddPeer(item.baseUrl, item.instanceName.split(".")[0])}
                              className="min-h-[44px] sm:min-h-0"
                            >
                              <span>{alreadyAdded ? t("devices.reconnect") : t("devices.connect")}</span>
                            </ActionButton>
                          </div>
                        );
                      })}
                    </div>
                  </div>
                )}
              </section>
            )}

            <section>
              {peers.length === 0 ? (
                <p className="py-8 text-center text-sm text-[var(--loom-text-muted)]">{t("devices.noPeers")}</p>
              ) : (
                <div className="space-y-3">
                  {peers.map((peer) => {
                    const isPaused = peer.policy?.direction === "paused";
                    const nextRelay = !(peer.policy?.relayEnabled ?? true);
                    const peerCatalog = catalogs.find((c) => c.deviceId === peer.id);
                    return (
                      <PeerCard
                        key={peer.id}
                        peer={peer}
                        sharedAppsText={formatSharedAppsSummary(peerCatalog?.apps ?? [], locale, t)}
                        activeFlowCount={countActiveSyncFlows(routes, catalogs, peers, localDeviceId, peer.id)}
                        isExpanded={expandedPeerId === peer.id}
                        steps={peerDiagSteps[peer.id] ?? []}
                        busy={{
                          toggling: togglingPeerId === peer.id,
                          diagnosing: diagnosingPeerId === peer.id,
                          removing: removePeerMutation.isPending
                        }}
                        actions={{
                          onManageFlows: () => openRoutesForDevice(peer.id),
                          onTogglePause: () =>
                            void handleUpdatePeerPolicy(
                              peer,
                              { direction: isPaused ? "bidirectional" : "paused" },
                              isPaused ? t("devices.resumedPeer", { name: peer.name }) : t("devices.pausedPeer", { name: peer.name }),
                              "success"
                            ),
                          onToggleRelay: () =>
                            void handleUpdatePeerPolicy(
                              peer,
                              { relayEnabled: nextRelay },
                              nextRelay ? t("devices.relayEnabledToast", { name: peer.name }) : t("devices.relayDisabledToast", { name: peer.name }),
                              "info"
                            ),
                          onDiagnose: () => void handleTestPeer(peer.id, peer.baseUrl),
                          onRemove: () => void handleRemovePeer(peer.id, peer.name),
                          onHideDiag: () => setExpandedPeerId(null)
                        }}
                      />
                    );
                  })}
                </div>
              )}
            </section>

            <section className="pt-1">
              <button
                type="button"
                onClick={() => setManualDiagOpen((open) => !open)}
                className="inline-flex min-h-[44px] cursor-pointer items-center gap-1.5 text-xs font-medium text-[var(--loom-text-muted)] transition-colors hover:text-[var(--loom-text-secondary)] sm:min-h-0"
              >
                {manualDiagOpen ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
                <span>{t("devices.manualDiagnoseToggle")}</span>
              </button>
              {manualDiagOpen && (
                <div className="mt-2.5 overflow-hidden rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                  <form
                    onSubmit={(e) => void handleManualDiagnoseSubmit(e)}
                    className="flex flex-col gap-2.5 p-3.5 sm:flex-row sm:items-center"
                  >
                    <input
                      type="text"
                      value={diagTarget}
                      onChange={(e) => setDiagTarget(e.target.value)}
                      placeholder={t("devices.diagnosePlaceholder")}
                      className="h-11 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9"
                    />
                    <ActionButton type="submit" size="sm" variant="secondary" disabled={manualDiagnosing} className="min-h-[44px] sm:min-h-0">
                      <span>{manualDiagnosing ? t("devices.diagnoseRunning") : t("devices.diagnoseStart")}</span>
                    </ActionButton>
                  </form>
                  {(manualDiagnosing || manualDiagSteps.length > 0) && (
                    <DiagnosticStepsInline steps={manualDiagSteps} loading={manualDiagnosing} onHide={() => setManualDiagSteps([])} />
                  )}
                </div>
              )}
            </section>
          </div>
        )}
      </div>

      <ModalDialog
        open={mobileQrOpen && !runtime.isMobileClient}
        title={t("devices.mobileQrTitle")}
        onClose={() => setMobileQrOpen(false)}
        maxWidthClass="max-w-lg"
      >
        <div className="space-y-5">
          <div className="flex flex-col items-center gap-4 sm:flex-row sm:items-center">
            <QrCodeCard value={localListenAddr} size={148} />
            <CopyCodeRow
              title={t("devices.localAddr")}
              tip={t("devices.mobileQrTip")}
              code={localListenAddr}
              copyLabel={t("devices.copyAddr")}
              onCopied={() => pushToast({ tone: "success", title: t("devices.copiedUrl", { url: localListenAddr }) })}
            />
          </div>
          <div className="border-t border-[var(--loom-border)] pt-4">
            <CopyCodeRow
              title={t("devices.termuxTitle")}
              tip={t("devices.termuxTip")}
              code={TERMUX_START_DAEMON_COMMAND}
              copyLabel={t("devices.copyCmd")}
              onCopied={() => pushToast({ tone: "success", title: t("devices.copiedCmd") })}
            />
          </div>
        </div>
      </ModalDialog>
    </div>
  );
}
