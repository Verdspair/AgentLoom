import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { Component, Suspense, lazy, useEffect, type ErrorInfo, type ReactNode } from "react";
import { AppShell } from "./components/AppShell";
import { useDaemonLifecycle } from "./hooks/useLoomApi";
import { resolveLocale, useI18n } from "./lib/i18n";
import { SessionsModule } from "./modules/SessionsModule";
import { useConsoleStore } from "./store/consoleStore";

const DevicesModule = lazy(() =>
  import("./modules/DevicesModule").then((m) => ({ default: m.DevicesModule }))
);
const SourcesModule = lazy(() =>
  import("./modules/SourcesModule").then((m) => ({ default: m.SourcesModule }))
);
const SettingsModule = lazy(() =>
  import("./modules/SettingsModule").then((m) => ({ default: m.SettingsModule }))
);

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: 0,
      refetchOnWindowFocus: false
    }
  }
});

class ConsoleErrorBoundary extends Component<
  { children: ReactNode },
  { hasError: boolean; detail: string }
> {
  constructor(props: { children: ReactNode }) {
    super(props);
    this.state = { hasError: false, detail: "" };
  }

  static getDerivedStateFromError(error: Error) {
    return { hasError: true, detail: error?.message ?? "" };
  }

  componentDidCatch(_error: Error, _info: ErrorInfo) {}

  render() {
    if (!this.state.hasError) {
      return this.props.children;
    }
    const pref = useConsoleStore.getState().localePreference;
    const locale = resolveLocale(pref);
    const isEn = locale === "en";
    return (
      <div className="flex h-screen flex-col items-center justify-center gap-4 bg-[var(--loom-bg)] px-6 text-center text-[var(--loom-text)]">
        <div className="text-base font-semibold">
          {isEn ? "Something went wrong on this view" : "当前页面遇到异常"}
        </div>
        {this.state.detail && (
          <div className="max-w-md rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3.5 py-2 font-mono text-xs text-[var(--loom-text-muted)]">
            {this.state.detail}
          </div>
        )}
        <button
          type="button"
          onClick={() => {
            this.setState({ hasError: false, detail: "" });
            window.location.reload();
          }}
          className="cursor-pointer rounded-lg bg-[var(--loom-accent)] px-4 py-2 text-xs font-medium text-[var(--loom-accent-fg)]"
        >
          {isEn ? "Reload" : "重新加载"}
        </button>
      </div>
    );
  }
}

function ThemeSynchronizer() {
  const themePreference = useConsoleStore((s) => s.themePreference);
  const syncResolvedDark = useConsoleStore((s) => s.syncResolvedDark);

  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark =
        themePreference === "dark" || (themePreference === "system" && media.matches);
      document.documentElement.classList.toggle("dark", dark);
      syncResolvedDark(dark);
    };
    apply();
    media.addEventListener("change", apply);
    return () => media.removeEventListener("change", apply);
  }, [syncResolvedDark, themePreference]);

  return null;
}

function LocaleSynchronizer() {
  const { locale } = useI18n();

  useEffect(() => {
    document.documentElement.lang = locale;
    try {
      if (typeof window !== "undefined" && isTauri()) {
        void invoke("sync_tray_locale", { locale }).catch(() => {});
      }
    } catch {
    }
  }, [locale]);

  return null;
}

function ModuleLoadingFallback() {
  const { locale } = useI18n();
  return (
    <div className="flex flex-1 items-center justify-center text-sm text-[var(--loom-text-muted)]">
      {locale === "en" ? "Loading..." : "加载中..."}
    </div>
  );
}

function ConsoleViewport() {
  useDaemonLifecycle();
  const activeModule = useConsoleStore((s) => s.activeModule);

  return (
    <AppShell>
      <Suspense fallback={<ModuleLoadingFallback />}>
        {activeModule === "sessions" && <SessionsModule />}
        {activeModule === "devices" && <DevicesModule />}
        {activeModule === "sources" && <SourcesModule />}
        {activeModule === "settings" && <SettingsModule />}
      </Suspense>
    </AppShell>
  );
}

export function App() {
  return (
    <ConsoleErrorBoundary>
      <QueryClientProvider client={queryClient}>
        <ThemeSynchronizer />
        <LocaleSynchronizer />
        <ConsoleViewport />
      </QueryClientProvider>
    </ConsoleErrorBoundary>
  );
}

export default App;
