import { beforeEach, describe, expect, it } from "vitest";
import { useConsoleStore } from "../store/consoleStore";

describe("consoleStore flattened 4-nav state", () => {
  beforeEach(() => {
    useConsoleStore.setState({
      activeModule: "sessions",
      devicesView: "list",
      sourcesSubTab: "apps",
      routeFilterDeviceId: null,
      sourcesOpenWizard: false,
      sourcesExpandProjects: false,
      sourcesScopeAdapterId: null,
      settingsInitialTab: "general",
      selectedConflictId: null,
      globalQuery: ""
    });
  });

  it("defaults to sessions and routes flattened cross-module shortcuts accurately", () => {
    expect(useConsoleStore.getState().activeModule).toBe("sessions");

    useConsoleStore.getState().openSourcesSubTab("apps", { expandProjects: true });
    expect(useConsoleStore.getState().activeModule).toBe("sources");
    expect(useConsoleStore.getState().sourcesSubTab).toBe("apps");
    expect(useConsoleStore.getState().sourcesExpandProjects).toBe(true);
    expect(useConsoleStore.getState().sourcesOpenWizard).toBe(false);
    useConsoleStore.getState().consumeSourcesExpandProjects();
    expect(useConsoleStore.getState().sourcesExpandProjects).toBe(false);

    useConsoleStore.getState().openRoutesForDevice("peer_win_01");
    expect(useConsoleStore.getState().activeModule).toBe("sources");
    expect(useConsoleStore.getState().sourcesSubTab).toBe("routes");
    expect(useConsoleStore.getState().routeFilterDeviceId).toBe("peer_win_01");

    useConsoleStore.getState().openSourcesSubTab("routes");
    expect(useConsoleStore.getState().activeModule).toBe("sources");
    expect(useConsoleStore.getState().sourcesSubTab).toBe("routes");

    useConsoleStore.getState().openAdapterScopeEditor("demo-cli");
    expect(useConsoleStore.getState().activeModule).toBe("sources");
    expect(useConsoleStore.getState().sourcesSubTab).toBe("apps");
    expect(useConsoleStore.getState().sourcesScopeAdapterId).toBe("demo-cli");
    useConsoleStore.getState().consumeSourcesScopeAdapterId();
    expect(useConsoleStore.getState().sourcesScopeAdapterId).toBeNull();

    useConsoleStore.getState().openAddSessionWizard();
    expect(useConsoleStore.getState().activeModule).toBe("sources");
    expect(useConsoleStore.getState().sourcesSubTab).toBe("apps");
    expect(useConsoleStore.getState().sourcesOpenWizard).toBe(true);
    useConsoleStore.getState().consumeSourcesOpenWizard();
    expect(useConsoleStore.getState().sourcesOpenWizard).toBe(false);

    useConsoleStore.getState().openDevicesView("topology");
    expect(useConsoleStore.getState().activeModule).toBe("devices");
    expect(useConsoleStore.getState().devicesView).toBe("topology");

    useConsoleStore.getState().openConflictInSessions("conf_fork_01");
    expect(useConsoleStore.getState().activeModule).toBe("sessions");
    expect(useConsoleStore.getState().selectedConflictId).toBe("conf_fork_01");

    useConsoleStore.getState().openSettingsTab("storage");
    expect(useConsoleStore.getState().activeModule).toBe("settings");
    expect(useConsoleStore.getState().settingsInitialTab).toBe("storage");
  });
});
