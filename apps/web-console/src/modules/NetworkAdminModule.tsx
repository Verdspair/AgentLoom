import {
  Activity,
  CheckCircle2,
  Globe,
  Laptop,
  Network,
  Plus,
  Radar,
  RefreshCw,
  Smartphone,
  Terminal,
  Trash2,
  Wifi,
  WifiOff,
  XCircle
} from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";
import {
  ActionButton,
  CopyActionButton,
  PanelCard,
  ToneBadge
} from "../components/StatusPrimitives";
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
import { formatRelativeIso } from "../lib/format";
import { TERMUX_START_DAEMON_COMMAND } from "../lib/prompts";
import { useConsoleStore, type NetworkHubTab } from "../store/consoleStore";
import type { DiscoveredLanPeer } from "../types/loom";

export function NetworkAdminModule() {
  const pushToast = useConsoleStore((s) => s.pushToast);
  const initialTab = useConsoleStore((s) => s.networkInitialTab);

  const [activeTab, setActiveTab] = useState<NetworkHubTab>(initialTab);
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
        title: "请先输入局域网设备地址",
        detail: "例如 http://198.51.100.22:18790"
      });
      return;
    }
    try {
      await addPeerMutation.mutateAsync({ baseUrl: trimmed, name: name?.trim() || undefined });
      const syncRes = await syncNowMutation.mutateAsync();
      setPeerUrlInput("");
      setPeerNameInput("");
      pushToast({
        tone: "success",
        title: "已添加局域网设备并完成同步",
        detail: `已连接 ${trimmed} · 推送 ${syncRes.pushedBundles} 包 · 拉取 ${syncRes.pulledBundles} 包`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "添加设备失败",
        detail: err instanceof Error ? err.message : "请确认地址格式为 http://<局域网IP>:18790"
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
        title: `已移除设备：${peerName}`,
        detail: "已停止向该地址推送与拉取，不影响本地历史数据。"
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
            ? `mDNS 发现 ${res.discovered.length} 台局域网设备`
            : "暂未发现广播中的局域网设备",
        detail:
          res.discovered.length > 0
            ? "点击任意设备的「+ 添加并同步」即可直连。"
            : "也可在上方直接输入 http://<局域网IP>:18790 添加。"
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "局域网自动发现失败",
        detail: err instanceof Error ? err.message : "请检查局域网 mDNS 广播是否可用"
      });
    }
  };

  const handleRunDiagnose = async (targetOverride?: string) => {
    const target = (targetOverride ?? diagTarget).trim();
    if (!target) {
      pushToast({
        tone: "warn",
        title: "请输入要检测的目标地址",
        detail: "例如 198.51.100.22:18790 或 http://198.51.100.22:18790"
      });
      return;
    }
    setDiagTarget(target);
    try {
      await diagnoseMutation.mutateAsync(target);
      pushToast({
        tone: "success",
        title: "连通性与 FakeIP 自检完成",
        detail: `已检测目标：${target}`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "网络自检失败",
        detail: err instanceof Error ? err.message : "请检查输入地址格式"
      });
    }
  };

  const handleSyncNow = async () => {
    try {
      const res = await syncNowMutation.mutateAsync();
      pushToast({
        tone: "success",
        title: "已向全部在线设备完成同步",
        detail: `采集 ${res.capturedRecords} 条 · 推送 ${res.pushedBundles} 包 · 拉取 ${res.pulledBundles} 包`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "同步失败",
        detail: err instanceof Error ? err.message : "请重试"
      });
    }
  };

  const onlinePeerCount = peers.filter((p) => p.online).length;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight sm:text-xl">局域网设备互联台</h1>
          <p className="text-xs text-[var(--loom-text-muted)]">
            零密码、零账号、零配对口令：安装 AgentLoom 后输入局域网地址或 mDNS 一键发现，立即互相同步。
          </p>
        </div>

        <div className="flex flex-wrap gap-1.5 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-1">
          {[
            { id: "peers" as const, label: "设备互联与拓扑", icon: <Network className="h-3.5 w-3.5" /> },
            { id: "diagnose" as const, label: "连通性与 FakeIP 自检", icon: <Activity className="h-3.5 w-3.5" /> },
            { id: "android" as const, label: "Android / Termux 接入", icon: <Smartphone className="h-3.5 w-3.5" /> }
          ].map((tab) => (
            <button
              key={tab.id}
              type="button"
              onClick={() => setActiveTab(tab.id)}
              className={`flex cursor-pointer items-center gap-1.5 rounded-xl px-3 py-1.5 text-xs font-medium transition-colors ${
                activeTab === tab.id
                  ? "bg-[var(--loom-accent)] text-white"
                  : "text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-subtle)]"
              }`}
            >
              {tab.icon}
              <span>{tab.label}</span>
            </button>
          ))}
        </div>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface)] px-4 py-3 text-xs">
        <div className="flex flex-wrap items-center gap-3">
          <div className="flex items-center gap-2">
            <Laptop className="h-4 w-4 text-[var(--loom-accent)]" />
            <span className="font-semibold text-[var(--loom-text)]">
              本机设备：{network?.localDeviceName ?? "alice-mac"}
            </span>
          </div>
          <span className="text-[var(--loom-text-muted)]">|</span>
          <div className="flex items-center gap-2">
            <span className="text-[var(--loom-text-muted)]">本机局域网监听地址：</span>
            <code className="rounded-lg bg-[var(--loom-surface-subtle)] px-2 py-0.5 font-mono font-semibold text-[var(--loom-accent-text)]">
              {localListenAddr}
            </code>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <CopyActionButton
            text={localListenAddr}
            label="复制本机地址"
            size="sm"
            onCopied={() =>
              pushToast({
                tone: "success",
                title: "已复制本机局域网地址",
                detail: "可在另一台设备的 AgentLoom 中直接粘贴添加。"
              })
            }
          />
          <ActionButton
            size="sm"
            variant="primary"
            disabled={syncNowMutation.isPending}
            onClick={() => void handleSyncNow()}
          >
            <RefreshCw className={`h-3.5 w-3.5 ${syncNowMutation.isPending ? "animate-spin" : ""}`} />
            <span>立即同步</span>
          </ActionButton>
        </div>
      </div>

      {activeTab === "peers" && (
        <div className="space-y-4">
          <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
            <div className="xl:col-span-5">
              <PanelCard
                title="+ 添加局域网设备"
                subtitle="输入另一台设备的 http://<局域网IP>:18790，添加后立刻连通并触发同步。"
              >
                <form onSubmit={handleFormSubmit} className="space-y-3 text-xs">
                  <label className="block space-y-1">
                    <span className="text-[11px] font-medium text-[var(--loom-text-secondary)]">
                      对端设备地址（必填）
                    </span>
                    <input
                      type="text"
                      value={peerUrlInput}
                      onChange={(e) => setPeerUrlInput(e.target.value)}
                      placeholder="http://198.51.100.22:18790"
                      className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2 font-mono text-xs focus:border-[var(--loom-accent)] focus:outline-none"
                    />
                  </label>

                  <label className="block space-y-1">
                    <span className="text-[11px] font-medium text-[var(--loom-text-secondary)]">
                      设备备注名称（可选，留空自动从对端读取）
                    </span>
                    <input
                      type="text"
                      value={peerNameInput}
                      onChange={(e) => setPeerNameInput(e.target.value)}
                      placeholder="例如 office-win 或 studio-linux"
                      className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2 text-xs focus:border-[var(--loom-accent)] focus:outline-none"
                    />
                  </label>

                  <div className="flex flex-wrap items-center gap-2 pt-1">
                    <ActionButton
                      type="submit"
                      variant="primary"
                      disabled={addPeerMutation.isPending || syncNowMutation.isPending}
                    >
                      <Plus className="h-3.5 w-3.5" />
                      <span>{addPeerMutation.isPending ? "连接中..." : "添加并立即同步"}</span>
                    </ActionButton>
                    <ActionButton
                      variant="secondary"
                      disabled={discoverMutation.isPending}
                      onClick={() => void handleDiscoverLan()}
                    >
                      <Radar className={`h-3.5 w-3.5 ${discoverMutation.isPending ? "animate-spin" : ""}`} />
                      <span>
                        {discoverMutation.isPending ? "扫描局域网..." : "局域网自动发现 (mDNS)"}
                      </span>
                    </ActionButton>
                  </div>
                </form>

                {discoveredPeers.length > 0 && (
                  <div className="mt-4 space-y-2 border-t border-[var(--loom-border)] pt-3 text-xs">
                    <div className="font-semibold text-[var(--loom-text)]">
                      mDNS 发现的局域网设备 ({discoveredPeers.length})
                    </div>
                    {discoveredPeers.map((item) => {
                      const alreadyAdded = peers.some((p) => p.baseUrl === item.baseUrl);
                      return (
                        <div
                          key={`${item.baseUrl}-${item.instanceName}`}
                          className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-2.5"
                        >
                          <div className="min-w-0">
                            <div className="truncate font-semibold">{item.instanceName}</div>
                            <div className="font-mono text-[11px] text-[var(--loom-text-muted)]">
                              {item.baseUrl}
                            </div>
                          </div>
                          <ActionButton
                            size="sm"
                            variant={alreadyAdded ? "secondary" : "primary"}
                            disabled={addPeerMutation.isPending}
                            onClick={() =>
                              void handleAddPeer(
                                item.baseUrl,
                                item.instanceName.split(".")[0]
                              )
                            }
                          >
                            <Plus className="h-3 w-3" />
                            <span>{alreadyAdded ? "重新连接" : "添加并同步"}</span>
                          </ActionButton>
                        </div>
                      );
                    })}
                  </div>
                )}
              </PanelCard>
            </div>

            <div className="xl:col-span-7">
              <PanelCard
                title="局域网设备连接拓扑图"
                subtitle={`本机直连局域网 HTTP 同步 · 在线对端 ${onlinePeerCount} / ${peers.length}`}
              >
                <TopologyCanvas
                  devices={devices}
                  edges={edges}
                  selectedDeviceId={selectedDeviceId}
                  onSelectDevice={(id) => setSelectedDeviceId(id)}
                />
              </PanelCard>
            </div>
          </div>

          <PanelCard
            title={`已添加的局域网设备 (${peers.length})`}
            subtitle="查看在线状态、往返延迟与累计同步包数，随时一键检测或移除。"
          >
            {peers.length === 0 ? (
              <div className="rounded-2xl border border-dashed border-[var(--loom-border)] p-8 text-center text-xs text-[var(--loom-text-muted)]">
                还没有添加其他局域网设备。在上方输入对端地址或点击「局域网自动发现 (mDNS)」即可开始同步。
              </div>
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full text-left text-xs">
                  <thead>
                    <tr className="border-b border-[var(--loom-border)] text-[var(--loom-text-muted)]">
                      <th className="py-2 pr-3 font-medium">设备名称</th>
                      <th className="py-2 pr-3 font-medium">局域网地址</th>
                      <th className="py-2 pr-3 font-medium">状态 / 延迟</th>
                      <th className="py-2 pr-3 font-medium">已同步包数</th>
                      <th className="py-2 pr-3 font-medium">添加时间</th>
                      <th className="py-2 text-right font-medium">操作</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-[var(--loom-border)]">
                    {peers.map((peer) => (
                      <tr key={peer.id}>
                        <td className="py-2.5 pr-3">
                          <div className="font-semibold text-[var(--loom-text)]">{peer.name}</div>
                          <div className="font-mono text-[10px] text-[var(--loom-text-muted)]">
                            {peer.platform} · {peer.id}
                          </div>
                        </td>
                        <td className="py-2.5 pr-3 font-mono text-[11px]">{peer.baseUrl}</td>
                        <td className="py-2.5 pr-3">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <ToneBadge tone={peer.online ? "success" : "neutral"} dot>
                              {peer.online ? (
                                <span className="inline-flex items-center gap-1">
                                  <Wifi className="h-3 w-3" />
                                  在线{peer.latencyMs !== null ? ` · ${peer.latencyMs}ms` : ""}
                                </span>
                              ) : (
                                <span className="inline-flex items-center gap-1">
                                  <WifiOff className="h-3 w-3" />
                                  离线
                                </span>
                              )}
                            </ToneBadge>
                          </div>
                          {peer.lastError && (
                            <div className="mt-1 text-[11px] text-[var(--loom-warn)]">
                              {peer.lastError}
                            </div>
                          )}
                        </td>
                        <td className="py-2.5 pr-3 font-mono text-[11px]">
                          推送 {peer.pushedBundles} · 拉取 {peer.pulledBundles}
                        </td>
                        <td className="py-2.5 pr-3 text-[var(--loom-text-muted)]">
                          {formatRelativeIso(peer.addedAt)}
                        </td>
                        <td className="py-2.5 text-right">
                          <div className="flex justify-end gap-1.5">
                            <ActionButton
                              size="sm"
                              variant="secondary"
                              onClick={() => {
                                setActiveTab("diagnose");
                                void handleRunDiagnose(peer.baseUrl);
                              }}
                            >
                              <Activity className="h-3 w-3" />
                              <span>检测</span>
                            </ActionButton>
                            <ActionButton
                              size="sm"
                              variant="danger"
                              disabled={removePeerMutation.isPending}
                              onClick={() => void handleRemovePeer(peer.id, peer.name)}
                            >
                              <Trash2 className="h-3 w-3" />
                              <span>移除</span>
                            </ActionButton>
                          </div>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </PanelCard>
        </div>
      )}

      {activeTab === "diagnose" && (
        <PanelCard
          title="连通性与 FakeIP 自检"
          subtitle="输入目标局域网地址（如 198.51.100.22:18790），一键检测是否被代理 FakeIP（198.18.0.0/16）劫持以及 TCP 端口是否可达。"
        >
          <div className="space-y-4 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <input
                type="text"
                value={diagTarget}
                onChange={(e) => setDiagTarget(e.target.value)}
                placeholder="http://198.51.100.22:18790 或 198.51.100.22:18790"
                className="min-w-[260px] flex-1 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2 font-mono text-xs focus:border-[var(--loom-accent)] focus:outline-none"
              />
              <ActionButton
                variant="primary"
                disabled={diagnoseMutation.isPending}
                onClick={() => void handleRunDiagnose()}
              >
                <Activity className="h-3.5 w-3.5" />
                <span>{diagnoseMutation.isPending ? "检测中..." : "一键检测"}</span>
              </ActionButton>
            </div>

            {peers.length > 0 && (
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-[11px] text-[var(--loom-text-muted)]">快捷选择已添加设备：</span>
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
                <ActionButton
                  size="sm"
                  variant="ghost"
                  onClick={() => void handleRunDiagnose("http://198.18.0.15:18790")}
                >
                  <span>测试 FakeIP 识别</span>
                </ActionButton>
              </div>
            )}

            <div className="space-y-2.5">
              {(network?.diagnosticSteps ?? []).length === 0 ? (
                <div className="rounded-2xl border border-dashed border-[var(--loom-border)] p-6 text-center text-[var(--loom-text-muted)]">
                  输入目标局域网地址并点击「一键检测」查看结果。
                </div>
              ) : (
                (network?.diagnosticSteps ?? []).map((step) => {
                  const isOk = step.status === "ok";
                  const isBlocked = step.status === "blocked";
                  return (
                    <div
                      key={`${step.step}-${step.layerName}`}
                      className={`rounded-2xl border p-3.5 ${
                        isBlocked
                          ? "border-[var(--loom-danger)]/35 bg-[var(--loom-danger-soft)]/50"
                          : isOk
                            ? "border-[var(--loom-success)]/30 bg-[var(--loom-success-soft)]/40"
                            : "border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]"
                      }`}
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-2 font-semibold">
                          {isOk ? (
                            <CheckCircle2 className="h-4 w-4 text-[var(--loom-success)]" />
                          ) : (
                            <XCircle className="h-4 w-4 text-[var(--loom-danger)]" />
                          )}
                          <span>
                            步骤 {step.step} · {step.layerName}
                          </span>
                        </div>
                        <ToneBadge tone={isOk ? "success" : isBlocked ? "danger" : "neutral"}>
                          {step.status}
                        </ToneBadge>
                      </div>
                      <p className="mt-1.5 text-[var(--loom-text-secondary)]">{step.detail}</p>
                      {step.suggestion && (
                        <div className="mt-2 rounded-xl border border-[var(--loom-warn)]/30 bg-[var(--loom-warn-soft)] p-2.5 text-[11px] text-[var(--loom-warn)]">
                          建议：{step.suggestion}
                        </div>
                      )}
                    </div>
                  );
                })
              )}
            </div>
          </div>
        </PanelCard>
      )}

      {activeTab === "android" && (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
          <PanelCard
            title="方式 ① Android 浏览器 / APK 直连本机控制台"
            subtitle="无需安装配置或扫码配对口令，手机与电脑在同一 Wi-Fi 下直接打开即可查看进度与复制 UHL 接力包。"
          >
            <div className="space-y-3 text-xs text-[var(--loom-text-secondary)]">
              <div className="flex items-start gap-2.5 rounded-xl bg-[var(--loom-surface-subtle)] p-3">
                <Globe className="mt-0.5 h-4 w-4 shrink-0 text-[var(--loom-accent)]" />
                <div className="min-w-0 flex-1">
                  <div className="font-semibold text-[var(--loom-text)]">
                    在手机浏览器或 Android APK 中访问本机地址
                  </div>
                  <div className="mt-1.5 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 py-1.5 font-mono text-[11px]">
                    <span className="truncate">{localListenAddr}</span>
                    <CopyActionButton text={localListenAddr} label="复制地址" size="sm" variant="ghost" />
                  </div>
                </div>
              </div>
              <p className="leading-relaxed text-[var(--loom-text-muted)]">
                启动本机守护进程时请使用 <code className="font-mono">--bind 0.0.0.0:18790</code> 监听局域网网卡，手机打开上方局域网地址即可实时浏览各设备会话并复制 UHL 接力卡。
              </p>
            </div>
          </PanelCard>

          <PanelCard
            title="方式 ② Android Termux 运行 loom 独立节点"
            subtitle="在 Termux 内运行 loom daemon，然后把手机局域网 IP 填回「+ 添加局域网设备」即可双向同步。"
          >
            <div className="space-y-3 text-xs text-[var(--loom-text-secondary)]">
              <div className="rounded-xl bg-[var(--loom-surface-subtle)] p-3">
                <div className="mb-1.5 flex items-center justify-between">
                  <span className="flex items-center gap-1.5 font-semibold text-[var(--loom-text)]">
                    <Terminal className="h-4 w-4 text-[var(--loom-accent)]" />
                    在 Termux 中启动守护进程
                  </span>
                  <CopyActionButton
                    text={TERMUX_START_DAEMON_COMMAND}
                    label="复制命令"
                    size="sm"
                    onCopied={() =>
                      pushToast({
                        tone: "success",
                        title: "已复制 Termux 启动命令"
                      })
                    }
                  />
                </div>
                <pre className="overflow-x-auto rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] p-2.5 font-mono text-[11px]">
                  {TERMUX_START_DAEMON_COMMAND}
                </pre>
              </div>
              <div className="space-y-1 text-[11px] text-[var(--loom-text-muted)]">
                <div>1. 在 Termux 中运行上述命令启动本机节点并开启局域网 mDNS 广播。</div>
                <div>2. 回到「设备互联与拓扑」点击「局域网自动发现 (mDNS)」或手动填入手机 IP:18790。</div>
                <div>3. 添加成功后立刻开始增量双向同步，无需配对口令或角色分配。</div>
              </div>
              <div className="flex justify-end pt-1">
                <ActionButton size="sm" variant="primary" onClick={() => setActiveTab("peers")}>
                  <Plus className="h-3.5 w-3.5" />
                  <span>前往添加 Termux 设备</span>
                </ActionButton>
              </div>
            </div>
          </PanelCard>
        </div>
      )}
    </div>
  );
}
