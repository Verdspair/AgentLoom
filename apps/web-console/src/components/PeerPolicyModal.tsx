import {
  ArrowLeft,
  ArrowLeftRight,
  ArrowRight,
  Pause,
  RotateCcw,
  WifiOff,
  X
} from "lucide-react";
import { useEffect, useState } from "react";
import {
  useAdaptersQuery,
  useHealthQuery,
  useLocalCatalogSummaryQuery,
  usePeerCatalogSummaryQuery,
  usePeerPolicyQuery,
  usePeersQuery,
  useSyncNowMutation,
  useUpdatePeerPolicyMutation
} from "../hooks/useLoomApi";
import { formatRelativeIso } from "../lib/format";
import { localizeDaemonMessage, useI18n } from "../lib/i18n";
import { useConsoleStore } from "../store/consoleStore";
import type {
  CatalogSummaryApp,
  DeliveryPolicy,
  DirectedFlowRule,
  PeerPolicyUpdateRequest,
  PeerSummary,
  SyncDirection
} from "../types/loom";
import {
  DeliveryPolicySection,
  cloneDeliveryPolicy,
  defaultDeliveryPolicy
} from "./DeliveryPolicySection";
import { ActionButton, InfoTooltip } from "./StatusPrimitives";
import { SyncScopePicker } from "./SyncScopePicker";

export interface PeerPolicyModalProps {
  open: boolean;
  peer: PeerSummary | null;
  localDeviceName: string;
  onClose: () => void;
}

function defaultFlowRule(enabled = true): DirectedFlowRule {
  return {
    enabled,
    mode: "all",
    includeAdapters: [],
    includeWorkspaces: [],
    includeStandaloneAdapters: [],
    includeSessions: []
  };
}

function cloneFlowRule(rule: DirectedFlowRule | undefined, fallbackEnabled: boolean): DirectedFlowRule {
  if (!rule) {
    return defaultFlowRule(fallbackEnabled);
  }
  return {
    enabled: rule.enabled,
    mode: rule.mode === "selected" ? "selected" : "all",
    includeAdapters: [...rule.includeAdapters],
    includeWorkspaces: [...rule.includeWorkspaces],
    includeStandaloneAdapters: [...rule.includeStandaloneAdapters],
    includeSessions: [...rule.includeSessions]
  };
}

function hasAnySelection(rule: DirectedFlowRule): boolean {
  return (
    rule.includeAdapters.length > 0 ||
    rule.includeWorkspaces.length > 0 ||
    rule.includeStandaloneAdapters.length > 0 ||
    rule.includeSessions.length > 0
  );
}

function switchRuleMode(
  current: DirectedFlowRule,
  nextMode: "all" | "selected",
  apps: CatalogSummaryApp[]
): DirectedFlowRule {
  if (nextMode === "all") {
    return {
      enabled: current.enabled,
      mode: "all",
      includeAdapters: [],
      includeWorkspaces: [],
      includeStandaloneAdapters: [],
      includeSessions: []
    };
  }
  if (current.mode === "selected") {
    return current;
  }
  if (!hasAnySelection(current) && apps.length > 0) {
    return {
      enabled: current.enabled,
      mode: "selected",
      includeAdapters: apps.map((a) => a.adapterId),
      includeWorkspaces: [],
      includeStandaloneAdapters: [],
      includeSessions: []
    };
  }
  return {
    ...current,
    mode: "selected"
  };
}

export function PeerPolicyModal({
  open,
  peer,
  localDeviceName,
  onClose
}: PeerPolicyModalProps) {
  const { locale, t } = useI18n();
  const pushToast = useConsoleStore((s) => s.pushToast);

  const peerId = open && peer ? peer.id : null;
  const { data: health } = useHealthQuery();
  const { data: peersData } = usePeersQuery();
  const { data: localAdapters } = useAdaptersQuery();
  const { data: policyData } = usePeerPolicyQuery(peerId);
  const { data: remoteCatalog, isLoading: remoteCatalogLoading } =
    usePeerCatalogSummaryQuery(peerId);
  const { data: localCatalog, isLoading: localCatalogLoading } =
    useLocalCatalogSummaryQuery(open && Boolean(peer));
  const updatePeerPolicy = useUpdatePeerPolicyMutation();
  const syncNow = useSyncNowMutation();

  const [direction, setDirection] = useState<SyncDirection>("bidirectional");
  const [inboundRule, setInboundRule] = useState<DirectedFlowRule>(() => defaultFlowRule(true));
  const [outboundRule, setOutboundRule] = useState<DirectedFlowRule>(() => defaultFlowRule(true));
  const [relayEnabled, setRelayEnabled] = useState(true);
  const [delivery, setDelivery] = useState<DeliveryPolicy>(() => defaultDeliveryPolicy());
  const [activeTab, setActiveTab] = useState<"receive" | "send">("receive");
  const [dirty, setDirty] = useState(false);
  const [isSaving, setIsSaving] = useState(false);

  useEffect(() => {
    setDirty(false);
    setActiveTab("receive");
  }, [open, peer?.id]);

  useEffect(() => {
    if (!open || !peer || dirty) {
      return;
    }
    const source = policyData ?? peer.policy;
    if (!source) {
      setDirection("bidirectional");
      setInboundRule(defaultFlowRule(true));
      setOutboundRule(defaultFlowRule(true));
      setRelayEnabled(true);
      setDelivery(defaultDeliveryPolicy());
      return;
    }
    setDirection(source.direction);
    setInboundRule(
      cloneFlowRule(
        source.inbound,
        source.direction === "bidirectional" || source.direction === "receive_only"
      )
    );
    setOutboundRule(
      cloneFlowRule(
        source.outbound,
        source.direction === "bidirectional" || source.direction === "send_only"
      )
    );
    setRelayEnabled(source.relayEnabled);
    setDelivery(cloneDeliveryPolicy(source.delivery));
  }, [dirty, open, peer, policyData]);

  useEffect(() => {
    if (!open) {
      return;
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !isSaving) {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [isSaving, onClose, open]);

  if (!open || !peer) {
    return null;
  }

  const resolvedLocalName = localDeviceName || health?.deviceName || t("devices.localDeviceFallback");
  const localDeviceId = health?.deviceId ?? "";
  const remoteApps = remoteCatalog?.apps ?? [];
  const localApps = localCatalog?.apps ?? [];
  const localAdapterList = localAdapters?.adapters ?? [];
  const stamp = policyData?.stamp ?? peer.policy?.stamp;

  const baselineOptions: Array<{ id: string; label: string }> = [];
  const seenDeviceIds = new Set<string>();
  const addBaselineOption = (id: string | undefined | null, label: string) => {
    const trimmed = id?.trim();
    if (!trimmed || seenDeviceIds.has(trimmed)) {
      return;
    }
    seenDeviceIds.add(trimmed);
    baselineOptions.push({ id: trimmed, label });
  };
  addBaselineOption(localDeviceId, resolvedLocalName);
  addBaselineOption(peer.id, peer.name);
  for (const item of peersData?.peers ?? []) {
    addBaselineOption(item.id, item.name);
  }
  addBaselineOption(delivery.baselineDeviceId, delivery.baselineDeviceId ?? "");

  const defaultBaselineDeviceId = peer.id || localDeviceId || null;

  const visibleScope: "receive" | "send" | null =
    direction === "paused"
      ? null
      : direction === "receive_only"
        ? "receive"
        : direction === "send_only"
          ? "send"
          : activeTab;

  const handleDirectionChange = (next: SyncDirection) => {
    setDirection(next);
    setInboundRule((prev) => ({
      ...prev,
      enabled: next === "bidirectional" || next === "receive_only"
    }));
    setOutboundRule((prev) => ({
      ...prev,
      enabled: next === "bidirectional" || next === "send_only"
    }));
    setDirty(true);
  };

  const handleInboundChange = (next: DirectedFlowRule) => {
    setInboundRule({
      ...next,
      enabled: direction === "bidirectional" || direction === "receive_only"
    });
    setDirty(true);
  };

  const handleOutboundChange = (next: DirectedFlowRule) => {
    setOutboundRule({
      ...next,
      enabled: direction === "bidirectional" || direction === "send_only"
    });
    setDirty(true);
  };

  const handleDeliveryChange = (next: DeliveryPolicy) => {
    setDelivery(next);
    setDirty(true);
  };

  const handleResetDefault = () => {
    setDirection("bidirectional");
    setInboundRule(defaultFlowRule(true));
    setOutboundRule(defaultFlowRule(true));
    setRelayEnabled(true);
    setDelivery(defaultDeliveryPolicy());
    setActiveTab("receive");
    setDirty(true);
  };

  const handleSave = async () => {
    setIsSaving(true);
    const cleanedAdapterMap: Record<string, string> = {};
    for (const [remoteId, targetId] of Object.entries(delivery.adapterTargetMap)) {
      const trimmed = targetId.trim();
      if (trimmed.length > 0) {
        cleanedAdapterMap[remoteId] = trimmed;
      }
    }
    const normalizedDelivery: DeliveryPolicy = {
      mode: delivery.mode,
      overwriteStrategy: delivery.overwriteStrategy,
      baselineDeviceId:
        delivery.mode === "overwrite" && delivery.overwriteStrategy === "baseline_device"
          ? delivery.baselineDeviceId || defaultBaselineDeviceId
          : delivery.baselineDeviceId ?? null,
      aiConsolidateMode: delivery.aiConsolidateMode,
      missingWorkspaceAction: delivery.missingWorkspaceAction,
      adapterTargetMap: cleanedAdapterMap
    };
    const req: PeerPolicyUpdateRequest = {
      direction,
      inbound: {
        ...inboundRule,
        enabled: direction === "bidirectional" || direction === "receive_only"
      },
      outbound: {
        ...outboundRule,
        enabled: direction === "bidirectional" || direction === "send_only"
      },
      relayEnabled,
      delivery: normalizedDelivery
    };
    try {
      await updatePeerPolicy.mutateAsync({ peerId: peer.id, req });
      try {
        await syncNow.mutateAsync();
      } catch {
        undefined;
      }
      pushToast({
        tone: "success",
        title: t("policy.savedToast", { name: peer.name })
      });
      onClose();
    } catch (err) {
      pushToast({
        tone: "danger",
        title: t("sessions.syncFailed"),
        detail:
          err instanceof Error ? localizeDaemonMessage(err.message, locale) : t("common.retry")
      });
    } finally {
      setIsSaving(false);
    }
  };

  const flowBadgeStyle =
    direction === "bidirectional"
      ? "bg-[var(--loom-success-soft)] text-[var(--loom-success)]"
      : direction === "receive_only"
        ? "bg-[var(--loom-info-soft)] text-[var(--loom-info)]"
        : direction === "send_only"
          ? "bg-[var(--loom-warn-soft)] text-[var(--loom-warn)]"
          : "bg-[var(--loom-surface)] text-[var(--loom-text-muted)] border border-[var(--loom-border)]";

  const flowText =
    direction === "bidirectional"
      ? t("policy.flowBidirectional", { local: resolvedLocalName, peer: peer.name })
      : direction === "receive_only"
        ? t("policy.flowReceiveOnly", { local: resolvedLocalName, peer: peer.name })
        : direction === "send_only"
          ? t("policy.flowSendOnly", { local: resolvedLocalName, peer: peer.name })
          : t("policy.flowPaused");

  const directionOptions: Array<{
    value: SyncDirection;
    label: string;
    activeClass: string;
    icon: typeof ArrowLeftRight;
  }> = [
    {
      value: "bidirectional",
      label: t("devices.dirBidirectional"),
      activeClass:
        "border-[var(--loom-success)] bg-[var(--loom-success-soft)] text-[var(--loom-success)]",
      icon: ArrowLeftRight
    },
    {
      value: "receive_only",
      label: t("devices.dirReceiveOnly"),
      activeClass: "border-[var(--loom-info)] bg-[var(--loom-info-soft)] text-[var(--loom-info)]",
      icon: ArrowLeft
    },
    {
      value: "send_only",
      label: t("devices.dirSendOnly"),
      activeClass: "border-[var(--loom-warn)] bg-[var(--loom-warn-soft)] text-[var(--loom-warn)]",
      icon: ArrowRight
    },
    {
      value: "paused",
      label: t("devices.dirPaused"),
      activeClass:
        "border-[var(--loom-border-strong)] bg-[var(--loom-surface-subtle)] text-[var(--loom-text)]",
      icon: Pause
    }
  ];

  const isBusy = isSaving || updatePeerPolicy.isPending;

  return (
    <div
      className="fixed inset-0 z-50 flex items-stretch justify-center bg-black/45 p-0 backdrop-blur-[2px] sm:items-center sm:p-4"
      onClick={() => {
        if (!isBusy) {
          onClose();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={`${peer.name} · ${t("policy.title")}`}
        className="flex h-full w-full flex-col bg-[var(--loom-surface)] sm:h-auto sm:max-h-[88vh] sm:max-w-3xl sm:overflow-hidden sm:rounded-2xl sm:border sm:border-[var(--loom-border)] sm:shadow-xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--loom-border)] px-4 py-3.5 sm:px-6 sm:py-4">
          <div className="flex min-w-0 items-center gap-2">
            <h3 className="truncate text-[15px] font-semibold text-[var(--loom-text)] sm:text-base">
              {`${peer.name} · ${t("policy.title")}`}
            </h3>
            <InfoTooltip text={t("policy.lwwSyncTip")} />
          </div>
          <button
            type="button"
            disabled={isBusy}
            onClick={onClose}
            aria-label={t("common.close")}
            className="inline-flex h-11 w-11 shrink-0 cursor-pointer items-center justify-center rounded-lg text-[var(--loom-text-muted)] transition-colors hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)] disabled:opacity-40 sm:h-8 sm:w-8"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="loom-scrollbar min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-4 sm:px-6 sm:py-5">
          <section className="space-y-3">
            <div className="text-xs font-medium text-[var(--loom-text-muted)]">
              {t("policy.directionLabel")}
            </div>

            <div className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55 px-3.5 py-3">
              <div className="flex items-center justify-between gap-2.5">
                <div className="min-w-0 flex-1 truncate rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 py-1.5 text-center text-xs font-medium text-[var(--loom-text)]">
                  {resolvedLocalName}
                </div>
                <span
                  className={`inline-flex h-8 w-10 shrink-0 items-center justify-center rounded-full ${flowBadgeStyle}`}
                >
                  {direction === "bidirectional" && <ArrowLeftRight className="h-4 w-4" />}
                  {direction === "receive_only" && <ArrowLeft className="h-4 w-4" />}
                  {direction === "send_only" && <ArrowRight className="h-4 w-4" />}
                  {direction === "paused" && <Pause className="h-4 w-4" />}
                </span>
                <div className="min-w-0 flex-1 truncate rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 py-1.5 text-center text-xs font-medium text-[var(--loom-text)]">
                  {peer.name}
                </div>
              </div>
              <p className="mt-2 text-center text-xs leading-relaxed text-[var(--loom-text-secondary)]">
                {flowText}
              </p>
            </div>

            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
              {directionOptions.map((opt) => {
                const Icon = opt.icon;
                const active = direction === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    onClick={() => handleDirectionChange(opt.value)}
                    className={`flex min-h-[44px] cursor-pointer items-center justify-center gap-1.5 rounded-xl border px-2.5 py-2 text-xs font-medium transition-colors sm:min-h-[40px] ${
                      active
                        ? opt.activeClass
                        : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)] hover:text-[var(--loom-text)]"
                    }`}
                  >
                    <Icon className="h-3.5 w-3.5 shrink-0" />
                    <span className="truncate">{opt.label}</span>
                  </button>
                );
              })}
            </div>
          </section>

          {visibleScope !== null && (
            <section className="space-y-3">
              {direction === "bidirectional" && (
                <div className="grid grid-cols-2 gap-1 rounded-xl bg-[var(--loom-surface-subtle)] p-1">
                  <button
                    type="button"
                    onClick={() => setActiveTab("receive")}
                    className={`flex min-h-[44px] cursor-pointer items-center justify-center gap-1.5 rounded-lg px-2.5 py-1.5 text-xs font-medium transition-all sm:min-h-[38px] ${
                      activeTab === "receive"
                        ? "bg-[var(--loom-surface)] text-[var(--loom-text)] shadow-2xs"
                        : "text-[var(--loom-text-secondary)] hover:text-[var(--loom-text)]"
                    }`}
                  >
                    <span className="truncate">{t("policy.tabReceive", { peer: peer.name })}</span>
                    {inboundRule.mode === "selected" && (
                      <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--loom-accent)]" />
                    )}
                  </button>
                  <button
                    type="button"
                    onClick={() => setActiveTab("send")}
                    className={`flex min-h-[44px] cursor-pointer items-center justify-center gap-1.5 rounded-lg px-2.5 py-1.5 text-xs font-medium transition-all sm:min-h-[38px] ${
                      activeTab === "send"
                        ? "bg-[var(--loom-surface)] text-[var(--loom-text)] shadow-2xs"
                        : "text-[var(--loom-text-secondary)] hover:text-[var(--loom-text)]"
                    }`}
                  >
                    <span className="truncate">{t("policy.tabSend", { peer: peer.name })}</span>
                    {outboundRule.mode === "selected" && (
                      <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--loom-accent)]" />
                    )}
                  </button>
                </div>
              )}

              {visibleScope === "receive" ? (
                <div className="space-y-3">
                  {remoteCatalog?.cachedOffline && (
                    <div className="flex items-start gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-warn-soft)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--loom-warn)]">
                      <WifiOff className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                      <span>{t("policy.offlineCacheNotice")}</span>
                    </div>
                  )}

                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    <label
                      className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3.5 py-2.5 transition-colors ${
                        inboundRule.mode === "all"
                          ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                          : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                      }`}
                    >
                      <input
                        type="radio"
                        name="peer-policy-receive-mode"
                        checked={inboundRule.mode === "all"}
                        onChange={() =>
                          handleInboundChange(switchRuleMode(inboundRule, "all", remoteApps))
                        }
                        className="h-4 w-4 shrink-0 accent-[var(--loom-accent)]"
                      />
                      <span className="min-w-0 flex-1 text-[13px] font-medium text-[var(--loom-text)]">
                        {t("policy.modeAllReceive")}
                      </span>
                    </label>

                    <label
                      className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3.5 py-2.5 transition-colors ${
                        inboundRule.mode === "selected"
                          ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                          : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                      }`}
                    >
                      <input
                        type="radio"
                        name="peer-policy-receive-mode"
                        checked={inboundRule.mode === "selected"}
                        onChange={() =>
                          handleInboundChange(switchRuleMode(inboundRule, "selected", remoteApps))
                        }
                        className="h-4 w-4 shrink-0 accent-[var(--loom-accent)]"
                      />
                      <span className="min-w-0 flex-1 text-[13px] font-medium text-[var(--loom-text)]">
                        {t("policy.modeSelectedReceive")}
                      </span>
                    </label>
                  </div>

                  {remoteCatalogLoading && !remoteCatalog ? (
                    <div className="h-24 animate-pulse rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/60" />
                  ) : (
                    <SyncScopePicker
                      apps={remoteApps}
                      rule={inboundRule}
                      onChange={handleInboundChange}
                      emptyMessage={t("policy.emptyRemoteCatalog")}
                      maxHeightClass="max-h-72"
                    />
                  )}
                </div>
              ) : (
                <div className="space-y-3">
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    <label
                      className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3.5 py-2.5 transition-colors ${
                        outboundRule.mode === "all"
                          ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                          : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                      }`}
                    >
                      <input
                        type="radio"
                        name="peer-policy-send-mode"
                        checked={outboundRule.mode === "all"}
                        onChange={() =>
                          handleOutboundChange(switchRuleMode(outboundRule, "all", localApps))
                        }
                        className="h-4 w-4 shrink-0 accent-[var(--loom-accent)]"
                      />
                      <span className="min-w-0 flex-1 text-[13px] font-medium text-[var(--loom-text)]">
                        {t("policy.modeAllSend")}
                      </span>
                    </label>

                    <label
                      className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3.5 py-2.5 transition-colors ${
                        outboundRule.mode === "selected"
                          ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                          : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                      }`}
                    >
                      <input
                        type="radio"
                        name="peer-policy-send-mode"
                        checked={outboundRule.mode === "selected"}
                        onChange={() =>
                          handleOutboundChange(switchRuleMode(outboundRule, "selected", localApps))
                        }
                        className="h-4 w-4 shrink-0 accent-[var(--loom-accent)]"
                      />
                      <span className="min-w-0 flex-1 text-[13px] font-medium text-[var(--loom-text)]">
                        {t("policy.modeSelectedSend")}
                      </span>
                    </label>
                  </div>

                  {localCatalogLoading && !localCatalog ? (
                    <div className="h-24 animate-pulse rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/60" />
                  ) : (
                    <SyncScopePicker
                      apps={localApps}
                      rule={outboundRule}
                      onChange={handleOutboundChange}
                      emptyMessage={t("policy.emptyLocalCatalog")}
                      maxHeightClass="max-h-72"
                    />
                  )}
                </div>
              )}
            </section>
          )}

          {direction !== "paused" && (
            <DeliveryPolicySection
              delivery={delivery}
              baselineOptions={baselineOptions}
              defaultBaselineDeviceId={defaultBaselineDeviceId}
              remoteApps={remoteApps}
              localAdapters={localAdapterList}
              onChange={handleDeliveryChange}
            />
          )}

          <section>
            <div className="flex min-h-[44px] items-center justify-between gap-3 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/40 px-3.5 py-2.5">
              <label className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5">
                <input
                  type="checkbox"
                  checked={relayEnabled}
                  onChange={(e) => {
                    setRelayEnabled(e.target.checked);
                    setDirty(true);
                  }}
                  className="h-4 w-4 shrink-0 cursor-pointer accent-[var(--loom-accent)]"
                />
                <span className="text-[13px] text-[var(--loom-text)]">
                  {t("policy.relayLabel")}
                </span>
              </label>
              <InfoTooltip text={t("policy.relayTip")} />
            </div>
          </section>
        </div>

        <div className="flex shrink-0 flex-col gap-2.5 border-t border-[var(--loom-border)] bg-[var(--loom-surface)] px-4 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] sm:flex-row sm:items-center sm:justify-between sm:px-6 sm:py-3.5">
          <div className="min-w-0 text-[11px] text-[var(--loom-text-muted)]">
            {stamp && stamp.updatedAtMs > 0
              ? t("policy.lastUpdated", {
                  by: stamp.updatedByName || stamp.updatedBy,
                  time: formatRelativeIso(new Date(stamp.updatedAtMs).toISOString(), locale)
                })
              : null}
          </div>

          <div className="flex flex-wrap items-center justify-end gap-2">
            <ActionButton
              variant="ghost"
              size="sm"
              disabled={isBusy}
              onClick={handleResetDefault}
              className="min-h-[44px] sm:min-h-[34px]"
            >
              <RotateCcw className="h-3.5 w-3.5" />
              <span>{t("policy.resetDefault")}</span>
            </ActionButton>
            <ActionButton
              variant="secondary"
              size="sm"
              disabled={isBusy}
              onClick={onClose}
              className="min-h-[44px] sm:min-h-[34px]"
            >
              <span>{t("common.cancel")}</span>
            </ActionButton>
            <ActionButton
              variant="primary"
              size="sm"
              disabled={isBusy}
              onClick={() => void handleSave()}
              className="min-h-[44px] sm:min-h-[34px]"
            >
              <span>{isBusy ? t("common.saving") : t("policy.saveAndSync")}</span>
            </ActionButton>
          </div>
        </div>
      </div>
    </div>
  );
}
