import { create } from "zustand";
import type { ConnectionMode, ConsoleModuleId, LoomEventFrame } from "../types/loom";

export interface ToastNotice {
  id: string;
  tone: "info" | "success" | "warn" | "danger";
  title: string;
  detail?: string;
}

export type DevicesTab = "peers" | "topology" | "diagnose" | "android";
export type SourcesTab = "agents" | "projects" | "skills";
export type SettingsTab = "general" | "storage" | "model" | "advanced";
export type StorageSubTab = "conflicts" | "snapshots" | "cleanup";
export type LocalePreference = "system" | "zh-CN" | "en";

const LOCALE_STORAGE_KEY = "agentloom-locale";

function readStoredLocale(): LocalePreference {
  try {
    if (typeof window === "undefined") {
      return "system";
    }
    const raw = window.localStorage.getItem(LOCALE_STORAGE_KEY);
    if (raw === "zh-CN" || raw === "en" || raw === "system") {
      return raw;
    }
  } catch {
    return "system";
  }
  return "system";
}

interface ConsoleState {
  activeModule: ConsoleModuleId;
  themePreference: "system" | "dark" | "light";
  localePreference: LocalePreference;
  resolvedDark: boolean;
  globalQuery: string;
  connectionMode: ConnectionMode;
  connectionDetail: string;
  recentEvents: LoomEventFrame[];
  toasts: ToastNotice[];
  selectedConflictId: string | null;
  devicesInitialTab: DevicesTab;
  sourcesInitialTab: SourcesTab;
  settingsInitialTab: SettingsTab;
  storageInitialSubTab: StorageSubTab;
  setActiveModule: (moduleId: ConsoleModuleId) => void;
  setThemePreference: (pref: "system" | "dark" | "light") => void;
  setLocalePreference: (pref: LocalePreference) => void;
  syncResolvedDark: (isDark: boolean) => void;
  setGlobalQuery: (query: string) => void;
  setConnectionState: (mode: ConnectionMode, detail: string) => void;
  appendEvents: (frames: LoomEventFrame[]) => void;
  pushToast: (toast: Omit<ToastNotice, "id">) => void;
  dismissToast: (id: string) => void;
  openConflictInSettings: (conflictId: string) => void;
  openDevicesTab: (tab: DevicesTab) => void;
  openSourcesTab: (tab: SourcesTab) => void;
  openSettingsTab: (tab: SettingsTab, subTab?: StorageSubTab) => void;
}

export const useConsoleStore = create<ConsoleState>((set) => ({
  activeModule: "sessions",
  themePreference: "system",
  localePreference: readStoredLocale(),
  resolvedDark: false,
  globalQuery: "",
  connectionMode: "demo-offline",
  connectionDetail: "正在连接本机服务",
  recentEvents: [],
  toasts: [],
  selectedConflictId: null,
  devicesInitialTab: "peers",
  sourcesInitialTab: "agents",
  settingsInitialTab: "general",
  storageInitialSubTab: "conflicts",
  setActiveModule: (activeModule) => set({ activeModule }),
  setThemePreference: (themePreference) => set({ themePreference }),
  setLocalePreference: (localePreference) => {
    try {
      if (typeof window !== "undefined") {
        window.localStorage.setItem(LOCALE_STORAGE_KEY, localePreference);
      }
    } catch {
    }
    set({ localePreference });
  },
  syncResolvedDark: (resolvedDark) => set({ resolvedDark }),
  setGlobalQuery: (globalQuery) => set({ globalQuery }),
  setConnectionState: (connectionMode, connectionDetail) =>
    set({ connectionMode, connectionDetail }),
  appendEvents: (frames) =>
    set((state) => ({
      recentEvents: [...frames.reverse(), ...state.recentEvents].slice(0, 60)
    })),
  pushToast: (toast) => {
    const id = `toast_${Date.now().toString(36)}_${Math.random().toString(16).slice(2, 6)}`;
    set((state) => ({
      toasts: [{ ...toast, id }, ...state.toasts].slice(0, 3)
    }));
    setTimeout(() => {
      set((state) => ({
        toasts: state.toasts.filter((item) => item.id !== id)
      }));
    }, 3600);
  },
  dismissToast: (id) =>
    set((state) => ({
      toasts: state.toasts.filter((item) => item.id !== id)
    })),
  openConflictInSettings: (conflictId) =>
    set({
      selectedConflictId: conflictId,
      settingsInitialTab: "storage",
      storageInitialSubTab: "conflicts",
      activeModule: "settings"
    }),
  openDevicesTab: (devicesInitialTab) =>
    set({
      devicesInitialTab,
      activeModule: "devices"
    }),
  openSourcesTab: (sourcesInitialTab) =>
    set({
      sourcesInitialTab,
      activeModule: "sources"
    }),
  openSettingsTab: (settingsInitialTab, storageInitialSubTab) =>
    set((state) => ({
      settingsInitialTab,
      storageInitialSubTab: storageInitialSubTab ?? state.storageInitialSubTab,
      activeModule: "settings"
    }))
}));
