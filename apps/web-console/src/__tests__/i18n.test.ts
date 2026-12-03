import { describe, expect, it } from "vitest";
import { detectClientOs, detectClientRuntime } from "../lib/clientEnv";
import { MESSAGES, resolveLocale, translate, type MessageKey } from "../lib/i18n";

describe("i18n catalog, locale resolution, and client runtime detection", () => {
  it("keeps zh-CN and en message keys identical with non-empty values and matching placeholders", () => {
    const zhKeys = Object.keys(MESSAGES["zh-CN"]).sort() as MessageKey[];
    const enKeys = Object.keys(MESSAGES.en).sort() as MessageKey[];

    expect(zhKeys).toEqual(enKeys);
    expect(zhKeys.length).toBeGreaterThan(0);

    for (const key of zhKeys) {
      const zhVal = MESSAGES["zh-CN"][key];
      const enVal = MESSAGES.en[key];
      expect(zhVal.trim().length, `empty zh-CN value for ${key}`).toBeGreaterThan(0);
      expect(enVal.trim().length, `empty en value for ${key}`).toBeGreaterThan(0);

      const zhVars = [...zhVal.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
      const enVars = [...enVal.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
      expect(zhVars, `mismatched placeholders for ${key}`).toEqual(enVars);
    }
  });

  it("resolves system locale and respects explicit user overrides", () => {
    expect(resolveLocale("system", "zh-CN")).toBe("zh-CN");
    expect(resolveLocale("system", "zh-TW")).toBe("zh-CN");
    expect(resolveLocale("system", "en-US")).toBe("en");
    expect(resolveLocale("system", "fr-FR")).toBe("en");

    expect(resolveLocale("zh-CN", "en-US")).toBe("zh-CN");
    expect(resolveLocale("en", "zh-CN")).toBe("en");
  });

  it("interpolates template variables accurately in translate", () => {
    expect(translate("en", "sessions.onlineCount", { count: 3 })).toBe("3 online");
    expect(translate("zh-CN", "sessions.onlineCount", { count: 3 })).toBe("3 台在线");
    expect(translate("en", "sessions.syncDetail", { pushed: 2, pulled: 5 })).toBe(
      "Pushed 2 · Pulled 5"
    );
  });

  it("distinguishes macOS, Windows, and Linux desktop apps via detectClientRuntime", () => {
    const macDesktop = detectClientRuntime({
      userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
      platform: "MacIntel",
      isTauriOverride: true
    });
    expect(macDesktop).toEqual({
      isDesktopApp: true,
      clientOs: "macos",
      isMobileClient: false,
      supportsWindowClosePolicy: true,
      supportsLinuxBrowserFallback: false,
      supportsNativeFolderPicker: true
    });

    const winDesktop = detectClientRuntime({
      userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
      platform: "Win32",
      isTauriOverride: true
    });
    expect(winDesktop).toEqual({
      isDesktopApp: true,
      clientOs: "windows",
      isMobileClient: false,
      supportsWindowClosePolicy: true,
      supportsLinuxBrowserFallback: false,
      supportsNativeFolderPicker: true
    });

    const linuxDesktop = detectClientRuntime({
      userAgent: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36",
      platform: "Linux x86_64",
      isTauriOverride: true
    });
    expect(linuxDesktop).toEqual({
      isDesktopApp: true,
      clientOs: "linux",
      isMobileClient: false,
      supportsWindowClosePolicy: true,
      supportsLinuxBrowserFallback: true,
      supportsNativeFolderPicker: true
    });
  });

  it("distinguishes iOS, Android mobile browsers, and desktop web browsers", () => {
    const iosBrowser = detectClientRuntime({
      userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15",
      platform: "iPhone",
      isTauriOverride: false
    });
    expect(iosBrowser).toEqual({
      isDesktopApp: false,
      clientOs: "ios",
      isMobileClient: true,
      supportsWindowClosePolicy: false,
      supportsLinuxBrowserFallback: false,
      supportsNativeFolderPicker: false
    });

    const androidBrowser = detectClientRuntime({
      userAgent: "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36",
      platform: "Linux armv8l",
      isTauriOverride: false
    });
    expect(androidBrowser).toEqual({
      isDesktopApp: false,
      clientOs: "android",
      isMobileClient: true,
      supportsWindowClosePolicy: false,
      supportsLinuxBrowserFallback: false,
      supportsNativeFolderPicker: false
    });

    const desktopBrowser = detectClientRuntime({
      userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36",
      platform: "MacIntel",
      isTauriOverride: false
    });
    expect(desktopBrowser).toEqual({
      isDesktopApp: false,
      clientOs: "macos",
      isMobileClient: false,
      supportsWindowClosePolicy: false,
      supportsLinuxBrowserFallback: false,
      supportsNativeFolderPicker: false
    });

    expect(detectClientOs("CustomUnknownAgent/1.0", "")).toBe("unknown");
  });
});
