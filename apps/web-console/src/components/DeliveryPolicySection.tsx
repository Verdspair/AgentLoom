import { Archive, Copy, Laptop, Layers, Sparkles } from "lucide-react";
import { useI18n } from "../lib/i18n";
import type {
  AdapterSummary,
  AiConsolidateMode,
  CatalogSummaryApp,
  DeliveryMode,
  DeliveryPolicy,
  MissingWorkspaceAction,
  OverwriteStrategy
} from "../types/loom";
import { InfoTooltip } from "./StatusPrimitives";

export interface DeliveryBaselineOption {
  id: string;
  label: string;
}

export interface DeliveryPolicySectionProps {
  delivery: DeliveryPolicy;
  baselineOptions: DeliveryBaselineOption[];
  defaultBaselineDeviceId: string | null;
  remoteApps: CatalogSummaryApp[];
  localAdapters: AdapterSummary[];
  onChange: (next: DeliveryPolicy) => void;
}

export function defaultDeliveryPolicy(): DeliveryPolicy {
  return {
    mode: "library_only",
    overwriteStrategy: "baseline_device",
    baselineDeviceId: null,
    aiConsolidateMode: "discuss_first",
    missingWorkspaceAction: "wait_mapping",
    adapterTargetMap: {}
  };
}

export function cloneDeliveryPolicy(delivery: DeliveryPolicy | undefined): DeliveryPolicy {
  if (!delivery) {
    return defaultDeliveryPolicy();
  }
  return {
    mode:
      delivery.mode === "new_copy" || delivery.mode === "overwrite"
        ? delivery.mode
        : "library_only",
    overwriteStrategy:
      delivery.overwriteStrategy === "ai_consolidate"
        ? "ai_consolidate"
        : "baseline_device",
    baselineDeviceId: delivery.baselineDeviceId ?? null,
    aiConsolidateMode: delivery.aiConsolidateMode === "auto" ? "auto" : "discuss_first",
    missingWorkspaceAction:
      delivery.missingWorkspaceAction === "write_handoff"
        ? "write_handoff"
        : "wait_mapping",
    adapterTargetMap: { ...(delivery.adapterTargetMap ?? {}) }
  };
}

export function DeliveryPolicySection({
  delivery,
  baselineOptions,
  defaultBaselineDeviceId,
  remoteApps,
  localAdapters,
  onChange
}: DeliveryPolicySectionProps) {
  const { t } = useI18n();

  const effectiveBaselineDeviceId = delivery.baselineDeviceId || defaultBaselineDeviceId || "";

  const handleDeliveryModeChange = (nextMode: DeliveryMode) => {
    onChange({
      ...delivery,
      mode: nextMode,
      baselineDeviceId:
        nextMode === "overwrite" &&
        delivery.overwriteStrategy === "baseline_device" &&
        !delivery.baselineDeviceId
          ? defaultBaselineDeviceId
          : delivery.baselineDeviceId
    });
  };

  const handleOverwriteStrategyChange = (nextStrategy: OverwriteStrategy) => {
    onChange({
      ...delivery,
      overwriteStrategy: nextStrategy,
      baselineDeviceId:
        nextStrategy === "baseline_device" && !delivery.baselineDeviceId
          ? defaultBaselineDeviceId
          : delivery.baselineDeviceId
    });
  };

  const handleBaselineDeviceChange = (nextDeviceId: string) => {
    onChange({
      ...delivery,
      baselineDeviceId: nextDeviceId || null
    });
  };

  const handleAiModeChange = (nextMode: AiConsolidateMode) => {
    onChange({
      ...delivery,
      aiConsolidateMode: nextMode
    });
  };

  const handleMissingWorkspaceActionChange = (nextAction: MissingWorkspaceAction) => {
    onChange({
      ...delivery,
      missingWorkspaceAction: nextAction
    });
  };

  const handleAdapterTargetChange = (remoteAdapterId: string, localAdapterId: string) => {
    const nextMap = { ...delivery.adapterTargetMap };
    if (!localAdapterId) {
      delete nextMap[remoteAdapterId];
    } else {
      nextMap[remoteAdapterId] = localAdapterId;
    }
    onChange({
      ...delivery,
      adapterTargetMap: nextMap
    });
  };

  const modeOptions: Array<{
    value: DeliveryMode;
    label: string;
    icon: typeof Archive;
  }> = [
    {
      value: "library_only",
      label: t("delivery.modeLibraryOnly"),
      icon: Archive
    },
    {
      value: "new_copy",
      label: t("delivery.modeNewCopy"),
      icon: Copy
    },
    {
      value: "overwrite",
      label: t("delivery.modeOverwrite"),
      icon: Layers
    }
  ];

  return (
    <section className="space-y-3">
      <div className="flex items-center gap-1.5">
        <span className="text-xs font-medium text-[var(--loom-text-muted)]">
          {t("delivery.sectionTitle")}
        </span>
        <InfoTooltip text={t("delivery.sectionTip")} />
      </div>

      <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
        {modeOptions.map((opt) => {
          const Icon = opt.icon;
          const active = delivery.mode === opt.value;
          return (
            <button
              key={opt.value}
              type="button"
              onClick={() => handleDeliveryModeChange(opt.value)}
              className={`flex min-h-[44px] cursor-pointer items-center justify-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium transition-colors sm:min-h-[40px] ${
                active
                  ? "border-[var(--loom-accent)] bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)]"
                  : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)] hover:text-[var(--loom-text)]"
              }`}
            >
              <Icon className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">{opt.label}</span>
            </button>
          );
        })}
      </div>

      {delivery.mode !== "library_only" && (
        <div className="space-y-3.5 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/45 p-3.5">
          {delivery.mode === "overwrite" && (
            <div className="space-y-3">
              <div className="space-y-2">
                <div className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {t("delivery.overwriteStrategyLabel")}
                </div>
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  <button
                    type="button"
                    onClick={() => handleOverwriteStrategyChange("baseline_device")}
                    className={`flex min-h-[44px] cursor-pointer items-center justify-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium transition-colors sm:min-h-[38px] ${
                      delivery.overwriteStrategy === "baseline_device"
                        ? "border-[var(--loom-accent)] bg-[var(--loom-selection)] text-[var(--loom-text)]"
                        : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)] hover:text-[var(--loom-text)]"
                    }`}
                  >
                    <Laptop className="h-3.5 w-3.5 shrink-0" />
                    <span className="truncate">{t("delivery.strategyBaseline")}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => handleOverwriteStrategyChange("ai_consolidate")}
                    className={`flex min-h-[44px] cursor-pointer items-center justify-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium transition-colors sm:min-h-[38px] ${
                      delivery.overwriteStrategy === "ai_consolidate"
                        ? "border-[var(--loom-accent)] bg-[var(--loom-selection)] text-[var(--loom-text)]"
                        : "border-[var(--loom-border)] bg-[var(--loom-surface)] text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-hover)] hover:text-[var(--loom-text)]"
                    }`}
                  >
                    <Sparkles className="h-3.5 w-3.5 shrink-0" />
                    <span className="truncate">{t("delivery.strategyAi")}</span>
                  </button>
                </div>
              </div>

              {delivery.overwriteStrategy === "baseline_device" ? (
                <div className="space-y-1.5">
                  <div className="flex items-center gap-1.5">
                    <label
                      htmlFor="peer-policy-baseline-device"
                      className="text-xs font-medium text-[var(--loom-text-muted)]"
                    >
                      {t("delivery.baselineDeviceLabel")}
                    </label>
                    <InfoTooltip text={t("delivery.baselineDeviceTip")} />
                  </div>
                  <select
                    id="peer-policy-baseline-device"
                    value={effectiveBaselineDeviceId}
                    onChange={(e) => handleBaselineDeviceChange(e.target.value)}
                    className="min-h-[44px] w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 text-[13px] text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none sm:min-h-[36px]"
                  >
                    {baselineOptions.map((opt) => (
                      <option key={opt.id} value={opt.id}>
                        {opt.label}
                      </option>
                    ))}
                  </select>
                </div>
              ) : (
                <div className="space-y-2">
                  <div className="flex items-center gap-1.5">
                    <span className="text-xs font-medium text-[var(--loom-text-muted)]">
                      {t("delivery.aiModeLabel")}
                    </span>
                    <InfoTooltip text={t("delivery.aiModeTip")} />
                  </div>
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    <label
                      className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3 py-2 transition-colors sm:min-h-[38px] ${
                        delivery.aiConsolidateMode === "discuss_first"
                          ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                          : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                      }`}
                    >
                      <input
                        type="radio"
                        name="peer-policy-ai-mode"
                        checked={delivery.aiConsolidateMode === "discuss_first"}
                        onChange={() => handleAiModeChange("discuss_first")}
                        className="h-4 w-4 shrink-0 accent-[var(--loom-accent)]"
                      />
                      <span className="min-w-0 flex-1 text-xs font-medium text-[var(--loom-text)]">
                        {t("delivery.aiDiscussFirst")}
                      </span>
                    </label>
                    <label
                      className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3 py-2 transition-colors sm:min-h-[38px] ${
                        delivery.aiConsolidateMode === "auto"
                          ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                          : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                      }`}
                    >
                      <input
                        type="radio"
                        name="peer-policy-ai-mode"
                        checked={delivery.aiConsolidateMode === "auto"}
                        onChange={() => handleAiModeChange("auto")}
                        className="h-4 w-4 shrink-0 accent-[var(--loom-accent)]"
                      />
                      <span className="min-w-0 flex-1 text-xs font-medium text-[var(--loom-text)]">
                        {t("delivery.aiAuto")}
                      </span>
                    </label>
                  </div>
                </div>
              )}
            </div>
          )}

          <div className="space-y-2">
            <div className="text-xs font-medium text-[var(--loom-text-muted)]">
              {t("delivery.missingWsLabel")}
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <label
                className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3 py-2 transition-colors sm:min-h-[38px] ${
                  delivery.missingWorkspaceAction === "wait_mapping"
                    ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                    : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                }`}
              >
                <input
                  type="radio"
                  name="peer-policy-missing-ws"
                  checked={delivery.missingWorkspaceAction === "wait_mapping"}
                  onChange={() => handleMissingWorkspaceActionChange("wait_mapping")}
                  className="h-4 w-4 shrink-0 accent-[var(--loom-accent)]"
                />
                <span className="min-w-0 flex-1 text-xs font-medium text-[var(--loom-text)]">
                  {t("delivery.missingWsWait")}
                </span>
              </label>
              <label
                className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-xl border px-3 py-2 transition-colors sm:min-h-[38px] ${
                  delivery.missingWorkspaceAction === "write_handoff"
                    ? "border-[var(--loom-accent)] bg-[var(--loom-selection)]"
                    : "border-[var(--loom-border)] bg-[var(--loom-surface)] hover:bg-[var(--loom-surface-hover)]"
                }`}
              >
                <input
                  type="radio"
                  name="peer-policy-missing-ws"
                  checked={delivery.missingWorkspaceAction === "write_handoff"}
                  onChange={() => handleMissingWorkspaceActionChange("write_handoff")}
                  className="h-4 w-4 shrink-0 accent-[var(--loom-accent)]"
                />
                <span className="min-w-0 flex-1 text-xs font-medium text-[var(--loom-text)]">
                  {t("delivery.missingWsHandoff")}
                </span>
              </label>
            </div>
          </div>

          {remoteApps.length > 0 && localAdapters.length > 0 && (
            <div className="space-y-2 border-t border-[var(--loom-border)] pt-3">
              <div className="flex items-center gap-1.5">
                <span className="text-xs font-medium text-[var(--loom-text-muted)]">
                  {t("delivery.adapterMapLabel")}
                </span>
                <InfoTooltip text={t("delivery.adapterMapTip")} />
              </div>
              <div className="space-y-2">
                {remoteApps.map((remoteApp) => {
                  const selectedTarget = delivery.adapterTargetMap[remoteApp.adapterId] ?? "";
                  return (
                    <div
                      key={remoteApp.adapterId}
                      className="flex flex-col gap-1.5 sm:flex-row sm:items-center sm:justify-between sm:gap-3"
                    >
                      <div className="flex min-w-0 items-center gap-1.5 text-xs text-[var(--loom-text)]">
                        <span className="truncate font-medium">
                          {remoteApp.displayName || remoteApp.adapterId}
                        </span>
                        <span className="shrink-0 text-[var(--loom-text-muted)]">→</span>
                      </div>
                      <select
                        aria-label={remoteApp.displayName || remoteApp.adapterId}
                        value={selectedTarget}
                        onChange={(e) =>
                          handleAdapterTargetChange(remoteApp.adapterId, e.target.value)
                        }
                        className="min-h-[44px] w-full rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-2.5 text-xs text-[var(--loom-text)] focus:border-[var(--loom-accent)] focus:outline-none sm:min-h-[34px] sm:w-56"
                      >
                        <option value="">{t("delivery.adapterAutoMatch")}</option>
                        {localAdapters.map((adapter) => (
                          <option key={adapter.id} value={adapter.id}>
                            {adapter.displayName || adapter.id}
                          </option>
                        ))}
                      </select>
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </div>
      )}
    </section>
  );
}
