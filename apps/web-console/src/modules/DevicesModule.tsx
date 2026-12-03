import {
  CheckCircle2,
  Plus,
  Radar,
  RefreshCw,
  Trash2,
  XCircle
} from "lucide-react";
import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  ActionButton,
  CopyActionButton,
  EmptyState,
  InfoTooltip,
  SegmentedControl,
  StatusDot
} from "../components/StatusPrimitives";
import { QrCodeCard } from "../components/QrCodeCard";
import { TopologyCanvas } from "../components/TopologyCanvas";
import {
  useAddPeerMutation,
  useDiagnoseNetworkMutation,
  useDiscoverLanPeersMutation,
  useNetworkQuery,
  usePeersQuery,
  useRemovePeerMutation,
  useSyncNowMutation
} from "../hooks/useLoomApi";
import { detectClientRuntime } from "../lib/clientEnv";
import { useI18n } from "../lib/i18n";
import { TERMUX_START_DAEMON_COMMAND } from "../lib/prompts";
import { useConsoleStore, type DevicesTab } from "../store/consoleStore";
import { loomTransport } from "../transport/loomTransport";
import type { DiscoveredLanPeer } from "../types/loom";

function platformText(
  platform: string,
  t: ReturnType<typeof useI18n>["t"]
): string {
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
      return t("platform.android-termux");
    case "ios":
      return t("platform.ios");
    case "unknown":
      return t("platform.unknown");
    default:
      return platform || t("platform.unknown");
  }
}

export function DevicesModule() {
  const { locale, t } = useI18n();
  const runtime = detectClientRuntime();
  const pushToast = useConsoleStore((s) => s.pushToast);
  const initialTab = useConsoleStore((s) => s.devicesInitialTab);

  const [activeTab, setActiveTab] = useState<DevicesTab>(initialTab);
  const [selectedDeviceId, setSelectedDeviceId] = useState<string | null>(null);
  const [peerUrlInput, setPeerUrlInput] = useState("");
  const [peerNameInput, setPeerNameInput] = useState("");
  const [discoveredPeers, setDiscoveredPeers] = useState<DiscoveredLanPeer[]>([]);
  const [diagTarget, setDiagTarget] = useState("");
  const autoDiscoveredRef = useRef(false);

  useEffect(() => {
    setActiveTab(initialTab);
  }, [initialTab]);

  const { data: network } = useNetworkQuery();
  const { data: peersData } = usePeersQuery();
  const addPeerMutation = useAddPeerMutation();
  const removePeerMutation = useRemovePeerMutation();
  const discoverMutation = useDiscoverLanPeersMutation();
  const syncNowMutation = useSyncNowMutation();
  const diagnoseMutation = useDiagnoseNetworkMutation();

  const peers = peersData?.peers ?? [];
  const devices = network?.devices ?? [];
  const edges = network?.edges ?? [];
  const localListenAddr = network?.localListenAddr ?? "http://127.0.0.1:18790";
  const alternateLanUrls = (network?.localLanUrls ?? []).filter((u) => u !== localListenAddr);

  const compatibilityLabel = (peer: (typeof peers)[number]) => {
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
      activeTab !== "peers" ||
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
  }, [activeTab, discoverMutation, peers.length]);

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
            ? err.message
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

  const handleRemovePeer = async (peerId: string, peerName: string) => {
    try {
      await removePeerMutation.mutateAsync(peerId);
      pushToast({
        tone: "info",
        title: t("devices.removedPeer", { name: peerName })
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "zh-CN" ? "移除失败" : "Remove failed",
        detail: err instanceof Error ? err.message : t("common.retry")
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
            ? err.message
            : locale === "zh-CN"
              ? "请检查局域网连接"
              : "Check your LAN connection"
      });
    }
  };

  const handleRunDiagnose = async (targetOverride?: string) => {
    const target = (targetOverride ?? diagTarget).trim();
    if (!target) {
      pushToast({
        tone: "warn",
        title: locale === "zh-CN" ? "请输入目标地址" : "Enter a target address"
      });
      return;
    }
    setDiagTarget(target);
    try {
      await diagnoseMutation.mutateAsync(target);
    } catch (err) {
      pushToast({
        tone: "danger",
        title: locale === "zh-CN" ? "检测失败" : "Check failed",
        detail:
          err instanceof Error
            ? err.message
            : locale === "zh-CN"
              ? "请检查地址格式"
              : "Check the address format"
      });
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
        detail: err instanceof Error ? err.message : t("common.retry")
      });
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-5 py-2 lg:px-6">
        <div className="flex items-center gap-4">
          <h1 className="text-[18px] font-semibold tracking-tight">{t("devices.title")}</h1>
          <SegmentedControl
            size="sm"
            value={activeTab}
            onChange={setActiveTab}
            options={[
              { value: "peers", label: t("devices.tabPeers") },
              { value: "topology", label: t("devices.tabTopology") },
              { value: "diagnose", label: t("devices.tabDiagnose") },
              { value: "android", label: t("devices.tabMobile") }
            ]}
          />
        </div>

        <ActionButton
          variant="secondary"
          size="sm"
          disabled={syncNowMutation.isPending}
          onClick={() => void handleSyncNow()}
        >
          <RefreshCw className={`h-3.5 w-3.5 ${syncNowMutation.isPending ? "animate-spin" : ""}`} />
          <span>{syncNowMutation.isPending ? t("common.syncing") : t("common.sync")}</span>
        </ActionButton>
      </div>

      <div className="loom-scrollbar flex-1 overflow-y-auto">
        {activeTab === "peers" && (
          <div className="mx-auto w-full max-w-4xl space-y-6 px-5 py-6 lg:px-6">
            <div className="space-y-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/60 px-4 py-3">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-3 text-[13px]">
                  <span className="text-[var(--loom-text-muted)]">{t("devices.localAddr")}</span>
                  <code className="font-mono text-[13px] font-medium text-[var(--loom-text)]">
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
                  onCopied={() =>
                    pushToast({ tone: "success", title: t("devices.copiedLocalAddr") })
                  }
                />
              </div>
              {alternateLanUrls.length > 0 && (
                <div className="flex flex-wrap items-center gap-2 text-xs text-[var(--loom-text-muted)]">
                  <span>{t("devices.otherNics")}</span>
                  {alternateLanUrls.map((url) => (
                    <CopyActionButton
                      key={url}
                      text={url}
                      label={url.replace(/^http:\/\//, "")}
                      copiedLabel={t("common.copied")}
                      size="sm"
                      variant="ghost"
                      onCopied={() =>
                        pushToast({ tone: "success", title: t("devices.copiedUrl", { url }) })
                      }
                    />
                  ))}
                </div>
              )}
            </div>

            <form
              onSubmit={handleFormSubmit}
              className="flex flex-wrap items-center gap-2.5"
            >
              <input
                type="text"
                value={peerUrlInput}
                onChange={(e) => setPeerUrlInput(e.target.value)}
                placeholder={t("devices.peerAddrPlaceholder")}
                className="h-9 min-w-[220px] flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
              />
              <input
                type="text"
                value={peerNameInput}
                onChange={(e) => setPeerNameInput(e.target.value)}
                placeholder={t("devices.peerNamePlaceholder")}
                className="h-9 w-40 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
              />
              <ActionButton
                type="submit"
                variant="primary"
                disabled={addPeerMutation.isPending || syncNowMutation.isPending}
              >
                <Plus className="h-3.5 w-3.5" />
                <span>
                  {addPeerMutation.isPending ? t("devices.connecting") : t("devices.connect")}
                </span>
              </ActionButton>
              <ActionButton
                variant="secondary"
                disabled={discoverMutation.isPending}
                onClick={() => void handleDiscoverLan()}
              >
                <Radar className={`h-3.5 w-3.5 ${discoverMutation.isPending ? "animate-spin" : ""}`} />
                <span>{t("devices.discover")}</span>
              </ActionButton>
            </form>

            {discoveredPeers.length > 0 && (
              <div className="space-y-2">
                <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {t("devices.discoveredTitle", { count: discoveredPeers.length })}
                </div>
                <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                  {discoveredPeers.map((item) => {
                    const alreadyAdded = peers.some((p) => p.baseUrl === item.baseUrl);
                    return (
                      <div
                        key={`${item.baseUrl}-${item.instanceName}`}
                        className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
                      >
                        <div className="min-w-0">
                          <div className="flex items-center gap-2 text-[13.5px] font-medium text-[var(--loom-text)]">
                            <span>{item.instanceName.split(".")[0]}</span>
                            {item.platform && (
                              <span className="text-xs font-normal text-[var(--loom-text-muted)]">
                                {platformText(item.platform, t)}
                              </span>
                            )}
                            {item.version && (
                              <span className="text-xs font-normal text-[var(--loom-text-muted)]">
                                v{item.version}
                              </span>
                            )}
                          </div>
                          <div className="font-mono text-xs text-[var(--loom-text-muted)]">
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
                          <span>
                            {alreadyAdded ? t("devices.reconnect") : t("devices.connect")}
                          </span>
                        </ActionButton>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}

            {peers.length === 0 ? (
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
            ) : (
              <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                {peers.map((peer) => (
                  <div
                    key={peer.id}
                    className="flex flex-wrap items-center justify-between gap-4 px-4 py-3.5"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2.5">
                        <StatusDot tone={peer.online ? "success" : "neutral"} />
                        <span className="text-[14px] font-medium text-[var(--loom-text)]">
                          {peer.name}
                        </span>
                        <span className="text-xs text-[var(--loom-text-muted)]">
                          {platformText(peer.platform, t)}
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
                      </div>
                      <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 pl-4 text-xs text-[var(--loom-text-muted)]">
                        <span className="font-mono">{peer.baseUrl}</span>
                        <span>
                          {peer.online
                            ? peer.latencyMs !== null
                              ? `${peer.latencyMs} ms`
                              : t("devices.online")
                            : peer.lastError || t("devices.offline")}
                        </span>
                        <span className="font-mono">
                          ↑{peer.pushedBundles} ↓{peer.pulledBundles}
                        </span>
                      </div>
                    </div>

                    <div className="flex items-center gap-1">
                      <ActionButton
                        size="sm"
                        variant="ghost"
                        onClick={() => {
                          setActiveTab("diagnose");
                          void handleRunDiagnose(peer.baseUrl);
                        }}
                      >
                        <span>{t("devices.diagnose")}</span>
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
                ))}
              </div>
            )}
          </div>
        )}

        {activeTab === "topology" && (
          <div className="mx-auto w-full max-w-5xl px-5 py-6 lg:px-6">
            <TopologyCanvas
              devices={devices}
              edges={edges}
              selectedDeviceId={selectedDeviceId}
              onSelectDevice={setSelectedDeviceId}
            />
          </div>
        )}

        {activeTab === "diagnose" && (
          <div className="mx-auto w-full max-w-3xl space-y-5 px-5 py-6 lg:px-6">
            <div className="flex flex-wrap items-center gap-2.5">
              <input
                type="text"
                value={diagTarget}
                onChange={(e) => setDiagTarget(e.target.value)}
                placeholder={t("devices.diagnosePlaceholder")}
                className="h-9 min-w-[240px] flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
              />
              <ActionButton
                variant="primary"
                disabled={diagnoseMutation.isPending}
                onClick={() => void handleRunDiagnose()}
              >
                <span>
                  {diagnoseMutation.isPending
                    ? t("devices.diagnoseRunning")
                    : t("devices.diagnoseStart")}
                </span>
              </ActionButton>
            </div>

            {peers.length > 0 && (
              <div className="flex flex-wrap items-center gap-2">
                {peers.map((peer) => (
                  <ActionButton
                    key={peer.id}
                    size="sm"
                    variant="secondary"
                    onClick={() => void handleRunDiagnose(peer.baseUrl)}
                  >
                    <span>{peer.name}</span>
                  </ActionButton>
                ))}
              </div>
            )}

            {(network?.diagnosticSteps ?? []).length === 0 ? (
              <EmptyState message={t("devices.diagnoseEmpty")} />
            ) : (
              <div className="divide-y divide-[var(--loom-border)] rounded-xl border border-[var(--loom-border)]">
                {(network?.diagnosticSteps ?? []).map((step) => {
                  const isOk = step.status === "ok";
                  return (
                    <div key={`${step.step}-${step.layerName}`} className="space-y-1.5 px-4 py-4">
                      <div className="flex items-center gap-2 text-[13.5px] font-medium text-[var(--loom-text)]">
                        {isOk ? (
                          <CheckCircle2 className="h-4 w-4 text-[var(--loom-success)]" />
                        ) : (
                          <XCircle className="h-4 w-4 text-[var(--loom-danger)]" />
                        )}
                        <span>{step.layerName}</span>
                      </div>
                      <p className="pl-6 text-[13px] text-[var(--loom-text-secondary)]">
                        {step.detail}
                      </p>
                      {step.suggestion && (
                        <p className="pl-6 text-xs text-[var(--loom-warn)]">{step.suggestion}</p>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}

        {activeTab === "android" && (
          <div className="mx-auto w-full max-w-3xl space-y-4 px-5 py-6 lg:px-6">
            <div className="flex flex-col gap-5 rounded-xl border border-[var(--loom-border)] p-5 sm:flex-row sm:items-center sm:justify-between">
              <div className="min-w-0 flex-1 space-y-3">
                <div className="flex items-center gap-1.5">
                  <h2 className="text-[15px] font-semibold">{t("devices.mobileQrTitle")}</h2>
                  <InfoTooltip text={t("devices.mobileQrTip")} />
                </div>
                <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-[var(--loom-surface-subtle)] px-3.5 py-2.5">
                  <code className="truncate font-mono text-[13px] text-[var(--loom-text)]">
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
              {!runtime.isMobileClient && (
                <div className="flex justify-center">
                  <QrCodeCard value={localListenAddr} size={144} />
                </div>
              )}
            </div>

            <div className="space-y-3 rounded-xl border border-[var(--loom-border)] p-5">
              <div className="flex items-center gap-1.5">
                <h2 className="text-[15px] font-semibold">{t("devices.termuxTitle")}</h2>
                <InfoTooltip text={t("devices.termuxTip")} />
              </div>
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-[var(--loom-surface-subtle)] px-3.5 py-2.5">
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
              <div className="pt-1">
                <ActionButton size="sm" variant="ghost" onClick={() => setActiveTab("peers")}>
                  <span>{t("devices.backToPeers")}</span>
                </ActionButton>
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
