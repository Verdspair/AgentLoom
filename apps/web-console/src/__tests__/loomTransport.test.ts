import { describe, expect, it } from "vitest";
import { DAEMON_API_PATHS, LoomTransport } from "../transport/loomTransport";

interface RecordedCall {
  method: string;
  url: string;
  authorization: string | null;
  operationId: string | null;
}

describe("LoomTransport dual-mode routing and API contract", () => {
  it("routes all daemon REST endpoints with Bearer token and operationId headers", async () => {
    const calls: RecordedCall[] = [];
    const mockFetch: typeof fetch = async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const headers = new Headers(init?.headers);
      calls.push({
        method: init?.method ?? "GET",
        url,
        authorization: headers.get("Authorization"),
        operationId: headers.get("X-Operation-Id")
      });
      return new Response(JSON.stringify({ ok: true }), {
        status: 200,
        headers: { "Content-Type": "application/json" }
      });
    };

    const transport = new LoomTransport({
      baseUrl: "http://127.0.0.1:18790",
      fetchFn: mockFetch
    });
    transport.setSessionBearerToken("demo-session-token");

    await transport.getHealth();
    await transport.getOverview();
    await transport.getSessions({ deviceId: "dev_alice_mac", query: "demo" });
    await transport.getSessionHandoff("sess_demo_01");
    await transport.refineSession("sess_demo_01", {
      destinationAlias: "local-ollama",
      approvedOutboundPreview: true,
      previewText: "preview"
    });
    await transport.getAdapters();
    await transport.inspectAdapterDir("/Users/alice/.demo-agent");
    await transport.validateAdapter("version: 1", null);
    await transport.dryRunAdapter("version: 1", null);
    await transport.applyAdapter({
      planId: "plan_1",
      configDigest: "sha256:abc",
      baseRevision: null,
      configYaml: "version: 1",
      humanConfirmed: true,
      operationId: "op_1"
    });
    await transport.approveAdapterDraft("draft_1");
    await transport.deleteAdapter("demo-cli");
    await transport.getWorkspaces();
    await transport.updateWorkspaceMapping("demo-app", "dev_alice_mac", "/Users/alice/projects/demo-app");
    await transport.prepareWorkspaceEnv("demo-app", "env_uv");
    await transport.getConflicts();
    await transport.resolveConflict("conf_1", "keep_both");
    await transport.restoreSnapshot("snap_1");
    await transport.updateRollbackRetention(12);
    await transport.executeCleanup(["clean_1"], true);
    await transport.getNetworkAdmin();
    await transport.diagnoseNetwork("dev_alice_win");
    await transport.startPairing();
    await transport.completePairing({
      pairingCode: "AL-1234",
      deviceName: "alice-node",
      platform: "linux",
      workspaceId: "demo-app",
      role: "Member"
    });
    await transport.initAdminVault("passphrase-1234", true);
    await transport.unlockAdminVault("passphrase-1234", true);
    await transport.lockAdminVault();
    await transport.updateDeviceRole("dev_alice_win", "demo-app", "Viewer");
    await transport.revokeDevice("dev_alice_win");
    await transport.updateDeviceEnvSecretAccess("dev_alice_win", "demo-app", true, ["DEMO_KEY"], "dev");
    await transport.getSettings();
    await transport.updateSettings({});

    expect(calls).toHaveLength(32);
    expect(calls.every((c) => c.authorization === "Bearer demo-session-token")).toBe(true);
    expect(calls.find((c) => c.url.endsWith("/api/v1/health"))?.method).toBe("GET");
    expect(calls.find((c) => c.url.endsWith("/api/v1/sessions/sess_demo_01/refine"))?.method).toBe("POST");
    expect(calls.find((c) => c.url.endsWith("/api/v1/adapters/approve-draft"))?.method).toBe("POST");
    expect(calls.find((c) => c.url.endsWith("/api/v1/adapters/demo-cli"))?.method).toBe("DELETE");
    expect(calls.find((c) => c.url.endsWith("/api/v1/workspaces/demo-app/mapping"))?.method).toBe("PUT");
    expect(calls.find((c) => c.url.endsWith("/api/v1/rollback/retention"))?.method).toBe("PUT");
    expect(calls.find((c) => c.url.endsWith("/api/v1/admin/devices/dev_alice_win/env-secret-access"))?.operationId).toBeTruthy();
    expect(DAEMON_API_PATHS.eventsWs).toBe("/api/v1/events/ws");
  });

  it("switches honestly to demo-offline mode when daemon health check fails", async () => {
    const failingFetch: typeof fetch = async () => {
      throw new Error("ECONNREFUSED");
    };
    const transport = new LoomTransport({
      baseUrl: "http://127.0.0.1:18790",
      fetchFn: failingFetch
    });

    const health = await transport.probeDaemon();
    expect(transport.getConnectionMode()).toBe("demo-offline");
    expect(transport.isDemoMode()).toBe(true);
    expect(health.daemonVersion).toContain("demo");
  });
});
