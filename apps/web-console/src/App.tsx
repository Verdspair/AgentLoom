import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Suspense, lazy, useEffect } from "react";
import { AppShell } from "./components/AppShell";
import { useDaemonLifecycle } from "./hooks/useLoomApi";
import { OverviewModule } from "./modules/OverviewModule";
import { useConsoleStore } from "./store/consoleStore";

const AdaptersModule = lazy(() =>
  import("./modules/AdaptersModule").then((m) => ({ default: m.AdaptersModule }))
);
const WorkspacesModule = lazy(() =>
  import("./modules/WorkspacesModule").then((m) => ({ default: m.WorkspacesModule }))
);
const ConflictsModule = lazy(() =>
  import("./modules/ConflictsModule").then((m) => ({ default: m.ConflictsModule }))
);
const NetworkAdminModule = lazy(() =>
  import("./modules/NetworkAdminModule").then((m) => ({ default: m.NetworkAdminModule }))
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

function ModuleLoadingFallback() {
  return (
    <div className="loom-surface flex h-64 items-center justify-center rounded-2xl text-xs text-[var(--loom-text-muted)]">
      正在加载模块视图...
    </div>
  );
}

function ConsoleViewport() {
  useDaemonLifecycle();
  const activeModule = useConsoleStore((s) => s.activeModule);

  return (
    <AppShell>
      <Suspense fallback={<ModuleLoadingFallback />}>
        {activeModule === "overview" && <OverviewModule />}
        {activeModule === "adapters" && <AdaptersModule />}
        {activeModule === "workspaces" && <WorkspacesModule />}
        {activeModule === "conflicts" && <ConflictsModule />}
        {activeModule === "network" && <NetworkAdminModule />}
        {activeModule === "settings" && <SettingsModule />}
      </Suspense>
    </AppShell>
  );
}

export function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <ThemeSynchronizer />
      <ConsoleViewport />
    </QueryClientProvider>
  );
}

export default App;
