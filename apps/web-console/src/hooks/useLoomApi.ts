import { useEffect } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useConsoleStore } from "../store/consoleStore";
import { loomTransport } from "../transport/loomTransport";
import type {
  ApplyAdapterRequest,
  LoomEventFrame,
  RefineSessionRequest,
  SettingsResponse,
  WorkspaceRole
} from "../types/loom";

export const queryKeys = {
  health: ["loom", "health"] as const,
  overview: ["loom", "overview"] as const,
  sessions: (filters: { deviceId?: string; adapterId?: string; query?: string }) =>
    ["loom", "sessions", filters] as const,
  handoff: (sessionId: string) => ["loom", "handoff", sessionId] as const,
  adapters: ["loom", "adapters"] as const,
  workspaces: ["loom", "workspaces"] as const,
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
      }
      if (categories.has("conflict.events")) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.conflicts });
        void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      }
      if (categories.has("adapter.drafts")) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.adapters });
        void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
      }
      if (categories.has("admin.policy")) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.network });
        void queryClient.invalidateQueries({ queryKey: queryKeys.health });
      }
      if (categories.has("system.resources")) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.health });
        void queryClient.invalidateQueries({ queryKey: queryKeys.settings });
      }
    };

    const handleFrame = (frame: LoomEventFrame) => {
      batch.push(frame);
      if (!flushTimer) {
        flushTimer = setTimeout(flush, 150);
      }
    };

    void loomTransport.probeDaemon().then(() => {
      if (!active) {
        return;
      }
      setConnectionState(loomTransport.getConnectionMode(), loomTransport.getModeDetail());
      void queryClient.invalidateQueries({ queryKey: ["loom"] });
      unsubEvents = loomTransport.subscribeEvents(handleFrame);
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

export function useAdaptersQuery() {
  return useQuery({
    queryKey: queryKeys.adapters,
    queryFn: () => loomTransport.getAdapters()
  });
}

export function useInspectAdapterMutation() {
  return useMutation({
    mutationFn: (directoryPath: string) => loomTransport.inspectAdapterDir(directoryPath)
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

export function useApplyAdapterMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (req: ApplyAdapterRequest) => loomTransport.applyAdapter(req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.adapters });
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
    }
  });
}

export function useApproveDraftMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (draftId: string) => loomTransport.approveAdapterDraft(draftId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.adapters });
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
    }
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
    }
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

export function useNetworkAdminQuery() {
  return useQuery({
    queryKey: queryKeys.network,
    queryFn: () => loomTransport.getNetworkAdmin()
  });
}

export function useDiagnoseNetworkMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (targetDeviceId: string) => loomTransport.diagnoseNetwork(targetDeviceId),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.network, data);
    }
  });
}

export function useStartPairingMutation() {
  return useMutation({
    mutationFn: () => loomTransport.startPairing()
  });
}

export function useCompletePairingMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (req: {
      pairingCode: string;
      deviceName: string;
      platform: "macos" | "windows" | "linux" | "android-apk" | "android-termux";
      workspaceId: string;
      role: WorkspaceRole;
    }) => loomTransport.completePairing(req),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.network, data);
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
    }
  });
}

export function useInitAdminVaultMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      passphrase,
      trustLocalDevice
    }: {
      passphrase: string;
      trustLocalDevice: boolean;
    }) => loomTransport.initAdminVault(passphrase, trustLocalDevice),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.network });
      void queryClient.invalidateQueries({ queryKey: queryKeys.health });
    }
  });
}

export function useUnlockAdminVaultMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      passphrase,
      trustLocalDevice
    }: {
      passphrase: string;
      trustLocalDevice: boolean;
    }) => loomTransport.unlockAdminVault(passphrase, trustLocalDevice),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.network, data);
      void queryClient.invalidateQueries({ queryKey: queryKeys.health });
    }
  });
}

export function useLockAdminVaultMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => loomTransport.lockAdminVault(),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.network, data);
      void queryClient.invalidateQueries({ queryKey: queryKeys.health });
    }
  });
}

export function useUpdateDeviceRoleMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      deviceId,
      workspaceId,
      role
    }: {
      deviceId: string;
      workspaceId: string;
      role: WorkspaceRole;
    }) => loomTransport.updateDeviceRole(deviceId, workspaceId, role),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.network, data);
    }
  });
}

export function useRevokeDeviceMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (deviceId: string) => loomTransport.revokeDevice(deviceId),
    onSuccess: (data) => {
      queryClient.setQueryData(queryKeys.network, data);
      void queryClient.invalidateQueries({ queryKey: queryKeys.overview });
    }
  });
}

export function useUpdateDeviceEnvSecretMutation() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      deviceId,
      workspaceId,
      enabled,
      allowedKeys,
      purpose
    }: {
      deviceId: string;
      workspaceId: string;
      enabled: boolean;
      allowedKeys: string[];
      purpose: string;
    }) =>
      loomTransport.updateDeviceEnvSecretAccess(deviceId, workspaceId, enabled, allowedKeys, purpose),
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
