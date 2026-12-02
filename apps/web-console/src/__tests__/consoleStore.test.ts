import { beforeEach, describe, expect, it } from "vitest";
import { useConsoleStore } from "../store/consoleStore";

describe("consoleStore 4-tab navigation state", () => {
  beforeEach(() => {
    useConsoleStore.setState({
      activeModule: "sessions",
      devicesInitialTab: "peers",
      sourcesInitialTab: "agents",
      settingsInitialTab: "general",
      storageInitialSubTab: "conflicts",
      selectedConflictId: null,
      globalQuery: ""
    });
  });

  it("defaults to sessions and routes cross-module shortcuts accurately", () => {
    expect(useConsoleStore.getState().activeModule).toBe("sessions");

    useConsoleStore.getState().openSourcesTab("projects");
    expect(useConsoleStore.getState().activeModule).toBe("sources");
    expect(useConsoleStore.getState().sourcesInitialTab).toBe("projects");

    useConsoleStore.getState().openDevicesTab("diagnose");
    expect(useConsoleStore.getState().activeModule).toBe("devices");
    expect(useConsoleStore.getState().devicesInitialTab).toBe("diagnose");

    useConsoleStore.getState().openConflictInSettings("conf_fork_01");
    expect(useConsoleStore.getState().activeModule).toBe("settings");
    expect(useConsoleStore.getState().settingsInitialTab).toBe("storage");
    expect(useConsoleStore.getState().storageInitialSubTab).toBe("conflicts");
    expect(useConsoleStore.getState().selectedConflictId).toBe("conf_fork_01");

    useConsoleStore.getState().openSettingsTab("model");
    expect(useConsoleStore.getState().activeModule).toBe("settings");
    expect(useConsoleStore.getState().settingsInitialTab).toBe("model");
  });
});
