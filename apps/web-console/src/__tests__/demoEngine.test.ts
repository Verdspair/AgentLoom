import { describe, expect, it } from "vitest";
import {
  applyTargetAdapterChange,
  applyTargetDeviceChange,
  buildInitialRouteDraft,
  buildRouteDraftTarget,
  buildRouteUpsertPayload,
  canDeviceCrossApp,
  createAllFlowRule,
  isInvalidFolderName,
  isOnlyStandaloneRouteSource,
  pickDefaultTargetApp,
  routeMatchesApp,
  routeMatchesStandalone,
  routeMatchesWorkspace,
  stripPrefix,
  withPrefix
} from "../lib/routeHelpers";
import { DemoLoomEngine } from "../transport/demoEngine";
import type { SyncRoute } from "../types/loom";

describe("DemoLoomEngine simplified zero-admin workflows", () => {
  it("inspects directory and saves adapter directly without approval ticket", () => {
    const engine = new DemoLoomEngine();
    const inspected = engine.inspectDirectory("/Users/alice/.demo-ide-db");
    expect(inspected.findings[0]?.kind).toBe("sqliteSlice");
    expect(inspected.deniedCategories.some((d) => d.category === "platform_login")).toBe(true);

    const saved = engine.saveAdapter(inspected.suggestedYaml, "/Users/alice/.demo-ide-db");
    expect(saved.adapterId).toBe("inspected-ide-agent");
    expect(saved.state).toBe("active");

    const after = engine.getAdapters();
    expect(after.adapters.some((a) => a.id === "inspected-ide-agent")).toBe(true);
  });

  it("manages LAN peers directly, runs mDNS discovery, syncNow, and FakeIP diagnostics", () => {
    const engine = new DemoLoomEngine();
    const initialPeers = engine.getPeers().peers;
    expect(initialPeers.length).toBeGreaterThan(0);

    const added = engine.addPeer("http://198.51.100.88:18790", "studio-linux");
    const created = added.peers.find((p) => p.baseUrl === "http://198.51.100.88:18790");
    expect(created?.name).toBe("studio-linux");
    expect(created?.online).toBe(true);

    const syncRes = engine.syncNow();
    expect(syncRes.status).toBe("ok");
    expect(syncRes.capturedRecords).toBeGreaterThan(0);
    expect(syncRes.pushedBundles).toBeGreaterThan(0);
    expect(syncRes.pulledBundles).toBeGreaterThan(0);

    const discovered = engine.discoverLanPeers();
    expect(discovered.discovered.length).toBeGreaterThan(0);
    expect(discovered.discovered[0]?.baseUrl).toContain("http://");

    const fakeDiag = engine.diagnoseNetwork("http://198.18.0.15:18790");
    expect(fakeDiag.diagnosticSteps[0]?.status).toBe("blocked");
    expect(fakeDiag.diagnosticSteps[0]?.suggestion).toContain("fake-ip-filter");

    const okDiag = engine.diagnoseNetwork("http://198.51.100.88:18790");
    expect(okDiag.diagnosticSteps[0]?.status).toBe("ok");
    expect(okDiag.diagnosticSteps[1]?.status).toBe("ok");

    const removed = engine.removePeer(created!.id);
    expect(removed.peers.some((p) => p.id === created!.id)).toBe(false);
  });

  it("defaults workspaces to history_only, switches sync mode, and computes env diff", () => {
    const engine = new DemoLoomEngine();
    const workspaces = engine.getWorkspaces().workspaces;
    expect(workspaces[0]?.syncMode).toBe("history_only");

    const updated = engine.updateWorkspaceSyncMode("demo-app", "diff_aware");
    expect(updated.workspaceId).toBe("demo-app");
    expect(updated.syncMode).toBe("diff_aware");

    const diff = engine.getWorkspaceEnvDiff("demo-app");
    expect(diff.syncMode).toBe("diff_aware");
    expect(diff.localFingerprint.lockfiles.length).toBeGreaterThan(0);
    expect(diff.plan.steps.length).toBeGreaterThan(0);
  });

  it("protects sole unsynced local copies during disk cleanup and enforces snapshot retention", () => {
    const engine = new DemoLoomEngine();
    const res = engine.executeCleanup(["clean_01", "clean_04"], true);
    expect(res.freedMB).toBe(186);
    expect(res.archivedCount).toBe(1);
    expect(res.skippedProtectedIds).toEqual(["clean_04"]);

    const updated = engine.updateRollbackRetention(2);
    expect(updated.rollbackRetention.keepLatestSnapshots).toBe(2);
    expect(updated.snapshots.length).toBeLessThanOrEqual(2);
  });

  it("requires explicit preview confirmation before optional session refine", () => {
    const engine = new DemoLoomEngine();
    expect(() =>
      engine.refineSession("sess_demo_01", {
        destinationAlias: "local-ollama",
        approvedOutboundPreview: false,
        previewText: "preview"
      })
    ).toThrow();

    const refined = engine.refineSession("sess_demo_01", {
      destinationAlias: "local-ollama",
      approvedOutboundPreview: true,
      previewText: "preview"
    });
    expect(refined.isAdvisoryOverlay).toBe(true);
    expect(refined.fallbackUsed).toBe(true);
  });

  it("supports AI-app-centric SyncRoute CRUD and updates peer routeCount", () => {
    const engine = new DemoLoomEngine();
    const initial = engine.getRoutes();
    expect(initial.catalogs.length).toBeGreaterThan(0);
    const localCat = initial.catalogs.find((c) => c.isLocal)!;
    const remoteCat = initial.catalogs.find((c) => !c.isLocal)!;

    const created = engine.createRoute({
      name: "cross-app-demo",
      source: {
        deviceId: localCat.deviceId,
        adapterId: localCat.apps[0]?.adapterId ?? "demo-cli",
        scopeMode: "all",
        includeWorkspaces: [],
        includeStandalone: true,
        includeSessions: []
      },
      target: {
        deviceId: remoteCat.deviceId,
        targetKind: "adapter",
        targetAdapterId: remoteCat.apps[0]?.adapterId ?? "demo-ide",
        workspaceMode: "auto_match",
        targetWorkspaceId: null,
        targetWorkspacePath: null,
        newWorkspaceName: null
      },
      direction: "bidirectional",
      writeMode: "overwrite",
      overwriteStrategy: "ai_consolidate",
      baselineDeviceId: null,
      aiConsolidateMode: "discuss_first",
      missingWorkspaceAction: "wait_mapping"
    });
    expect(created.route.routeId).toBeTruthy();
    expect(created.routes.some((r) => r.routeId === created.route.routeId)).toBe(true);

    const updated = engine.updateRoute(created.route.routeId, {
      ...created.route,
      direction: "paused"
    });
    expect(updated.route.direction).toBe("paused");

    const deleted = engine.deleteRoute(created.route.routeId);
    expect(deleted.deleted).toBe(true);
    expect(deleted.routes.some((r) => r.routeId === created.route.routeId)).toBe(false);

    const peersAfter = engine.getPeers().peers;
    expect(peersAfter.every((p) => p.policy?.relayEnabled === true)).toBe(true);
  });

  it("validates shared routeHelpers utilities and reverse bidirectional matchers", () => {
    const rule = createAllFlowRule();
    expect(rule).toEqual({
      enabled: true,
      mode: "all",
      includeAdapters: [],
      includeWorkspaces: [],
      includeStandaloneAdapters: [],
      includeSessions: []
    });
    expect(withPrefix("demo-cli", "ws-1")).toBe("demo-cli::ws-1");
    expect(withPrefix("demo-cli", "demo-cli::ws-1")).toBe("demo-cli::ws-1");
    expect(stripPrefix("demo-cli", "demo-cli::ws-1")).toBe("ws-1");
    expect(stripPrefix("demo-cli", "ws-1")).toBe("ws-1");

    expect(isInvalidFolderName("")).toBe(true);
    expect(isInvalidFolderName(".")).toBe(true);
    expect(isInvalidFolderName("..")).toBe(true);
    expect(isInvalidFolderName("a/b")).toBe(true);
    expect(isInvalidFolderName("a\\b")).toBe(true);
    expect(isInvalidFolderName("a:b")).toBe(true);
    expect(isInvalidFolderName("a\0b")).toBe(true);
    expect(isInvalidFolderName("foo..bar")).toBe(true);
    expect(isInvalidFolderName("project-handoff")).toBe(false);
    expect(isInvalidFolderName("My Project")).toBe(false);

    const route: SyncRoute = {
      routeId: "r-bidir-selected",
      name: null,
      source: {
        deviceId: "dev-a",
        adapterId: "demo-cli",
        scopeMode: "selected",
        includeWorkspaces: ["ws-1"],
        includeStandalone: false,
        includeSessions: []
      },
      target: {
        deviceId: "dev-b",
        targetKind: "adapter",
        targetAdapterId: null,
        workspaceMode: "auto_match",
        targetWorkspaceId: null,
        targetWorkspacePath: null,
        newWorkspaceName: null
      },
      direction: "bidirectional",
      writeMode: "new_copy",
      overwriteStrategy: "baseline_device",
      baselineDeviceId: null,
      aiConsolidateMode: "discuss_first",
      missingWorkspaceAction: "wait_mapping",
      deleted: false,
      stamp: { updatedAtMs: 1, revision: 1, updatedBy: "dev-a", updatedByName: "A" }
    };

    expect(routeMatchesApp(route, "dev-b", "demo-cli")).toBe(true);
    expect(routeMatchesApp(route, "dev-b", "other-app")).toBe(false);
    expect(routeMatchesWorkspace(route, "dev-b", "demo-cli", "ws-1")).toBe(true);
    expect(routeMatchesWorkspace(route, "dev-b", "demo-cli", "ws-2")).toBe(false);
    expect(routeMatchesStandalone(route, "dev-b", "demo-cli")).toBe(false);

    const specificRoute: SyncRoute = {
      ...route,
      target: {
        ...route.target,
        targetAdapterId: "demo-ide",
        workspaceMode: "specific_dir",
        targetWorkspaceId: "ws-target"
      }
    };
    expect(routeMatchesApp(specificRoute, "dev-b", "demo-ide")).toBe(true);
    expect(routeMatchesWorkspace(specificRoute, "dev-b", "demo-ide", "ws-target")).toBe(true);
    expect(routeMatchesWorkspace(specificRoute, "dev-b", "demo-ide", "ws-1")).toBe(false);
    expect(routeMatchesStandalone(specificRoute, "dev-b", "demo-ide")).toBe(false);
  });

  it("defaults syncIntervalSecs to 30 and persists updates via updateSettings", () => {
    const engine = new DemoLoomEngine();
    expect(engine.getSettings().syncIntervalSecs).toBe(30);

    const powerSave = engine.updateSettings({ syncIntervalSecs: 300 });
    expect(powerSave.syncIntervalSecs).toBe(300);

    const manual = engine.updateSettings({ syncIntervalSecs: 0 });
    expect(manual.syncIntervalSecs).toBe(0);
    expect(engine.getSettings().syncIntervalSecs).toBe(0);
  });

  it("initializes route drafts app-first without forcing raw manual IDs when target has 0 apps", () => {
    const catalogs = [
      {
        deviceId: "dev_win",
        deviceName: "win-box",
        isLocal: false,
        online: true,
        platform: "windows",
        totalSessions: 2,
        cachedOffline: false,
        apps: [
          {
            adapterId: "demo-cli",
            displayName: "Demo CLI",
            sessionCount: 2,
            latestUpdatedAt: new Date().toISOString(),
            workspaces: [],
            standaloneSessions: []
          }
        ]
      },
      {
        deviceId: "dev_mac",
        deviceName: "mac-local",
        isLocal: true,
        online: true,
        platform: "macos",
        totalSessions: 0,
        cachedOffline: false,
        apps: []
      },
      {
        deviceId: "dev_ios",
        deviceName: "phone",
        isLocal: false,
        online: true,
        platform: "ios",
        totalSessions: 0,
        cachedOffline: false,
        apps: []
      }
    ];

    const emptyTargetDraft = buildInitialRouteDraft(catalogs, "dev_mac", null, {
      sourceDeviceId: "dev_win",
      sourceAdapterId: "demo-cli",
      targetDeviceId: "dev_mac",
      defaultTargetKind: "adapter"
    });
    expect(emptyTargetDraft.targetKind).toBe("adapter");
    expect(emptyTargetDraft.targetAdapterId).toBe("");
    expect(emptyTargetDraft.manualTargetAdapter).toBe(false);
    expect(emptyTargetDraft.customTargetAdapterId).toBe("");

    const mobileDraft = buildInitialRouteDraft(catalogs, "dev_mac", null, {
      sourceDeviceId: "dev_win",
      sourceAdapterId: "demo-cli",
      targetDeviceId: "dev_ios",
      defaultTargetKind: "adapter"
    });
    expect(mobileDraft.targetKind).toBe("library");
    expect(mobileDraft.direction).toBe("one_way");

    expect(pickDefaultTargetApp(catalogs[0], true, "demo-cli")).toBe("");
    expect(pickDefaultTargetApp(catalogs[0], false, "other-app")).toBe("demo-cli");

    const editing: SyncRoute = {
      routeId: "r_preserve",
      name: null,
      source: {
        deviceId: "dev_win",
        adapterId: "demo-cli",
        scopeMode: "all",
        includeWorkspaces: [],
        includeStandalone: true,
        includeSessions: []
      },
      target: {
        deviceId: "dev_mac",
        targetKind: "adapter",
        targetAdapterId: "demo-cli",
        workspaceMode: "specific_dir",
        targetWorkspaceId: "ws_keep_me",
        targetWorkspacePath: "/Users/alice/app",
        newWorkspaceName: null
      },
      direction: "one_way",
      writeMode: "new_copy",
      overwriteStrategy: "baseline_device",
      baselineDeviceId: null,
      aiConsolidateMode: "discuss_first",
      missingWorkspaceAction: "wait_mapping",
      deleted: false,
      stamp: { updatedAtMs: 1, revision: 1, updatedBy: "dev_mac", updatedByName: "mac-local" }
    };
    const editDraft = buildInitialRouteDraft(catalogs, "dev_mac", editing);
    const builtTarget = buildRouteDraftTarget(editDraft, "demo-cli", editing);
    expect(builtTarget.targetWorkspaceId).toBe("ws_keep_me");
  });

  it("handles 0-app source fallback, canDeviceCrossApp, isOnlyStandaloneRouteSource, and cross-app safety", () => {
    const now = new Date().toISOString();
    const richApp = {
      adapterId: "demo-cli",
      displayName: "Demo CLI",
      sessionCount: 3,
      latestUpdatedAt: now,
      workspaces: [
        {
          workspaceId: "ws_1",
          workspaceName: "project-a",
          sessionCount: 1,
          latestUpdatedAt: now,
          sessions: [
            {
              sessionRef: "sess_ws_1",
              recordId: "sess_ws_1",
              title: "Workspace chat",
              workspaceId: "ws_1",
              isStandalone: false,
              updatedAt: now
            }
          ]
        }
      ],
      standaloneSessions: [
        {
          sessionRef: "sess_solo_1",
          recordId: "sess_solo_1",
          title: "Quick note",
          workspaceId: "__standalone__",
          isStandalone: true,
          updatedAt: now
        },
        {
          sessionRef: "solo-1",
          recordId: "solo-1",
          title: "Follow-up note",
          workspaceId: "__standalone__",
          isStandalone: true,
          updatedAt: now
        }
      ]
    };

    const secondApp = {
      adapterId: "demo-ide",
      displayName: "Demo IDE",
      sessionCount: 1,
      latestUpdatedAt: now,
      workspaces: [],
      standaloneSessions: []
    };

    const catalogs = [
      {
        deviceId: "dev_mac",
        deviceName: "mac-local",
        isLocal: true,
        online: true,
        platform: "macos",
        totalSessions: 0,
        cachedOffline: false,
        apps: []
      },
      {
        deviceId: "dev_win",
        deviceName: "win-peer",
        isLocal: false,
        online: true,
        platform: "windows",
        totalSessions: 3,
        cachedOffline: false,
        apps: [richApp]
      },
      {
        deviceId: "dev_linux",
        deviceName: "linux-dual",
        isLocal: false,
        online: true,
        platform: "linux",
        totalSessions: 4,
        cachedOffline: false,
        apps: [richApp, secondApp]
      }
    ];

    expect(canDeviceCrossApp(null)).toBe(false);
    expect(canDeviceCrossApp(catalogs[0])).toBe(false);
    expect(canDeviceCrossApp(catalogs[1])).toBe(false);
    expect(canDeviceCrossApp(catalogs[2])).toBe(true);

    const noPresetDraft = buildInitialRouteDraft(catalogs, "dev_mac", null);
    expect(noPresetDraft.sourceDeviceId).toBe("dev_win");
    expect(noPresetDraft.sourceAdapterId).toBe("demo-cli");
    expect(noPresetDraft.targetDeviceId).toBe("dev_mac");

    const sameSingleTarget = applyTargetDeviceChange(
      noPresetDraft,
      "dev_win",
      "demo-cli",
      catalogs
    );
    expect(sameSingleTarget.targetAdapterId).toBe("");

    const sameDualDraft = buildInitialRouteDraft(catalogs, "dev_linux", null, {
      sourceDeviceId: "dev_linux",
      sourceAdapterId: "demo-cli",
      targetDeviceId: "dev_linux",
      defaultTargetKind: "adapter"
    });
    expect(sameDualDraft.targetAdapterId).toBe("demo-ide");
    expect(sameDualDraft.direction).toBe("one_way");

    expect(
      isOnlyStandaloneRouteSource(
        {
          deviceId: "dev_win",
          adapterId: "demo-cli",
          scopeMode: "all",
          includeWorkspaces: [],
          includeStandalone: true,
          includeSessions: []
        },
        richApp
      )
    ).toBe(false);

    expect(
      isOnlyStandaloneRouteSource(
        {
          deviceId: "dev_win",
          adapterId: "demo-cli",
          scopeMode: "selected",
          includeWorkspaces: [],
          includeStandalone: true,
          includeSessions: []
        },
        richApp
      )
    ).toBe(true);

    expect(
      isOnlyStandaloneRouteSource(
        {
          deviceId: "dev_win",
          adapterId: "demo-cli",
          scopeMode: "selected",
          includeWorkspaces: [],
          includeStandalone: true,
          includeSessions: ["sess_solo_1"]
        },
        richApp
      )
    ).toBe(true);

    expect(
      isOnlyStandaloneRouteSource(
        {
          deviceId: "dev_win",
          adapterId: "demo-cli",
          scopeMode: "selected",
          includeWorkspaces: [],
          includeStandalone: true,
          includeSessions: ["sess_ws_1"]
        },
        richApp
      )
    ).toBe(false);

    expect(
      isOnlyStandaloneRouteSource(
        {
          deviceId: "dev_win",
          adapterId: "demo-cli",
          scopeMode: "selected",
          includeWorkspaces: ["ws_1"],
          includeStandalone: true,
          includeSessions: []
        },
        richApp
      )
    ).toBe(false);

    expect(
      isOnlyStandaloneRouteSource(
        {
          deviceId: "dev_win",
          adapterId: "demo-cli",
          scopeMode: "selected",
          includeWorkspaces: [],
          includeStandalone: false,
          includeSessions: ["solo-1"]
        },
        richApp
      )
    ).toBe(true);

    expect(
      isOnlyStandaloneRouteSource(
        {
          deviceId: "dev_win",
          adapterId: "demo-cli",
          scopeMode: "selected",
          includeWorkspaces: [],
          includeStandalone: false,
          includeSessions: ["solo-1"]
        },
        null
      )
    ).toBe(false);

    expect(
      isOnlyStandaloneRouteSource(
        {
          deviceId: "dev_win",
          adapterId: "demo-cli",
          scopeMode: "selected",
          includeWorkspaces: [],
          includeStandalone: false,
          includeSessions: []
        },
        richApp
      )
    ).toBe(false);

    expect(
      isOnlyStandaloneRouteSource(
        {
          deviceId: "dev_win",
          adapterId: "demo-cli",
          scopeMode: "selected",
          includeWorkspaces: [],
          includeStandalone: false,
          includeSessions: ["solo-1", "sess_ws_1"]
        },
        richApp
      )
    ).toBe(false);

    const overwriteSameApp = {
      ...sameDualDraft,
      targetDeviceId: "dev_win",
      targetAdapterId: "demo-cli",
      writeMode: "overwrite" as const,
      overwriteStrategy: "baseline_device" as const,
      baselineDeviceId: "dev_linux"
    };
    const switchedToCross = applyTargetAdapterChange(overwriteSameApp, "demo-ide", "demo-cli");
    expect(switchedToCross.writeMode).toBe("new_copy");

    const sanitizedCrossPayload = buildRouteUpsertPayload(
      overwriteSameApp,
      {
        deviceId: "dev_linux",
        adapterId: "demo-cli",
        scopeMode: "all",
        includeWorkspaces: [],
        includeStandalone: true,
        includeSessions: []
      },
      {
        deviceId: "dev_win",
        targetKind: "adapter",
        targetAdapterId: "demo-ide",
        workspaceMode: "auto_match",
        targetWorkspaceId: null,
        targetWorkspacePath: null,
        newWorkspaceName: null
      },
      true,
      null
    );
    expect(sanitizedCrossPayload.writeMode).toBe("new_copy");
    expect(sanitizedCrossPayload.baselineDeviceId).toBeNull();
  });
});
