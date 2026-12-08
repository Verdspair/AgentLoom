import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { detectClientOs, detectClientRuntime } from "../lib/clientEnv";
import { formatRelativeIso } from "../lib/format";
import {
  MESSAGES,
  localizeDaemonMessage,
  localizeDiagnosticStep,
  localizeSyncScope,
  resolveLocale,
  translate,
  type MessageKey
} from "../lib/i18n";
import { getAgentSetupPrompt } from "../lib/prompts";
import { validateAdapterYamlLocal } from "../lib/yamlBridge";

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
    expect(translate("zh-CN", "routes.sameDeviceSameAppWarn")).toContain("同一设备");
    expect(translate("en", "routes.sameDeviceSameAppWarn")).toContain("same device");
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

  it("localizes relative timestamps, diagnostic steps, daemon errors, prompts, and YAML validation in both zh-CN and en", () => {
    const fiveMinsAgo = new Date(Date.now() - 5 * 60 * 1000).toISOString();
    expect(formatRelativeIso(fiveMinsAgo, "zh-CN")).toBe("5 分钟前");
    expect(formatRelativeIso(fiveMinsAgo, "en")).toBe("5m ago");

    const zhStep = localizeDiagnosticStep(
      {
        step: 2,
        layerName: "TCP Reachability",
        status: "blocked",
        detail: "Failed to reach 192.0.2.10:18790: connection timed out",
        suggestion:
          "Check that AgentLoom is running and firewall allows TCP 18790 on LAN. On public/campus Wi-Fi with AP client isolation, use a personal hotspot or Tailscale/ZeroTier overlay address."
      },
      "zh-CN"
    );
    expect(zhStep.layerName).toBe("局域网连通性检测");
    expect(zhStep.detail).toContain("连接超时");
    expect(zhStep.suggestion).toContain("防火墙放行局域网 18790 端口");

    const enStep = localizeDiagnosticStep(
      {
        step: 1,
        layerName: "地址与 FakeIP 检查",
        status: "ok",
        detail: "Direct numeric LAN address 192.0.2.10",
        suggestion: null
      },
      "en"
    );
    expect(enStep.layerName).toBe("Address & FakeIP Check");

    expect(localizeDaemonMessage("cannot add this local device as its own peer", "zh-CN")).toBe(
      "不能将当前设备添加为对端设备"
    );
    expect(localizeSyncScope("global", "zh-CN")).toBe("全局");
    expect(localizeSyncScope("global", "en")).toBe("Global");

    expect(getAgentSetupPrompt("en")).not.toMatch(/[\u4e00-\u9fff]/);
    expect(getAgentSetupPrompt("zh-CN")).toContain("AgentLoom");

    const enVal = validateAdapterYamlLocal("", "en");
    expect(enVal.valid).toBe(false);
    expect(enVal.issues[0].message).not.toMatch(/[\u4e00-\u9fff]/);
    const zhVal = validateAdapterYamlLocal("", "zh-CN");
    expect(zhVal.issues[0].message).toContain("不能为空");
  });

  it("has zero missing and zero unused i18n keys across src/", () => {
    const srcRoot = path.resolve(import.meta.dirname, "..");
    const defined = new Set(Object.keys(MESSAGES["zh-CN"]));
    const used = new Set<string>();
    const keyRe = /(?:\bt|translate)\(\s*(?:locale\s*,\s*)?"([a-zA-Z0-9_.-]+)"|labelKey:\s*"([a-zA-Z0-9_.-]+)"/g;

    const walk = (dir: string) => {
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) {
          if (entry.name !== "__tests__") {
            walk(full);
          }
          continue;
        }
        if (!/\.tsx?$/.test(entry.name) || full.endsWith(path.join("lib", "i18n.ts"))) {
          continue;
        }
        const content = fs.readFileSync(full, "utf8");
        for (const m of content.matchAll(keyRe)) {
          const k = m[1] || m[2];
          if (k) {
            used.add(k);
          }
        }
        for (const k of defined) {
          if (content.includes(`"${k}"`) || content.includes(`'${k}'`)) {
            used.add(k);
          }
        }
      }
    };
    walk(srcRoot);

    const missing = [...used].filter((k) => !defined.has(k)).sort();
    const unused = [...defined].filter((k) => !used.has(k)).sort();
    expect(missing).toEqual([]);
    expect(unused).toEqual([]);
  });
});
