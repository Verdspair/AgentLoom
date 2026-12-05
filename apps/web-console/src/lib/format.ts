export type RelativeTimeLocale = "zh-CN" | "en";

export function formatBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  const kb = bytes / 1024;
  if (kb < 1024) {
    return `${kb.toFixed(1)} KB`;
  }
  const mb = kb / 1024;
  if (mb < 1024) {
    return `${mb.toFixed(1)} MB`;
  }
  return `${(mb / 1024).toFixed(2)} GB`;
}

export function formatMegabytes(mb: number): string {
  if (mb >= 1024) {
    return `${(mb / 1024).toFixed(2)} GB`;
  }
  return `${mb.toFixed(0)} MB`;
}

export function shortDigest(digest: string, keep = 10): string {
  if (digest.length <= keep + 10) {
    return digest;
  }
  const prefix = digest.startsWith("sha256:") ? "sha256:" : "";
  const body = prefix ? digest.slice(7) : digest;
  return `${prefix}${body.slice(0, keep)}...`;
}

export function formatRelativeIso(iso: string, locale: RelativeTimeLocale = "zh-CN"): string {
  const parsed = Date.parse(iso);
  if (Number.isNaN(parsed)) {
    return iso;
  }
  const diffSec = Math.max(0, Math.floor((Date.now() - parsed) / 1000));
  if (diffSec < 15) {
    return locale === "en" ? "just now" : "刚刚";
  }
  if (diffSec < 60) {
    return locale === "en" ? `${diffSec}s ago` : `${diffSec} 秒前`;
  }
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) {
    return locale === "en" ? `${diffMin}m ago` : `${diffMin} 分钟前`;
  }
  const diffHours = Math.floor(diffMin / 60);
  if (diffHours < 24) {
    return locale === "en" ? `${diffHours}h ago` : `${diffHours} 小时前`;
  }
  const diffDays = Math.floor(diffHours / 24);
  return locale === "en" ? `${diffDays}d ago` : `${diffDays} 天前`;
}

export async function copyTextToClipboard(text: string): Promise<boolean> {
  if (typeof navigator !== "undefined" && navigator.clipboard && navigator.clipboard.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      return false;
    }
  }
  return false;
}
