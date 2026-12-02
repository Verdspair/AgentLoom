import { describe, expect, it } from "vitest";
import { DemoLoomEngine } from "../transport/demoEngine";

describe("DemoLoomEngine end-to-end synthetic workflows", () => {
  it("starts with zero preset adapters and 1 pending MCP draft, then approves cleanly", () => {
    const engine = new DemoLoomEngine();
    const initial = engine.getAdapters();
    expect(initial.adapters).toHaveLength(0);
    expect(initial.drafts).toHaveLength(1);

    const applied = engine.approveDraft("draft_mcp_01", "op_approve_1");
    expect(applied.adapterId).toBe("demo-cli");
    expect(applied.state).toBe("active");
    expect(applied.replayed).toBe(false);

    const after = engine.getAdapters();
    expect(after.adapters).toHaveLength(1);
    expect(after.drafts).toHaveLength(0);
  });

  it("enforces inspect -> dry-run -> human-confirmed apply with idempotent replay", () => {
    const engine = new DemoLoomEngine();
    const inspected = engine.inspectDirectory("/Users/alice/.demo-ide-db");
    expect(inspected.findings[0]?.kind).toBe("sqliteSlice");
    expect(inspected.deniedCategories.some((d) => d.category === "platform_login")).toBe(true);

    const dryRun = engine.dryRunAdapter(inspected.suggestedYaml, null);
    expect(dryRun.planId).toBeTruthy();

    expect(() =>
      engine.applyAdapter({
        planId: dryRun.planId!,
        configDigest: dryRun.configDigest,
        baseRevision: dryRun.baseRevision,
        configYaml: inspected.suggestedYaml,
        humanConfirmed: false,
        operationId: "op_reject_unconfirmed"
      })
    ).toThrow();

    const first = engine.applyAdapter({
      planId: dryRun.planId!,
      configDigest: dryRun.configDigest,
      baseRevision: dryRun.baseRevision,
      configYaml: inspected.suggestedYaml,
      humanConfirmed: true,
      operationId: "op_ide_01"
    });
    expect(first.replayed).toBe(false);

    const replay = engine.applyAdapter({
      planId: dryRun.planId!,
      configDigest: dryRun.configDigest,
      baseRevision: dryRun.baseRevision,
      configYaml: inspected.suggestedYaml,
      humanConfirmed: true,
      operationId: "op_ide_01"
    });
    expect(replay.replayed).toBe(true);
    expect(replay.revision).toBe(first.revision);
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

  it("enforces admin lock boundaries, BlindVault secret denial, device revocation, and 7-layer diagnostics", () => {
    const engine = new DemoLoomEngine();
    const init = engine.initAdminVault("synthetic-passphrase-2026", true);
    expect(init.mnemonicWords).toHaveLength(24);
    expect(init.keychainTrusted).toBe(true);

    expect(() =>
      engine.updateEnvSecretAccess("dev_alice_nas", "demo-app", true, ["DEMO_KEY"], "test")
    ).toThrow();

    engine.lockAdminVault();
    expect(() => engine.updateDeviceRole("dev_alice_win", "demo-app", "Viewer")).toThrow();

    engine.unlockAdminVault("synthetic-passphrase-2026", true);
    const beforeEpoch = engine.getNetworkAdmin().policyEpoch;
    const afterRevoke = engine.revokeDevice("dev_alice_win");
    expect(afterRevoke.policyEpoch).toBe(beforeEpoch + 1);
    expect(afterRevoke.devices.find((d) => d.deviceId === "dev_alice_win")?.revoked).toBe(true);

    const diag = engine.runNetworkDiagnostics("dev_alice_android");
    expect(diag.diagnosticSteps).toHaveLength(7);
    expect(diag.diagnosticSteps[2]?.verdict).toBe("suspected_blocked");
    expect(diag.diagnosticSteps[2]?.bypassSuggestion).toContain("fake-ip-filter");
  });

  it("requires explicit human preview confirmation before optional session refine", () => {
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
