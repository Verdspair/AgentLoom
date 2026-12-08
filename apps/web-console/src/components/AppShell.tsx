import {
  ArrowLeftRight,
  Laptop,
  MessageSquareText,
  Moon,
  Settings,
  Sun,
  X
} from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { useHealthQuery, useOverviewQuery } from "../hooks/useLoomApi";
import { useI18n, type MessageKey } from "../lib/i18n";
import { useConsoleStore } from "../store/consoleStore";
import { BrandMark } from "./BrandMark";
import { loomTransport } from "../transport/loomTransport";
import type { ConsoleModuleId } from "../types/loom";

interface NavItem {
  id: ConsoleModuleId;
  labelKey: MessageKey;
  icon: ReactNode;
}

const NAV_ITEMS: NavItem[] = [
  {
    id: "sessions",
    labelKey: "nav.sessions",
    icon: <MessageSquareText className="h-4 w-4" />
  },
  {
    id: "sources",
    labelKey: "nav.sources",
    icon: <ArrowLeftRight className="h-4 w-4" />
  },
  {
    id: "devices",
    labelKey: "nav.devices",
    icon: <Laptop className="h-4 w-4" />
  },
  {
    id: "settings",
    labelKey: "nav.settings",
    icon: <Settings className="h-4 w-4" />
  }
];

export function AppShell({ children }: { children: ReactNode }) {
  const { t } = useI18n();
  const activeModule = useConsoleStore((s) => s.activeModule);
  const setActiveModule = useConsoleStore((s) => s.setActiveModule);
  const setThemePreference = useConsoleStore((s) => s.setThemePreference);
  const resolvedDark = useConsoleStore((s) => s.resolvedDark);
  const connectionMode = useConsoleStore((s) => s.connectionMode);
  const setConnectionState = useConsoleStore((s) => s.setConnectionState);
  const toasts = useConsoleStore((s) => s.toasts);
  const dismissToast = useConsoleStore((s) => s.dismissToast);
  const pushToast = useConsoleStore((s) => s.pushToast);

  const queryClient = useQueryClient();
  const { data: health } = useHealthQuery();
  const { data: overview } = useOverviewQuery();

  const toggleTheme = () => {
    setThemePreference(resolvedDark ? "light" : "dark");
  };

  const handleRetryDaemon = async () => {
    try {
      await loomTransport.retryDaemonConnection();
      setConnectionState(loomTransport.getConnectionMode(), loomTransport.getModeDetail());
      await queryClient.invalidateQueries({ queryKey: ["loom"] });
      pushToast({
        tone: "success",
        title: t("shell.reconnectedTitle")
      });
    } catch {
      setConnectionState(loomTransport.getConnectionMode(), loomTransport.getModeDetail());
      pushToast({
        tone: "danger",
        title: t("shell.reconnectFailedTitle"),
        detail: t("shell.reconnectFailedDetail")
      });
    }
  };

  const isDemo = connectionMode === "demo-offline";
  const isDisconnected = connectionMode === "disconnected";
  const resources = overview?.resources ?? health?.resources;
  const memMB = resources ? Math.round(resources.coreDaemonMiB) : null;
  const openForks = overview?.activeForkCount ?? 0;
  const themeToggleTitle = resolvedDark ? t("shell.switchToLight") : t("shell.switchToDark");
  const connectionTitle =
    isDemo || isDisconnected ? t("shell.clickReconnect") : t("shell.serviceRunning");
  const statusDotClass = isDisconnected
    ? "bg-[var(--loom-danger)]"
    : isDemo
      ? "bg-[var(--loom-text-muted)]"
      : "bg-[var(--loom-success)]";
  const statusLabel = isDisconnected
    ? t("shell.disconnected")
    : isDemo
      ? t("shell.demoData")
      : `${t("shell.connected")}${memMB !== null ? ` · ${memMB} MB` : ""}`;
  const compactStatusLabel = isDisconnected
    ? t("shell.disconnected")
    : isDemo
      ? t("shell.demoData")
      : t("shell.connected");

  return (
    <div className="flex h-screen flex-col overflow-hidden bg-[var(--loom-bg)] text-[var(--loom-text)] lg:flex-row">
      <aside className="hidden w-[210px] shrink-0 flex-col border-r border-[var(--loom-border)] bg-[var(--loom-sidebar)] lg:flex">
        <div className="flex h-14 items-center gap-2.5 px-4">
          <BrandMark className="h-6 w-6 shrink-0" />
          <span className="text-[14px] font-semibold tracking-tight">AgentLoom</span>
        </div>

        <nav className="flex-1 space-y-1 px-2.5 py-2">
          {NAV_ITEMS.map((item) => {
            const active = activeModule === item.id;
            const badgeCount = item.id === "sessions" ? openForks : 0;

            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setActiveModule(item.id)}
                className={`flex w-full cursor-pointer items-center justify-between rounded-lg px-3 py-2 text-left text-[13.5px] font-medium transition-colors ${
                  active
                    ? "bg-[var(--loom-surface)] text-[var(--loom-text)] shadow-2xs"
                    : "text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)] hover:text-[var(--loom-text)]"
                }`}
              >
                <span className="flex items-center gap-2.5 truncate">
                  <span className={active ? "text-[var(--loom-text)]" : "text-[var(--loom-text-muted)]"}>
                    {item.icon}
                  </span>
                  <span className="truncate">{t(item.labelKey)}</span>
                </span>
                {badgeCount > 0 && (
                  <span className="text-xs font-medium text-[var(--loom-warn)]">{badgeCount}</span>
                )}
              </button>
            );
          })}
        </nav>

        <div className="flex items-center justify-between border-t border-[var(--loom-border)] px-3.5 py-3">
          <button
            type="button"
            onClick={() => void handleRetryDaemon()}
            title={connectionTitle}
            className="flex min-w-0 cursor-pointer items-center gap-2 rounded-md py-0.5 text-xs text-[var(--loom-text-secondary)] hover:text-[var(--loom-text)]"
          >
            <span className={`h-2 w-2 shrink-0 rounded-full ${statusDotClass}`} />
            <span className="truncate">{statusLabel}</span>
          </button>

          <button
            type="button"
            onClick={toggleTheme}
            title={themeToggleTitle}
            aria-label={t("shell.toggleTheme")}
            className="cursor-pointer rounded-md p-1.5 text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface-hover)] hover:text-[var(--loom-text)]"
          >
            {resolvedDark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
          </button>
        </div>
      </aside>

      <header className="flex h-12 shrink-0 items-center justify-between border-b border-[var(--loom-border)] bg-[var(--loom-surface)] px-4 lg:hidden">
        <div className="flex items-center gap-2">
          <BrandMark className="h-6 w-6 shrink-0" />
          <span className="text-sm font-semibold">AgentLoom</span>
        </div>
        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={() => void handleRetryDaemon()}
            title={connectionTitle}
            className="flex cursor-pointer items-center gap-1.5 text-xs text-[var(--loom-text-secondary)]"
          >
            <span className={`h-2 w-2 rounded-full ${statusDotClass}`} />
            <span>{compactStatusLabel}</span>
          </button>
          <button
            type="button"
            onClick={toggleTheme}
            title={themeToggleTitle}
            aria-label={t("shell.toggleTheme")}
            className="cursor-pointer rounded-md p-1.5 text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface-subtle)]"
          >
            {resolvedDark ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
          </button>
        </div>
      </header>

      <main className="loom-scrollbar flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto bg-[var(--loom-surface)] pb-16 lg:pb-0">
        {isDisconnected && (
          <div className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-5 py-2.5 text-xs text-[var(--loom-text-secondary)]">
            <span className="flex items-center gap-2">
              <span className="h-2 w-2 shrink-0 rounded-full bg-[var(--loom-danger)]" />
              <span>{t("shell.disconnectedBanner")}</span>
            </span>
            <button
              type="button"
              onClick={() => void handleRetryDaemon()}
              className="shrink-0 cursor-pointer font-medium text-[var(--loom-accent-text)] hover:underline"
            >
              {t("common.retry")}
            </button>
          </div>
        )}
        {children}
      </main>

      <nav className="fixed right-0 bottom-0 left-0 z-40 grid min-h-14 grid-cols-4 border-t border-[var(--loom-border)] bg-[var(--loom-surface)]/95 px-2 pt-1.5 pb-[max(0.375rem,env(safe-area-inset-bottom))] backdrop-blur-md lg:hidden">
        {NAV_ITEMS.map((item) => {
          const active = activeModule === item.id;
          const badgeCount = item.id === "sessions" ? openForks : 0;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => setActiveModule(item.id)}
              className={`relative flex cursor-pointer flex-col items-center justify-center gap-1 text-xs font-medium ${
                active ? "text-[var(--loom-text)]" : "text-[var(--loom-text-muted)]"
              }`}
            >
              <span className="relative">
                {item.icon}
                {badgeCount > 0 && (
                  <span className="absolute -top-1 -right-2 h-2 w-2 rounded-full bg-[var(--loom-warn)]" />
                )}
              </span>
              <span>{t(item.labelKey)}</span>
            </button>
          );
        })}
      </nav>

      {toasts.length > 0 && (
        <div className="fixed right-4 bottom-18 z-50 flex w-80 max-w-[calc(100vw-2rem)] flex-col gap-2 lg:bottom-5">
          {toasts.map((toast) => (
            <div
              key={toast.id}
              className="loom-surface flex items-start justify-between gap-3 rounded-xl px-4 py-3 shadow-lg"
            >
              <div className="flex items-start gap-2.5">
                <span
                  className={`mt-1.5 h-2 w-2 shrink-0 rounded-full ${
                    toast.tone === "success"
                      ? "bg-[var(--loom-success)]"
                      : toast.tone === "warn"
                        ? "bg-[var(--loom-warn)]"
                        : toast.tone === "danger"
                          ? "bg-[var(--loom-danger)]"
                          : "bg-[var(--loom-info)]"
                  }`}
                />
                <div>
                  <div className="text-[13px] font-medium text-[var(--loom-text)]">{toast.title}</div>
                  {toast.detail && (
                    <div className="mt-0.5 text-xs text-[var(--loom-text-muted)]">{toast.detail}</div>
                  )}
                </div>
              </div>
              <button
                type="button"
                onClick={() => dismissToast(toast.id)}
                aria-label={t("common.close")}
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
