import { create } from "zustand";
import type { ConnectionMode, ConsoleModuleId, LoomEventFrame } from "../types/loom";

export interface ToastNotice {
  id: string;
  tone: "info" | "success" | "warn" | "danger";
  title: string;
  detail?: string;
}

export type DevicesView = "list" | "topology";
export type SourcesSubTab = "apps" | "routes";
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
  sourcesSubTab: SourcesSubTab;
  routeFilterDeviceId: string | null;
  sourcesOpenWizard: boolean;
  sourcesExpandProjects: boolean;
  sourcesScopeAdapterId: string | null;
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
  setSourcesSubTab: (subTab: SourcesSubTab) => void;
  setRouteFilterDeviceId: (deviceId: string | null) => void;
  openSourcesSubTab: (
    subTab: SourcesSubTab,
    options?: { filterDeviceId?: string | null; expandProjects?: boolean }
  ) => void;
  openRoutesForDevice: (deviceId: string) => void;
  openAddSessionWizard: () => void;
  consumeSourcesOpenWizard: () => void;
  consumeSourcesExpandProjects: () => void;
  openAdapterScopeEditor: (adapterId: string) => void;
  consumeSourcesScopeAdapterId: () => void;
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
  sourcesSubTab: "apps",
  routeFilterDeviceId: null,
  sourcesOpenWizard: false,
  sourcesExpandProjects: false,
  sourcesScopeAdapterId: null,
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
  setSourcesSubTab: (sourcesSubTab) => set({ sourcesSubTab }),
  setRouteFilterDeviceId: (routeFilterDeviceId) => set({ routeFilterDeviceId }),
  openSourcesSubTab: (subTab, options) =>
    set({
      sourcesSubTab: subTab,
      routeFilterDeviceId: options?.filterDeviceId ?? null,
      sourcesOpenWizard: false,
      sourcesExpandProjects: Boolean(options?.expandProjects),
      activeModule: "sources"
    }),
  openRoutesForDevice: (deviceId) =>
    set({
      sourcesSubTab: "routes",
      routeFilterDeviceId: deviceId,
      sourcesOpenWizard: false,
      sourcesExpandProjects: false,
      activeModule: "sources"
    }),
  openAddSessionWizard: () =>
    set({
      sourcesSubTab: "apps",
      sourcesOpenWizard: true,
      sourcesExpandProjects: false,
      activeModule: "sources"
    }),
  consumeSourcesOpenWizard: () => set({ sourcesOpenWizard: false }),
  consumeSourcesExpandProjects: () => set({ sourcesExpandProjects: false }),
  openAdapterScopeEditor: (adapterId) =>
    set({
      sourcesSubTab: "apps",
      sourcesOpenWizard: false,
      sourcesScopeAdapterId: adapterId,
      activeModule: "sources"
    }),
  consumeSourcesScopeAdapterId: () => set({ sourcesScopeAdapterId: null }),
  openSettingsTab: (tab) =>
    set({
      settingsInitialTab: tab,
      activeModule: "settings"
    })
}));
