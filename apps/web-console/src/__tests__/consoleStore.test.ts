import { beforeEach, describe, expect, it } from "vitest";
import { useConsoleStore } from "../store/consoleStore";

describe("consoleStore flattened 4-nav state", () => {
  beforeEach(() => {
    useConsoleStore.setState({
      activeModule: "sessions",
      devicesView: "list",
      sourcesInitialTab: "agents",
      settingsInitialTab: "general",
      selectedConflictId: null,
      globalQuery: ""
    });
  });

  it("defaults to sessions and routes flattened cross-module shortcuts accurately", () => {
    expect(useConsoleStore.getState().activeModule).toBe("sessions");

    useConsoleStore.getState().openSourcesTab("projects");
    expect(useConsoleStore.getState().activeModule).toBe("sources");
    expect(useConsoleStore.getState().sourcesInitialTab).toBe("projects");
    expect(useConsoleStore.getState().sourcesOpenWizard).toBe(false);

    useConsoleStore.getState().openAddSessionWizard();
    expect(useConsoleStore.getState().activeModule).toBe("sources");
    expect(useConsoleStore.getState().sourcesInitialTab).toBe("agents");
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
