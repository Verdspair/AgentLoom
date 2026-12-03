import { isTauri } from "@tauri-apps/api/core";

export type ClientOs = "macos" | "windows" | "linux" | "ios" | "android" | "unknown";

export interface ClientRuntimeInfo {
  isDesktopApp: boolean;
  clientOs: ClientOs;
  isMobileClient: boolean;
  supportsWindowClosePolicy: boolean;
  supportsLinuxBrowserFallback: boolean;
  supportsNativeFolderPicker: boolean;
}

export function detectClientOs(userAgent?: string, platform?: string): ClientOs {
  const ua = (
    userAgent ??
    (typeof navigator !== "undefined" ? navigator.userAgent : "")
  ).toLowerCase();
  const pf = (
    platform ??
    (typeof navigator !== "undefined" ? navigator.platform : "")
  ).toLowerCase();

  if (ua.includes("android")) {
    return "android";
  }
  if (ua.includes("iphone") || ua.includes("ipad") || ua.includes("ipod")) {
    return "ios";
  }
  if (pf.includes("mac") || ua.includes("macintosh") || ua.includes("mac os")) {
    return "macos";
  }
  if (pf.includes("win") || ua.includes("windows")) {
    return "windows";
  }
  if (pf.includes("linux") || ua.includes("linux") || ua.includes("x11")) {
    return "linux";
  }
  return "unknown";
}

export function detectClientRuntime(options?: {
  userAgent?: string;
  platform?: string;
  isTauriOverride?: boolean;
}): ClientRuntimeInfo {
  const isDesktopApp =
    options?.isTauriOverride ??
    (() => {
      try {
        return typeof window !== "undefined" && isTauri();
      } catch {
        return false;
      }
    })();
  const clientOs = detectClientOs(options?.userAgent, options?.platform);
  const isMobileOs = clientOs === "android" || clientOs === "ios";
  const isDesktopOs = !isMobileOs;

  return {
    isDesktopApp: isDesktopApp && isDesktopOs,
    clientOs,
    isMobileClient: isMobileOs,
    supportsWindowClosePolicy: isDesktopApp && isDesktopOs,
    supportsLinuxBrowserFallback: isDesktopApp && clientOs === "linux",
    supportsNativeFolderPicker: isDesktopApp && isDesktopOs
  };
}
