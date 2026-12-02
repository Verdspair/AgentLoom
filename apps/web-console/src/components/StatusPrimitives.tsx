import { Check, Copy, X } from "lucide-react";
import { useState, type ReactNode } from "react";
import { copyTextToClipboard } from "../lib/format";
import type { CaptureQuality, SyncStage } from "../types/loom";

export type BadgeTone = "neutral" | "accent" | "success" | "warn" | "danger" | "info";

const TONE_STYLES: Record<BadgeTone, string> = {
  neutral:
    "bg-[var(--loom-surface-subtle)] text-[var(--loom-text-secondary)] border-[var(--loom-border)]",
  accent:
    "bg-[var(--loom-accent-soft)] text-[var(--loom-accent-text)] border-[var(--loom-accent)]/25",
  success:
    "bg-[var(--loom-success-soft)] text-[var(--loom-success)] border-[var(--loom-success)]/25",
  warn: "bg-[var(--loom-warn-soft)] text-[var(--loom-warn)] border-[var(--loom-warn)]/30",
  danger:
    "bg-[var(--loom-danger-soft)] text-[var(--loom-danger)] border-[var(--loom-danger)]/30",
  info: "bg-[var(--loom-info-soft)] text-[var(--loom-info)] border-[var(--loom-info)]/25"
};

export function ToneBadge({
  tone = "neutral",
  dot = false,
  children,
  className = ""
}: {
  tone?: BadgeTone;
  dot?: boolean;
  children: ReactNode;
  className?: string;
}) {
  return (
    <span
      className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-xs font-medium leading-5 ${TONE_STYLES[tone]} ${className}`}
    >
      {dot && <span className="h-1.5 w-1.5 rounded-full bg-current" />}
      {children}
    </span>
  );
}

const SYNC_STAGE_META: Record<SyncStage, { label: string; tone: BadgeTone }> = {
  received: { label: "已接收", tone: "neutral" },
  encrypted_durable: { label: "密文持久副本", tone: "info" },
  authorized_closure_ready: { label: "授权且闭包就绪", tone: "accent" },
  verified_applied: { label: "已验证可恢复", tone: "success" }
};

export function SyncStageBadge({ stage }: { stage: SyncStage }) {
  const meta = SYNC_STAGE_META[stage];
  return (
    <ToneBadge tone={meta.tone} dot>
      {meta.label}
    </ToneBadge>
  );
}

const QUALITY_META: Record<CaptureQuality, { label: string; tone: BadgeTone }> = {
  sealed: { label: "sealed", tone: "success" },
  observed: { label: "observed", tone: "info" },
  partial: { label: "partial", tone: "warn" }
};

export function QualityBadge({ quality }: { quality: CaptureQuality }) {
  const meta = QUALITY_META[quality];
  return (
    <ToneBadge tone={meta.tone} className="font-mono text-[11px]">
      {meta.label}
    </ToneBadge>
  );
}

export function PanelCard({
  title,
  subtitle,
  actions,
  children,
  className = ""
}: {
  title?: string;
  subtitle?: string;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={`loom-surface rounded-2xl p-4 sm:p-5 ${className}`}>
      {(title || actions) && (
        <div className="mb-4 flex flex-wrap items-start justify-between gap-3">
          <div>
            {title && (
              <h2 className="text-sm font-semibold tracking-tight text-[var(--loom-text)] sm:text-base">
                {title}
              </h2>
            )}
            {subtitle && (
              <p className="mt-0.5 text-xs text-[var(--loom-text-muted)]">{subtitle}</p>
            )}
          </div>
          {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
        </div>
      )}
      {children}
    </section>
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
  title
}: {
  variant?: "primary" | "secondary" | "ghost" | "danger" | "success";
  size?: "sm" | "md";
  disabled?: boolean;
  onClick?: () => void;
  children: ReactNode;
  className?: string;
  type?: "button" | "submit";
  title?: string;
}) {
  const variantClasses: Record<string, string> = {
    primary:
      "bg-[var(--loom-accent)] text-white border-transparent hover:opacity-92 shadow-xs",
    secondary:
      "bg-[var(--loom-surface-subtle)] text-[var(--loom-text)] border-[var(--loom-border)] hover:bg-[var(--loom-surface-hover)]",
    ghost:
      "bg-transparent text-[var(--loom-text-secondary)] border-transparent hover:bg-[var(--loom-surface-subtle)]",
    danger:
      "bg-[var(--loom-danger-soft)] text-[var(--loom-danger)] border-[var(--loom-danger)]/30 hover:opacity-90",
    success:
      "bg-[var(--loom-success-soft)] text-[var(--loom-success)] border-[var(--loom-success)]/30 hover:opacity-90"
  };

  const sizeClasses = size === "sm" ? "px-2.5 py-1.5 text-xs gap-1.5" : "px-3.5 py-2 text-xs sm:text-sm gap-2";

  return (
    <button
      type={type}
      title={title}
      disabled={disabled}
      onClick={onClick}
      className={`inline-flex cursor-pointer items-center justify-center rounded-xl border font-medium transition-all disabled:cursor-not-allowed disabled:opacity-45 ${variantClasses[variant]} ${sizeClasses} ${className}`}
    >
      {children}
    </button>
  );
}

export function CopyActionButton({
  text,
  label = "复制",
  copiedLabel = "已复制",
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
      <span>{copied ? copiedLabel : label}</span>
    </ActionButton>
  );
}

export function ModalDialog({
  open,
  title,
  subtitle,
  onClose,
  children,
  maxWidthClass = "max-w-2xl"
}: {
  open: boolean;
  title: string;
  subtitle?: string;
  onClose: () => void;
  children: ReactNode;
  maxWidthClass?: string;
}) {
  if (!open) {
    return null;
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-[2px]"
      onClick={onClose}
    >
      <div
        className={`loom-surface loom-scrollbar max-h-[88vh] w-full overflow-y-auto rounded-2xl p-5 shadow-2xl ${maxWidthClass}`}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="mb-4 flex items-start justify-between gap-3 border-b border-[var(--loom-border)] pb-3">
          <div>
            <h3 className="text-base font-semibold text-[var(--loom-text)]">{title}</h3>
            {subtitle && (
              <p className="mt-0.5 text-xs text-[var(--loom-text-muted)]">{subtitle}</p>
            )}
          </div>
          <button
            type="button"
            onClick={onClose}
            className="cursor-pointer rounded-lg p-1.5 text-[var(--loom-text-muted)] hover:bg-[var(--loom-surface-subtle)] hover:text-[var(--loom-text)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        {children}
      </div>
    </div>
  );
}
