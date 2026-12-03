import {
  CheckCircle2,
  Plus,
  Radar,
  RefreshCw,
  Trash2,
  XCircle
} from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";
import {
  ActionButton,
  CopyActionButton,
  EmptyState,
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
import { TERMUX_START_DAEMON_COMMAND } from "../lib/prompts";
import { useConsoleStore, type DevicesTab } from "../store/consoleStore";
import type { DiscoveredLanPeer } from "../types/loom";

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
    case "android":
      return "Android";
    case "android-termux":
      return "Termux";
    default:
      return platform;
  }
}

export function DevicesModule() {
  const pushToast = useConsoleStore((s) => s.pushToast);
  const initialTab = useConsoleStore((s) => s.devicesInitialTab);

  const [activeTab, setActiveTab] = useState<DevicesTab>(initialTab);
  const [selectedDeviceId, setSelectedDeviceId] = useState<string | null>(null);
  const [peerUrlInput, setPeerUrlInput] = useState("");
  const [peerNameInput, setPeerNameInput] = useState("");
  const [discoveredPeers, setDiscoveredPeers] = useState<DiscoveredLanPeer[]>([]);
  const [diagTarget, setDiagTarget] = useState("");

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
    if (peer.compatibility === "incompatible") return `v${peer.remoteVersion} · 版本不兼容`;
    if (peer.compatibility === "compatible") return `v${peer.remoteVersion} · 兼容`;
    return `v${peer.remoteVersion}`;
  };

  useEffect(() => {
    if (!diagTarget && network?.diagnosticTarget) {
      setDiagTarget(network.diagnosticTarget);
    }
  }, [diagTarget, network?.diagnosticTarget]);

  const handleAddPeer = async (baseUrl: string, name?: string) => {
    const trimmed = baseUrl.trim();
    if (!trimmed) {
      pushToast({
        tone: "warn",
        title: "请输入设备地址",
        detail: "例如 http://10.0.0.12:18790"
      });
      return;
    }
    try {
      await addPeerMutation.mutateAsync({ baseUrl: trimmed, name: name?.trim() || undefined });
      await syncNowMutation.mutateAsync();
      setPeerUrlInput("");
      setPeerNameInput("");
      pushToast({
        tone: "success",
        title: "已连接并开始同步"
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "连接失败",
        detail: err instanceof Error ? err.message : "请检查地址格式"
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
        title: `已移除 ${peerName}`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "移除失败",
        detail: err instanceof Error ? err.message : "请重试"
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
            ? `发现 ${res.discovered.length} 台局域网设备`
            : "未发现局域网设备"
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "发现失败",
        detail: err instanceof Error ? err.message : "请检查局域网连接"
      });
    }
  };

  const handleRunDiagnose = async (targetOverride?: string) => {
    const target = (targetOverride ?? diagTarget).trim();
    if (!target) {
      pushToast({
        tone: "warn",
        title: "请输入目标地址"
      });
      return;
    }
    setDiagTarget(target);
    try {
      await diagnoseMutation.mutateAsync(target);
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "检测失败",
        detail: err instanceof Error ? err.message : "请检查地址格式"
      });
    }
  };

  const handleSyncNow = async () => {
    try {
      const res = await syncNowMutation.mutateAsync();
      pushToast({
        tone: "success",
        title: "同步完成",
        detail: `推送 ${res.pushedBundles} · 拉取 ${res.pulledBundles}`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "同步失败",
        detail: err instanceof Error ? err.message : "请重试"
      });
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--loom-border)] px-5 py-2 lg:px-6">
        <div className="flex items-center gap-4">
          <h1 className="text-[18px] font-semibold tracking-tight">设备</h1>
          <SegmentedControl
            size="sm"
            value={activeTab}
            onChange={setActiveTab}
            options={[
              { value: "peers", label: "设备列表" },
              { value: "topology", label: "拓扑图" },
              { value: "diagnose", label: "网络检测" },
              { value: "android", label: "手机接入" }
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
          <span>同步</span>
        </ActionButton>
      </div>

      <div className="loom-scrollbar flex-1 overflow-y-auto">
        {activeTab === "peers" && (
          <div className="mx-auto w-full max-w-4xl space-y-6 px-5 py-6 lg:px-6">
            <div className="space-y-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/60 px-4 py-3">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-3 text-[13px]">
                  <span className="text-[var(--loom-text-muted)]">本机地址</span>
                  <code className="font-mono text-[13px] font-medium text-[var(--loom-text)]">
                    {localListenAddr}
                  </code>
                  <span className="text-xs text-[var(--loom-text-muted)]">
                    {network?.localDeviceName ?? "本机"}
                  </span>
                </div>
                <CopyActionButton
                  text={localListenAddr}
                  label="复制"
                  size="sm"
                  variant="secondary"
                  onCopied={() => pushToast({ tone: "success", title: "已复制本机地址" })}
                />
              </div>
              {alternateLanUrls.length > 0 && (
                <div className="flex flex-wrap items-center gap-2 text-xs text-[var(--loom-text-muted)]">
                  <span>其他网卡</span>
                  {alternateLanUrls.map((url) => (
                    <CopyActionButton
                      key={url}
                      text={url}
                      label={url.replace(/^http:\/\//, "")}
                      size="sm"
                      variant="ghost"
                      onCopied={() => pushToast({ tone: "success", title: `已复制 ${url}` })}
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
                placeholder="输入对方地址，如 192.0.2.10:18790"
                className="h-9 min-w-[220px] flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
              />
              <input
                type="text"
                value={peerNameInput}
                onChange={(e) => setPeerNameInput(e.target.value)}
                placeholder="备注名（可选）"
                className="h-9 w-40 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
              />
              <ActionButton
                type="submit"
                variant="primary"
                disabled={addPeerMutation.isPending || syncNowMutation.isPending}
              >
                <Plus className="h-3.5 w-3.5" />
                <span>{addPeerMutation.isPending ? "连接中" : "连接"}</span>
              </ActionButton>
              <ActionButton
                variant="secondary"
                disabled={discoverMutation.isPending}
                onClick={() => void handleDiscoverLan()}
              >
                <Radar className={`h-3.5 w-3.5 ${discoverMutation.isPending ? "animate-spin" : ""}`} />
                <span>发现设备</span>
              </ActionButton>
            </form>

            {discoveredPeers.length > 0 && (
              <div className="space-y-2">
                <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                  局域网发现 ({discoveredPeers.length})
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
                          <div className="text-[13.5px] font-medium text-[var(--loom-text)]">
                            {item.instanceName.split(".")[0]}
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
                          <span>{alreadyAdded ? "重新连接" : "连接"}</span>
                        </ActionButton>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}

            {peers.length === 0 ? (
              <EmptyState
                message="还没有添加其他设备"
                action={
                  <ActionButton
                    variant="secondary"
                    disabled={discoverMutation.isPending}
                    onClick={() => void handleDiscoverLan()}
                  >
                    <Radar className="h-3.5 w-3.5" />
                    <span>发现局域网设备</span>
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
                          {platformText(peer.platform)}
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
                              : "在线"
                            : peer.lastError || "离线"}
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
                        <span>检测</span>
                      </ActionButton>
                      <ActionButton
                        size="sm"
                        variant="ghost"
                        disabled={removePeerMutation.isPending}
                        onClick={() => void handleRemovePeer(peer.id, peer.name)}
                        aria-label={`移除 ${peer.name}`}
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
                placeholder="http://IP:18790"
                className="h-9 min-w-[240px] flex-1 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 font-mono text-[13px] text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
              />
              <ActionButton
                variant="primary"
                disabled={diagnoseMutation.isPending}
                onClick={() => void handleRunDiagnose()}
              >
                <span>{diagnoseMutation.isPending ? "检测中..." : "开始检测"}</span>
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
              <EmptyState message="输入设备地址开始检测" />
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
                <h2 className="text-[15px] font-semibold">手机扫码或浏览器直连</h2>
                <p className="text-[13.5px] text-[var(--loom-text-secondary)]">
                  手机与电脑连接同一 Wi-Fi 后，直接用手机相机扫描右侧二维码即可免安装打开，随时查看会话并复制接力内容。
                </p>
                <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-[var(--loom-surface-subtle)] px-3.5 py-2.5">
                  <code className="truncate font-mono text-[13px] text-[var(--loom-text)]">
                    {localListenAddr}
                  </code>
                  <CopyActionButton
                    text={localListenAddr}
                    label="复制地址"
                    size="sm"
                    variant="secondary"
                  />
                </div>
              </div>
              <div className="flex justify-center">
                <QrCodeCard value={localListenAddr} size={144} />
              </div>
            </div>

            <div className="space-y-3 rounded-xl border border-[var(--loom-border)] p-5">
              <h2 className="text-[15px] font-semibold">Termux 双向同步</h2>
              <p className="text-[13.5px] text-[var(--loom-text-secondary)]">
                在 Termux 运行下方命令启动服务，再回到设备列表连接即可。
              </p>
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-[var(--loom-surface-subtle)] px-3.5 py-2.5">
                <code className="overflow-x-auto font-mono text-xs text-[var(--loom-text)]">
                  {TERMUX_START_DAEMON_COMMAND}
                </code>
                <CopyActionButton
                  text={TERMUX_START_DAEMON_COMMAND}
                  label="复制命令"
                  size="sm"
                  variant="secondary"
                  onCopied={() => pushToast({ tone: "success", title: "已复制命令" })}
                />
              </div>
              <div className="pt-1">
                <ActionButton size="sm" variant="ghost" onClick={() => setActiveTab("peers")}>
                  <span>前往设备列表添加</span>
                </ActionButton>
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
