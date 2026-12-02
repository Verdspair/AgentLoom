import {
  Activity,
  AlertTriangle,
  Cpu,
  FolderGit2,
  GitFork,
  HardDrive,
  LayoutDashboard,
  Moon,
  Network,
  PanelLeftClose,
  PanelLeftOpen,
  PlugZap,
  RefreshCw,
  Search,
  Settings,
  Shield,
  ShieldCheck,
  Sun,
  X
} from "lucide-react";
import { useEffect, useRef, type ReactNode } from "react";
import { useHealthQuery, useOverviewQuery } from "../hooks/useLoomApi";
import { useConsoleStore } from "../store/consoleStore";
import { loomTransport } from "../transport/loomTransport";
import type { ConsoleModuleId } from "../types/loom";
import { ToneBadge } from "./StatusPrimitives";

interface NavItem {
  id: ConsoleModuleId;
  label: string;
  shortLabel: string;
  icon: ReactNode;
}

const NAV_ITEMS: NavItem[] = [
  {
    id: "overview",
    label: "全网总控台",
    shortLabel: "总览",
    icon: <LayoutDashboard className="h-4 w-4" />
  },
  {
    id: "adapters",
    label: "Agent 适配中心",
    shortLabel: "适配",
    icon: <PlugZap className="h-4 w-4" />
  },
  {
    id: "workspaces",
    label: "项目与资产环境",
    shortLabel: "项目",
    icon: <FolderGit2 className="h-4 w-4" />
  },
  {
    id: "conflicts",
    label: "冲突回滚与清理",
    shortLabel: "清理",
    icon: <GitFork className="h-4 w-4" />
  },
  {
    id: "network",
    label: "设备网络与管理",
    shortLabel: "设备",
    icon: <Network className="h-4 w-4" />
  },
  {
    id: "settings",
    label: "策略与系统设置",
    shortLabel: "设置",
    icon: <Settings className="h-4 w-4" />
  }
];

export function AppShell({ children }: { children: ReactNode }) {
  const activeModule = useConsoleStore((s) => s.activeModule);
  const setActiveModule = useConsoleStore((s) => s.setActiveModule);
  const sidebarCollapsed = useConsoleStore((s) => s.sidebarCollapsed);
  const setSidebarCollapsed = useConsoleStore((s) => s.setSidebarCollapsed);
  const themePreference = useConsoleStore((s) => s.themePreference);
  const setThemePreference = useConsoleStore((s) => s.setThemePreference);
  const resolvedDark = useConsoleStore((s) => s.resolvedDark);
  const globalQuery = useConsoleStore((s) => s.globalQuery);
  const setGlobalQuery = useConsoleStore((s) => s.setGlobalQuery);
  const connectionMode = useConsoleStore((s) => s.connectionMode);
  const setConnectionState = useConsoleStore((s) => s.setConnectionState);
  const toasts = useConsoleStore((s) => s.toasts);
  const dismissToast = useConsoleStore((s) => s.dismissToast);
  const pushToast = useConsoleStore((s) => s.pushToast);
  const openNetworkTab = useConsoleStore((s) => s.openNetworkTab);

  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const { data: health, refetch: refetchHealth } = useHealthQuery();
  const { data: overview } = useOverviewQuery();

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        searchInputRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const cycleTheme = () => {
    const next =
      themePreference === "system" ? "dark" : themePreference === "dark" ? "light" : "system";
    setThemePreference(next);
  };

  const handleRetryDaemon = async () => {
    await loomTransport.retryDaemonConnection();
    setConnectionState(loomTransport.getConnectionMode(), loomTransport.getModeDetail());
    await refetchHealth();
    if (loomTransport.isDemoMode()) {
      pushToast({
        tone: "warn",
        title: "本机未检测到 loom daemon",
        detail: "当前保持在本地演示模式（离线预览 · 虚构合成数据）。"
      });
    } else {
      pushToast({
        tone: "success",
        title: "已连接到本机 loom daemon",
        detail: loomTransport.getModeDetail()
      });
    }
  };

  const isDemo = connectionMode === "demo-offline";
  const resources = overview?.resources ?? health?.resources;

  return (
    <div className="flex min-h-screen flex-col bg-[var(--loom-bg)] text-[var(--loom-text)] lg:flex-row">
      <aside
        className={`hidden shrink-0 flex-col border-r border-[var(--loom-border)] bg-[var(--loom-surface)] transition-all lg:flex ${
          sidebarCollapsed ? "w-[74px]" : "w-[248px]"
        }`}
      >
        <div className="flex h-14 items-center justify-between border-b border-[var(--loom-border)] px-3.5">
          {!sidebarCollapsed && (
            <div className="flex items-center gap-2.5">
              <div className="flex h-8 w-8 items-center justify-center rounded-xl bg-[var(--loom-accent)] text-sm font-bold text-white shadow-xs">
                AL
              </div>
              <div>
                <div className="text-sm font-semibold tracking-tight">AgentLoom</div>
                <div className="text-[11px] text-[var(--loom-text-muted)]">
                  {health?.deviceName ?? "alice-mac"}
                </div>
              </div>
            </div>
          )}
          <button
            type="button"
            onClick={() => setSidebarCollapsed(!sidebarCollapsed)}
            title={sidebarCollapsed ? "展开导航栏" : "折叠导航栏"}
            className="cursor-pointer rounded-lg p-1.5 text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)]"
          >
            {sidebarCollapsed ? (
              <PanelLeftOpen className="h-4 w-4" />
            ) : (
              <PanelLeftClose className="h-4 w-4" />
            )}
          </button>
        </div>

        <nav className="flex-1 space-y-1 p-2.5">
          {NAV_ITEMS.map((item) => {
            const active = activeModule === item.id;
            const badgeCount =
              item.id === "conflicts"
                ? overview?.activeForkCount ?? 0
                : item.id === "adapters"
                  ? overview?.pendingDraftCount ?? 0
                  : 0;

            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setActiveModule(item.id)}
                title={item.label}
                className={`flex w-full cursor-pointer items-center justify-between rounded-xl px-3 py-2.5 text-left text-xs font-medium transition-all ${
                  active
                    ? "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                    : "text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)]"
                }`}
              >
                <span className="flex items-center gap-2.5 truncate">
                  {item.icon}
                  {!sidebarCollapsed && <span className="truncate">{item.label}</span>}
                </span>
                {!sidebarCollapsed && badgeCount > 0 && (
                  <span className="rounded-full bg-[var(--loom-warn)] px-1.5 py-0.5 text-[10px] font-semibold text-white">
                    {badgeCount}
                  </span>
                )}
              </button>
            );
          })}
        </nav>

        <div className="border-t border-[var(--loom-border)] p-3">
          {sidebarCollapsed ? (
            <div className="flex flex-col items-center gap-2 text-[10px] text-[var(--loom-text-muted)]">
              <Cpu className="h-4 w-4 text-[var(--loom-success)]" />
              <span>{resources ? `${Math.round(resources.coreDaemonMiB)}M` : "--"}</span>
            </div>
          ) : (
            <div className="space-y-2 rounded-xl bg-[var(--loom-surface-subtle)] p-2.5 text-[11px]">
              <div className="flex items-center justify-between font-medium text-[var(--loom-text)]">
                <span className="flex items-center gap-1.5">
                  <Activity className="h-3.5 w-3.5 text-[var(--loom-success)]" />
                  Core Daemon
                </span>
                <span className="font-mono">
                  {resources ? `${resources.coreDaemonMiB.toFixed(1)} MiB` : "--"}
                </span>
              </div>
              <div className="flex items-center justify-between text-[var(--loom-text-secondary)]">
                <span className="flex items-center gap-1.5">
                  <HardDrive className="h-3.5 w-3.5 text-[var(--loom-info)]" />
                  Syncthing Sidecar
                </span>
                <span className="font-mono">
                  {resources
                    ? resources.sidecarRunning
                      ? `${resources.sidecarMiB.toFixed(1)} MiB`
                      : "未运行 · 0 MiB"
                    : "--"}
                </span>
              </div>
              <div className="flex items-center justify-between border-t border-[var(--loom-border)] pt-1.5 text-[10px] text-[var(--loom-text-muted)]">
                <span>派生索引 catalog.sqlite</span>
                <span className="text-[var(--loom-success)]">
                  {resources?.catalogState === "rebuilding" ? "增量重建中" : "就绪"}
                </span>
              </div>
            </div>
          )}
        </div>
      </aside>

      <div className="flex min-w-0 flex-1 flex-col">
        <header className="sticky top-0 z-30 border-b border-[var(--loom-border)] bg-[var(--loom-surface)]/92 backdrop-blur-md">
          <div className="flex h-14 items-center justify-between gap-2 px-3 sm:px-5">
            <div className="flex items-center gap-2 lg:hidden">
              <div className="flex h-7 w-7 items-center justify-center rounded-lg bg-[var(--loom-accent)] text-xs font-bold text-white">
                AL
              </div>
              <span className="text-sm font-semibold">AgentLoom</span>
            </div>

            <div className="relative hidden max-w-md flex-1 sm:block">
              <Search className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-[var(--loom-text-muted)]" />
              <input
                ref={searchInputRef}
                type="search"
                value={globalQuery}
                onChange={(e) => {
                  setGlobalQuery(e.target.value);
                  if (activeModule !== "overview" && e.target.value.trim().length > 0) {
                    setActiveModule("overview");
                  }
                }}
                placeholder="搜索会话标题、设备、分支或 UHL 摘要... (⌘K)"
                className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] py-1.5 pr-3 pl-8 text-xs text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
              />
            </div>

            <div className="flex items-center gap-2">
              {isDemo ? (
                <div className="flex items-center gap-1.5">
                  <ToneBadge tone="warn" dot>
                    离线预览模式
                  </ToneBadge>
                  <button
                    type="button"
                    onClick={() => void handleRetryDaemon()}
                    title="重试连接本机 loom daemon"
                    className="cursor-pointer rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-1.5 text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)]"
                  >
                    <RefreshCw className="h-3.5 w-3.5" />
                  </button>
                </div>
              ) : (
                <ToneBadge tone="success" dot>
                  已连接本机 loom daemon
                </ToneBadge>
              )}

              <button
                type="button"
                onClick={() => openNetworkTab("admin")}
                className="hidden cursor-pointer items-center gap-1.5 rounded-full border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1 text-xs font-medium text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)] md:inline-flex"
              >
                {health?.adminUnlocked ? (
                  <>
                    <ShieldCheck className="h-3.5 w-3.5 text-[var(--loom-success)]" />
                    <span>{health.adminTrustedKeychain ? "管理员已免登" : "管理员已解锁"}</span>
                  </>
                ) : (
                  <>
                    <Shield className="h-3.5 w-3.5 text-[var(--loom-warn)]" />
                    <span>管理员已锁定</span>
                  </>
                )}
              </button>

              <button
                type="button"
                onClick={cycleTheme}
                title={`当前主题：${themePreference}（点击切换）`}
                className="cursor-pointer rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-1.5 text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)]"
              >
                {resolvedDark ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
              </button>
            </div>
          </div>

          {isDemo && (
            <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--loom-warn)]/25 bg-[var(--loom-warn-soft)] px-4 py-1.5 text-xs text-[var(--loom-warn)]">
              <div className="flex items-center gap-2">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                <span>
                  <strong>本地演示模式（未连接 loom daemon）</strong>：当前展示全部为虚构合成数据（
                  <code className="font-mono">demo-app</code> /{" "}
                  <code className="font-mono">alice-mac</code>），不读写任何本机真实数据或真实密钥。
                </span>
              </div>
              <button
                type="button"
                onClick={() => void handleRetryDaemon()}
                className="cursor-pointer rounded-lg border border-[var(--loom-warn)]/40 px-2 py-0.5 text-[11px] font-medium hover:bg-[var(--loom-warn)]/10"
              >
                重试连接本机 daemon
              </button>
            </div>
          )}
        </header>

        <main className="mx-auto w-full max-w-[1440px] flex-1 px-3 py-4 pb-24 sm:px-5 sm:py-5 lg:pb-6">
          {children}
        </main>

        <footer className="hidden items-center justify-between border-t border-[var(--loom-border)] bg-[var(--loom-surface)] px-5 py-2 text-[11px] text-[var(--loom-text-muted)] lg:flex">
          <div className="flex items-center gap-4">
            <span>
              Core Daemon:{" "}
              <strong className="font-mono text-[var(--loom-text)]">
                {resources ? `${resources.coreDaemonMiB.toFixed(1)} MiB` : "--"}
              </strong>{" "}
              ({resources ? `${resources.coreDaemonCpuPct.toFixed(1)}% CPU` : "--"})
            </span>
            <span>
              Syncthing Sidecar:{" "}
              <strong className="font-mono text-[var(--loom-text)]">
                {resources
                  ? resources.sidecarRunning
                    ? `${resources.sidecarMiB.toFixed(1)} MiB`
                    : "未运行 (0 MiB)"
                  : "--"}
              </strong>{" "}
              ({resources?.sidecarRunning ? `${resources.sidecarCpuPct.toFixed(1)}% CPU` : "待机"})
            </span>
            <span>
              管理台渲染窗口（瞬态）:{" "}
              <strong className="font-mono text-[var(--loom-text)]">
                {resources ? `${Math.round(resources.webviewTransientMiB)} MiB` : "--"}
              </strong>
            </span>
          </div>
          <div>
            通信通道：
            <span className="font-mono text-[var(--loom-text-secondary)]">
              {connectionMode === "tauri-ipc"
                ? "Tauri 2 IPC"
                : connectionMode === "daemon-http"
                  ? "HTTP /api/v1 + WS"
                  : "本地演示回退"}
            </span>
          </div>
        </footer>
      </div>

      <nav className="fixed right-0 bottom-0 left-0 z-40 grid grid-cols-6 border-t border-[var(--loom-border)] bg-[var(--loom-surface)]/95 px-1 py-1.5 backdrop-blur-md lg:hidden">
        {NAV_ITEMS.map((item) => {
          const active = activeModule === item.id;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => setActiveModule(item.id)}
              className={`flex cursor-pointer flex-col items-center justify-center gap-0.5 rounded-xl py-1 text-[10px] font-medium ${
                active
                  ? "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                  : "text-[var(--loom-text-muted)]"
              }`}
            >
              {item.icon}
              <span>{item.shortLabel}</span>
            </button>
          );
        })}
      </nav>

      {toasts.length > 0 && (
        <div className="fixed right-4 bottom-20 z-50 flex w-80 max-w-[calc(100vw-2rem)] flex-col gap-2 lg:bottom-5">
          {toasts.map((toast) => (
            <div
              key={toast.id}
              className="loom-surface flex items-start justify-between gap-2 rounded-2xl p-3 shadow-lg"
            >
              <div>
                <div className="text-xs font-semibold text-[var(--loom-text)]">{toast.title}</div>
                {toast.detail && (
                  <p className="mt-0.5 text-[11px] text-[var(--loom-text-muted)]">{toast.detail}</p>
                )}
              </div>
              <button
                type="button"
                onClick={() => dismissToast(toast.id)}
                className="cursor-pointer rounded p-0.5 text-[var(--loom-text-muted)] hover:text-[var(--loom-text)]"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
