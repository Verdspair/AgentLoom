import {
  ArrowLeft,
  ArrowRight,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  List,
  Network,
  Pause,
  Play,
  Plus,
  QrCode,
  Radar,
  RefreshCw,
  Share2,
  Trash2,
  XCircle
} from "lucide-react";
import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { QrCodeCard } from "../components/QrCodeCard";
import {
  ActionButton,
  CopyActionButton,
  EmptyState,
  InfoTooltip,
  ModalDialog,
  StatusDot
} from "../components/StatusPrimitives";
import { TopologyCanvas } from "../components/TopologyCanvas";
import {
  useAddPeerMutation,
  useDiagnoseNetworkMutation,
  useDiscoverLanPeersMutation,
  useHealthQuery,
  useNetworkQuery,
  usePeersQuery,
  useRemovePeerMutation,
  useRoutesQuery,
  useSyncNowMutation,
  useUpdatePeerPolicyMutation
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { localizeDaemonMessage, localizeDiagnosticStep, useI18n } from "../lib/i18n";
import { TERMUX_START_DAEMON_COMMAND } from "../lib/prompts";
import { computePeerEdgeDirection, createAllFlowRule, platformLabel } from "../lib/routeHelpers";
import { useConsoleStore } from "../store/consoleStore";
import { loomTransport } from "../transport/loomTransport";
import type {
  DiagnosticStepResult,
  DiscoveredLanPeer,
  PeerPolicyUpdateRequest,
  PeerSummary
} from "../types/loom";

function buildPolicyPayload(
  peer: PeerSummary,
  overrides: Partial<PeerPolicyUpdateRequest>
): PeerPolicyUpdateRequest {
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

function DiagnosticStepsInline({
  steps,
  loading,
  loadingLabel,
  emptyLabel,
  hideLabel,
  onHide
}: {
  steps: DiagnosticStepResult[];
  loading: boolean;
  loadingLabel: string;
  emptyLabel: string;
  hideLabel: string;
  onHide: () => void;
}) {
  const { locale } = useI18n();
  return (
    <div className="space-y-3 border-t border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55 px-4 py-3.5">
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-medium text-[var(--loom-text-muted)]">
          {loading ? loadingLabel : null}
        </span>
        <ActionButton size="sm" variant="ghost" onClick={onHide}>
          <span>{hideLabel}</span>
        </ActionButton>
      </div>

      {!loading && steps.length === 0 ? (
        <p className="text-xs text-[var(--loom-text-muted)]">{emptyLabel}</p>
      ) : (
        <div className="space-y-2.5">
          {steps.map((rawStep) => {
            const step = localizeDiagnosticStep(rawStep, locale);
            const isOk = step.status === "ok";
            return (
              <div key={`${step.step}-${step.layerName}`} className="space-y-1">
                <div className="flex items-center gap-2 text-[13px] font-medium text-[var(--loom-text)]">
                  {isOk ? (
                    <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-[var(--loom-success)]" />
                  ) : (
                    <XCircle className="h-3.5 w-3.5 shrink-0 text-[var(--loom-danger)]" />
                  )}
                  <span>{step.layerName}</span>
                </div>
                <p className="pl-5.5 text-xs text-[var(--loom-text-secondary)]">{step.detail}</p>
                {step.suggestion && (
                  <p className="pl-5.5 text-xs text-[var(--loom-warn)]">{step.suggestion}</p>
                )}
              </div>
            );
          })}
        </div>
      )}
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
  const routes = useMemo(
    () => (routesData?.routes ?? []).filter((r) => !r.deleted),
    [routesData?.routes]
  );
  const devices = network?.devices ?? [];
  const localDeviceId = health?.deviceId ?? network?.localDeviceId ?? "";
  const localListenAddr = network?.localListenAddr ?? "http://127.0.0.1:18790";
  const alternateLanUrls = (network?.localLanUrls ?? []).filter((u) => u !== localListenAddr);

  const effectiveEdges = useMemo(() => {
    const rawEdges = network?.edges ?? [];
    return rawEdges.map((edge) => {
      const peerId = edge.source === localDeviceId ? edge.target : edge.source;
      const peer = peers.find((p) => p.id === peerId);
      const direction = computePeerEdgeDirection(
        localDeviceId,
        peerId,
        peer?.policy?.direction ?? edge.direction,
        routes
      );
      return { ...edge, direction };
    });
  }, [localDeviceId, network?.edges, peers, routes]);

  const compatibilityLabel = (peer: PeerSummary) => {
    if (!peer.remoteVersion) return null;
    if (peer.compatibility === "incompatible") {
      return t("devices.compatIncompat", { version: peer.remoteVersion });
    }
    if (peer.compatibility === "compatible") {
      return t("devices.compatCross", { version: peer.remoteVersion });
    }
    return t("devices.compatMatch", { version: peer.remoteVersion });
  };

  useEffect(() => {
    if (!diagTarget && network?.diagnosticTarget) {
      setDiagTarget(network.diagnosticTarget);
    }
  }, [diagTarget, network?.diagnosticTarget]);

  useEffect(() => {
    if (
      autoDiscoveredRef.current ||
      isTopologyView ||
      loomTransport.isDemoMode() ||
      peers.length > 0
    ) {
      return;
    }
    autoDiscoveredRef.current = true;
    discoverMutation
      .mutateAsync()
      .then((res) => {
        if (res.discovered.length > 0) {
          setDiscoveredPeers(res.discovered);
        }
      })
      .catch(() => {});
  }, [discoverMutation, isTopologyView, peers.length]);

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
      pushToast({
        tone: "success",
        title: t("devices.addedPeer", { name: resolvedName })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("sessions.connectFailed"),
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : locale === "zh-CN"
              ? "请检查地址格式"
              : "Check the address format"
      });
    }
  };

  const handleFormSubmit = (e: FormEvent) => {
    e.preventDefault();
    void handleAddPeer(peerUrlInput, peerNameInput);
  };

  const handleTogglePeerPause = async (peer: PeerSummary) => {
    const currentlyPaused = peer.policy?.direction === "paused";
    const nextDirection = currentlyPaused ? "bidirectional" : "paused";
    setTogglingPeerId(peer.id);
    try {
      await updatePeerPolicyMutation.mutateAsync({
        peerId: peer.id,
        req: buildPolicyPayload(peer, { direction: nextDirection })
      });
      pushToast({
        tone: "success",
        title: currentlyPaused
          ? t("devices.resumedPeer", { name: peer.name })
          : t("devices.pausedPeer", { name: peer.name })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    } finally {
      setTogglingPeerId((curr) => (curr === peer.id ? null : curr));
    }
  };

  const handleTogglePeerRelay = async (peer: PeerSummary) => {
    const nextRelay = !(peer.policy?.relayEnabled ?? true);
    setTogglingPeerId(peer.id);
    try {
      await updatePeerPolicyMutation.mutateAsync({
        peerId: peer.id,
        req: buildPolicyPayload(peer, { relayEnabled: nextRelay })
      });
      pushToast({
        tone: "info",
        title: nextRelay
          ? t("devices.relayEnabledToast", { name: peer.name })
          : t("devices.relayDisabledToast", { name: peer.name })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("settings.saveFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    } finally {
      setTogglingPeerId((curr) => (curr === peer.id ? null : curr));
    }
  };

  const handleRemovePeer = async (peerId: string, peerName: string) => {
    try {
      await removePeerMutation.mutateAsync(peerId);
      setExpandedPeerId((curr) => (curr === peerId ? null : curr));
      setPeerDiagSteps((prev) => {
        if (!(peerId in prev)) {
          return prev;
        }
        const next = { ...prev };
        delete next[peerId];
        return next;
      });
      pushToast({
        tone: "info",
        title: t("devices.removedPeer", { name: peerName })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "zh-CN" ? "移除失败" : "Remove failed",
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  const handleDiscoverLan = async () => {
    try {
      const res = await discoverMutation.mutateAsync();
      setDiscoveredPeers(res.discovered);
      pushToast({
        tone: res.discovered.length > 0 ? "success" : "info",
        title:
          res.discovered.length > 0
            ? t("devices.discoveredCount", { count: res.discovered.length })
            : t("devices.discoveredNone")
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "zh-CN" ? "发现失败" : "Discovery failed",
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : locale === "zh-CN"
              ? "请检查局域网连接"
              : "Check your LAN connection"
      });
    }
  };

  const handleTestPeer = async (peerId: string, baseUrl: string) => {
    setExpandedPeerId(peerId);
    setDiagnosingPeerId(peerId);
    try {
      const res = await diagnoseMutation.mutateAsync(baseUrl);
      setPeerDiagSteps((prev) => ({
        ...prev,
        [peerId]: res.diagnosticSteps ?? []
      }));
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "zh-CN" ? "检测失败" : "Check failed",
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : locale === "zh-CN"
              ? "请检查地址格式"
              : "Check the address format"
      });
    } finally {
      setDiagnosingPeerId((curr) => (curr === peerId ? null : curr));
    }
  };

  const handleManualDiagnoseSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const target = diagTarget.trim();
    if (!target) {
      pushToast({
        tone: "warn",
        title: locale === "zh-CN" ? "请输入目标地址" : "Enter a target address"
      });
      return;
    }
    setManualDiagnosing(true);
    try {
      const res = await diagnoseMutation.mutateAsync(target);
      setManualDiagSteps(res.diagnosticSteps ?? []);
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "zh-CN" ? "检测失败" : "Check failed",
        detail:
          err instanceof Error
            ? localizeDaemonMessage(err.message, locale)
            : locale === "zh-CN"
              ? "请检查地址格式"
              : "Check the address format"
      });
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
        detail: t("sessions.syncDetail", {
          pushed: res.pushedBundles,
          pulled: res.pulledBundles
        })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("sessions.syncFailed"),
        detail: err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-4 py-2 sm:px-5 lg:px-6">
        <h1 className="text-[18px] font-semibold tracking-tight">{t("devices.title")}</h1>

        <div className="flex flex-wrap items-center gap-2">
          {!runtime.isMobileClient && (
            <>
              <ActionButton
                variant="ghost"
                size="sm"
                onClick={() => openDevicesView(isTopologyView ? "list" : "topology")}
              >
                {isTopologyView ? <List className="h-3.5 w-3.5" /> : <Network className="h-3.5 w-3.5" />}
                <span>{isTopologyView ? t("devices.listBtn") : t("devices.topologyBtn")}</span>
              </ActionButton>
              <ActionButton variant="secondary" size="sm" onClick={() => setMobileQrOpen(true)}>
                <QrCode className="h-3.5 w-3.5" />
                <span>{t("devices.mobileBtn")}</span>
              </ActionButton>
            </>
          )}

          <ActionButton
            variant="primary"
            size="sm"
            disabled={syncNowMutation.isPending}
            onClick={() => void handleSyncNow()}
          >
            <RefreshCw className={`h-3.5 w-3.5 ${syncNowMutation.isPending ? "animate-spin" : ""}`} />
            <span>{syncNowMutation.isPending ? t("common.syncing") : t("common.sync")}</span>
          </ActionButton>
        </div>
      </div>

      <div className="loom-scrollbar flex-1 overflow-y-auto">
        {isTopologyView ? (
          <div className="mx-auto w-full max-w-5xl space-y-4 px-4 py-5 sm:px-5 lg:px-6">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <ActionButton size="sm" variant="ghost" onClick={() => openDevicesView("list")}>
                <ArrowLeft className="h-3.5 w-3.5" />
                <span>{t("devices.backToPeers")}</span>
              </ActionButton>
              <span className="text-xs text-[var(--loom-text-muted)]">
                {t("devices.topologyClickHint")}
              </span>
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
          <div className="mx-auto w-full max-w-4xl space-y-5 px-4 py-5 sm:px-5 lg:px-6">
            <section className="space-y-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/60 px-4 py-3.5">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-[13px]">
                  <span className="text-[var(--loom-text-muted)]">{t("devices.localAddr")}</span>
                  <code className="break-all font-mono text-[13px] font-medium text-[var(--loom-text)]">
                    {localListenAddr}
                  </code>
                  <span className="text-xs text-[var(--loom-text-muted)]">
                    {network?.localDeviceName ?? t("devices.localDeviceFallback")}
                  </span>
                </div>
                <CopyActionButton
                  text={localListenAddr}
                  label={t("common.copy")}
                  copiedLabel={t("common.copied")}
                  size="sm"
                  variant="secondary"
                  onCopied={() => pushToast({ tone: "success", title: t("devices.copiedLocalAddr") })}
                />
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

            <section className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-4">
              <form
                onSubmit={handleFormSubmit}
                className="flex flex-col gap-2.5 sm:flex-row sm:flex-wrap sm:items-center"
              >
                <input
                  type="text"
                  value={peerUrlInput}
                  onChange={(e) => setPeerUrlInput(e.target.value)}
                  placeholder={t("devices.peerAddrPlaceholder")}
                  className="h-10 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9 sm:min-w-[220px]"
                />
                <input
                  type="text"
                  value={peerNameInput}
                  onChange={(e) => setPeerNameInput(e.target.value)}
                  placeholder={t("devices.peerNamePlaceholder")}
                  className="h-10 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9 sm:w-40"
                />
                <div className="flex items-center gap-2">
                  <ActionButton
                    type="submit"
                    variant="primary"
                    disabled={addPeerMutation.isPending || syncNowMutation.isPending}
                    className="flex-1 sm:flex-none"
                  >
                    <Plus className="h-3.5 w-3.5" />
                    <span>{addPeerMutation.isPending ? t("devices.connecting") : t("devices.connect")}</span>
                  </ActionButton>
                  <ActionButton
                    variant="secondary"
                    disabled={discoverMutation.isPending}
                    onClick={() => void handleDiscoverLan()}
                    className="flex-1 sm:flex-none"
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
                          <div className="min-w-0">
                            <div className="flex flex-wrap items-center gap-2 text-[13.5px] font-medium text-[var(--loom-text)]">
                              <span>{item.instanceName.split(".")[0]}</span>
                              {item.platform && (
                                <span className="text-xs font-normal text-[var(--loom-text-muted)]">
                                  {platformLabel(item.platform, t)}
                                </span>
                              )}
                              {item.version && (
                                <span className="text-xs font-normal text-[var(--loom-text-muted)]">
                                  v{item.version}
                                </span>
                              )}
                            </div>
                            <div className="break-all font-mono text-xs text-[var(--loom-text-muted)]">
                              {item.baseUrl}
                            </div>
                          </div>
                          <ActionButton
                            size="sm"
                            variant="secondary"
                            disabled={addPeerMutation.isPending}
                            onClick={() =>
                              void handleAddPeer(item.baseUrl, item.instanceName.split(".")[0])
                            }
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

            <section>
              {peers.length === 0 ? (
                <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                  <EmptyState
                    message={t("devices.noPeers")}
                    action={
                      <ActionButton
                        variant="secondary"
                        disabled={discoverMutation.isPending}
                        onClick={() => void handleDiscoverLan()}
                      >
                        <Radar className="h-3.5 w-3.5" />
                        <span>{t("devices.discoverLan")}</span>
                      </ActionButton>
                    }
                  />
                </div>
              ) : (
                <div className="divide-y divide-[var(--loom-border)] overflow-hidden rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]">
                  {peers.map((peer) => {
                    const isExpanded = expandedPeerId === peer.id;
                    const isDiagnosing = diagnosingPeerId === peer.id;
                    const isToggling = togglingPeerId === peer.id;
                    const steps = peerDiagSteps[peer.id] ?? [];
                    const isPaused = peer.policy?.direction === "paused";
                    const relayEnabled = peer.policy?.relayEnabled ?? true;
                    const isInboundChannel =
                      peer.online &&
                      peer.latencyMs === null &&
                      peer.compatibilityDetail === "Connected via inbound LAN sync";
                    const matchingRoutesCount =
                      peer.routeCount ??
                      routes.filter(
                        (r) => r.source.deviceId === peer.id || r.target.deviceId === peer.id
                      ).length;

                    return (
                      <div key={peer.id}>
                        <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
                          <div className="min-w-0 flex-1">
                            <div className="flex flex-wrap items-center gap-2">
                              <StatusDot tone={peer.online ? "success" : "neutral"} />
                              <span className="text-[14px] font-medium text-[var(--loom-text)]">
                                {peer.name}
                              </span>
                              <span className="text-xs text-[var(--loom-text-muted)]">
                                {platformLabel(peer.platform, t)}
                              </span>
                              {compatibilityLabel(peer) && (
                                <span
                                  className={`text-xs ${
                                    peer.compatibility === "incompatible"
                                      ? "text-[var(--loom-danger)]"
                                      : "text-[var(--loom-text-muted)]"
                                  }`}
                                >
                                  {compatibilityLabel(peer)}
                                </span>
                              )}
                              {isPaused && (
                                <span className="inline-flex items-center rounded-md bg-[var(--loom-surface-subtle)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--loom-text-muted)]">
                                  ⏸ {t("devices.dirPaused")}
                                </span>
                              )}
                              {relayEnabled && (
                                <span className="inline-flex items-center rounded-md bg-[var(--loom-accent-soft)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--loom-accent-text)]">
                                  {t("devices.relayBadge")}
                                </span>
                              )}
                            </div>

                            <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 pl-4 text-xs text-[var(--loom-text-muted)]">
                              <span className="break-all font-mono">{peer.baseUrl}</span>
                              <span
                                title={peer.lastError ?? undefined}
                                className="inline-flex items-center gap-1"
                              >
                                {peer.online ? (
                                  peer.latencyMs !== null ? (
                                    <span>{peer.latencyMs} ms</span>
                                  ) : isInboundChannel ? (
                                    <>
                                      <span className="text-[var(--loom-success)]">
                                        {t("devices.onlineInbound")}
                                      </span>
                                      <InfoTooltip text={t("devices.onlineInboundTip")} />
                                    </>
                                  ) : (
                                    <span>{t("devices.online")}</span>
                                  )
                                ) : (
                                  <span>{t("devices.offline")}</span>
                                )}
                              </span>
                              <span className="font-mono">
                                ↑{peer.pushedBundles} ↓{peer.pulledBundles}
                              </span>
                            </div>
                          </div>

                          <div className="flex flex-wrap items-center gap-1.5">
                            <ActionButton
                              size="sm"
                              variant="secondary"
                              onClick={() => openRoutesForDevice(peer.id)}
                            >
                              <span>{t("devices.routesCountBtn", { count: matchingRoutesCount })}</span>
                              <ArrowRight className="h-3.5 w-3.5" />
                            </ActionButton>
                            <ActionButton
                              size="sm"
                              variant="ghost"
                              disabled={isToggling}
                              onClick={() => void handleTogglePeerPause(peer)}
                            >
                              {isPaused ? (
                                <Play className="h-3.5 w-3.5 text-[var(--loom-success)]" />
                              ) : (
                                <Pause className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                              )}
                              <span>{isPaused ? t("devices.resumeBtn") : t("devices.pauseBtn")}</span>
                            </ActionButton>
                            <ActionButton
                              size="sm"
                              variant="ghost"
                              disabled={isToggling}
                              onClick={() => void handleTogglePeerRelay(peer)}
                              className={
                                relayEnabled ? "text-[var(--loom-accent-text)]" : undefined
                              }
                            >
                              <Share2 className="h-3.5 w-3.5" />
                              <span>{t("devices.relayToggleBtn")}</span>
                            </ActionButton>
                            <ActionButton
                              size="sm"
                              variant="ghost"
                              disabled={isDiagnosing}
                              onClick={() => void handleTestPeer(peer.id, peer.baseUrl)}
                            >
                              <span>
                                {isDiagnosing ? t("devices.diagnoseRunning") : t("devices.diagnose")}
                              </span>
                            </ActionButton>
                            <ActionButton
                              size="sm"
                              variant="ghost"
                              disabled={removePeerMutation.isPending}
                              onClick={() => void handleRemovePeer(peer.id, peer.name)}
                              aria-label={t("devices.removeAria", { name: peer.name })}
                            >
                              <Trash2 className="h-3.5 w-3.5 text-[var(--loom-text-muted)] hover:text-[var(--loom-danger)]" />
                            </ActionButton>
                          </div>
                        </div>

                        {isExpanded && (
                          <DiagnosticStepsInline
                            steps={steps}
                            loading={isDiagnosing}
                            loadingLabel={t("devices.diagnoseRunning")}
                            emptyLabel={t("devices.diagnoseEmpty")}
                            hideLabel={t("devices.hideDiagnose")}
                            onHide={() => setExpandedPeerId(null)}
                          />
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </section>

            <section className="pt-1">
              <button
                type="button"
                onClick={() => setManualDiagOpen((open) => !open)}
                className="inline-flex cursor-pointer items-center gap-1.5 text-xs font-medium text-[var(--loom-text-muted)] transition-colors hover:text-[var(--loom-text-secondary)]"
              >
                {manualDiagOpen ? (
                  <ChevronDown className="h-3.5 w-3.5" />
                ) : (
                  <ChevronRight className="h-3.5 w-3.5" />
                )}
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
                      className="h-10 min-w-0 flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none sm:h-9"
                    />
                    <ActionButton type="submit" size="sm" variant="secondary" disabled={manualDiagnosing}>
                      <span>
                        {manualDiagnosing ? t("devices.diagnoseRunning") : t("devices.diagnoseStart")}
                      </span>
                    </ActionButton>
                  </form>

                  {(manualDiagnosing || manualDiagSteps.length > 0) && (
                    <DiagnosticStepsInline
                      steps={manualDiagSteps}
                      loading={manualDiagnosing}
                      loadingLabel={t("devices.diagnoseRunning")}
                      emptyLabel={t("devices.diagnoseEmpty")}
                      hideLabel={t("devices.hideDiagnose")}
                      onHide={() => setManualDiagSteps([])}
                    />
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
            <div className="min-w-0 flex-1 space-y-2.5">
              <div className="flex items-center gap-1.5 text-[13px] font-medium text-[var(--loom-text)]">
                <span>{t("devices.localAddr")}</span>
                <InfoTooltip text={t("devices.mobileQrTip")} />
              </div>
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-[var(--loom-surface-subtle)] px-3 py-2">
                <code className="break-all font-mono text-xs text-[var(--loom-text)]">
                  {localListenAddr}
                </code>
                <CopyActionButton
                  text={localListenAddr}
                  label={t("devices.copyAddr")}
                  copiedLabel={t("common.copied")}
                  size="sm"
                  variant="secondary"
                  onCopied={() =>
                    pushToast({
                      tone: "success",
                      title: t("devices.copiedUrl", { url: localListenAddr })
                    })
                  }
                />
              </div>
            </div>
          </div>

          <div className="space-y-2.5 border-t border-[var(--loom-border)] pt-4">
            <div className="flex items-center gap-1.5 text-[13px] font-medium text-[var(--loom-text)]">
              <span>{t("devices.termuxTitle")}</span>
              <InfoTooltip text={t("devices.termuxTip")} />
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-[var(--loom-surface-subtle)] px-3 py-2">
              <code className="overflow-x-auto font-mono text-xs text-[var(--loom-text)]">
                {TERMUX_START_DAEMON_COMMAND}
              </code>
              <CopyActionButton
                text={TERMUX_START_DAEMON_COMMAND}
                label={t("devices.copyCmd")}
                copiedLabel={t("common.copied")}
                size="sm"
                variant="secondary"
                onCopied={() => pushToast({ tone: "success", title: t("devices.copiedCmd") })}
              />
            </div>
          </div>
        </div>
      </ModalDialog>
    </div>
  );
}
