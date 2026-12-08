import { Check, Copy, HelpCircle, X } from "lucide-react";
import { useState, type ReactNode } from "react";
import { copyTextToClipboard } from "../lib/format";
import { translate, useI18n, type ResolvedLocale } from "../lib/i18n";
import type { SessionStatus } from "../types/loom";

export type StatusTone = "neutral" | "success" | "warn" | "danger" | "info";

const DOT_COLORS: Record<StatusTone, string> = {
  neutral: "bg-[var(--loom-text-muted)]",
  success: "bg-[var(--loom-success)]",
  warn: "bg-[var(--loom-warn)]",
  danger: "bg-[var(--loom-danger)]",
  info: "bg-[var(--loom-info)]"
};

const TEXT_COLORS: Record<StatusTone, string> = {
  neutral: "text-[var(--loom-text-muted)]",
  success: "text-[var(--loom-success)]",
  warn: "text-[var(--loom-warn)]",
  danger: "text-[var(--loom-danger)]",
  info: "text-[var(--loom-info)]"
};

export function StatusDot({
  tone = "neutral",
  label,
  className = ""
}: {
  tone?: StatusTone;
  label?: string;
  className?: string;
}) {
  return (
    <span className={`inline-flex items-center gap-1.5 text-[13px] ${className}`}>
      <span className={`h-2 w-2 shrink-0 rounded-full ${DOT_COLORS[tone]}`} />
      {label && <span className={tone === "neutral" ? "text-[var(--loom-text-muted)]" : TEXT_COLORS[tone]}>{label}</span>}
    </span>
  );
}

export function sessionStatusMeta(
  status: SessionStatus,
  locale: ResolvedLocale = "zh-CN"
): { label: string; tone: StatusTone } {
  switch (status) {
    case "ready":
      return { label: translate(locale, "status.ready"), tone: "success" };
    case "queued_apply":
      return { label: translate(locale, "status.queued_apply"), tone: "info" };
    case "forked":
      return { label: translate(locale, "status.forked"), tone: "warn" };
    case "blocked":
      return { label: translate(locale, "status.blocked"), tone: "neutral" };
  }
}

export function InfoTooltip({ text, label, align = "left" }: { text: string; label?: string; align?: "left" | "right" }) {
  const [hovered, setHovered] = useState(false);
  const [pinned, setPinned] = useState(false);
  const open = hovered || pinned;
  return (
    <span
      className="relative inline-flex items-center"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
    >
      <button
        type="button"
        aria-label={label ?? text}
        onFocus={() => setHovered(true)}
        onBlur={() => {
          setHovered(false);
          setPinned(false);
        }}
        onClick={(e) => {
          e.stopPropagation();
          setPinned((v) => !v);
        }}
        className="inline-flex h-4 w-4 cursor-pointer items-center justify-center rounded-full text-[var(--loom-text-muted)] transition-colors hover:text-[var(--loom-text)] focus:text-[var(--loom-text)] focus:outline-none"
      >
        <HelpCircle className="h-3.5 w-3.5" />
      </button>
      {open && (
        <span
          role="tooltip"
          className={`pointer-events-none absolute top-full z-50 mt-2 w-60 max-w-[75vw] rounded-lg border border-[var(--loom-border)] bg-[var(--loom-surface)] px-3 py-2 text-left text-xs leading-relaxed font-normal text-[var(--loom-text-secondary)] shadow-lg ${align === "right" ? "right-0" : "left-0"}`}
        >
          {text}
        </span>
      )}
    </span>
  );
}

export function SegmentedControl<T extends string>({
  options,
  value,
  onChange,
  size = "md",
  fullWidth = false,
  className = ""
}: {
  options: Array<{ value: T; label: string; count?: number; disabled?: boolean }>;
  value: T;
  onChange: (next: T) => void;
  size?: "sm" | "md";
  fullWidth?: boolean;
  className?: string;
}) {
  const pad = size === "sm" ? "px-2.5 py-1 text-xs" : "px-3 py-1.5 text-[13px]";
  return (
    <div
      className={`${fullWidth ? "flex w-full" : "inline-flex"} flex-wrap items-center gap-0.5 rounded-lg bg-[var(--loom-surface-subtle)] p-0.5 ${className}`}
    >
      {options.map((opt) => {
        const active = opt.value === value;
        return (
          <button
            key={opt.value}
            type="button"
            disabled={opt.disabled}
            onClick={() => {
              if (!opt.disabled) {
                onChange(opt.value);
              }
            }}
            className={`${fullWidth ? "min-h-[44px] flex-1 justify-center sm:min-h-[32px]" : ""} inline-flex items-center gap-1.5 rounded-md font-medium transition-all ${pad} ${
              opt.disabled
                ? "cursor-not-allowed text-[var(--loom-text-muted)] opacity-45"
                : active
                  ? "cursor-pointer bg-[var(--loom-surface)] text-[var(--loom-text)] ring-1 ring-[var(--loom-border-strong)] shadow-xs"
                  : "cursor-pointer text-[var(--loom-text-secondary)] hover:text-[var(--loom-text)]"
            }`}
          >
            <span className="truncate">{opt.label}</span>
            {opt.count !== undefined && opt.count > 0 && (
              <span className="text-xs text-[var(--loom-text-muted)]">{opt.count}</span>
            )}
          </button>
        );
      })}
    </div>
  );
}

export function ToggleSwitch({
  checked,
  onChange,
  disabled = false,
  ariaLabel
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
  ariaLabel?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full transition-colors disabled:cursor-not-allowed disabled:opacity-45 ${
        checked ? "bg-[var(--loom-accent)]" : "bg-[var(--loom-border-strong)]"
      }`}
    >
      <span
        className={`inline-block h-3.5 w-3.5 rounded-full bg-white shadow-xs transition-transform ${
          checked ? "translate-x-[18px]" : "translate-x-[3px]"
        }`}
      />
    </button>
  );
}

export function ActionButton({
  variant = "secondary",
  size = "md",
  disabled = false,
  onClick,
  children,
  className = "",
  type = "button",
  title,
  "aria-label": ariaLabel
}: {
  variant?: "primary" | "secondary" | "ghost" | "danger";
  size?: "sm" | "md";
  disabled?: boolean;
  onClick?: () => void;
  children: ReactNode;
  className?: string;
  type?: "button" | "submit";
  title?: string;
  "aria-label"?: string;
}) {
  const variantClasses: Record<string, string> = {
    primary:
      "bg-[var(--loom-primary-bg)] text-[var(--loom-primary-text)] border-transparent hover:bg-[var(--loom-primary-hover)]",
    secondary:
      "bg-[var(--loom-surface)] text-[var(--loom-text)] border-[var(--loom-border)] hover:bg-[var(--loom-surface-subtle)]",
    ghost:
      "bg-transparent text-[var(--loom-text-secondary)] border-transparent hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)]",
    danger:
      "bg-transparent text-[var(--loom-danger)] border-[var(--loom-border)] hover:bg-[var(--loom-danger-soft)] hover:border-transparent"
  };

  const sizeClasses =
    size === "sm" ? "h-8 px-2.5 text-xs gap-1.5" : "h-9 px-3.5 text-[13px] gap-1.5";

  return (
    <button
      type={type}
      title={title}
      aria-label={ariaLabel}
      disabled={disabled}
      onClick={onClick}
      className={`inline-flex shrink-0 cursor-pointer items-center justify-center rounded-lg border font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-40 ${variantClasses[variant]} ${sizeClasses} ${className}`}
    >
      {children}
    </button>
  );
}

export function CopyActionButton({
  text,
  label,
  copiedLabel,
  variant = "secondary",
  size = "sm",
  onCopied
}: {
  text: string;
  label?: string;
  copiedLabel?: string;
  variant?: "primary" | "secondary" | "ghost";
  size?: "sm" | "md";
  onCopied?: () => void;
}) {
  const { t } = useI18n();
  const resolvedLabel = label ?? t("common.copy");
  const resolvedCopiedLabel = copiedLabel ?? t("common.copied");
  const [copied, setCopied] = useState(false);

  const handleCopy = async () => {
    await copyTextToClipboard(text);
    setCopied(true);
    onCopied?.();
    setTimeout(() => setCopied(false), 1800);
  };

  return (
    <ActionButton variant={variant} size={size} onClick={() => void handleCopy()}>
      {copied ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
      <span>{copied ? resolvedCopiedLabel : resolvedLabel}</span>
    </ActionButton>
  );
}

export function EmptyState({
  message,
  action
}: {
  message: string;
  action?: ReactNode;
}) {
  return (
    <div className="flex flex-col items-center justify-center gap-4 py-16 text-center">
      <p className="text-sm text-[var(--loom-text-muted)]">{message}</p>
      {action}
    </div>
  );
}

export function ModalDialog({
  open,
  title,
  onClose,
  children,
  maxWidthClass = "max-w-2xl"
}: {
  open: boolean;
  title: string;
  onClose: () => void;
  children: ReactNode;
  maxWidthClass?: string;
}) {
  const { t } = useI18n();
  if (!open) {
    return null;
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[2px]"
      onClick={onClose}
    >
      <div
        className={`loom-surface loom-scrollbar max-h-[85vh] w-full overflow-y-auto rounded-xl p-6 shadow-xl ${maxWidthClass}`}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="mb-5 flex items-center justify-between gap-4">
          <h3 className="text-base font-semibold text-[var(--loom-text)]">{title}</h3>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("common.close")}
            className="cursor-pointer rounded-md p-1 text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        {children}
      </div>
    </div>
  );
}
