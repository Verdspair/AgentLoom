import {
  Activity,
  Bell,
  Cpu,
  Layers,
  Lock,
  Save,
  Sparkles,
  Zap
} from "lucide-react";
import { useEffect, useState } from "react";
import { ActionButton, PanelCard, ToneBadge } from "../components/StatusPrimitives";
import { useSettingsQuery, useUpdateSettingsMutation } from "../hooks/useLoomApi";
import { useConsoleStore } from "../store/consoleStore";
import type {
  ConfigLayer,
  EventBusTriggerRule,
  NotificationTierPolicy,
  OptionalRefinerSettings,
  RestrictionKind
} from "../types/loom";

type SettingsTab = "provenance" | "triggers" | "refiner" | "system";

const LAYER_LABELS: Record<ConfigLayer, string> = {
  default: "default",
  global: "global",
  device: "device",
  adapter: "adapter",
  workspace: "workspace"
};

function restrictionLabel(kind?: RestrictionKind): { label: string; tone: "danger" | "warn" | "neutral" } | null {
  if (!kind) {
    return null;
  }
  if (kind === "hard_deny") {
    return { label: "hard_deny · 核心硬锁", tone: "danger" };
  }
  if (kind === "policy_cap") {
    return { label: "policy_cap · 策略上限", tone: "warn" };
  }
  return { label: "unsupported", tone: "neutral" };
}

export function SettingsModule() {
  const pushToast = useConsoleStore((s) => s.pushToast);
  const themePreference = useConsoleStore((s) => s.themePreference);
  const setThemePreference = useConsoleStore((s) => s.setThemePreference);
  const recentEvents = useConsoleStore((s) => s.recentEvents);

  const [activeTab, setActiveTab] = useState<SettingsTab>("provenance");
  const { data } = useSettingsQuery();
  const updateMutation = useUpdateSettingsMutation();

  const [tiers, setTiers] = useState<NotificationTierPolicy | null>(null);
  const [triggers, setTriggers] = useState<EventBusTriggerRule[] | null>(null);
  const [refiner, setRefiner] = useState<OptionalRefinerSettings | null>(null);

  useEffect(() => {
    if (data) {
      setTiers(data.notificationTiers);
      setTriggers(data.triggers);
      setRefiner(data.refiner);
    }
  }, [data]);

  const effectiveTiers = tiers ?? data?.notificationTiers;
  const effectiveTriggers = triggers ?? data?.triggers ?? [];
  const effectiveRefiner = refiner ?? data?.refiner;

  const handleSaveTriggers = async () => {
    if (!effectiveTiers) {
      return;
    }
    await updateMutation.mutateAsync({
      notificationTiers: effectiveTiers,
      triggers: effectiveTriggers
    });
    pushToast({
      tone: "success",
      title: "EventBus 触发器与通知分级已保存"
    });
  };

  const handleSaveRefiner = async () => {
    if (!effectiveRefiner) {
      return;
    }
    await updateMutation.mutateAsync({ refiner: effectiveRefiner });
    pushToast({
      tone: "success",
      title: effectiveRefiner.enabled
        ? "已更新可选摘要润色配置（每次发送仍须人工预览确认）"
        : "已保持可选摘要润色关闭（纯确定性零 LLM 模式）"
    });
  };

  const handleAppearancePatch = async (
    patch: Partial<NonNullable<typeof data>["appearance"]>
  ) => {
    if (!data) {
      return;
    }
    if (patch.theme) {
      setThemePreference(patch.theme);
    }
    await updateMutation.mutateAsync({
      appearance: { ...data.appearance, ...patch }
    });
    pushToast({
      tone: "success",
      title: "客户端偏好已保存"
    });
  };

  const isLoopbackPreview =
    effectiveRefiner?.baseUrl.startsWith("http://127.0.0.1") ||
    effectiveRefiner?.baseUrl.startsWith("http://localhost") ||
    effectiveRefiner?.baseUrl.startsWith("http://[::1]");

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight sm:text-xl">策略配置、触发器与系统设置</h1>
          <p className="text-xs text-[var(--loom-text-muted)]">
            四级配置继承溯源、允许列表 EventBus 触发器与通知分级、默认关闭的可选润色设置与诚实资源指示。
          </p>
        </div>

        <div className="flex flex-wrap gap-1.5 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface)] p-1">
          {[
            { id: "provenance" as const, label: "四级配置溯源", icon: <Layers className="h-3.5 w-3.5" /> },
            { id: "triggers" as const, label: "触发器与通知分级", icon: <Zap className="h-3.5 w-3.5" /> },
            { id: "refiner" as const, label: "可选摘要模型", icon: <Sparkles className="h-3.5 w-3.5" /> },
            { id: "system" as const, label: "外观与资源指示", icon: <Cpu className="h-3.5 w-3.5" /> }
          ].map((tab) => (
            <button
              key={tab.id}
              type="button"
              onClick={() => setActiveTab(tab.id)}
              className={`flex cursor-pointer items-center gap-1.5 rounded-xl px-3 py-1.5 text-xs font-medium transition-colors ${
                activeTab === tab.id
                  ? "bg-[var(--loom-accent)] text-white"
                  : "text-[var(--loom-text-secondary)] hover:bg-[var(--loom-surface-subtle)]"
              }`}
            >
              {tab.icon}
              <span>{tab.label}</span>
            </button>
          ))}
        </div>
      </div>

      {activeTab === "provenance" && (
        <PanelCard
          title="四级配置继承与 Effective Config 溯源检查器"
          subtitle={`固定覆盖顺序：Global → Device → Adapter → Workspace · 结构指纹 ${data?.configFingerprint ?? "--"}`}
          actions={
            <div className="flex flex-wrap items-center gap-1.5 text-xs">
              <ToneBadge tone="neutral" className="font-mono">
                设备：{data?.inspectContext.deviceId}
              </ToneBadge>
              <ToneBadge tone="neutral" className="font-mono">
                Adapter：{data?.inspectContext.adapterId}
              </ToneBadge>
              <ToneBadge tone="accent" className="font-mono">
                项目：{data?.inspectContext.workspaceId}
              </ToneBadge>
            </div>
          }
        >
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead>
                <tr className="border-b border-[var(--loom-border)] text-[var(--loom-text-muted)]">
                  <th className="py-2 pr-3 font-medium">配置指针 (Pointer)</th>
                  <th className="py-2 pr-3 font-medium">最终生效值</th>
                  <th className="py-2 pr-3 font-medium">胜出层级</th>
                  <th className="py-2 pr-3 font-medium">继承覆盖链</th>
                  <th className="py-2 font-medium">硬限制 / 说明</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--loom-border)]">
                {(data?.provenance ?? []).map((entry) => {
                  const rest = restrictionLabel(entry.restriction);
                  return (
                    <tr key={entry.pointer}>
                      <td className="py-2.5 pr-3 font-mono font-semibold text-[var(--loom-text)]">
                        {entry.pointer}
                      </td>
                      <td className="py-2.5 pr-3 font-mono">
                        <span className="rounded bg-[var(--loom-surface-subtle)] px-2 py-0.5 font-semibold">
                          {String(entry.effective)}
                        </span>
                      </td>
                      <td className="py-2.5 pr-3">
                        <ToneBadge
                          tone={
                            entry.winner === "workspace"
                              ? "accent"
                              : entry.winner === "adapter"
                                ? "info"
                                : "neutral"
                          }
                          className="font-mono text-[10px]"
                        >
                          {LAYER_LABELS[entry.winner]}
                        </ToneBadge>
                      </td>
                      <td className="py-2.5 pr-3 font-mono text-[11px] text-[var(--loom-text-secondary)]">
                        {entry.chain.map((step) => `${step.layer}(${String(step.value)})`).join(" → ")}
                      </td>
                      <td className="py-2.5">
                        <div className="flex flex-wrap items-center gap-1.5">
                          {rest && (
                            <ToneBadge tone={rest.tone} className="font-mono text-[10px]">
                              <Lock className="h-3 w-3" />
                              {rest.label}
                            </ToneBadge>
                          )}
                          {entry.description && (
                            <span className="text-[11px] text-[var(--loom-text-muted)]">
                              {entry.description}
                            </span>
                          )}
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </PanelCard>
      )}

      {activeTab === "triggers" && effectiveTiers && (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
          <div className="space-y-4 lg:col-span-7">
            <PanelCard
              title="轻量 EventBus 自动化触发器"
              subtitle="仅允许触发允许列表内的无侵入动作，内置节流去重；严禁配置任意 Shell 命令，索引重建期自动抑制。"
              actions={
                <ActionButton
                  size="sm"
                  variant="primary"
                  disabled={updateMutation.isPending}
                  onClick={() => void handleSaveTriggers()}
                >
                  <Save className="h-3.5 w-3.5" />
                  <span>保存触发与通知策略</span>
                </ActionButton>
              }
            >
              <div className="space-y-2.5 text-xs">
                {effectiveTriggers.map((rule) => (
                  <label
                    key={rule.id}
                    className="flex cursor-pointer items-start justify-between gap-3 rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/55 p-3"
                  >
                    <div className="flex items-start gap-2.5">
                      <input
                        type="checkbox"
                        checked={rule.enabled}
                        onChange={(e) => {
                          setTriggers(
                            effectiveTriggers.map((item) =>
                              item.id === rule.id
                                ? { ...item, enabled: e.target.checked }
                                : item
                            )
                          );
                        }}
                        className="mt-0.5 accent-[var(--loom-accent)]"
                      />
                      <div>
                        <div className="flex flex-wrap items-center gap-1.5 font-mono">
                          <span className="font-semibold text-[var(--loom-accent-text)]">
                            {rule.eventTopic}
                          </span>
                          <span className="text-[var(--loom-text-muted)]">→</span>
                          <span>{rule.allowedAction}</span>
                        </div>
                        <p className="mt-1 text-[11px] text-[var(--loom-text-muted)]">
                          {rule.description}
                        </p>
                      </div>
                    </div>
                    <ToneBadge tone="neutral" className="shrink-0 font-mono text-[10px]">
                      节流 {rule.throttleSeconds}s
                    </ToneBadge>
                  </label>
                ))}
              </div>
            </PanelCard>
          </div>

          <div className="space-y-4 lg:col-span-5">
            <PanelCard
              title="通知分级策略（默认安静）"
              subtitle="日常同步与运行中排队不打扰弹窗，仅异常与策略冻结触发系统级提醒。"
            >
              <div className="space-y-3 text-xs">
                <label className="flex items-center justify-between gap-2">
                  <span className="flex items-center gap-1.5">
                    <Bell className="h-3.5 w-3.5 text-[var(--loom-text-muted)]" />
                    常规同步与待退出排队
                  </span>
                  <select
                    value={effectiveTiers.routineSyncAndQueue}
                    onChange={(e) =>
                      setTiers({
                        ...effectiveTiers,
                        routineSyncAndQueue: e.target.value as "silent_log" | "tray_badge"
                      })
                    }
                    className="rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1 text-xs"
                  >
                    <option value="silent_log">静默记录日志（默认）</option>
                    <option value="tray_badge">仅更新托盘角标</option>
                  </select>
                </label>

                <label className="flex items-center justify-between gap-2">
                  <span className="flex items-center gap-1.5">
                    <Bell className="h-3.5 w-3.5 text-[var(--loom-warn)]" />
                    离线分叉与校验失败
                  </span>
                  <select
                    value={effectiveTiers.forkAndValidation}
                    onChange={(e) =>
                      setTiers({
                        ...effectiveTiers,
                        forkAndValidation: e.target.value as "tray_badge" | "system_alert"
                      })
                    }
                    className="rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-2.5 py-1 text-xs"
                  >
                    <option value="system_alert">非阻断系统提醒</option>
                    <option value="tray_badge">仅托盘角标</option>
                  </select>
                </label>

                <div className="flex items-center justify-between gap-2 border-t border-[var(--loom-border)] pt-2.5">
                  <span className="flex items-center gap-1.5">
                    <Lock className="h-3.5 w-3.5 text-[var(--loom-danger)]" />
                    策略冻结与吊销阻断
                  </span>
                  <ToneBadge tone="danger">锁定：系统级高优提醒</ToneBadge>
                </div>
              </div>
            </PanelCard>

            <PanelCard
              title="近期元数据事件流（零正文/零秘密）"
              subtitle="仅包含事件类别、作用域与原因码，前端按需拉取受权视图。"
            >
              {recentEvents.length === 0 ? (
                <div className="text-xs text-[var(--loom-text-muted)]">
                  尚无新增事件；执行任意操作后将在此展示元数据事件帧。
                </div>
              ) : (
                <div className="loom-scrollbar max-h-44 space-y-1.5 overflow-y-auto font-mono text-[11px]">
                  {recentEvents.slice(0, 8).map((evt) => (
                    <div
                      key={evt.eventId}
                      className="flex items-center justify-between rounded-lg bg-[var(--loom-surface-subtle)] px-2.5 py-1.5"
                    >
                      <span className="text-[var(--loom-accent-text)]">{evt.category}</span>
                      <span className="text-[var(--loom-text-secondary)]">{evt.reasonCode}</span>
                      <span className="text-[var(--loom-text-muted)]">#{evt.seq}</span>
                    </div>
                  ))}
                </div>
              )}
            </PanelCard>
          </div>
        </div>
      )}

      {activeTab === "refiner" && effectiveRefiner && (
        <PanelCard
          title="可选 OpenAI-Compatible 摘要润色设置（默认关闭）"
          subtitle="零 LLM 即可完整使用 UHL 接力与本地日报；启用后每次发送前仍强制弹窗由人类预览脱敏投影，失败自动静默回退确定性摘要。"
          actions={
            <ActionButton
              size="sm"
              variant="primary"
              disabled={updateMutation.isPending}
              onClick={() => void handleSaveRefiner()}
            >
              <Save className="h-3.5 w-3.5" />
              <span>保存润色设置</span>
            </ActionButton>
          }
        >
          <div className="space-y-4 text-xs">
            <label className="flex cursor-pointer items-center justify-between rounded-2xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3.5">
              <div>
                <div className="font-semibold">启用可选 OpenAI-Compatible 精炼润色</div>
                <div className="mt-0.5 text-[11px] text-[var(--loom-text-muted)]">
                  默认关闭；润色结果作为只读附加层展示，绝不覆盖原始 UHL 对象 ID。
                </div>
              </div>
              <input
                type="checkbox"
                checked={effectiveRefiner.enabled}
                onChange={(e) =>
                  setRefiner({ ...effectiveRefiner, enabled: e.target.checked })
                }
                className="h-4 w-4 accent-[var(--loom-accent)]"
              />
            </label>

            <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
              <label className="space-y-1">
                <span className="text-[11px] text-[var(--loom-text-muted)]">Base URL</span>
                <input
                  value={effectiveRefiner.baseUrl}
                  onChange={(e) =>
                    setRefiner({ ...effectiveRefiner, baseUrl: e.target.value })
                  }
                  placeholder="http://127.0.0.1:11434/v1"
                  className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2 font-mono text-xs"
                />
              </label>

              <label className="space-y-1">
                <span className="text-[11px] text-[var(--loom-text-muted)]">Model 标识</span>
                <input
                  value={effectiveRefiner.model}
                  onChange={(e) => setRefiner({ ...effectiveRefiner, model: e.target.value })}
                  placeholder="local-summary-8b"
                  className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2 font-mono text-xs"
                />
              </label>

              <label className="space-y-1">
                <span className="text-[11px] text-[var(--loom-text-muted)]">目的地别名</span>
                <input
                  value={effectiveRefiner.destinationAlias}
                  onChange={(e) =>
                    setRefiner({ ...effectiveRefiner, destinationAlias: e.target.value })
                  }
                  placeholder="local-ollama"
                  className="w-full rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-2 font-mono text-xs"
                />
              </label>
            </div>

            <div className="flex flex-wrap items-center gap-2 rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)]/70 p-3">
              <ToneBadge tone={isLoopbackPreview ? "success" : "warn"} dot>
                {isLoopbackPreview
                  ? "本机回环地址（数据不出机）"
                  : "非本机回环地址（须按工作区显式批准出机）"}
              </ToneBadge>
              <ToneBadge tone="info">
                <Lock className="h-3 w-3" />
                每次发送前强制人工预览确认
              </ToneBadge>
              <span className="text-[11px] text-[var(--loom-text-muted)]">
                API Key（如有）仅通过本机 OS 钥匙串托管，绝不写入配置明文、日志、UHL 或浏览器存储。
              </span>
            </div>
          </div>
        </PanelCard>
      )}

      {activeTab === "system" && data && (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
          <div className="lg:col-span-6">
            <PanelCard
              title="外观与窗口生命周期"
              subtitle="桌面端默认关窗即销毁 WebView 仅留零 WebView 托盘，保障极低日常常驻内存。"
            >
              <div className="space-y-3 text-xs">
                <label className="flex items-center justify-between gap-2">
                  <span>界面主题</span>
                  <select
                    value={themePreference}
                    onChange={(e) =>
                      void handleAppearancePatch({
                        theme: e.target.value as "system" | "dark" | "light"
                      })
                    }
                    className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-1.5 text-xs"
                  >
                    <option value="system">跟随系统自适应</option>
                    <option value="dark">深色开发工具主题</option>
                    <option value="light">浅色中性灰主题</option>
                  </select>
                </label>

                <label className="flex items-center justify-between gap-2">
                  <span>桌面关闭主窗口行为</span>
                  <select
                    value={data.appearance.closeWindowBehavior}
                    onChange={(e) =>
                      void handleAppearancePatch({
                        closeWindowBehavior: e.target.value as
                          | "destroy_webview_keep_tray"
                          | "minimize_to_tray"
                      })
                    }
                    className="rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] px-3 py-1.5 text-xs"
                  >
                    <option value="destroy_webview_keep_tray">
                      销毁 WebView 释放内存，仅保留托盘（推荐）
                    </option>
                    <option value="minimize_to_tray">隐藏窗口至托盘</option>
                  </select>
                </label>

                <label className="flex cursor-pointer items-center justify-between rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] p-3">
                  <div>
                    <div className="font-medium">Linux 零 WebView 浏览器兜底（ui.mode = browser）</div>
                    <div className="text-[11px] text-[var(--loom-text-muted)]">
                      遇到 Wayland + NVIDIA 下 WebKitGTK 异常时改用系统浏览器打开本机认证 WebUI。
                    </div>
                  </div>
                  <input
                    type="checkbox"
                    checked={data.appearance.linuxBrowserFallback}
                    onChange={(e) =>
                      void handleAppearancePatch({ linuxBrowserFallback: e.target.checked })
                    }
                    className="accent-[var(--loom-accent)]"
                  />
                </label>
              </div>
            </PanelCard>
          </div>

          <div className="lg:col-span-6">
            <PanelCard
              title="实时资源指示（按进程边界诚实分列）"
              subtitle="下方靶值标注为工程验收靶值，待四端实机测量核验。"
            >
              <div className="space-y-2.5 text-xs">
                <div className="flex items-center justify-between rounded-xl bg-[var(--loom-surface-subtle)] p-3">
                  <div>
                    <div className="flex items-center gap-1.5 font-semibold">
                      <Activity className="h-3.5 w-3.5 text-[var(--loom-success)]" />
                      Core Daemon (loom daemon)
                    </div>
                    <div className="text-[11px] text-[var(--loom-text-muted)]">
                      空闲靶值 &lt;40 MiB（上限 &lt;64 MiB）
                    </div>
                  </div>
                  <div className="text-right font-mono">
                    <div className="font-semibold">{data.resources.coreDaemonMiB.toFixed(1)} MiB</div>
                    <div className="text-[11px] text-[var(--loom-text-muted)]">
                      {data.resources.coreDaemonCpuPct.toFixed(1)}% CPU
                    </div>
                  </div>
                </div>

                <div className="flex items-center justify-between rounded-xl bg-[var(--loom-surface-subtle)] p-3">
                  <div>
                    <div className="font-semibold">Syncthing Sidecar</div>
                    <div className="text-[11px] text-[var(--loom-text-muted)]">
                      整栈（Core + Sidecar）空闲靶值 &lt;200 MiB
                    </div>
                  </div>
                  <div className="text-right font-mono">
                    <div className="font-semibold">
                      {data.resources.sidecarRunning
                        ? `${data.resources.sidecarMiB.toFixed(1)} MiB`
                        : "未运行 · 0 MiB"}
                    </div>
                    <div className="text-[11px] text-[var(--loom-text-muted)]">
                      {data.resources.sidecarRunning
                        ? `${data.resources.sidecarCpuPct.toFixed(1)}% CPU`
                        : "待机"}
                    </div>
                  </div>
                </div>

                <div className="flex items-center justify-between rounded-xl bg-[var(--loom-surface-subtle)] p-3">
                  <div>
                    <div className="font-semibold">当前 WebView 管理台窗口（瞬态）</div>
                    <div className="text-[11px] text-[var(--loom-text-muted)]">
                      关闭窗口即销毁回收，不计入常驻后台预算
                    </div>
                  </div>
                  <div className="font-mono font-semibold">
                    {Math.round(data.resources.webviewTransientMiB)} MiB
                  </div>
                </div>
              </div>
            </PanelCard>
          </div>
        </div>
      )}
    </div>
  );
}
