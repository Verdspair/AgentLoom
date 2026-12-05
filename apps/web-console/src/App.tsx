import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { Suspense, lazy, useEffect } from "react";
import { AppShell } from "./components/AppShell";
import { useDaemonLifecycle } from "./hooks/useLoomApi";
import { useI18n } from "./lib/i18n";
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
    <QueryClientProvider client={queryClient}>
      <ThemeSynchronizer />
      <LocaleSynchronizer />
      <ConsoleViewport />
    </QueryClientProvider>
  );
}

export default App;
