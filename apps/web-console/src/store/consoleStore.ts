import { create } from "zustand";
import type { ConnectionMode, ConsoleModuleId, LoomEventFrame } from "../types/loom";

export interface ToastNotice {
  id: string;
  tone: "info" | "success" | "warn" | "danger";
  title: string;
  detail?: string;
}

interface ConsoleState {
  activeModule: ConsoleModuleId;
  sidebarCollapsed: boolean;
  themePreference: "system" | "dark" | "light";
  resolvedDark: boolean;
  globalQuery: string;
  connectionMode: ConnectionMode;
  connectionDetail: string;
  recentEvents: LoomEventFrame[];
  toasts: ToastNotice[];
  selectedConflictId: string | null;
  networkInitialTab: "topology" | "admin" | "secrets" | "diagnose" | "android";
  setActiveModule: (moduleId: ConsoleModuleId) => void;
  setSidebarCollapsed: (collapsed: boolean) => void;
  setThemePreference: (pref: "system" | "dark" | "light") => void;
  syncResolvedDark: (isDark: boolean) => void;
  setGlobalQuery: (query: string) => void;
  setConnectionState: (mode: ConnectionMode, detail: string) => void;
  appendEvents: (frames: LoomEventFrame[]) => void;
  pushToast: (toast: Omit<ToastNotice, "id">) => void;
  dismissToast: (id: string) => void;
  openConflictInCenter: (conflictId: string) => void;
  openNetworkTab: (tab: "topology" | "admin" | "secrets" | "diagnose" | "android") => void;
}

export const useConsoleStore = create<ConsoleState>((set) => ({
  activeModule: "overview",
  sidebarCollapsed: false,
  themePreference: "system",
  resolvedDark: false,
  globalQuery: "",
  connectionMode: "demo-offline",
  connectionDetail: "正在探测本机 loom daemon",
  recentEvents: [],
  toasts: [],
  selectedConflictId: null,
  networkInitialTab: "topology",
  setActiveModule: (activeModule) => set({ activeModule }),
  setSidebarCollapsed: (sidebarCollapsed) => set({ sidebarCollapsed }),
  setThemePreference: (themePreference) => set({ themePreference }),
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
      toasts: [{ ...toast, id }, ...state.toasts].slice(0, 4)
    }));
    setTimeout(() => {
      set((state) => ({
        toasts: state.toasts.filter((item) => item.id !== id)
      }));
    }, 4200);
  },
  dismissToast: (id) =>
    set((state) => ({
      toasts: state.toasts.filter((item) => item.id !== id)
    })),
  openConflictInCenter: (conflictId) =>
    set({
      selectedConflictId: conflictId,
      activeModule: "conflicts"
    }),
  openNetworkTab: (networkInitialTab) =>
    set({
      networkInitialTab,
      activeModule: "network"
    })
}));
