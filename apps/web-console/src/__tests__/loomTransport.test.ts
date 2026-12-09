import { describe, expect, it } from "vitest";
import { DAEMON_API_PATHS, LoomTransport } from "../transport/loomTransport";

interface RecordedCall {
  method: string;
  url: string;
  authorization: string | null;
  body: string | null;
}

describe("LoomTransport simplified zero-auth daemon REST contract", () => {
  it("routes all daemon REST endpoints directly without Authorization headers", async () => {
    const calls: RecordedCall[] = [];
    const mockFetch: typeof fetch = async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const headers = new Headers(init?.headers);
      calls.push({
        method: init?.method ?? "GET",
        url,
        authorization: headers.get("Authorization"),
        body: typeof init?.body === "string" ? init.body : null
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

    await transport.getHealth();
    await transport.getOverview();
    await transport.syncNow();
    await transport.getPeers();
    await transport.addPeer("http://198.51.100.22:18790", "alice-win");
    await transport.removePeer("peer-1");
    await transport.getPeerPolicy("peer-1");
    await transport.updatePeerPolicy("peer-1", {
      direction: "receive_only",
      inbound: {
        enabled: true,
        mode: "selected",
        includeAdapters: [],
        includeWorkspaces: ["demo-cli::demo-app"],
        includeStandaloneAdapters: [],
        includeSessions: []
      },
      outbound: {
        enabled: false,
        mode: "all",
        includeAdapters: [],
        includeWorkspaces: [],
        includeStandaloneAdapters: [],
        includeSessions: []
      },
      relayEnabled: false
    });
    await transport.getPeerCatalogSummary("peer-1");
    await transport.getLocalCatalogSummary();
    await transport.discoverLanPeers();
    await transport.getPeerAdapterTemplates();
    await transport.getSessions({ deviceId: "dev_alice_mac", query: "demo" });
    await transport.getSessionHandoff("sess_demo_01");
    await transport.refineSession("sess_demo_01", {
      destinationAlias: "local-ollama",
      approvedOutboundPreview: true,
      previewText: "preview"
    });
    await transport.getAdapters();
    await transport.discoverLocalApps();
    await transport.previewAppScope("/Users/alice/.demo-agent");
    await transport.saveAdapter("version: 1", "/Users/alice/.demo-agent", "Demo Agent", {
      mode: "selected",
      includeWorkspaces: ["demo-app"],
      includeSessions: [],
      includeStandalone: false
    });
    await transport.updateAdapterScope("demo-cli", {
      mode: "all",
      includeWorkspaces: [],
      includeSessions: [],
      includeStandalone: true
    });
    await transport.inspectAdapterDir("/Users/alice/.demo-agent");
    await transport.validateAdapter("version: 1", null);
    await transport.dryRunAdapter("version: 1", null);
    await transport.deleteAdapter("demo-cli");
    await transport.getWorkspaces();
    await transport.updateWorkspaceMapping(
      "demo-app",
      "dev_alice_mac",
      "/Users/alice/projects/demo-app"
    );
    await transport.updateWorkspaceSyncMode("demo-app", "diff_aware");
    await transport.getWorkspaceEnvDiff("demo-app");
    await transport.prepareWorkspaceEnv("demo-app", "env_uv");
    await transport.getWorkspaceMultiDeviceContext("demo-app");
    await transport.consolidateWorkspace("demo-app", {
      strategy: "baseline_device",
      baselineDeviceId: "dev_alice_mac",
      format: "native_jsonl",
      overwriteMode: "overwrite"
    });
    await transport.getConflicts();
    await transport.resolveConflict("conf_1", "keep_both");
    await transport.restoreSnapshot("snap_1");
    await transport.updateRollbackRetention(12);
    await transport.executeCleanup(["clean_1"], true);
    await transport.getNetwork();
    await transport.diagnoseNetwork("http://198.51.100.22:18790");
    await transport.materializeSession("sess_demo_01", {
      targetDir: "/Users/alice/projects/demo-app/.agentloom/handoffs",
      filename: "handoff.jsonl",
      rewriteFromPrefix: "/Users/alice/projects/demo-app",
      rewriteToPrefix: "E:\\projects\\demo-app"
    });
    await transport.getRoutes();
    await transport.createRoute({
      name: "demo-route",
      source: {
        deviceId: "dev_alice_mac",
        adapterId: "demo-cli",
        scopeMode: "all",
        includeWorkspaces: [],
        includeStandalone: true,
        includeSessions: []
      },
      target: {
        deviceId: "dev_bob_win",
        targetKind: "adapter",
        targetAdapterId: "demo-ide",
        workspaceMode: "new_dir",
        targetWorkspaceId: null,
        targetWorkspacePath: "E:\\projects",
        newWorkspaceName: "handoff-demo"
      },
      direction: "one_way",
      writeMode: "new_copy",
      overwriteStrategy: "baseline_device",
      baselineDeviceId: null,
      aiConsolidateMode: "discuss_first",
      missingWorkspaceAction: "wait_mapping"
    });
    await transport.updateRoute("route_01", {
      name: "demo-route",
      source: {
        deviceId: "dev_alice_mac",
        adapterId: "demo-cli",
        scopeMode: "all",
        includeWorkspaces: [],
        includeStandalone: true,
        includeSessions: []
      },
      target: {
        deviceId: "dev_bob_win",
        targetKind: "library",
        targetAdapterId: null,
        workspaceMode: "auto_match",
        targetWorkspaceId: null,
        targetWorkspacePath: null,
        newWorkspaceName: null
      },
      direction: "paused",
      writeMode: "library_only",
      overwriteStrategy: "baseline_device",
      baselineDeviceId: null,
      aiConsolidateMode: "discuss_first",
      missingWorkspaceAction: "wait_mapping"
    });
    await transport.deleteRoute("route_01");
    await transport.getSettings();
    await transport.updateSettings({});

    expect(calls).toHaveLength(45);
    expect(calls.find((c) => c.url.endsWith("/api/v1/routes") && c.method === "GET")).toBeTruthy();
    expect(calls.find((c) => c.url.endsWith("/api/v1/routes") && c.method === "POST")).toBeTruthy();
    expect(
      calls.find((c) => c.url.endsWith("/api/v1/routes/route_01") && c.method === "PUT")
    ).toBeTruthy();
    expect(
      calls.find((c) => c.url.endsWith("/api/v1/routes/route_01") && c.method === "DELETE")
    ).toBeTruthy();
    expect(calls.every((c) => c.authorization === null)).toBe(true);
    expect(calls.find((c) => c.url.endsWith("/api/v1/sync/now"))?.method).toBe("POST");
    expect(calls.find((c) => c.url.endsWith("/api/v1/peers") && c.method === "GET")).toBeTruthy();
    expect(calls.find((c) => c.url.endsWith("/api/v1/peers") && c.method === "POST")).toBeTruthy();
    expect(calls.find((c) => c.url.endsWith("/api/v1/peers/peer-1"))?.method).toBe("DELETE");
    expect(calls.find((c) => c.url.endsWith("/api/v1/peers/discover"))?.method).toBe("POST");
    expect(calls.find((c) => c.url.endsWith("/api/v1/adapters/save"))?.method).toBe("POST");
    expect(calls.find((c) => c.url.endsWith("/api/v1/workspaces/demo-app/sync-mode"))?.method).toBe(
      "PUT"
    );
    expect(calls.find((c) => c.url.endsWith("/api/v1/workspaces/demo-app/env-diff"))?.method).toBe(
      "GET"
    );
    const diagCall = calls.find((c) => c.url.endsWith("/api/v1/network/diagnose"));
    expect(diagCall?.method).toBe("POST");
    expect(diagCall?.body).toBe(JSON.stringify({ target: "http://198.51.100.22:18790" }));
    expect(DAEMON_API_PATHS.eventsWs).toBe("/api/v1/events/ws");
    expect(DAEMON_API_PATHS.routes).toBe("/api/v1/routes");
    expect("policies" in DAEMON_API_PATHS).toBe(false);
  });

  it("marks disconnected instead of silently injecting fake demo data when daemon health check fails", async () => {
    const failingFetch: typeof fetch = async () => {
      throw new Error("ECONNREFUSED");
    };
    const transport = new LoomTransport({
      baseUrl: "http://127.0.0.1:18790",
      fetchFn: failingFetch
    });

    await expect(transport.probeDaemon()).rejects.toThrow("ECONNREFUSED");
    expect(transport.getConnectionMode()).toBe("disconnected");
    expect(transport.isDisconnected()).toBe(true);
    expect(transport.isDemoMode()).toBe(false);
  });

  it("uses demo-offline only when explicitly requested via forceDemo", async () => {
    const transport = new LoomTransport({ forceDemo: true });
    const health = await transport.probeDaemon();
    expect(transport.getConnectionMode()).toBe("demo-offline");
    expect(transport.isDemoMode()).toBe(true);
    expect(health.daemonVersion).toContain("demo");
  });

  it("propagates daemon HTTP 4xx and peer timeout errors without falling back to demo-offline", async () => {
    const errorFetch: typeof fetch = async (input) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/v1/peers")) {
        throw new Error("request timed out");
      }
      return new Response(JSON.stringify({ error: "cannot add this local device as its own peer" }), {
        status: 400,
        headers: { "Content-Type": "application/json" }
      });
    };
    const transport = new LoomTransport({
      baseUrl: "http://127.0.0.1:18790",
      fetchFn: errorFetch
    });

    await expect(transport.addPeer("http://192.0.2.10:18790")).rejects.toThrow(
      "request timed out"
    );
    expect(transport.getConnectionMode()).toBe("daemon-http");
    expect(transport.isDemoMode()).toBe(false);
  });

  it("appends ?refresh=true to /api/v1/routes only when refresh is requested", async () => {
    const requestedUrls: string[] = [];
    const mockFetch: typeof fetch = async (input) => {
      requestedUrls.push(typeof input === "string" ? input : input.toString());
      return new Response(JSON.stringify({ routes: [], catalogs: [] }), {
        status: 200,
        headers: { "Content-Type": "application/json" }
      });
    };

    const transport = new LoomTransport({
      baseUrl: "http://127.0.0.1:18790",
      fetchFn: mockFetch
    });

    await transport.getRoutes();
    await transport.getRoutes(false);
    await transport.getRoutes(true);

    expect(requestedUrls).toEqual([
      "http://127.0.0.1:18790/api/v1/routes",
      "http://127.0.0.1:18790/api/v1/routes",
      "http://127.0.0.1:18790/api/v1/routes?refresh=true"
    ]);

    const demoTransport = new LoomTransport({ forceDemo: true });
    const demoRoutes = await demoTransport.getRoutes(true);
    expect(Array.isArray(demoRoutes.catalogs)).toBe(true);
  });
});
