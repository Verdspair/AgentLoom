import { describe, expect, it } from "vitest";
import { DemoLoomEngine } from "../transport/demoEngine";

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
});
