import { useEffect } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useConsoleStore } from "../store/consoleStore";
import { loomTransport } from "../transport/loomTransport";
import type {
  AdapterSyncScope,
  ConsolidateWorkspaceRequest,
  LoomEventFrame,
  MaterializeSessionRequest,
  PeerPolicyUpdateRequest,
  RefineSessionRequest,
  SettingsResponse,
  WorkspaceSyncMode
} from "../types/loom";

export const queryKeys = {
  health: ["loom", "health"] as const,
  overview: ["loom", "overview"] as const,
  peers: ["loom", "peers"] as const,
  peerPolicy: (peerId: string) => ["loom", "peer-policy", peerId] as const,
  peerCatalogSummary: (peerId: string) => ["loom", "peer-catalog-summary", peerId] as const,
  localCatalogSummary: ["loom", "local-catalog-summary"] as const,
  peerAdapterTemplates: ["loom", "peerAdapterTemplates"] as const,
  sessions: (filters: { deviceId?: string; adapterId?: string; query?: string }) =>
    ["loom", "sessions", filters] as const,
  handoff: (sessionId: string) => ["loom", "handoff", sessionId] as const,
  adapters: ["loom", "adapters"] as const,
  workspaces: ["loom", "workspaces"] as const,
  workspaceEnvDiff: (workspaceId: string) => ["loom", "workspace-env-diff", workspaceId] as const,
  workspaceMultiDevice: (workspaceId: string) => ["loom", "workspace-multi-device", workspaceId] as const,
  conflicts: ["loom", "conflicts"] as const,
  network: ["loom", "network"] as const,
  settings: ["loom", "settings"] as const
};

export function useDaemonLifecycle() {
  const queryClient = useQueryClient();
  const setConnectionState = useConsoleStore((s) => s.setConnectionState);
  const appendEvents = useConsoleStore((s) => s.appendEvents);

  useEffect(() => {
    let active = true;
    let unsubEvents: (() => void) | null = null;

    const unsubMode = loomTransport.onModeChange((mode, detail) => {
      setConnectionState(mode, detail);
    });

    let batch: LoomEventFrame[] = [];
    let flushTimer: ReturnType<typeof setTimeout> | null = null;

    const flush = () => {
      flushTimer = null;
      if (batch.length === 0) {
        return;
      }
      const next = batch;
      batch = [];
      appendEvents(next);
      const categories = new Set(next.map((f) => f.category));
      if (
        categories.has("sync.progress") ||
        categories.has("apply.queue") ||
        categories.has("catalog.status")
      ) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
        void queryClient.invalidateQueries({ queryKey: ["loom", "sessions"] });
        void queryClient.invalidateQueries({ queryKey: queryKeys.workspaces });
        void queryClient.invalidateQueries({ queryKey: queryKeys.peers });
        void queryClient.invalidateQueries({ queryKey: queryKeys.network });
      }
      if (categories.has("conflict.events")) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.conflicts });
        void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      }
      if (categories.has("adapter.drafts")) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.adapters });
        void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      }
      if (categories.has("system.resources")) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.health });
        void queryClient.invalidateQueries({ queryKey: queryKeys.settings });
        void queryClient.invalidateQueries({ queryKey: queryKeys.network });
      }
    };

    const handleFrame = (frame: LoomEventFrame) => {
      batch.push(frame);
      if (!flushTimer) {
        flushTimer = setTimeout(flush, 150);
      }
    };

    void loomTransport
      .probeDaemon()
      .then(() => {
        if (!active) {
          return;
        }
        setConnectionState(loomTransport.getConnectionMode(), loomTransport.getModeDetail());
        void queryClient.invalidateQueries({ queryKey: ["loom"] });
        unsubEvents = loomTransport.subscribeEvents(handleFrame);
      })
      .catch(() => {
        if (!active) {
          return;
        }
        setConnectionState(loomTransport.getConnectionMode(), loomTransport.getModeDetail());
      });

    return () => {
      active = false;
      unsubMode();
      unsubEvents?.();
      if (flushTimer) {
        clearTimeout(flushTimer);
      }
    };
  }, [appendEvents, queryClient, setConnectionState]);
}

export function useHealthQuery() {
  return useQuery({
    queryKey: queryKeys.health,
    queryFn: () => loomTransport.getHealth(),
    staleTime: 10_000
  });
}

export function useOverviewQuery() {
  return useQuery({
    queryKey: queryKeys.overview,
    queryFn: () => loomTransport.getOverview(),
    staleTime: 5_000
  });
}

export function useSyncNowMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => loomTransport.syncNow(),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      void queryClient.invalidateQueries({ queryKey: ["loom", "sessions"] });
      void queryClient.invalidateQueries({ queryKey: queryKeys.peers });
      void queryClient.invalidateQueries({ queryKey: queryKeys.network });
      void queryClient.invalidateQueries({ queryKey: queryKeys.workspaces });
    }
  });
}

export function usePeersQuery() {
  return useQuery({
    queryKey: queryKeys.peers,
    queryFn: () => loomTransport.getPeers()
  });
}

export function usePeerPolicyQuery(peerId: string | null) {
  return useQuery({
    queryKey: queryKeys.peerPolicy(peerId ?? "none"),
    queryFn: () => loomTransport.getPeerPolicy(peerId!),
    enabled: Boolean(peerId)
  });
}

export function useUpdatePeerPolicyMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({ peerId, req }: { peerId: string; req: PeerPolicyUpdateRequest }) =>
      loomTransport.updatePeerPolicy(peerId, req),
    onSuccess: (_data, vars) => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.peerPolicy(vars.peerId) });
      void queryClient.invalidateQueries({ queryKey: queryKeys.peers });
      void queryClient.invalidateQueries({ queryKey: queryKeys.network });
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      void queryClient.invalidateQueries({ queryKey: ["loom", "sessions"] });
    }
  });
}

export function usePeerCatalogSummaryQuery(peerId: string | null) {
  return useQuery({
    queryKey: queryKeys.peerCatalogSummary(peerId ?? "none"),
    queryFn: () => loomTransport.getPeerCatalogSummary(peerId!),
    enabled: Boolean(peerId)
  });
}

export function useLocalCatalogSummaryQuery(enabled = true) {
  return useQuery({
    queryKey: queryKeys.localCatalogSummary,
    queryFn: () => loomTransport.getLocalCatalogSummary(),
    enabled
  });
}

export function useAddPeerMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({ baseUrl, name }: { baseUrl: string; name?: string }) =>
      loomTransport.addPeer(baseUrl, name),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.peers, data);
      void queryClient.invalidateQueries({ queryKey: queryKeys.network });
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      void queryClient.invalidateQueries({ queryKey: queryKeys.peerAdapterTemplates });
    }
  });
}

export function useRemovePeerMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => loomTransport.removePeer(id),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.peers, data);
      void queryClient.invalidateQueries({ queryKey: queryKeys.network });
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
    }
  });
}

export function useDiscoverLanPeersMutation() {
  return useMutation({
    mutationFn: () => loomTransport.discoverLanPeers()
  });
}

export function usePeerAdapterTemplatesQuery() {
  return useQuery({
    queryKey: queryKeys.peerAdapterTemplates,
    queryFn: () => loomTransport.getPeerAdapterTemplates(),
    refetchInterval: 15000
  });
}

export function useSessionsQuery(filters: {
  deviceId?: string;
  adapterId?: string;
  query?: string;
}) {
  return useQuery({
    queryKey: queryKeys.sessions(filters),
    queryFn: () => loomTransport.getSessions(filters),
    staleTime: 5_000
  });
}

export function useSessionHandoffQuery(sessionId: string | null) {
  return useQuery({
    queryKey: queryKeys.handoff(sessionId ?? ""),
    queryFn: () => loomTransport.getSessionHandoff(sessionId ?? ""),
    enabled: Boolean(sessionId)
  });
}

export function useRefineSessionMutation() {
  return useMutation({
    mutationFn: ({ sessionId, req }: { sessionId: string; req: RefineSessionRequest }) =>
      loomTransport.refineSession(sessionId, req)
  });
}

export function useMaterializeSessionMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      sessionId,
      req
    }: {
      sessionId: string;
      req: MaterializeSessionRequest;
    }) => loomTransport.materializeSession(sessionId, req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.conflicts });
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      void queryClient.invalidateQueries({ queryKey: ["loom", "sessions"] });
      void queryClient.invalidateQueries({ queryKey: ["loom", "workspace-multi-device"] });
    }
  });
}

export function useAdaptersQuery() {
  return useQuery({
    queryKey: queryKeys.adapters,
    queryFn: () => loomTransport.getAdapters()
  });
}

export function useDiscoverLocalAppsMutation() {
  return useMutation({
    mutationFn: () => loomTransport.discoverLocalApps()
  });
}

export function usePreviewAppScopeMutation() {
  return useMutation({
    mutationFn: (directoryPath: string) => loomTransport.previewAppScope(directoryPath)
  });
}

export function useUpdateAdapterScopeMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      adapterId,
      scope
    }: {
      adapterId: string;
      scope: AdapterSyncScope;
    }) => loomTransport.updateAdapterScope(adapterId, scope),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.adapters });
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      void queryClient.invalidateQueries({ queryKey: ["loom", "sessions"] });
    }
  });
}

export function useSaveAdapterMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      configYaml,
      agentDataDir,
      displayName,
      syncScope
    }: {
      configYaml: string;
      agentDataDir?: string;
      displayName?: string;
      syncScope?: AdapterSyncScope;
    }) => loomTransport.saveAdapter(configYaml, agentDataDir, displayName, syncScope),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.adapters });
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      void queryClient.invalidateQueries({ queryKey: ["loom", "sessions"] });
    }
  });
}

export function useValidateAdapterMutation() {
  return useMutation({
    mutationFn: ({
      configYaml,
      baseRevision
    }: {
      configYaml: string;
      baseRevision: string | null;
    }) => loomTransport.validateAdapter(configYaml, baseRevision)
  });
}

export function useDryRunAdapterMutation() {
  return useMutation({
    mutationFn: ({
      configYaml,
      baseRevision
    }: {
      configYaml: string;
      baseRevision: string | null;
    }) => loomTransport.dryRunAdapter(configYaml, baseRevision)
  });
}

export function useDeleteAdapterMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (adapterId: string) => loomTransport.deleteAdapter(adapterId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.adapters });
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
    }
  });
}

export function useWorkspacesQuery() {
  return useQuery({
    queryKey: queryKeys.workspaces,
    queryFn: () => loomTransport.getWorkspaces()
  });
}

export function useUpdateWorkspaceMappingMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      workspaceId,
      deviceId,
      physicalRoot
    }: {
      workspaceId: string;
      deviceId: string;
      physicalRoot: string;
    }) => loomTransport.updateWorkspaceMapping(workspaceId, deviceId, physicalRoot),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.workspaces, data);
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      void queryClient.invalidateQueries({ queryKey: ["loom", "sessions"] });
      void queryClient.invalidateQueries({ queryKey: queryKeys.conflicts });
      void queryClient.invalidateQueries({ queryKey: ["loom", "workspace-multi-device"] });
    }
  });
}

export function useUpdateWorkspaceSyncModeMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      workspaceId,
      syncMode
    }: {
      workspaceId: string;
      syncMode: WorkspaceSyncMode;
    }) => loomTransport.updateWorkspaceSyncMode(workspaceId, syncMode),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.workspaces });
    }
  });
}

export function useWorkspaceEnvDiffMutation() {
  return useMutation({
    mutationFn: (workspaceId: string) => loomTransport.getWorkspaceEnvDiff(workspaceId)
  });
}

export function usePrepareWorkspaceEnvMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({ workspaceId, envId }: { workspaceId: string; envId: string }) =>
      loomTransport.prepareWorkspaceEnv(workspaceId, envId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.workspaces });
    }
  });
}

export function useWorkspaceMultiDeviceQuery(workspaceId: string | null) {
  return useQuery({
    queryKey: queryKeys.workspaceMultiDevice(workspaceId ?? "none"),
    queryFn: () => loomTransport.getWorkspaceMultiDeviceContext(workspaceId!),
    enabled: Boolean(workspaceId)
  });
}

export function useConsolidateWorkspaceMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      workspaceId,
      req
    }: {
      workspaceId: string;
      req: ConsolidateWorkspaceRequest;
    }) => loomTransport.consolidateWorkspace(workspaceId, req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      void queryClient.invalidateQueries({ queryKey: ["loom", "sessions"] });
      void queryClient.invalidateQueries({ queryKey: queryKeys.conflicts });
      void queryClient.invalidateQueries({ queryKey: queryKeys.workspaces });
      void queryClient.invalidateQueries({ queryKey: ["loom", "workspace-multi-device"] });
    }
  });
}

export function useConflictsQuery() {
  return useQuery({
    queryKey: queryKeys.conflicts,
    queryFn: () => loomTransport.getConflicts()
  });
}

export function useResolveConflictMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      conflictId,
      strategy
    }: {
      conflictId: string;
      strategy: "keep_both" | "select_baseline_a" | "select_baseline_b" | "generate_fused_uhl";
    }) => loomTransport.resolveConflict(conflictId, strategy),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.conflicts, data);
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      void queryClient.invalidateQueries({ queryKey: ["loom", "sessions"] });
    }
  });
}

export function useRestoreSnapshotMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (snapshotId: string) => loomTransport.restoreSnapshot(snapshotId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.conflicts });
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
    }
  });
}

export function useUpdateRollbackRetentionMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (keepLatestSnapshots: number) =>
      loomTransport.updateRollbackRetention(keepLatestSnapshots),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.conflicts, data);
      void queryClient.invalidateQueries({ queryKey: queryKeys.settings });
    }
  });
}

export function useExecuteCleanupMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      candidateIds,
      archiveToUhl
    }: {
      candidateIds: string[];
      archiveToUhl: boolean;
    }) => loomTransport.executeCleanup(candidateIds, archiveToUhl),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.conflicts });
    }
  });
}

export function useNetworkQuery() {
  return useQuery({
    queryKey: queryKeys.network,
    queryFn: () => loomTransport.getNetwork()
  });
}

export function useDiagnoseNetworkMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (target: string) => loomTransport.diagnoseNetwork(target),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.network, data);
    }
  });
}

export function useSettingsQuery() {
  return useQuery({
    queryKey: queryKeys.settings,
    queryFn: () => loomTransport.getSettings()
  });
}

export function useUpdateSettingsMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (patch: Partial<SettingsResponse>) => loomTransport.updateSettings(patch),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.settings, data);
    }
  });
}
