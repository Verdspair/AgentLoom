import {
  AlertCircle,
  ArrowRight,
  Clock,
  FileCode2,
  GitFork,
  Laptop,
  Play,
  RefreshCw,
  RotateCcw,
  Search,
  Smartphone,
  Sparkles,
  SquareTerminal
} from "lucide-react";
import { useMemo, useState } from "react";
import {
  ActionButton,
  CopyActionButton,
  ModalDialog,
  PanelCard,
  QualityBadge,
  SyncStageBadge,
  ToneBadge
} from "../components/StatusPrimitives";
import {
  useOverviewQuery,
  useRefineSessionMutation,
  useRestoreSnapshotMutation,
  useSessionHandoffQuery,
  useSessionsQuery,
  useSettingsQuery,
  useSyncNowMutation
} from "../hooks/useLoomApi";
import { formatRelativeIso } from "../lib/format";
import { useConsoleStore } from "../store/consoleStore";
import type { RefineSessionResponse, SessionRecord, SyncNowResponse } from "../types/loom";

export function OverviewModule() {
  const globalQuery = useConsoleStore((s) => s.globalQuery);
  const setGlobalQuery = useConsoleStore((s) => s.setGlobalQuery);
  const setActiveModule = useConsoleStore((s) => s.setActiveModule);
  const openConflictInCenter = useConsoleStore((s) => s.openConflictInCenter);
  const openNetworkTab = useConsoleStore((s) => s.openNetworkTab);
  const pushToast = useConsoleStore((s) => s.pushToast);

  const [deviceFilter, setDeviceFilter] = useState<string>("all");
  const [adapterFilter, setAdapterFilter] = useState<string>("all");
  const [statusFilter, setStatusFilter] = useState<string>("all");
  const [lastSyncResult, setLastSyncResult] = useState<SyncNowResponse | null>(null);

  const [handoffSession, setHandoffSession] = useState<SessionRecord | null>(null);
  const [handoffFormat, setHandoffFormat] = useState<"markdown" | "json">("markdown");

  const [refineSession, setRefineSession] = useState<SessionRecord | null>(null);
  const [approveOutbound, setApproveOutbound] = useState(false);
  const [refineResult, setRefineResult] = useState<RefineSessionResponse | null>(null);

  const [rollbackTarget, setRollbackTarget] = useState<SessionRecord | null>(null);
  const [prepareHandoffOpen, setPrepareHandoffOpen] = useState(false);

  const { data: overview } = useOverviewQuery();
  const { data: settings } = useSettingsQuery();
  const { data: filteredSessions } = useSessionsQuery({
    deviceId: deviceFilter,
    adapterId: adapterFilter,
    query: globalQuery
  });

  const activeSessionForHandoff = handoffSession?.id ?? refineSession?.id ?? null;
  const { data: handoffData } = useSessionHandoffQuery(activeSessionForHandoff);

  const syncNowMutation = useSyncNowMutation();
  const refineMutation = useRefineSessionMutation();
  const restoreMutation = useRestoreSnapshotMutation();

  const allSessions = overview?.sessions ?? [];

  const deviceOptions = useMemo(() => {
    const map = new Map<string, string>();
    for (const s of allSessions) {
      map.set(s.deviceId, s.deviceName);
    }
    return Array.from(map.entries());
  }, [allSessions]);

  const adapterOptions = useMemo(() => {
    const map = new Map<string, string>();
    for (const s of allSessions) {
      map.set(s.adapterId, s.agentLabel);
    }
    return Array.from(map.entries());
  }, [allSessions]);

  const visibleSessions = useMemo(() => {
    const base = filteredSessions ?? allSessions;
    if (statusFilter === "all") {
      return base;
    }
    return base.filter((item) => item.status === statusFilter);
  }, [allSessions, filteredSessions, statusFilter]);

  const handleSyncNow = async () => {
    try {
      const res = await syncNowMutation.mutateAsync();
      setLastSyncResult(res);
      pushToast({
        tone: "success",
        title: "局域网同步已完成",
        detail: `采集 ${res.capturedRecords} 条记录 · 推送 ${res.pushedBundles} 包 · 拉取 ${res.pulledBundles} 包`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "立即同步失败",
        detail: err instanceof Error ? err.message : "请检查局域网设备连通状态"
      });
    }
  };

  const handleRunRefine = async () => {
    if (!refineSession || !handoffData) {
      return;
    }
    try {
      const res = await refineMutation.mutateAsync({
        sessionId: refineSession.id,
        req: {
          destinationAlias: settings?.refiner.destinationAlias ?? "local-ollama",
          approvedOutboundPreview: approveOutbound,
          previewText: handoffData.outboundProjectionPreview
        }
      });
      setRefineResult(res);
      pushToast({
        tone: "success",
        title: "已生成可选模型润色注解",
        detail: "该结果仅作只读附加层，未修改原始确定性 UHL 对象。"
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "润色请求失败",
        detail: err instanceof Error ? err.message : "请先勾选确认脱敏投影预览"
      });
    }
  };

  const handleConfirmRollback = async () => {
    if (!rollbackTarget?.latestSnapshotId) {
      return;
    }
    try {
      const res = await restoreMutation.mutateAsync(rollbackTarget.latestSnapshotId);
      setRollbackTarget(null);
      pushToast({
        tone: "success",
        title: `已回滚至快照 ${rollbackTarget.latestSnapshotId}`,
        detail: `已自动生成回滚前防误操作快照 ${res.safetySnapshotId}。`
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "回滚失败",
        detail: err instanceof Error ? err.message : "无法恢复目标快照"
      });
    }
  };

  const pendingQueue = overview?.pendingApplyQueue ?? [];

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight sm:text-xl">全网总控台</h1>
          <p className="text-xs text-[var(--loom-text-muted)]">
            按「设备 × Agent × 会话」一屏总览最新进度，直接局域网互连并一键同步。
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <ActionButton
            variant="primary"
            disabled={syncNowMutation.isPending}
            onClick={() => void handleSyncNow()}
          >
            <RefreshCw className={`h-3.5 w-3.5 ${syncNowMutation.isPending ? "animate-spin" : ""}`} />
            <span>{syncNowMutation.isPending ? "同步中..." : "立即同步"}</span>
          </ActionButton>
          <ActionButton variant="secondary" onClick={() => setPrepareHandoffOpen(true)}>
            <Laptop className="h-3.5 w-3.5" />
            <span>准备换机</span>
          </ActionButton>
          <ActionButton variant="secondary" onClick={() => setActiveModule("adapters")}>
            <SquareTerminal className="h-3.5 w-3.5" />
            <span>接入新 Agent</span>
          </ActionButton>
        </div>
      </div>

      {lastSyncResult && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-[var(--loom-success)]/30 bg-[var(--loom-success-soft)] px-4 py-2.5 text-xs">
          <div className="flex flex-wrap items-center gap-3 text-[var(--loom-success)]">
            <span className="font-semibold">最近一次立即同步结果</span>
            <span className="font-mono text-[var(--loom-text)]">
              采集 {lastSyncResult.capturedRecords} 条 · 推送 {lastSyncResult.pushedBundles} 包 · 拉取{" "}
              {lastSyncResult.pulledBundles} 包
            </span>
          </div>
          <span className="text-[11px] text-[var(--loom-text-muted)]">
            {formatRelativeIso(lastSyncResult.observedAt)}
          </span>
        </div>
      )}

      {pendingQueue.length > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-[var(--loom-info)]/30 bg-[var(--loom-info-soft)] px-4 py-3 text-xs">
          <div className="flex items-start gap-2.5 text-[var(--loom-info)]">
            <Clock className="mt-0.5 h-4 w-4 shrink-0" />
            <div>
              <div className="font-semibold">
                待退出自动应用队列 ({pendingQueue.length}) · 非阻断静默等待
              </div>
              <div className="mt-0.5 text-[var(--loom-text-secondary)]">
                {pendingQueue[0].workspaceName} · {pendingQueue[0].agentLabel}（进程{" "}
                <code className="font-mono">
                  {pendingQueue[0].blockingProcess} / PID {pendingQueue[0].blockingPid}
                </code>
                ）运行中，退出并复验写屏障后自动原子应用；绝不强杀进程，也不跳过锁屏障。
              </div>
            </div>
          </div>
          <ToneBadge tone="info" dot>
            {pendingQueue[0].reasonCode}
          </ToneBadge>
        </div>
      )}

      {(overview?.activeForkCount ?? 0) > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-[var(--loom-warn)]/35 bg-[var(--loom-warn-soft)] px-4 py-3 text-xs">
          <div className="flex items-start gap-2.5 text-[var(--loom-warn)]">
            <GitFork className="mt-0.5 h-4 w-4 shrink-0" />
            <div>
              <div className="font-semibold">
                存在 {overview?.activeForkCount} 处离线并发分叉（FORKED）待查看
              </div>
              <div className="mt-0.5 text-[var(--loom-text-secondary)]">
                离线并行修改已完整保留双分叉，绝不静默覆盖；随时可进入双轨对比裁决。
              </div>
            </div>
          </div>
          <ActionButton
            size="sm"
            variant="secondary"
            onClick={() => openConflictInCenter("conf_fork_01")}
          >
            <span>打开分叉对比</span>
            <ArrowRight className="h-3.5 w-3.5" />
          </ActionButton>
        </div>
      )}

      <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
        <div className="space-y-4 xl:col-span-8">
          <PanelCard
            title="设备 × Agent × 会话视图"
            subtitle={`来自本机可重建派生索引 catalog.sqlite · 共 ${visibleSessions.length} 条会话`}
          >
            <div className="mb-4 grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
              <div className="relative sm:col-span-2 lg:col-span-1">
                <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--loom-text-muted)]" />
                <input
                  type="search"
                  value={globalQuery}
                  onChange={(e) => setGlobalQuery(e.target.value)}
                  placeholder="全文筛选标题/分支..."
                  className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] py-1.5 pr-2.5 pl-8 text-xs focus:border-[var(--loom-accent)] focus:outline-none"
                />
              </div>

              <select
                aria-label="按设备筛选"
                value={deviceFilter}
                onChange={(e) => setDeviceFilter(e.target.value)}
                className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1.5 text-xs focus:border-[var(--loom-accent)] focus:outline-none"
              >
                <option value="all">全部设备</option>
                {deviceOptions.map(([id, name]) => (
                  <option key={id} value={id}>
                    设备：{name}
                  </option>
                ))}
              </select>

              <select
                aria-label="按 Agent 筛选"
                value={adapterFilter}
                onChange={(e) => setAdapterFilter(e.target.value)}
                className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1.5 text-xs focus:border-[var(--loom-accent)] focus:outline-none"
              >
                <option value="all">全部 Agent</option>
                {adapterOptions.map(([id, label]) => (
                  <option key={id} value={id}>
                    Agent：{label}
                  </option>
                ))}
              </select>

              <select
                aria-label="按状态筛选"
                value={statusFilter}
                onChange={(e) => setStatusFilter(e.target.value)}
                className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1.5 text-xs focus:border-[var(--loom-accent)] focus:outline-none"
              >
                <option value="all">全部状态</option>
                <option value="ready">就绪</option>
                <option value="queued_apply">待退出自动应用</option>
                <option value="forked">离线分叉</option>
                <option value="blocked">待补齐同步</option>
              </select>
            </div>

            <div className="space-y-3">
              {visibleSessions.length === 0 ? (
                <div className="rounded-2xl border border-dashed border-[var(--loom-border)] p-8 text-center text-xs text-[var(--loom-text-muted)]">
                  未匹配到符合当前筛选条件的会话。
                </div>
              ) : (
                visibleSessions.map((session) => (
                  <article
                    key={session.id}
                    className="rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55 p-3.5 transition-colors hover:border-[var(--loom-border-strong)]"
                  >
                    <div className="flex flex-wrap items-start justify-between gap-2">
                      <div>
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="font-mono text-xs font-semibold text-[var(--loom-accent-text)]">
                            {session.workspaceName}
                          </span>
                          <span className="text-[var(--loom-text-muted)]">·</span>
                          <span className="text-sm font-semibold text-[var(--loom-text)]">
                            {session.title}
                          </span>
                        </div>
                        <div className="mt-1 flex flex-wrap items-center gap-2 text-[11px] text-[var(--loom-text-muted)]">
                          <span>设备：{session.deviceName}</span>
                          <span>·</span>
                          <span>Agent：{session.agentLabel}</span>
                          <span>·</span>
                          <span className="font-mono">分支：{session.branch}</span>
                          <span>·</span>
                          <span>{session.turnCount} 轮</span>
                          <span>·</span>
                          <span>{formatRelativeIso(session.updatedAt)}</span>
                        </div>
                      </div>

                      <div className="flex flex-wrap items-center gap-1.5">
                        <SyncStageBadge stage={session.syncStage} />
                        <QualityBadge quality={session.quality} />
                      </div>
                    </div>

                    <p className="mt-2.5 text-xs leading-relaxed text-[var(--loom-text-secondary)]">
                      {session.summary}
                    </p>

                    {!session.canResumeLocally && session.resumeBlockedReason && (
                      <div className="mt-2 flex items-center gap-1.5 text-[11px] text-[var(--loom-warn)]">
                        <AlertCircle className="h-3.5 w-3.5 shrink-0" />
                        <span>{session.resumeBlockedReason}</span>
                      </div>
                    )}

                    <div className="mt-3 flex flex-wrap items-center gap-2 border-t border-[var(--loom-border)] pt-2.5">
                      <ActionButton
                        size="sm"
                        variant={session.canResumeLocally ? "primary" : "secondary"}
                        disabled={!session.canResumeLocally}
                        title={session.resumeBlockedReason ?? "经写屏障校验后在本机续接"}
                        onClick={() =>
                          pushToast({
                            tone: "info",
                            title: `已提交 ${session.workspaceName} 本机续接检查`,
                            detail:
                              session.status === "queued_apply"
                                ? "目标 Agent 正在运行，已保持在待退出自动应用队列中。"
                                : "已自动生成写前快照并快进就绪。"
                          })
                        }
                      >
                        <Play className="h-3 w-3" />
                        <span>本机续接</span>
                      </ActionButton>

                      <ActionButton
                        size="sm"
                        variant="secondary"
                        onClick={() => {
                          setHandoffFormat("markdown");
                          setHandoffSession(session);
                        }}
                      >
                        <FileCode2 className="h-3.5 w-3.5" />
                        <span>查看/复制 UHL 接力包</span>
                      </ActionButton>

                      <ActionButton
                        size="sm"
                        variant="secondary"
                        onClick={() => {
                          setRefineResult(null);
                          setApproveOutbound(false);
                          setRefineSession(session);
                        }}
                      >
                        <Sparkles className="h-3.5 w-3.5" />
                        <span>可选模型润色</span>
                      </ActionButton>

                      {session.forkConflictId && (
                        <ActionButton
                          size="sm"
                          variant="danger"
                          onClick={() => openConflictInCenter(session.forkConflictId!)}
                        >
                          <GitFork className="h-3.5 w-3.5" />
                          <span>查看分叉</span>
                        </ActionButton>
                      )}

                      {session.latestSnapshotId && (
                        <ActionButton
                          size="sm"
                          variant="ghost"
                          onClick={() => setRollbackTarget(session)}
                        >
                          <RotateCcw className="h-3.5 w-3.5" />
                          <span>一键回滚</span>
                        </ActionButton>
                      )}
                    </div>
                  </article>
                ))
              )}
            </div>
          </PanelCard>
        </div>

        <div className="space-y-4 xl:col-span-4">
          <PanelCard
            title="局域网互联速览"
            subtitle="零账号零密码，安装后直接添加局域网设备互相同步"
            actions={
              <ActionButton size="sm" variant="ghost" onClick={() => openNetworkTab("peers")}>
                <span>局域网互联台</span>
                <ArrowRight className="h-3.5 w-3.5" />
              </ActionButton>
            }
          >
            <div className="grid grid-cols-2 gap-2.5">
              <div className="loom-surface-subtle rounded-xl p-3">
                <div className="text-[11px] text-[var(--loom-text-muted)]">在线设备</div>
                <div className="mt-1 text-xl font-semibold">
                  {overview?.onlineDevices ?? 0}
                  <span className="text-xs font-normal text-[var(--loom-text-muted)]">
                    {" "}
                    / {overview?.totalDevices ?? 0}
                  </span>
                </div>
              </div>
              <div className="loom-surface-subtle rounded-xl p-3">
                <div className="text-[11px] text-[var(--loom-text-muted)]">待裁决分叉</div>
                <div className="mt-1 text-xl font-semibold">
                  {overview?.activeForkCount ?? 0}
                </div>
              </div>
              <div className="loom-surface-subtle rounded-xl p-3">
                <div className="text-[11px] text-[var(--loom-text-muted)]">今日活跃会话</div>
                <div className="mt-1 text-xl font-semibold">
                  {overview?.todayActiveSessions ?? 0}
                </div>
              </div>
              <div className="loom-surface-subtle rounded-xl p-3">
                <div className="text-[11px] text-[var(--loom-text-muted)]">今日推进轮次</div>
                <div className="mt-1 text-xl font-semibold">{overview?.todayTurns ?? 0}</div>
              </div>
            </div>
            <div className="mt-3 flex flex-wrap gap-2">
              <ActionButton
                size="sm"
                variant="secondary"
                onClick={() => setActiveModule("workspaces")}
              >
                <span>查看本地进度日报</span>
              </ActionButton>
              <ActionButton
                size="sm"
                variant="secondary"
                onClick={() => openNetworkTab("android")}
              >
                <Smartphone className="h-3.5 w-3.5" />
                <span>Android / Termux 接入</span>
              </ActionButton>
            </div>
          </PanelCard>

          <PanelCard
            title="运行状态与资源开销"
            subtitle="单进程轻量守护，按需触发同步与索引投影"
          >
            <div className="space-y-2.5 text-xs">
              <div className="flex items-center justify-between rounded-xl bg-[var(--loom-surface-subtle)] px-3 py-2">
                <span>Core Daemon</span>
                <span className="font-mono font-medium">
                  {overview?.resources.coreDaemonMiB.toFixed(1) ?? "--"} MiB ·{" "}
                  {overview?.resources.coreDaemonCpuPct.toFixed(1) ?? "--"}% CPU
                </span>
              </div>
              <div className="flex items-center justify-between rounded-xl bg-[var(--loom-surface-subtle)] px-3 py-2">
                <span>管理台窗口（瞬态）</span>
                <span className="font-mono font-medium">
                  {overview ? `${Math.round(overview.resources.webviewTransientMiB)} MiB` : "--"}
                </span>
              </div>
              <p className="text-[11px] leading-relaxed text-[var(--loom-text-muted)]">
                默认仅同步 Agent 历史进度（history_only），写前自动留存本地回滚快照，遇到离线并发修改完整保留双分叉。
              </p>
            </div>
          </PanelCard>
        </div>
      </div>

      <ModalDialog
        open={Boolean(handoffSession)}
        title={`UHL 通用接力包 · ${handoffSession?.workspaceName ?? ""}`}
        subtitle="零 LLM 确定性结构输出 · 已自动过滤登录凭据与本地物理绝对路径"
        onClose={() => setHandoffSession(null)}
        maxWidthClass="max-w-3xl"
      >
        {handoffData && (
          <div className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl bg-[var(--loom-surface-subtle)] p-2.5 text-xs">
              <div className="truncate font-mono text-[11px] text-[var(--loom-text-secondary)]">
                MCP URI: {handoffData.mcpResourceUri}
              </div>
              <CopyActionButton
                text={handoffData.mcpResourceUri}
                label="复制 MCP URI"
                size="sm"
              />
            </div>

            <div className="flex items-center justify-between">
              <div className="flex gap-1.5">
                <ActionButton
                  size="sm"
                  variant={handoffFormat === "markdown" ? "primary" : "secondary"}
                  onClick={() => setHandoffFormat("markdown")}
                >
                  <span>Markdown 接力卡</span>
                </ActionButton>
                <ActionButton
                  size="sm"
                  variant={handoffFormat === "json" ? "primary" : "secondary"}
                  onClick={() => setHandoffFormat("json")}
                >
                  <span>UHL JSON v1.0</span>
                </ActionButton>
              </div>
              <CopyActionButton
                variant="primary"
                size="sm"
                label="一键复制接力内容"
                text={
                  handoffFormat === "markdown"
                    ? handoffData.markdown
                    : JSON.stringify(handoffData.jsonPayload, null, 2)
                }
                onCopied={() =>
                  pushToast({
                    tone: "success",
                    title: "UHL 接力内容已复制到剪贴板"
                  })
                }
              />
            </div>

            <pre className="loom-scrollbar max-h-80 overflow-auto rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3.5 font-mono text-xs leading-relaxed whitespace-pre-wrap">
              {handoffFormat === "markdown"
                ? handoffData.markdown
                : JSON.stringify(handoffData.jsonPayload, null, 2)}
            </pre>
          </div>
        )}
      </ModalDialog>

      <ModalDialog
        open={Boolean(refineSession)}
        title={`可选模型润色预览 · ${refineSession?.workspaceName ?? ""}`}
        subtitle="发送前先核对下方脱敏出站投影；润色结果仅作只读附加层，不修改原始 UHL。"
        onClose={() => setRefineSession(null)}
      >
        {handoffData && (
          <div className="space-y-3 text-xs">
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl bg-[var(--loom-surface-subtle)] px-3 py-2">
              <span>
                目的地别名：
                <strong className="font-mono">
                  {settings?.refiner.destinationAlias ?? "local-ollama"}
                </strong>{" "}
                ({settings?.refiner.isLoopback ? "本机回环" : "远端端点"})
              </span>
              <ToneBadge tone={settings?.refiner.enabled ? "success" : "warn"}>
                {settings?.refiner.enabled ? "已启用润色" : "默认关闭（将返回确定性本地回退）"}
              </ToneBadge>
            </div>

            <div>
              <div className="mb-1.5 font-medium text-[var(--loom-text)]">
                将要发送的脱敏出站投影（只读预览）
              </div>
              <pre className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3 font-mono text-[11px] whitespace-pre-wrap">
                {handoffData.outboundProjectionPreview}
              </pre>
            </div>

            <label className="flex cursor-pointer items-start gap-2 rounded-xl border border-[var(--loom-border)] p-3">
              <input
                type="checkbox"
                checked={approveOutbound}
                onChange={(e) => setApproveOutbound(e.target.checked)}
                className="mt-0.5 accent-[var(--loom-accent)]"
              />
              <span className="text-[var(--loom-text-secondary)]">
                我已核对上述脱敏投影不含隐私凭据或敏感路径，继续生成只读润色注解。
              </span>
            </label>

            <div className="flex justify-end gap-2">
              <ActionButton variant="ghost" onClick={() => setRefineSession(null)}>
                <span>取消</span>
              </ActionButton>
              <ActionButton
                variant="primary"
                disabled={!approveOutbound || refineMutation.isPending}
                onClick={() => void handleRunRefine()}
              >
                <Sparkles className="h-3.5 w-3.5" />
                <span>{refineMutation.isPending ? "生成中..." : "确认预览并生成润色"}</span>
              </ActionButton>
            </div>

            {refineResult && (
              <div className="rounded-xl border border-[var(--loom-success)]/30 bg-[var(--loom-success-soft)] p-3.5">
                <div className="flex items-center justify-between font-semibold text-[var(--loom-success)]">
                  <span>只读润色附加结果（{refineResult.model}）</span>
                  {refineResult.fallbackUsed && (
                    <span className="text-[11px]">润色开关关闭 · 已按安全回退展示</span>
                  )}
                </div>
                <p className="mt-1.5 leading-relaxed text-[var(--loom-text)]">
                  {refineResult.refinedSummary}
                </p>
                {refineResult.bulletHighlights.length > 0 && (
                  <ul className="mt-2 list-disc space-y-1 pl-4 text-[var(--loom-text-secondary)]">
                    {refineResult.bulletHighlights.map((item) => (
                      <li key={item}>{item}</li>
                    ))}
                  </ul>
                )}
              </div>
            )}
          </div>
        )}
      </ModalDialog>

      <ModalDialog
        open={Boolean(rollbackTarget)}
        title="一键回滚确认"
        subtitle="回滚仅恢复本机受管内容，恢复前会自动为当前状态再留存一份防误操作快照。"
        onClose={() => setRollbackTarget(null)}
        maxWidthClass="max-w-lg"
      >
        {rollbackTarget && (
          <div className="space-y-3 text-xs">
            <div className="rounded-xl bg-[var(--loom-surface-subtle)] p-3">
              <div>
                目标工作区：<strong>{rollbackTarget.workspaceName}</strong> ({rollbackTarget.agentLabel})
              </div>
              <div className="mt-1 font-mono text-[var(--loom-text-muted)]">
                回滚快照 ID：{rollbackTarget.latestSnapshotId}
              </div>
            </div>
            <p className="text-[var(--loom-text-secondary)]">
              执行恢复前，`loom daemon` 会自动为你当前本地状态再留存一份防误操作快照。
            </p>
            <div className="flex justify-end gap-2">
              <ActionButton variant="ghost" onClick={() => setRollbackTarget(null)}>
                <span>取消</span>
              </ActionButton>
              <ActionButton
                variant="danger"
                disabled={restoreMutation.isPending}
                onClick={() => void handleConfirmRollback()}
              >
                <RotateCcw className="h-3.5 w-3.5" />
                <span>确认回滚至该快照</span>
              </ActionButton>
            </div>
          </div>
        )}
      </ModalDialog>

      <ModalDialog
        open={prepareHandoffOpen}
        title="准备换机（Prepare Handoff）"
        subtitle="执行一次即时局域网同步冲刷，并打开最新 UHL 接力卡。"
        onClose={() => setPrepareHandoffOpen(false)}
        maxWidthClass="max-w-lg"
      >
        <div className="space-y-3 text-xs text-[var(--loom-text-secondary)]">
          <div className="space-y-2 rounded-xl bg-[var(--loom-surface-subtle)] p-3">
            <div>1. 立即采集本地活跃 Adapter 的最新会话记录。</div>
            <div>2. 向局域网在线设备推送增量同步包并拉取最新变更。</div>
            <div>3. 生成并打开最新 UHL 接力包供跨设备续接。</div>
          </div>
          <div className="flex justify-end gap-2">
            <ActionButton variant="ghost" onClick={() => setPrepareHandoffOpen(false)}>
              <span>关闭</span>
            </ActionButton>
            <ActionButton
              variant="primary"
              disabled={syncNowMutation.isPending}
              onClick={() => {
                void handleSyncNow().then(() => {
                  setPrepareHandoffOpen(false);
                  if (allSessions[0]) {
                    setHandoffSession(allSessions[0]);
                  }
                });
              }}
            >
              <span>立即同步并打开接力卡</span>
            </ActionButton>
          </div>
        </div>
      </ModalDialog>
    </div>
  );
}
