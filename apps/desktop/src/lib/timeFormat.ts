import type { Locale } from "./i18n";

const EN_MONTHS_SHORT = [
  "Jan",
  "Feb",
  "Mar",
  "Apr",
  "May",
  "Jun",
  "Jul",
  "Aug",
  "Sep",
  "Oct",
  "Nov",
  "Dec",
] as const;

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

function isValidTimestamp(timestampMs: number): boolean {
  return typeof timestampMs === "number" && Number.isFinite(timestampMs) && timestampMs > 0;
}

function isSameLocalDay(a: Date, b: Date): boolean {
  return (
    a.getFullYear() === b.getFullYear() &&
    a.getMonth() === b.getMonth() &&
    a.getDate() === b.getDate()
  );
}

function isLocalYesterday(target: Date, now: Date): boolean {
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
  return isSameLocalDay(target, yesterday);
}

/**
 * Format a compact, human-readable relative timestamp for the sidebar session list.
 * Uses the local browser timezone and accepts an explicit `nowMs` for deterministic tests.
 */
export function formatSessionRelativeTime(
  timestampMs: number,
  locale: Locale,
  nowMs: number = Date.now()
): string {
  if (!isValidTimestamp(timestampMs)) return "";
  const isEn = locale === "en-US";
  const effectiveNow = Number.isFinite(nowMs) ? nowMs : Date.now();
  const diffMs = effectiveNow - timestampMs;
  const tsDate = new Date(timestampMs);
  const nowDate = new Date(effectiveNow);

  if (diffMs >= -60_000 && diffMs < 60_000) {
    return isEn ? "Just now" : "刚刚";
  }

  if (diffMs >= 60_000 && diffMs < 3_600_000) {
    const mins = Math.floor(diffMs / 60_000);
    return isEn ? `${mins}m ago` : `${mins}分钟前`;
  }

  if (diffMs >= 3_600_000 && diffMs < 86_400_000 && isSameLocalDay(tsDate, nowDate)) {
    const hours = Math.floor(diffMs / 3_600_000);
    return isEn ? `${hours}h ago` : `${hours}小时前`;
  }

  if (isLocalYesterday(tsDate, nowDate)) {
    return isEn ? "Yesterday" : "昨天";
  }

  const year = tsDate.getFullYear();
  const monthIndex = tsDate.getMonth();
  const month = monthIndex + 1;
  const day = tsDate.getDate();

  if (year === nowDate.getFullYear()) {
    return isEn ? `${EN_MONTHS_SHORT[monthIndex]} ${day}` : `${pad2(month)}/${pad2(day)}`;
  }

  return isEn
    ? `${year}-${pad2(month)}-${pad2(day)}`
    : `${year}/${pad2(month)}/${pad2(day)}`;
}

/**
 * Format a local full date-time string: `YYYY-MM-DD HH:mm` (or `YYYY-MM-DD HH:mm:ss`).
 */
export function formatFullDateTime(timestampMs: number, includeSeconds = false): string {
  if (!isValidTimestamp(timestampMs)) return "";
  const d = new Date(timestampMs);
  const base = `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(
    d.getHours()
  )}:${pad2(d.getMinutes())}`;
  return includeSeconds ? `${base}:${pad2(d.getSeconds())}` : base;
}

/**
 * Local calendar day key `YYYY-MM-DD` used for detecting cross-day boundaries.
 */
export function getLocalDayKey(timestampMs: number): string {
  if (!isValidTimestamp(timestampMs)) return "";
  const d = new Date(timestampMs);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
}

/**
 * Format a centered conversation date timeline divider label (`今天` / `昨天` / `2026年12月7日`
 * or `Today` / `Yesterday` / `Dec 7, 2026`).
 */
export function formatDateDividerLabel(
  timestampMs: number,
  locale: Locale,
  nowMs: number = Date.now()
): string {
  if (!isValidTimestamp(timestampMs)) return "";
  const isEn = locale === "en-US";
  const effectiveNow = Number.isFinite(nowMs) ? nowMs : Date.now();
  const tsDate = new Date(timestampMs);
  const nowDate = new Date(effectiveNow);

  if (isSameLocalDay(tsDate, nowDate)) {
    return isEn ? "Today" : "今天";
  }
  if (isLocalYesterday(tsDate, nowDate)) {
    return isEn ? "Yesterday" : "昨天";
  }

  const year = tsDate.getFullYear();
  const monthIndex = tsDate.getMonth();
  const day = tsDate.getDate();
  return isEn
    ? `${EN_MONTHS_SHORT[monthIndex]} ${day}, ${year}`
    : `${year}年${monthIndex + 1}月${day}日`;
}

/**
 * Format a compact local 24-hour message timestamp: `HH:mm`.
 */
export function formatMessageTime(timestampMs: number): string {
  if (!isValidTimestamp(timestampMs)) return "";
  const d = new Date(timestampMs);
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}
