import { create } from "zustand";
import type { ConnectionMode, ConsoleModuleId, LoomEventFrame } from "../types/loom";

export interface ToastNotice {
  id: string;
  tone: "info" | "success" | "warn" | "danger";
  title: string;
  detail?: string;
}

export type DevicesView = "list" | "topology";
export type SourcesTab = "agents" | "projects";
export type SettingsTab = "general" | "storage";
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
  devicesView: DevicesView;
  sourcesInitialTab: SourcesTab;
  sourcesOpenWizard: boolean;
  settingsInitialTab: SettingsTab;
  setActiveModule: (moduleId: ConsoleModuleId) => void;
  setThemePreference: (pref: "system" | "dark" | "light") => void;
  setLocalePreference: (pref: LocalePreference) => void;
  syncResolvedDark: (isDark: boolean) => void;
  setGlobalQuery: (query: string) => void;
  setConnectionState: (mode: ConnectionMode, detail: string) => void;
  appendEvents: (frames: LoomEventFrame[]) => void;
  pushToast: (toast: Omit<ToastNotice, "id">) => void;
  dismissToast: (id: string) => void;
  openConflictInSessions: (conflictId: string | null) => void;
  openDevicesView: (view?: DevicesView) => void;
  openSourcesTab: (tab: SourcesTab) => void;
  openAddSessionWizard: () => void;
  consumeSourcesOpenWizard: () => void;
  openSettingsTab: (tab: SettingsTab) => void;
}

export const useConsoleStore = create<ConsoleState>((set) => ({
  activeModule: "sessions",
  themePreference: "system",
  localePreference: readStoredLocale(),
  resolvedDark: false,
  globalQuery: "",
  connectionMode: "daemon-http",
  connectionDetail: "",
  recentEvents: [],
  toasts: [],
  selectedConflictId: null,
  devicesView: "list",
  sourcesInitialTab: "agents",
  sourcesOpenWizard: false,
  settingsInitialTab: "general",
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
  openConflictInSessions: (conflictId) =>
    set({
      selectedConflictId: conflictId,
      activeModule: "sessions"
    }),
  openDevicesView: (view = "list") =>
    set({
      devicesView: view,
      activeModule: "devices"
    }),
  openSourcesTab: (tab) =>
    set({
      sourcesInitialTab: tab,
      sourcesOpenWizard: false,
      activeModule: "sources"
    }),
  openAddSessionWizard: () =>
    set({
      sourcesInitialTab: "agents",
      sourcesOpenWizard: true,
      activeModule: "sources"
    }),
  consumeSourcesOpenWizard: () => set({ sourcesOpenWizard: false }),
  openSettingsTab: (tab) =>
    set({
      settingsInitialTab: tab,
      activeModule: "settings"
    })
}));
