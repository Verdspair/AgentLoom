import {
  Activity,
  AlertTriangle,
  CheckCircle2,
  KeyRound,
  Lock,
  Network,
  QrCode,
  Shield,
  ShieldAlert,
  ShieldCheck,
  Smartphone,
  Terminal,
  Unlock,
  UserX
} from "lucide-react";
import { useEffect, useState } from "react";
import {
  ActionButton,
  CopyActionButton,
  ModalDialog,
  PanelCard,
  ToneBadge
} from "../components/StatusPrimitives";
import { TopologyCanvas } from "../components/TopologyCanvas";
import {
  useCompletePairingMutation,
  useDiagnoseNetworkMutation,
  useInitAdminVaultMutation,
  useLockAdminVaultMutation,
  useNetworkAdminQuery,
  useRevokeDeviceMutation,
  useStartPairingMutation,
  useUnlockAdminVaultMutation,
  useUpdateDeviceEnvSecretMutation,
  useUpdateDeviceRoleMutation
} from "../hooks/useLoomApi";
import { shortDigest } from "../lib/format";
import { TERMUX_VERIFIED_INSTALL_COMMAND } from "../lib/prompts";
import { useConsoleStore } from "../store/consoleStore";
import type { PairingSessionResponse, WorkspaceRole } from "../types/loom";

type NetworkTab = "topology" | "admin" | "secrets" | "diagnose" | "android";

const ROLE_OPTIONS: WorkspaceRole[] = ["Owner", "Member", "Viewer", "BlindVault", "None"];

function DeterministicQrMatrix({ seed }: { seed: string }) {
  const size = 15;
  const cells: boolean[] = [];
  for (let row = 0; row < size; row += 1) {
    for (let col = 0; col < size; col += 1) {
      const inCorner =
        (row < 4 && col < 4) ||
        (row < 4 && col >= size - 4) ||
        (row >= size - 4 && col < 4);
      if (inCorner) {
        const border =
          row === 0 ||
          col === 0 ||
          row === 3 ||
          col === 3 ||
          row === size - 1 ||
          col === size - 1 ||
          row === size - 4 ||
          col === size - 4;
        cells.push(border || (row % 3 === 1 && col % 3 === 1));
      } else {
        const ch = seed.charCodeAt((row * size + col) % Math.max(1, seed.length));
        cells.push(((ch + row * 7 + col * 13) % 3) === 0);
      }
    }
  }

  return (
    <svg
      viewBox={`0 0 ${size} ${size}`}
      className="h-36 w-36 rounded-xl border border-[var(--loom-border)] bg-white p-2"
      aria-label="一次性配对二维码"
    >
      {cells.map((filled, idx) => {
        if (!filled) {
          return null;
        }
        const x = idx % size;
        const y = Math.floor(idx / size);
        return <rect key={idx} x={x} y={y} width={1} height={1} fill="#111827" />;
      })}
    </svg>
  );
}

export function NetworkAdminModule() {
  const pushToast = useConsoleStore((s) => s.pushToast);
  const networkInitialTab = useConsoleStore((s) => s.networkInitialTab);

  const [activeTab, setActiveTab] = useState<NetworkTab>(networkInitialTab);
  const [selectedDeviceId, setSelectedDeviceId] = useState<string | null>("dev_alice_mac");

  const [pairingOpen, setPairingOpen] = useState(false);
  const [pairingSession, setPairingSession] = useState<PairingSessionResponse | null>(null);
  const [pairCodeInput, setPairCodeInput] = useState("");
  const [pairDeviceName, setPairDeviceName] = useState("alice-linux-box");
  const [pairPlatform, setPairPlatform] = useState<
    "macos" | "windows" | "linux" | "android-apk" | "android-termux"
  >("linux");
  const [pairWorkspaceId, setPairWorkspaceId] = useState("demo-app");
  const [pairRole, setPairRole] = useState<WorkspaceRole>("Member");
  const [tofuVerified, setTofuVerified] = useState(false);

  const [unlockPassphrase, setUnlockPassphrase] = useState("");
  const [trustLocalDevice, setTrustLocalDevice] = useState(true);
  const [initModalOpen, setInitModalOpen] = useState(false);
  const [initPassphrase, setInitPassphrase] = useState("");
  const [generatedMnemonic, setGeneratedMnemonic] = useState<string[] | null>(null);

  const [revokeTargetId, setRevokeTargetId] = useState<string | null>(null);
  const [diagTargetId, setDiagTargetId] = useState<string>("dev_alice_win");
  const [termuxWorkspaceRole, setTermuxWorkspaceRole] = useState<WorkspaceRole>("Member");

  useEffect(() => {
    setActiveTab(networkInitialTab);
  }, [networkInitialTab]);

  const { data } = useNetworkAdminQuery();
  const diagnoseMutation = useDiagnoseNetworkMutation();
  const startPairingMutation = useStartPairingMutation();
  const completePairingMutation = useCompletePairingMutation();
  const initAdminMutation = useInitAdminVaultMutation();
  const unlockAdminMutation = useUnlockAdminVaultMutation();
  const lockAdminMutation = useLockAdminVaultMutation();
  const updateRoleMutation = useUpdateDeviceRoleMutation();
  const revokeMutation = useRevokeDeviceMutation();
  const updateEnvSecretMutation = useUpdateDeviceEnvSecretMutation();

  const devices = data?.devices ?? [];
  const edges = data?.edges ?? [];
  const workspaces = data?.workspaces ?? [];
  const selectedDevice = devices.find((d) => d.deviceId === selectedDeviceId) ?? devices[0] ?? null;
  const adminUnlocked =
    data?.adminVaultState === "unlocked_keychain" || data?.adminVaultState === "unlocked_session";

  const handleOpenPairing = async () => {
    setPairingOpen(true);
    setTofuVerified(false);
    const session = await startPairingMutation.mutateAsync();
    setPairingSession(session);
    setPairCodeInput(session.shortCode);
  };

  const handleCompletePairing = async () => {
    await completePairingMutation.mutateAsync({
      pairingCode: pairCodeInput,
      deviceName: pairDeviceName,
      platform: pairPlatform,
      workspaceId: pairWorkspaceId,
      role: pairRole
    });
    setPairingOpen(false);
    pushToast({
      tone: "success",
      title: `设备 ${pairDeviceName} 已完成零信任双向配对`,
      detail: `已在工作区 ${pairWorkspaceId} 授予 ${pairRole} 角色并签发最新策略。`
    });
  };

  const handleInitVault = async () => {
    try {
      const res = await initAdminMutation.mutateAsync({
        passphrase: initPassphrase,
        trustLocalDevice
      });
      setGeneratedMnemonic(res.mnemonicWords);
      pushToast({
        tone: "success",
        title: "已生成信任域 24 词助记词与加密密库",
        detail: "请离线手写备份助记词，严禁截图或传入聊天工具。"
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "建域初始化失败",
        detail: err instanceof Error ? err.message : "请检查主口令强度"
      });
    }
  };

  const handleUnlock = async () => {
    try {
      await unlockAdminMutation.mutateAsync({
        passphrase: unlockPassphrase,
        trustLocalDevice
      });
      setUnlockPassphrase("");
      pushToast({
        tone: "success",
        title: trustLocalDevice
          ? "管理员已解锁并托管至系统钥匙串（后续免重登）"
          : "管理员已在本次会话解锁"
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "解锁失败",
        detail: err instanceof Error ? err.message : "请核对管理员口令"
      });
    }
  };

  const handleLock = async () => {
    await lockAdminMutation.mutateAsync();
    pushToast({
      tone: "info",
      title: "管理员密库已立即锁定",
      detail: "已清空本机钥匙串免登会话状态。"
    });
  };

  const handleRoleChange = async (deviceId: string, workspaceId: string, role: WorkspaceRole) => {
    try {
      await updateRoleMutation.mutateAsync({ deviceId, workspaceId, role });
      pushToast({
        tone: "success",
        title: "已签署工作区角色变更",
        detail: `${workspaceId} → ${role}`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "角色更新失败",
        detail: err instanceof Error ? err.message : "需要解锁管理员模式"
      });
    }
  };

  const handleConfirmRevoke = async () => {
    if (!revokeTargetId) {
      return;
    }
    try {
      await revokeMutation.mutateAsync(revokeTargetId);
      setRevokeTargetId(null);
      pushToast({
        tone: "warn",
        title: "设备已永久吊销并轮换工作区 epoch",
        detail: "已立即断开该设备会话，旧权限队列全部作废。"
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "吊销失败",
        detail: err instanceof Error ? err.message : "需要解锁管理员模式"
      });
    }
  };

  const handleToggleEnvSecret = async (
    deviceId: string,
    workspaceId: string,
    enabled: boolean,
    allowedKeys: string[],
    purpose: string
  ) => {
    try {
      await updateEnvSecretMutation.mutateAsync({
        deviceId,
        workspaceId,
        enabled,
        allowedKeys: allowedKeys.length > 0 ? allowedKeys : ["DEMO_API_BASE", "MCP_LOCAL_TOKEN"],
        purpose: purpose || "按设备显式授权项目 .env 白名单同步"
      });
      pushToast({
        tone: "success",
        title: enabled ? "已为该设备启用 age/SOPS 项目秘密通道" : "已关闭该设备的项目秘密通道",
        detail: enabled ? "仅同步指定 .env 字段，绝不含平台登录态。" : "提示：移除设备后请轮换源服务密钥。"
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "操作被安全策略拒绝",
        detail: err instanceof Error ? err.message : "无法更改通道授权"
      });
    }
  };

  const handleRunDiagnostics = async () => {
    await diagnoseMutation.mutateAsync(diagTargetId);
    pushToast({
      tone: "info",
      title: "7 层分层网络自检已完成",
      detail: "仅探测已配对目标，未扫描局域网子网，不生成导出包。"
    });
  };

  const handleAuthorizeTermux = async () => {
    await completePairingMutation.mutateAsync({
      pairingCode: "TERMUX-LOCAL-TOFU",
      deviceName: "alice-android-termux",
      platform: "android-termux",
      workspaceId: "demo-app",
      role: termuxWorkspaceRole
    });
    pushToast({
      tone: "success",
      title: "本机 Termux 独立节点配对与授权完成",
      detail: `已在 demo-app 授予 ${termuxWorkspaceRole}（不继承 APK 管理员权限）。`
    });
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight sm:text-xl">设备网络与人类管理员中心</h1>
          <p className="text-xs text-[var(--loom-text-muted)]">
            局域网设备拓扑、30 秒零信任扫码配对、管理员免重登体系、可选 .env 加密通道、7 层网络自检与 Android Termux 接入。
          </p>
        </div>

        <div className="flex flex-wrap gap-1.5 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-1">
          {[
            { id: "topology" as const, label: "拓扑与配对", icon: <Network className="h-3.5 w-3.5" /> },
            { id: "admin" as const, label: "人类管理员与 RBAC", icon: <ShieldCheck className="h-3.5 w-3.5" /> },
            { id: "secrets" as const, label: "可选 .env 秘密通道", icon: <KeyRound className="h-3.5 w-3.5" /> },
            { id: "diagnose" as const, label: "7 层网络自检", icon: <Activity className="h-3.5 w-3.5" /> },
            { id: "android" as const, label: "Android / Termux", icon: <Smartphone className="h-3.5 w-3.5" /> }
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

      {data?.policyFrozen && (
        <div className="flex items-center gap-2 rounded-2xl border border-[var(--loom-danger)] bg-[var(--loom-danger-soft)] px-4 py-3 text-xs text-[var(--loom-danger)]">
          <ShieldAlert className="h-4 w-4 shrink-0" />
          <span>
            检测到 AdminPolicy 策略分叉，新管理动作与远端特权访问已冻结；请离线核验分叉头后由恢复签名者解冻。
          </span>
        </div>
      )}

      {activeTab === "topology" && (
        <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
          <div className="xl:col-span-8">
            <PanelCard
              title="局域网设备拓扑画布（@xyflow/react）"
              subtitle="展示直连 LAN QUIC、Sidecar 密文仓、锚点按需链路以及 WSL2 / Termux 独立子节点边界。"
              actions={
                <ActionButton variant="primary" size="sm" onClick={() => void handleOpenPairing()}>
                  <QrCode className="h-3.5 w-3.5" />
                  <span>30 秒扫码配对新设备</span>
                </ActionButton>
              }
            >
              <TopologyCanvas
                devices={devices}
                edges={edges}
                selectedDeviceId={selectedDeviceId}
                onSelectDevice={setSelectedDeviceId}
              />
            </PanelCard>
          </div>

          <div className="xl:col-span-4">
            <PanelCard
              title="选中设备详情"
              subtitle="点击左侧拓扑画布任意节点查看指纹、链路协议与授权状态。"
            >
              {selectedDevice ? (
                <div className="space-y-3 text-xs">
                  <div className="flex items-center justify-between">
                    <span className="text-sm font-semibold">{selectedDevice.deviceName}</span>
                    <ToneBadge
                      tone={
                        selectedDevice.revoked
                          ? "danger"
                          : selectedDevice.online
                            ? "success"
                            : "neutral"
                      }
                      dot
                    >
                      {selectedDevice.revoked
                        ? "已吊销"
                        : selectedDevice.online
                          ? "在线"
                          : "离线"}
                    </ToneBadge>
                  </div>
                  <div className="space-y-1.5 rounded-xl bg-[var(--loom-surface-subtle)] p-3 font-mono text-[11px]">
                    <div>平台：{selectedDevice.platform}</div>
                    <div>传输模式：{selectedDevice.transportMode}</div>
                    <div>端点：{selectedDevice.endpointHint}</div>
                    <div>
                      延迟：
                      {selectedDevice.latencyMs !== null ? `${selectedDevice.latencyMs} ms` : "N/A"}
                    </div>
                    <div className="break-all">SPKI：{selectedDevice.spkiFingerprint}</div>
                  </div>
                  <div>
                    <div className="mb-1.5 font-medium">工作区授权角色</div>
                    <div className="flex flex-wrap gap-1.5">
                      {Object.entries(selectedDevice.workspaceRoles).map(([wsId, role]) => (
                        <ToneBadge
                          key={wsId}
                          tone={
                            role === "Owner"
                              ? "accent"
                              : role === "BlindVault"
                                ? "info"
                                : role === "None"
                                  ? "neutral"
                                  : "success"
                          }
                        >
                          {wsId}: {role}
                        </ToneBadge>
                      ))}
                    </div>
                  </div>
                  {!selectedDevice.isLocal && !selectedDevice.revoked && (
                    <div className="flex justify-end gap-2 border-t border-[var(--loom-border)] pt-3">
                      <ActionButton
                        size="sm"
                        variant="secondary"
                        onClick={() => {
                          setDiagTargetId(selectedDevice.deviceId);
                          setActiveTab("diagnose");
                        }}
                      >
                        <Activity className="h-3.5 w-3.5" />
                        <span>对该设备运行自检</span>
                      </ActionButton>
                      <ActionButton
                        size="sm"
                        variant="danger"
                        onClick={() => setRevokeTargetId(selectedDevice.deviceId)}
                      >
                        <UserX className="h-3.5 w-3.5" />
                        <span>吊销设备</span>
                      </ActionButton>
                    </div>
                  )}
                </div>
              ) : (
                <div className="text-xs text-[var(--loom-text-muted)]">暂无设备数据</div>
              )}
            </PanelCard>
          </div>
        </div>
      )}

      {activeTab === "admin" && (
        <div className="space-y-4">
          <PanelCard
            title="人类管理员免重复登录面板"
            subtitle={`信任域 ${data?.trustDomainId ?? ""} · 策略头 ${shortDigest(data?.policyHeadDigest ?? "")} · epoch=${data?.policyEpoch ?? 0}`}
            actions={
              <div className="flex flex-wrap items-center gap-2">
                <ActionButton
                  size="sm"
                  variant="secondary"
                  onClick={() => {
                    setGeneratedMnemonic(null);
                    setInitModalOpen(true);
                  }}
                >
                  <KeyRound className="h-3.5 w-3.5" />
                  <span>建域 / 生成 24 词助记词</span>
                </ActionButton>
                {adminUnlocked && (
                  <ActionButton
                    size="sm"
                    variant="danger"
                    disabled={lockAdminMutation.isPending}
                    onClick={() => void handleLock()}
                  >
                    <Lock className="h-3.5 w-3.5" />
                    <span>立即锁定管理员</span>
                  </ActionButton>
                )}
              </div>
            }
          >
            <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
              <div className="rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/65 p-4 text-xs lg:col-span-5">
                <div className="flex items-center justify-between">
                  <span className="font-semibold">当前密库状态</span>
                  <ToneBadge tone={adminUnlocked ? "success" : "warn"} dot>
                    {data?.adminVaultState === "unlocked_keychain"
                      ? "已解锁（系统钥匙串免重登）"
                      : data?.adminVaultState === "unlocked_session"
                        ? "已解锁（仅本次短会话）"
                        : "已锁定"}
                  </ToneBadge>
                </div>
                <div className="mt-2 space-y-1 text-[11px] text-[var(--loom-text-muted)]">
                  <div>
                    管理员根指纹：<code className="font-mono">{data?.adminRootFingerprint}</code>
                  </div>
                  <div>钥匙串后端：{data?.keychainBackendLabel}</div>
                </div>

                {!adminUnlocked ? (
                  <div className="mt-3 space-y-2.5 border-t border-[var(--loom-border)] pt-3">
                    <input
                      type="password"
                      value={unlockPassphrase}
                      onChange={(e) => setUnlockPassphrase(e.target.value)}
                      placeholder="输入管理员主口令解锁 admin-vault.enc"
                      className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 py-2 text-xs"
                    />
                    <label className="flex cursor-pointer items-center gap-2 text-[11px] text-[var(--loom-text-secondary)]">
                      <input
                        type="checkbox"
                        checked={trustLocalDevice}
                        onChange={(e) => setTrustLocalDevice(e.target.checked)}
                        className="accent-[var(--loom-accent)]"
                      />
                      <span>设为常驻管理员设备（存系统钥匙串免重登，不降级为明文文件）</span>
                    </label>
                    <ActionButton
                      variant="primary"
                      size="sm"
                      disabled={unlockAdminMutation.isPending}
                      onClick={() => void handleUnlock()}
                    >
                      <Unlock className="h-3.5 w-3.5" />
                      <span>解锁管理员模式</span>
                    </ActionButton>
                  </div>
                ) : (
                  <div className="mt-3 rounded-xl border border-[var(--loom-success)]/25 bg-[var(--loom-success-soft)] p-2.5 text-[11px] text-[var(--loom-success)]">
                    日常设备配对审批、工作区 RBAC 调整与一键吊销无需重复输密；口令轮换或撤销后旧钥匙串封装自动失效。
                  </div>
                )}
              </div>

              <div className="lg:col-span-7">
                <div className="mb-2 text-xs font-semibold">
                  按设备工作区 RBAC 角色矩阵（Owner / Member / Viewer / BlindVault）
                </div>
                <div className="overflow-x-auto rounded-2xl border border-[var(--loom-border)]">
                  <table className="w-full text-left text-xs">
                    <thead className="bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)]">
                      <tr>
                        <th className="px-3 py-2 font-medium">设备</th>
                        {workspaces.map((ws) => (
                          <th key={ws.id} className="px-3 py-2 font-mono font-medium">
                            {ws.name}
                          </th>
                        ))}
                        <th className="px-3 py-2 text-right font-medium">操作</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-[var(--loom-border)]">
                      {devices.map((dev) => (
                        <tr key={dev.deviceId} className={dev.revoked ? "opacity-55" : ""}>
                          <td className="px-3 py-2.5">
                            <div className="font-medium">{dev.deviceName}</div>
                            <div className="text-[10px] text-[var(--loom-text-muted)]">
                              {dev.platform}
                              {dev.isAdminDevice ? " · 管理员设备" : ""}
                            </div>
                          </td>
                          {workspaces.map((ws) => (
                            <td key={ws.id} className="px-3 py-2.5">
                              <select
                                aria-label={`${dev.deviceName} 在 ${ws.name} 的角色`}
                                disabled={!adminUnlocked || dev.revoked}
                                value={dev.workspaceRoles[ws.id] ?? "None"}
                                onChange={(e) =>
                                  void handleRoleChange(
                                    dev.deviceId,
                                    ws.id,
                                    e.target.value as WorkspaceRole
                                  )
                                }
                                className="rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1 text-xs disabled:opacity-50"
                              >
                                {ROLE_OPTIONS.map((role) => (
                                  <option key={role} value={role}>
                                    {role}
                                  </option>
                                ))}
                              </select>
                            </td>
                          ))}
                          <td className="px-3 py-2.5 text-right">
                            {dev.isLocal ? (
                              <ToneBadge tone="neutral">本机</ToneBadge>
                            ) : dev.revoked ? (
                              <ToneBadge tone="danger">已退役</ToneBadge>
                            ) : (
                              <ActionButton
                                size="sm"
                                variant="danger"
                                disabled={!adminUnlocked}
                                onClick={() => setRevokeTargetId(dev.deviceId)}
                              >
                                <span>一键吊销</span>
                              </ActionButton>
                            )}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </div>
            </div>
          </PanelCard>
        </div>
      )}

      {activeTab === "secrets" && (
        <PanelCard
          title="可选项目 .env / MCP Key 加密通道（独立 age / SOPS + age，默认关闭）"
          subtitle="仅限管理员按工作区与设备显式勾选白名单字段；加入工作区或拥有管理员角色均不自动进入接收名单。"
        >
          <div className="mb-4 rounded-2xl border border-[var(--loom-danger)]/35 bg-[var(--loom-danger-soft)] p-3.5 text-xs">
            <div className="flex items-center gap-1.5 font-semibold text-[var(--loom-danger)]">
              <ShieldAlert className="h-4 w-4" />
              <span>两条不可绕过的安全硬边界</span>
            </div>
            <ul className="mt-1.5 list-disc space-y-1 pl-5 text-[var(--loom-text-secondary)]">
              <li>
                Agent / 云平台登录态、Cookie、OAuth Refresh Token 与 SSH 私钥<strong>始终硬拒绝离机</strong>，任何设置都无法开启。
              </li>
              <li>
                下方勾选的项目 <code>.env</code> 字段与 MCP 密钥明文绝不写入共享快照、<code>catalog.sqlite</code>、UHL 或日志；移除接收设备后请重新加密并轮换源服务密钥。
              </li>
            </ul>
          </div>

          <div className="overflow-x-auto rounded-2xl border border-[var(--loom-border)]">
            <table className="w-full text-left text-xs">
              <thead className="bg-[var(--loom-surface-subtle)] text-[var(--loom-text-muted)]">
                <tr>
                  <th className="px-3 py-2 font-medium">设备</th>
                  <th className="px-3 py-2 font-medium">工作区角色 (demo-app)</th>
                  <th className="px-3 py-2 font-medium">启用 .env 加密通道</th>
                  <th className="px-3 py-2 font-medium">允许同步字段白名单</th>
                  <th className="px-3 py-2 font-medium">用途说明</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--loom-border)]">
                {devices.map((dev) => {
                  const role = dev.workspaceRoles["demo-app"] ?? "None";
                  const access = dev.envSecretAccess["demo-app"] ?? {
                    enabled: false,
                    allowedKeys: [],
                    purpose: ""
                  };
                  const forbidden = role === "BlindVault" || role === "None" || dev.revoked;
                  return (
                    <tr key={dev.deviceId}>
                      <td className="px-3 py-2.5 font-medium">{dev.deviceName}</td>
                      <td className="px-3 py-2.5">
                        <ToneBadge tone={role === "BlindVault" ? "info" : "neutral"}>
                          {role}
                        </ToneBadge>
                      </td>
                      <td className="px-3 py-2.5">
                        <label className="inline-flex cursor-pointer items-center gap-2">
                          <input
                            type="checkbox"
                            disabled={!adminUnlocked || forbidden}
                            checked={access.enabled}
                            onChange={(e) =>
                              void handleToggleEnvSecret(
                                dev.deviceId,
                                "demo-app",
                                e.target.checked,
                                access.allowedKeys,
                                access.purpose
                              )
                            }
                            className="accent-[var(--loom-accent)]"
                          />
                          <span>
                            {forbidden
                              ? "禁止接收"
                              : access.enabled
                                ? "已授权 age 通道"
                                : "未启用"}
                          </span>
                        </label>
                      </td>
                      <td className="px-3 py-2.5 font-mono text-[11px] text-[var(--loom-text-secondary)]">
                        {access.enabled && access.allowedKeys.length > 0
                          ? access.allowedKeys.join(", ")
                          : "—"}
                      </td>
                      <td className="px-3 py-2.5 text-[var(--loom-text-muted)]">
                        {access.purpose || (forbidden ? "未获该工作区明文权限" : "—")}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </PanelCard>
      )}

      {activeTab === "diagnose" && (
        <PanelCard
          title="7 层分层网络自检（控制面与数据面独立校验）"
          subtitle="仅探测已配置或已配对的目标设备，绝不扫描局域网子网；仅在本机展示最少必要证据，不提供整包诊断导出。"
          actions={
            <div className="flex flex-wrap items-center gap-2">
              <select
                aria-label="选择自检目标设备"
                value={diagTargetId}
                onChange={(e) => setDiagTargetId(e.target.value)}
                className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1.5 text-xs"
              >
                {devices
                  .filter((d) => !d.isLocal)
                  .map((dev) => (
                    <option key={dev.deviceId} value={dev.deviceId}>
                      目标：{dev.deviceName} ({dev.platform})
                    </option>
                  ))}
              </select>
              <ActionButton
                size="sm"
                variant="primary"
                disabled={diagnoseMutation.isPending}
                onClick={() => void handleRunDiagnostics()}
              >
                <Activity className="h-3.5 w-3.5" />
                <span>{diagnoseMutation.isPending ? "检测中..." : "运行分层自检"}</span>
              </ActionButton>
            </div>
          }
        >
          <div className="space-y-2.5">
            {(data?.diagnosticSteps ?? []).map((step) => (
              <div
                key={step.step}
                className={`rounded-2xl border p-3.5 text-xs ${
                  step.verdict === "suspected_blocked"
                    ? "border-[var(--loom-warn)]/40 bg-[var(--loom-warn-soft)]/55"
                    : "border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55"
                }`}
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-2">
                    {step.verdict === "detected_ok" ? (
                      <CheckCircle2 className="h-4 w-4 text-[var(--loom-success)]" />
                    ) : step.verdict === "suspected_blocked" ? (
                      <AlertTriangle className="h-4 w-4 text-[var(--loom-warn)]" />
                    ) : (
                      <Shield className="h-4 w-4 text-[var(--loom-text-muted)]" />
                    )}
                    <span className="font-semibold">{step.layerName}</span>
                    <ToneBadge tone="neutral" className="font-mono text-[10px]">
                      {step.plane === "both"
                        ? "控制+数据面"
                        : step.plane === "control"
                          ? "控制面"
                          : "数据面"}
                    </ToneBadge>
                  </div>
                  <ToneBadge
                    tone={
                      step.verdict === "detected_ok"
                        ? "success"
                        : step.verdict === "suspected_blocked"
                          ? "warn"
                          : "neutral"
                    }
                  >
                    {step.verdict === "detected_ok"
                      ? "已检测 · 通过"
                      : step.verdict === "suspected_blocked"
                        ? "疑似阻断"
                        : "未知"}
                  </ToneBadge>
                </div>

                <p className="mt-1.5 text-[var(--loom-text-secondary)]">{step.evidence}</p>

                {step.bypassSuggestion && (
                  <div className="mt-2 rounded-xl border border-[var(--loom-warn)]/30 bg-[var(--loom-surface)] p-2.5 text-[11px] text-[var(--loom-text)]">
                    <strong className="text-[var(--loom-warn)]">最小代理绕过建议：</strong>
                    {step.bypassSuggestion}
                  </div>
                )}
              </div>
            ))}
          </div>
        </PanelCard>
      )}

      {activeTab === "android" && (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
          <div className="lg:col-span-7">
            <PanelCard
              title="Android 移动端 · Termux 一键接入命令（带发布公钥验签）"
              subtitle="Layer 1 (Tauri 2 单 APK) 与 Layer 2 (Termux 单二进制 loom CLI) 为两套独立沙箱与独立设备身份。"
              actions={
                <CopyActionButton
                  variant="primary"
                  size="sm"
                  label="一键复制验签安装命令"
                  text={TERMUX_VERIFIED_INSTALL_COMMAND}
                  onCopied={() =>
                    pushToast({
                      tone: "success",
                      title: "已复制 Termux 校验安装命令",
                      detail: "包含 minisign 清单验签，绝非未验证裸管道脚本。"
                    })
                  }
                />
              }
            >
              <div className="space-y-3 text-xs">
                <div className="rounded-xl border border-[var(--loom-warn)]/30 bg-[var(--loom-warn-soft)] p-3 text-[var(--loom-text-secondary)]">
                  <strong className="text-[var(--loom-warn)]">硬隔离边界：</strong>
                  {data?.termuxNode.sandboxIsolationNotice}
                </div>

                <div>
                  <div className="mb-1.5 font-medium">步骤 1：在 Termux 终端复制并执行校验安装命令</div>
                  <pre className="overflow-x-auto rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 font-mono text-[11px] leading-relaxed whitespace-pre-wrap">
                    {TERMUX_VERIFIED_INSTALL_COMMAND}
                  </pre>
                  <p className="mt-1.5 text-[11px] text-[var(--loom-text-muted)]">
                    自动识别设备 ABI 与 Android API 级别，使用预置发布公钥验证清单签名与 SHA-256 后原子安装至{" "}
                    <code className="font-mono">$PREFIX/bin/loom</code>；校验失败自动保留旧版，严禁未验签{" "}
                    <code className="font-mono">curl | sh</code>。
                  </p>
                </div>
              </div>
            </PanelCard>
          </div>

          <div className="lg:col-span-5">
            <PanelCard
              title="本机 Termux 节点配对状态与最小权限授权"
              subtitle={data?.termuxNode.abiLabel ?? "aarch64 · Android NDK 单二进制"}
            >
              {data?.termuxNode && (
                <div className="space-y-3 text-xs">
                  <div className="flex items-center justify-between rounded-xl bg-[var(--loom-surface-subtle)] p-3">
                    <span className="flex items-center gap-1.5 font-semibold">
                      <Terminal className="h-4 w-4 text-[var(--loom-accent)]" />
                      <span>{data.termuxNode.deviceId}</span>
                    </span>
                    <ToneBadge
                      tone={
                        data.termuxNode.status === "paired_online"
                          ? "success"
                          : data.termuxNode.status === "revoked"
                            ? "danger"
                            : "warn"
                      }
                      dot
                    >
                      {data.termuxNode.status === "paired_online"
                        ? "已配对在线"
                        : data.termuxNode.status === "revoked"
                          ? "已吊销"
                          : "未配对（独立身份）"}
                    </ToneBadge>
                  </div>

                  <div className="rounded-xl border border-[var(--loom-border)] p-3 font-mono text-[11px]">
                    <div>待核对设备指纹：{data.termuxNode.fingerprint}</div>
                    <div className="mt-1 text-[var(--loom-text-muted)]">
                      Termux 运行 <code>loom sync pair</code> 后，请人工确认两端指纹完全一致。
                    </div>
                  </div>

                  <div className="space-y-2 rounded-xl bg-[var(--loom-surface-subtle)] p-3">
                    <div className="font-medium">步骤 2：为 Termux 独立授予工作区权限（demo-app）</div>
                    <select
                      aria-label="Termux 工作区授权角色"
                      value={termuxWorkspaceRole}
                      onChange={(e) => setTermuxWorkspaceRole(e.target.value as WorkspaceRole)}
                      className="w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 py-1.5 text-xs"
                    >
                      <option value="Member">Member（参与会话同步与接力）</option>
                      <option value="Viewer">Viewer（只读查阅进度与 UHL）</option>
                    </select>
                    <ActionButton
                      variant="primary"
                      size="sm"
                      disabled={completePairingMutation.isPending}
                      onClick={() => void handleAuthorizeTermux()}
                    >
                      <CheckCircle2 className="h-3.5 w-3.5" />
                      <span>
                        {data.termuxNode.status === "paired_online"
                          ? "更新 Termux 工作区授权"
                          : "核对指纹并完成 Termux 配对"}
                      </span>
                    </ActionButton>
                  </div>
                </div>
              )}
            </PanelCard>
          </div>
        </div>
      )}

      <ModalDialog
        open={pairingOpen}
        title="30 秒零信任扫码配对向导"
        subtitle="扫码不替代指纹核对：必须人工比对管理员根指纹、对端 SPKI 指纹与策略头摘要后才能授予角色。"
        onClose={() => setPairingOpen(false)}
      >
        {pairingSession && (
          <div className="space-y-4 text-xs">
            <div className="flex flex-col items-center gap-4 rounded-2xl bg-[var(--loom-surface-subtle)] p-4 sm:flex-row">
              <DeterministicQrMatrix seed={pairingSession.qrPayload} />
              <div className="min-w-0 flex-1 space-y-1.5">
                <div className="flex items-center justify-between">
                  <span className="text-[var(--loom-text-muted)]">一次性配对短码</span>
                  <ToneBadge tone="accent">有效期 {pairingSession.expiresInSeconds}s</ToneBadge>
                </div>
                <div className="font-mono text-lg font-bold tracking-wider">
                  {pairingSession.shortCode}
                </div>
                <div className="font-mono text-[11px] text-[var(--loom-text-secondary)]">
                  管理员根指纹：{pairingSession.adminRootFingerprint}
                </div>
                <div className="font-mono text-[11px] text-[var(--loom-text-secondary)]">
                  本机 SPKI：{pairingSession.localDeviceFingerprint}
                </div>
                <div className="truncate font-mono text-[10px] text-[var(--loom-text-muted)]">
                  策略头：{shortDigest(pairingSession.policyHeadDigest)}
                </div>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className="space-y-1">
                <span className="text-[11px] text-[var(--loom-text-muted)]">输入配对短码</span>
                <input
                  value={pairCodeInput}
                  onChange={(e) => setPairCodeInput(e.target.value)}
                  className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-1.5 font-mono text-xs"
                />
              </label>
              <label className="space-y-1">
                <span className="text-[11px] text-[var(--loom-text-muted)]">新设备名称（虚构）</span>
                <input
                  value={pairDeviceName}
                  onChange={(e) => setPairDeviceName(e.target.value)}
                  className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-1.5 text-xs"
                />
              </label>
              <label className="space-y-1">
                <span className="text-[11px] text-[var(--loom-text-muted)]">平台类型</span>
                <select
                  value={pairPlatform}
                  onChange={(e) =>
                    setPairPlatform(
                      e.target.value as
                        | "macos"
                        | "windows"
                        | "linux"
                        | "android-apk"
                        | "android-termux"
                    )
                  }
                  className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-1.5 text-xs"
                >
                  <option value="macos">macOS</option>
                  <option value="windows">Windows</option>
                  <option value="linux">Linux / NAS</option>
                  <option value="android-apk">Android APK</option>
                  <option value="android-termux">Android Termux 独立节点</option>
                </select>
              </label>
              <label className="space-y-1">
                <span className="text-[11px] text-[var(--loom-text-muted)]">初始工作区与角色</span>
                <div className="flex gap-2">
                  <select
                    value={pairWorkspaceId}
                    onChange={(e) => setPairWorkspaceId(e.target.value)}
                    className="flex-1 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1.5 text-xs"
                  >
                    {workspaces.map((ws) => (
                      <option key={ws.id} value={ws.id}>
                        {ws.name}
                      </option>
                    ))}
                  </select>
                  <select
                    value={pairRole}
                    onChange={(e) => setPairRole(e.target.value as WorkspaceRole)}
                    className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2 py-1.5 text-xs"
                  >
                    {ROLE_OPTIONS.filter((r) => r !== "None").map((role) => (
                      <option key={role} value={role}>
                        {role}
                      </option>
                    ))}
                  </select>
                </div>
              </label>
            </div>

            <label className="flex cursor-pointer items-start gap-2 rounded-xl border border-[var(--loom-border)] p-3">
              <input
                type="checkbox"
                checked={tofuVerified}
                onChange={(e) => setTofuVerified(e.target.checked)}
                className="mt-0.5 accent-[var(--loom-accent)]"
              />
              <span>
                我已在两端屏幕人工核对管理员根指纹、SPKI 公钥指纹与策略头摘要完全一致（TOFU 不可跳过步骤）。
              </span>
            </label>

            <div className="flex justify-end gap-2">
              <ActionButton variant="ghost" onClick={() => setPairingOpen(false)}>
                <span>取消</span>
              </ActionButton>
              <ActionButton
                variant="primary"
                disabled={!tofuVerified || completePairingMutation.isPending}
                onClick={() => void handleCompletePairing()}
              >
                <CheckCircle2 className="h-3.5 w-3.5" />
                <span>确认配对并签发成员策略</span>
              </ActionButton>
            </div>
          </div>
        )}
      </ModalDialog>

      <ModalDialog
        open={initModalOpen}
        title="建域初始化 · 生成 24 词 BIP-39 助记词"
        subtitle="仅限本机原生客户端或本机 CLI 执行，严禁在远端浏览器 WebUI 录入或传输助记词。"
        onClose={() => setInitModalOpen(false)}
      >
        <div className="space-y-3 text-xs">
          {!generatedMnemonic ? (
            <>
              <p className="text-[var(--loom-text-secondary)]">
                主口令将经 Argon2id + XChaCha20-Poly1305 封装 <code className="font-mono">admin-vault.enc</code>，助记词派生管理员根密钥，绝不写入任何日志或浏览器持久化存储。
              </p>
              <input
                type="password"
                value={initPassphrase}
                onChange={(e) => setInitPassphrase(e.target.value)}
                placeholder="设置独立强口令（至少 8 位）"
                className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2 text-xs"
              />
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={trustLocalDevice}
                  onChange={(e) => setTrustLocalDevice(e.target.checked)}
                  className="accent-[var(--loom-accent)]"
                />
                <span>初始化后将本机设为常驻管理员设备（存系统钥匙串免重登）</span>
              </label>
              <div className="flex justify-end gap-2">
                <ActionButton variant="ghost" onClick={() => setInitModalOpen(false)}>
                  <span>取消</span>
                </ActionButton>
                <ActionButton
                  variant="primary"
                  disabled={initPassphrase.length < 8 || initAdminMutation.isPending}
                  onClick={() => void handleInitVault()}
                >
                  <span>生成 24 词助记词</span>
                </ActionButton>
              </div>
            </>
          ) : (
            <div className="space-y-3">
              <div className="rounded-xl border border-[var(--loom-warn)]/35 bg-[var(--loom-warn-soft)] p-2.5 text-[var(--loom-warn)]">
                请离线手写抄录以下 24 个虚构演示助记词并妥善保管，关闭窗口后将立即从界面内存清空。
              </div>
              <div className="grid grid-cols-3 gap-2 sm:grid-cols-4">
                {generatedMnemonic.map((word, idx) => (
                  <div
                    key={`${word}-${idx}`}
                    className="rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1.5 font-mono text-xs"
                  >
                    <span className="mr-1.5 text-[10px] text-[var(--loom-text-muted)]">
                      {idx + 1}.
                    </span>
                    <span>{word}</span>
                  </div>
                ))}
              </div>
              <div className="flex justify-end">
                <ActionButton
                  variant="primary"
                  onClick={() => {
                    setGeneratedMnemonic(null);
                    setInitPassphrase("");
                    setInitModalOpen(false);
                  }}
                >
                  <span>我已离线抄录并关闭</span>
                </ActionButton>
              </div>
            </div>
          )}
        </div>
      </ModalDialog>

      <ModalDialog
        open={Boolean(revokeTargetId)}
        title="确认永久吊销设备并轮换 epoch"
        subtitle="被吊销设备身份永久退役；活跃会话立即断开，未完成权限队列全部取消。"
        onClose={() => setRevokeTargetId(null)}
        maxWidthClass="max-w-lg"
      >
        <div className="space-y-3 text-xs">
          <div className="rounded-xl border border-[var(--loom-danger)]/30 bg-[var(--loom-danger-soft)] p-3 text-[var(--loom-danger)]">
            将永久吊销设备 <strong className="font-mono">{revokeTargetId}</strong>，并立即轮换受影响工作区的密钥 epoch。若该设备曾接收项目 <code>.env</code> 秘密，吊销后请同时轮换源服务密钥。
          </div>
          <div className="flex justify-end gap-2">
            <ActionButton variant="ghost" onClick={() => setRevokeTargetId(null)}>
              <span>取消</span>
            </ActionButton>
            <ActionButton
              variant="danger"
              disabled={revokeMutation.isPending}
              onClick={() => void handleConfirmRevoke()}
            >
              <UserX className="h-3.5 w-3.5" />
              <span>确认永久吊销</span>
            </ActionButton>
          </div>
        </div>
      </ModalDialog>
    </div>
  );
}
