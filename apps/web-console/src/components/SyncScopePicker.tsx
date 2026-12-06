import {
  ChevronDown,
  ChevronRight,
  Cpu,
  Folder,
  MessageSquare,
  Search
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { formatRelativeIso } from "../lib/format";
import { useI18n } from "../lib/i18n";
import type { CatalogSummaryApp, DirectedFlowRule } from "../types/loom";
import { InfoTooltip } from "./StatusPrimitives";

interface TriCheckboxProps {
  checked: boolean;
  indeterminate?: boolean;
  ariaLabel: string;
  onChange: () => void;
}

function TriCheckbox({ checked, indeterminate = false, ariaLabel, onChange }: TriCheckboxProps) {
  const ref = useRef<HTMLInputElement | null>(null);
  useEffect(() => {
    if (ref.current) {
      ref.current.indeterminate = indeterminate;
    }
  }, [indeterminate]);
  return (
    <input
      ref={ref}
      type="checkbox"
      aria-label={ariaLabel}
      checked={checked}
      onChange={onChange}
      className="h-4 w-4 shrink-0 cursor-pointer accent-[var(--loom-accent)]"
    />
  );
}

export interface SyncScopePickerProps {
  apps: CatalogSummaryApp[];
  rule: DirectedFlowRule;
  onChange: (next: DirectedFlowRule) => void;
  hideAppHeaderWhenSingle?: boolean;
  emptyMessage: string;
  maxHeightClass?: string;
}

function makeWsKey(adapterId: string, workspaceId: string): string {
  return `${adapterId}::${workspaceId}`;
}

function makeSessionKey(adapterId: string, sessionRef: string): string {
  return `${adapterId}::${sessionRef}`;
}

function normalizeRule(rule: DirectedFlowRule): DirectedFlowRule {
  return {
    enabled: rule.enabled,
    mode: rule.mode === "selected" ? "selected" : "all",
    includeAdapters: Array.from(new Set(rule.includeAdapters)).sort(),
    includeWorkspaces: Array.from(new Set(rule.includeWorkspaces)).sort(),
    includeStandaloneAdapters: Array.from(new Set(rule.includeStandaloneAdapters)).sort(),
    includeSessions: Array.from(new Set(rule.includeSessions)).sort()
  };
}

function expandAllToSelected(apps: CatalogSummaryApp[]): DirectedFlowRule {
  return {
    enabled: true,
    mode: "selected",
    includeAdapters: apps.map((a) => a.adapterId),
    includeWorkspaces: [],
    includeStandaloneAdapters: [],
    includeSessions: []
  };
}

function expandAppToChildren(rule: DirectedFlowRule, app: CatalogSummaryApp): DirectedFlowRule {
  if (!rule.includeAdapters.includes(app.adapterId)) {
    return rule;
  }
  const nextAdapters = rule.includeAdapters.filter((id) => id !== app.adapterId);
  const nextWorkspaces = new Set(rule.includeWorkspaces);
  for (const ws of app.workspaces) {
    nextWorkspaces.add(makeWsKey(app.adapterId, ws.workspaceId));
  }
  const nextStandalone = new Set(rule.includeStandaloneAdapters);
  if (app.standaloneSessions.length > 0) {
    nextStandalone.add(app.adapterId);
  }
  return normalizeRule({
    ...rule,
    includeAdapters: nextAdapters,
    includeWorkspaces: Array.from(nextWorkspaces),
    includeStandaloneAdapters: Array.from(nextStandalone)
  });
}

function promoteIfComplete(rule: DirectedFlowRule, apps: CatalogSummaryApp[]): DirectedFlowRule {
  let next = normalizeRule(rule);
  for (const app of apps) {
    if (next.includeAdapters.includes(app.adapterId)) {
      continue;
    }
    const nextWs = new Set(next.includeWorkspaces);
    const nextSess = new Set(next.includeSessions);
    const nextStandalone = new Set(next.includeStandaloneAdapters);

    for (const ws of app.workspaces) {
      const wsKey = makeWsKey(app.adapterId, ws.workspaceId);
      if (!nextWs.has(wsKey) && ws.sessions.length > 0) {
        const allIn = ws.sessions.every((s) =>
          nextSess.has(makeSessionKey(app.adapterId, s.sessionRef))
        );
        if (allIn) {
          nextWs.add(wsKey);
          for (const s of ws.sessions) {
            nextSess.delete(makeSessionKey(app.adapterId, s.sessionRef));
          }
        }
      }
    }

    if (app.standaloneSessions.length > 0 && !nextStandalone.has(app.adapterId)) {
      const allSolo = app.standaloneSessions.every((s) =>
        nextSess.has(makeSessionKey(app.adapterId, s.sessionRef))
      );
      if (allSolo) {
        nextStandalone.add(app.adapterId);
        for (const s of app.standaloneSessions) {
          nextSess.delete(makeSessionKey(app.adapterId, s.sessionRef));
        }
      }
    }

    const allWorkspacesChecked = app.workspaces.every((ws) =>
      nextWs.has(makeWsKey(app.adapterId, ws.workspaceId))
    );
    const standaloneSatisfied =
      app.standaloneSessions.length === 0 || nextStandalone.has(app.adapterId);
    const hasAnyChild = app.workspaces.length > 0 || app.standaloneSessions.length > 0;

    const nextAdapters = new Set(next.includeAdapters);
    if (hasAnyChild && allWorkspacesChecked && standaloneSatisfied) {
      nextAdapters.add(app.adapterId);
      for (const ws of app.workspaces) {
        nextWs.delete(makeWsKey(app.adapterId, ws.workspaceId));
      }
      nextStandalone.delete(app.adapterId);
    }

    next = normalizeRule({
      ...next,
      includeAdapters: Array.from(nextAdapters),
      includeWorkspaces: Array.from(nextWs),
      includeStandaloneAdapters: Array.from(nextStandalone),
      includeSessions: Array.from(nextSess)
    });
  }
  return next;
}

export function SyncScopePicker({
  apps,
  rule,
  onChange,
  hideAppHeaderWhenSingle = false,
  emptyMessage,
  maxHeightClass = "max-h-[360px]"
}: SyncScopePickerProps) {
  const { locale, t } = useI18n();
  const [searchQuery, setSearchQuery] = useState("");
  const [filterMode, setFilterMode] = useState<"all" | "selected">("all");
  const [expandedApps, setExpandedApps] = useState<Record<string, boolean>>({});
  const [expandedGroups, setExpandedGroups] = useState<Record<string, boolean>>({});

  const totalSessions = useMemo(
    () => apps.reduce((sum, app) => sum + app.sessionCount, 0),
    [apps]
  );
  const totalGroups = useMemo(
    () =>
      apps.reduce(
        (sum, app) => sum + app.workspaces.length + (app.standaloneSessions.length > 0 ? 1 : 0),
        0
      ),
    [apps]
  );

  const showSearch = totalSessions > 6 || totalGroups > 4;
  const query = searchQuery.trim().toLowerCase();
  const isSingleHiddenApp = hideAppHeaderWhenSingle && apps.length === 1;

  const isSessionSelected = (
    adapterId: string,
    workspaceId: string,
    sessionRef: string,
    isStandalone: boolean
  ): boolean => {
    if (rule.mode !== "selected") {
      return true;
    }
    if (rule.includeAdapters.includes(adapterId)) {
      return true;
    }
    if (rule.includeSessions.includes(makeSessionKey(adapterId, sessionRef))) {
      return true;
    }
    if (isStandalone) {
      return rule.includeStandaloneAdapters.includes(adapterId);
    }
    return rule.includeWorkspaces.includes(makeWsKey(adapterId, workspaceId));
  };

  const workspaceSelectionState = (
    adapterId: string,
    workspaceId: string,
    sessionRefs: string[]
  ): { checked: boolean; indeterminate: boolean; selectedCount: number } => {
    if (rule.mode !== "selected" || rule.includeAdapters.includes(adapterId)) {
      return { checked: true, indeterminate: false, selectedCount: sessionRefs.length };
    }
    if (rule.includeWorkspaces.includes(makeWsKey(adapterId, workspaceId))) {
      return { checked: true, indeterminate: false, selectedCount: sessionRefs.length };
    }
    const count = sessionRefs.filter((sref) =>
      rule.includeSessions.includes(makeSessionKey(adapterId, sref))
    ).length;
    return {
      checked: count > 0 && count === sessionRefs.length,
      indeterminate: count > 0 && count < sessionRefs.length,
      selectedCount: count
    };
  };

  const standaloneSelectionState = (
    adapterId: string,
    sessionRefs: string[]
  ): { checked: boolean; indeterminate: boolean; selectedCount: number } => {
    if (rule.mode !== "selected" || rule.includeAdapters.includes(adapterId)) {
      return { checked: true, indeterminate: false, selectedCount: sessionRefs.length };
    }
    if (rule.includeStandaloneAdapters.includes(adapterId)) {
      return { checked: true, indeterminate: false, selectedCount: sessionRefs.length };
    }
    const count = sessionRefs.filter((sref) =>
      rule.includeSessions.includes(makeSessionKey(adapterId, sref))
    ).length;
    return {
      checked: count > 0 && count === sessionRefs.length,
      indeterminate: count > 0 && count < sessionRefs.length,
      selectedCount: count
    };
  };

  const appSelectionState = (
    app: CatalogSummaryApp
  ): { checked: boolean; indeterminate: boolean; selectedSessions: number } => {
    if (rule.mode !== "selected" || rule.includeAdapters.includes(app.adapterId)) {
      return { checked: true, indeterminate: false, selectedSessions: app.sessionCount };
    }
    let selected = 0;
    for (const ws of app.workspaces) {
      selected += workspaceSelectionState(
        app.adapterId,
        ws.workspaceId,
        ws.sessions.map((s) => s.sessionRef)
      ).selectedCount;
    }
    selected += standaloneSelectionState(
      app.adapterId,
      app.standaloneSessions.map((s) => s.sessionRef)
    ).selectedCount;
    return {
      checked: app.sessionCount > 0 && selected === app.sessionCount,
      indeterminate: selected > 0 && selected < app.sessionCount,
      selectedSessions: selected
    };
  };

  const selectionCounts = useMemo(() => {
    let selectedApps = 0;
    let selectedWorkspaces = 0;
    let selectedSessions = 0;
    for (const app of apps) {
      let appHasAny = false;
      for (const ws of app.workspaces) {
        const st = workspaceSelectionState(
          app.adapterId,
          ws.workspaceId,
          ws.sessions.map((s) => s.sessionRef)
        );
        if (st.selectedCount > 0) {
          selectedWorkspaces += 1;
          selectedSessions += st.selectedCount;
          appHasAny = true;
        }
      }
      const soloSt = standaloneSelectionState(
        app.adapterId,
        app.standaloneSessions.map((s) => s.sessionRef)
      );
      if (soloSt.selectedCount > 0) {
        selectedSessions += soloSt.selectedCount;
        appHasAny = true;
      }
      if (appHasAny || (rule.mode === "selected" && rule.includeAdapters.includes(app.adapterId))) {
        selectedApps += 1;
      }
    }
    return { selectedApps, selectedWorkspaces, selectedSessions };
  }, [apps, rule]);

  const ensureSelectedBase = (): DirectedFlowRule =>
    rule.mode === "selected" ? normalizeRule(rule) : expandAllToSelected(apps);

  const toggleApp = (app: CatalogSummaryApp) => {
    const base = ensureSelectedBase();
    const st = appSelectionState(app);
    const nextAdapters = new Set(base.includeAdapters);
    const nextWs = new Set(base.includeWorkspaces);
    const nextStandalone = new Set(base.includeStandaloneAdapters);
    const nextSess = new Set(base.includeSessions);

    for (const ws of app.workspaces) {
      nextWs.delete(makeWsKey(app.adapterId, ws.workspaceId));
      for (const s of ws.sessions) {
        nextSess.delete(makeSessionKey(app.adapterId, s.sessionRef));
      }
    }
    nextStandalone.delete(app.adapterId);
    for (const s of app.standaloneSessions) {
      nextSess.delete(makeSessionKey(app.adapterId, s.sessionRef));
    }

    if (st.checked) {
      nextAdapters.delete(app.adapterId);
    } else {
      nextAdapters.add(app.adapterId);
    }

    onChange(
      promoteIfComplete(
        {
          ...base,
          includeAdapters: Array.from(nextAdapters),
          includeWorkspaces: Array.from(nextWs),
          includeStandaloneAdapters: Array.from(nextStandalone),
          includeSessions: Array.from(nextSess)
        },
        apps
      )
    );
  };

  const toggleWorkspace = (app: CatalogSummaryApp, workspaceId: string) => {
    const base = expandAppToChildren(ensureSelectedBase(), app);
    const ws = app.workspaces.find((w) => w.workspaceId === workspaceId);
    if (!ws) {
      return;
    }
    const wsKey = makeWsKey(app.adapterId, workspaceId);
    const st = workspaceSelectionState(
      app.adapterId,
      workspaceId,
      ws.sessions.map((s) => s.sessionRef)
    );
    const nextWs = new Set(base.includeWorkspaces);
    const nextSess = new Set(base.includeSessions);
    for (const s of ws.sessions) {
      nextSess.delete(makeSessionKey(app.adapterId, s.sessionRef));
    }
    if (st.checked) {
      nextWs.delete(wsKey);
    } else {
      nextWs.add(wsKey);
    }
    onChange(
      promoteIfComplete(
        {
          ...base,
          includeWorkspaces: Array.from(nextWs),
          includeSessions: Array.from(nextSess)
        },
        apps
      )
    );
  };

  const toggleStandaloneGroup = (app: CatalogSummaryApp) => {
    const base = expandAppToChildren(ensureSelectedBase(), app);
    const st = standaloneSelectionState(
      app.adapterId,
      app.standaloneSessions.map((s) => s.sessionRef)
    );
    const nextStandalone = new Set(base.includeStandaloneAdapters);
    const nextSess = new Set(base.includeSessions);
    for (const s of app.standaloneSessions) {
      nextSess.delete(makeSessionKey(app.adapterId, s.sessionRef));
    }
    if (st.checked) {
      nextStandalone.delete(app.adapterId);
    } else {
      nextStandalone.add(app.adapterId);
    }
    onChange(
      promoteIfComplete(
        {
          ...base,
          includeStandaloneAdapters: Array.from(nextStandalone),
          includeSessions: Array.from(nextSess)
        },
        apps
      )
    );
  };

  const toggleSession = (
    app: CatalogSummaryApp,
    workspaceId: string,
    sessionRef: string,
    isStandalone: boolean
  ) => {
    let base = expandAppToChildren(ensureSelectedBase(), app);
    const nextWs = new Set(base.includeWorkspaces);
    const nextStandalone = new Set(base.includeStandaloneAdapters);
    const nextSess = new Set(base.includeSessions);
    const sessKey = makeSessionKey(app.adapterId, sessionRef);

    if (isStandalone) {
      if (nextStandalone.has(app.adapterId)) {
        nextStandalone.delete(app.adapterId);
        for (const s of app.standaloneSessions) {
          if (s.sessionRef !== sessionRef) {
            nextSess.add(makeSessionKey(app.adapterId, s.sessionRef));
          }
        }
      } else if (nextSess.has(sessKey)) {
        nextSess.delete(sessKey);
      } else {
        nextSess.add(sessKey);
      }
    } else {
      const ws = app.workspaces.find((w) => w.workspaceId === workspaceId);
      const wsKey = makeWsKey(app.adapterId, workspaceId);
      if (nextWs.has(wsKey) && ws) {
        nextWs.delete(wsKey);
        for (const s of ws.sessions) {
          if (s.sessionRef !== sessionRef) {
            nextSess.add(makeSessionKey(app.adapterId, s.sessionRef));
          }
        }
      } else if (nextSess.has(sessKey)) {
        nextSess.delete(sessKey);
      } else {
        nextSess.add(sessKey);
      }
    }

    base = {
      ...base,
      includeWorkspaces: Array.from(nextWs),
      includeStandaloneAdapters: Array.from(nextStandalone),
      includeSessions: Array.from(nextSess)
    };
    onChange(promoteIfComplete(base, apps));
  };

  const handleSelectAll = () => {
    onChange({
      enabled: rule.enabled,
      mode: "all",
      includeAdapters: [],
      includeWorkspaces: [],
      includeStandaloneAdapters: [],
      includeSessions: []
    });
  };

  const handleClearAll = () => {
    onChange({
      enabled: rule.enabled,
      mode: "selected",
      includeAdapters: [],
      includeWorkspaces: [],
      includeStandaloneAdapters: [],
      includeSessions: []
    });
  };

  const filteredApps = useMemo(() => {
    return apps
      .map((app) => {
        const appMatchesQuery =
          !query ||
          app.displayName.toLowerCase().includes(query) ||
          app.adapterId.toLowerCase().includes(query);

        const workspaces = app.workspaces
          .map((ws) => {
            const wsMatchesQuery =
              appMatchesQuery ||
              ws.workspaceName.toLowerCase().includes(query) ||
              ws.workspaceId.toLowerCase().includes(query);
            const sessions = ws.sessions.filter((s) => {
              const matchesQ = wsMatchesQuery || s.title.toLowerCase().includes(query);
              const matchesSel =
                filterMode === "all" ||
                isSessionSelected(app.adapterId, ws.workspaceId, s.sessionRef, false);
              return matchesQ && matchesSel;
            });
            return { ...ws, sessions, sessionCount: sessions.length };
          })
          .filter((ws) => ws.sessions.length > 0);

        const standaloneMatchesQuery =
          appMatchesQuery || t("sessions.standaloneGroup").toLowerCase().includes(query);
        const standaloneSessions = app.standaloneSessions.filter((s) => {
          const matchesQ = standaloneMatchesQuery || s.title.toLowerCase().includes(query);
          const matchesSel =
            filterMode === "all" ||
            isSessionSelected(app.adapterId, s.workspaceId, s.sessionRef, true);
          return matchesQ && matchesSel;
        });

        return {
          ...app,
          workspaces,
          standaloneSessions,
          sessionCount:
            workspaces.reduce((sum, w) => sum + w.sessions.length, 0) + standaloneSessions.length
        };
      })
      .filter((app) => app.sessionCount > 0);
  }, [apps, filterMode, query, rule, t]);

  const isAppExpanded = (adapterId: string): boolean => {
    if (query.length > 0 || isSingleHiddenApp) {
      return true;
    }
    return expandedApps[adapterId] ?? true;
  };

  const isGroupExpanded = (groupKey: string): boolean => {
    if (query.length > 0) {
      return true;
    }
    if (groupKey in expandedGroups) {
      return expandedGroups[groupKey];
    }
    return totalSessions <= 5;
  };

  if (apps.length === 0 || totalSessions === 0) {
    return (
      <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/50 px-4 py-4 text-[13px] leading-relaxed text-[var(--loom-text-secondary)]">
        {emptyMessage}
      </div>
    );
  }

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/60 px-3 py-2 text-xs">
        <div className="flex min-w-0 items-center gap-1.5 text-[var(--loom-text-secondary)]">
          <span className="truncate font-medium text-[var(--loom-text)]">
            {rule.mode === "all"
              ? t("picker.summaryAll", { apps: apps.length, sessions: totalSessions })
              : t("picker.summarySelected", {
                  apps: selectionCounts.selectedApps,
                  workspaces: selectionCounts.selectedWorkspaces,
                  sessions: selectionCounts.selectedSessions
                })}
          </span>
          <InfoTooltip text={t("policy.scopeFutureTip")} />
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {rule.mode === "selected" && (
            <div className="inline-flex rounded-md border border-[var(--loom-border)] bg-[var(--loom-surface)] p-0.5">
              <button
                type="button"
                onClick={() => setFilterMode("all")}
                className={`cursor-pointer rounded px-2 py-0.5 text-[11px] font-medium transition-colors ${
                  filterMode === "all"
                    ? "bg-[var(--loom-selection)] text-[var(--loom-text)]"
                    : "text-[var(--loom-text-muted)] hover:text-[var(--loom-text)]"
                }`}
              >
                {t("picker.filterAll")}
              </button>
              <button
                type="button"
                onClick={() => setFilterMode("selected")}
                className={`cursor-pointer rounded px-2 py-0.5 text-[11px] font-medium transition-colors ${
                  filterMode === "selected"
                    ? "bg-[var(--loom-selection)] text-[var(--loom-text)]"
                    : "text-[var(--loom-text-muted)] hover:text-[var(--loom-text)]"
                }`}
              >
                {t("picker.filterSelected")}
              </button>
            </div>
          )}

          <button
            type="button"
            onClick={handleSelectAll}
            className="cursor-pointer rounded px-1.5 py-0.5 text-[11px] font-medium text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface)] hover:text-[var(--loom-text)]"
          >
            {t("picker.selectAll")}
          </button>
          <button
            type="button"
            onClick={handleClearAll}
            className="cursor-pointer rounded px-1.5 py-0.5 text-[11px] font-medium text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface)] hover:text-[var(--loom-text)]"
          >
            {t("picker.clearAll")}
          </button>
        </div>
      </div>

      {showSearch && (
        <div className="relative">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--loom-text-muted)]" />
          <input
            type="search"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder={t("picker.searchPlaceholder")}
            className="h-8 w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] pr-3 pl-8 text-xs text-[var(--loom-text)] placeholder:text-[var(--loom-text-muted)] focus:border-[var(--loom-accent)] focus:outline-none"
          />
        </div>
      )}

      {filteredApps.length === 0 ? (
        <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)] px-4 py-6 text-center text-xs text-[var(--loom-text-muted)]">
          {t("picker.noSearchMatch")}
        </div>
      ) : (
        <div className={`loom-scrollbar space-y-2.5 overflow-y-auto pr-0.5 ${maxHeightClass}`}>
          {filteredApps.map((app) => {
            const fullApp = apps.find((a) => a.adapterId === app.adapterId) ?? app;
            const appState = appSelectionState(fullApp);
            const appOpen = isAppExpanded(app.adapterId);
            return (
              <div
                key={app.adapterId}
                className="overflow-hidden rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface)]"
              >
                {!isSingleHiddenApp && (
                  <div className="flex min-h-[44px] items-center justify-between gap-2 bg-[var(--loom-surface-subtle)]/55 px-3.5 py-2">
                    <div className="flex min-w-0 flex-1 items-center gap-2.5">
                      <TriCheckbox
                        checked={appState.checked}
                        indeterminate={appState.indeterminate}
                        ariaLabel={app.displayName}
                        onChange={() => toggleApp(fullApp)}
                      />
                      <button
                        type="button"
                        onClick={() =>
                          setExpandedApps((prev) => ({
                            ...prev,
                            [app.adapterId]: !appOpen
                          }))
                        }
                        className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 text-left"
                      >
                        {appOpen ? (
                          <ChevronDown className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                        ) : (
                          <ChevronRight className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                        )}
                        <Cpu className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                        <span className="truncate text-[13px] font-semibold text-[var(--loom-text)]">
                          {app.displayName}
                        </span>
                      </button>
                    </div>
                    <span className="shrink-0 rounded-md bg-[var(--loom-surface)] px-2 py-0.5 text-[11px] text-[var(--loom-text-muted)]">
                      {t("picker.appSelectedRatio", {
                        selected: appState.selectedSessions,
                        total: fullApp.sessionCount
                      })}
                    </span>
                  </div>
                )}

                {appOpen && (
                  <div className="divide-y divide-[var(--loom-border)]">
                    {app.workspaces.map((ws) => {
                      const fullWs =
                        fullApp.workspaces.find((w) => w.workspaceId === ws.workspaceId) ?? ws;
                      const wsState = workspaceSelectionState(
                        app.adapterId,
                        ws.workspaceId,
                        fullWs.sessions.map((s) => s.sessionRef)
                      );
                      const groupKey = makeWsKey(app.adapterId, ws.workspaceId);
                      const open = isGroupExpanded(groupKey);
                      return (
                        <div key={groupKey}>
                          <div className="flex min-h-[44px] items-center justify-between gap-2 px-3.5 py-2 hover:bg-[var(--loom-surface-subtle)]/40">
                            <div className="flex min-w-0 flex-1 items-center gap-2.5">
                              <TriCheckbox
                                checked={wsState.checked}
                                indeterminate={wsState.indeterminate}
                                ariaLabel={ws.workspaceName}
                                onChange={() => toggleWorkspace(fullApp, ws.workspaceId)}
                              />
                              <button
                                type="button"
                                onClick={() =>
                                  setExpandedGroups((prev) => ({ ...prev, [groupKey]: !open }))
                                }
                                className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 text-left"
                              >
                                <Folder className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                <span className="truncate text-[13px] font-medium text-[var(--loom-text)]">
                                  {ws.workspaceName}
                                </span>
                              </button>
                            </div>
                            <button
                              type="button"
                              onClick={() =>
                                setExpandedGroups((prev) => ({ ...prev, [groupKey]: !open }))
                              }
                              className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-md px-2 py-1 text-xs text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)]"
                            >
                              <span>
                                {t("picker.workspaceSessionsCount", { count: ws.sessions.length })}
                              </span>
                              {open ? (
                                <ChevronDown className="h-3.5 w-3.5" />
                              ) : (
                                <ChevronRight className="h-3.5 w-3.5" />
                              )}
                            </button>
                          </div>

                          {open && (
                            <div className="ml-6 border-l border-[var(--loom-border)] py-1 pr-3 pl-3">
                              {ws.sessions.map((sess) => {
                                const checked = isSessionSelected(
                                  app.adapterId,
                                  ws.workspaceId,
                                  sess.sessionRef,
                                  false
                                );
                                return (
                                  <label
                                    key={sess.sessionRef}
                                    className="flex min-h-[40px] cursor-pointer items-center justify-between gap-2 rounded-lg px-2 py-1.5 hover:bg-[var(--loom-surface-subtle)]/60"
                                  >
                                    <span className="flex min-w-0 flex-1 items-center gap-2.5">
                                      <input
                                        type="checkbox"
                                        checked={checked}
                                        onChange={() =>
                                          toggleSession(
                                            fullApp,
                                            ws.workspaceId,
                                            sess.sessionRef,
                                            false
                                          )
                                        }
                                        className="h-3.5 w-3.5 shrink-0 cursor-pointer accent-[var(--loom-accent)]"
                                      />
                                      <span className="truncate text-xs text-[var(--loom-text-secondary)]">
                                        {sess.title}
                                      </span>
                                    </span>
                                    <span className="shrink-0 text-[11px] text-[var(--loom-text-muted)]">
                                      {formatRelativeIso(sess.updatedAt, locale)}
                                    </span>
                                  </label>
                                );
                              })}
                            </div>
                          )}
                        </div>
                      );
                    })}

                    {app.standaloneSessions.length > 0 && (() => {
                      const soloState = standaloneSelectionState(
                        app.adapterId,
                        fullApp.standaloneSessions.map((s) => s.sessionRef)
                      );
                      const groupKey = `${app.adapterId}::__standalone__`;
                      const open = isGroupExpanded(groupKey);
                      return (
                        <div>
                          <div className="flex min-h-[44px] items-center justify-between gap-2 px-3.5 py-2 hover:bg-[var(--loom-surface-subtle)]/40">
                            <div className="flex min-w-0 flex-1 items-center gap-2.5">
                              <TriCheckbox
                                checked={soloState.checked}
                                indeterminate={soloState.indeterminate}
                                ariaLabel={t("sessions.standaloneGroup")}
                                onChange={() => toggleStandaloneGroup(fullApp)}
                              />
                              <button
                                type="button"
                                onClick={() =>
                                  setExpandedGroups((prev) => ({ ...prev, [groupKey]: !open }))
                                }
                                className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 text-left"
                              >
                                <MessageSquare className="h-3.5 w-3.5 shrink-0 text-[var(--loom-text-muted)]" />
                                <span className="truncate text-[13px] font-medium text-[var(--loom-text)]">
                                  {t("sessions.standaloneGroup")}
                                </span>
                              </button>
                            </div>
                            <button
                              type="button"
                              onClick={() =>
                                setExpandedGroups((prev) => ({ ...prev, [groupKey]: !open }))
                              }
                              className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-md px-2 py-1 text-xs text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)]"
                            >
                              <span>
                                {t("picker.workspaceSessionsCount", {
                                  count: app.standaloneSessions.length
                                })}
                              </span>
                              {open ? (
                                <ChevronDown className="h-3.5 w-3.5" />
                              ) : (
                                <ChevronRight className="h-3.5 w-3.5" />
                              )}
                            </button>
                          </div>

                          {open && (
                            <div className="ml-6 border-l border-[var(--loom-border)] py-1 pr-3 pl-3">
                              {app.standaloneSessions.map((sess) => {
                                const checked = isSessionSelected(
                                  app.adapterId,
                                  sess.workspaceId,
                                  sess.sessionRef,
                                  true
                                );
                                return (
                                  <label
                                    key={sess.sessionRef}
                                    className="flex min-h-[40px] cursor-pointer items-center justify-between gap-2 rounded-lg px-2 py-1.5 hover:bg-[var(--loom-surface-subtle)]/60"
                                  >
                                    <span className="flex min-w-0 flex-1 items-center gap-2.5">
                                      <input
                                        type="checkbox"
                                        checked={checked}
                                        onChange={() =>
                                          toggleSession(
                                            fullApp,
                                            sess.workspaceId,
                                            sess.sessionRef,
                                            true
                                          )
                                        }
                                        className="h-3.5 w-3.5 shrink-0 cursor-pointer accent-[var(--loom-accent)]"
                                      />
                                      <span className="truncate text-xs text-[var(--loom-text-secondary)]">
                                        {sess.title}
                                      </span>
                                    </span>
                                    <span className="shrink-0 text-[11px] text-[var(--loom-text-muted)]">
                                      {formatRelativeIso(sess.updatedAt, locale)}
                                    </span>
                                  </label>
                                );
                              })}
                            </div>
                          )}
                        </div>
                      );
                    })()}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
