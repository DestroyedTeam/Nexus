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

const MS_PER_DAY = 86_400_000;

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

function isValidTimestamp(timestampMs: number): boolean {
  return typeof timestampMs === "number" && Number.isFinite(timestampMs) && timestampMs > 0;
}

/**
 * Exact local calendar day difference (`nowDate - targetDate`), immune to DST transitions.
 * Returns 0 for same local calendar day, 1 for yesterday, 2 for two days ago, etc.
 */
function localCalendarDayDiff(target: Date, now: Date): number {
  const targetUtcDay = Date.UTC(target.getFullYear(), target.getMonth(), target.getDate());
  const nowUtcDay = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
  return Math.round((nowUtcDay - targetUtcDay) / MS_PER_DAY);
}

function formatEnglish12HourTime(hour: number, minute: number): string {
  const suffix = hour >= 12 ? "PM" : "AM";
  const hour12 = hour % 12 === 0 ? 12 : hour % 12;
  return `${hour12}:${pad2(minute)} ${suffix}`;
}

/**
 * Map a 24-hour local hour (0-23) to its Chinese day period label:
 * 0-5 凌晨, 6-8 早上, 9-11 上午, 12-13 中午, 14-17 下午, 18-23 晚上.
 */
export function formatChineseDayPeriod(hour: number): string {
  const normalized = ((Math.floor(hour) % 24) + 24) % 24;
  if (normalized <= 5) return "凌晨";
  if (normalized <= 8) return "早上";
  if (normalized <= 11) return "上午";
  if (normalized <= 13) return "中午";
  if (normalized <= 17) return "下午";
  return "晚上";
}

/**
 * Format a compact, human-readable relative timestamp for the sidebar session list.
 * Uses the local browser timezone and accepts an explicit `nowMs` for deterministic tests.
 *
 * Buckets:
 * - < 60s: `刚刚` / `Just now`
 * - < 60m: `${mins}分钟前` / `${mins}m ago`
 * - Same local calendar day: `${hours}小时前` / `${hours}h ago`
 * - Yesterday (diffDays === 1): `昨天` / `Yesterday`
 * - 2..7 calendar days ago: `${diffDays}天前` / `${diffDays}d ago`
 * - > 7 calendar days ago (same year): `MM/DD` / `Dec 1`
 * - > 7 calendar days ago (other year): `YYYY/MM/DD` / `2025-12-01`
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
  const diffDays = localCalendarDayDiff(tsDate, nowDate);

  if (diffMs >= -60_000 && diffMs < 60_000) {
    return isEn ? "Just now" : "刚刚";
  }

  if (diffMs >= 60_000 && diffMs < 3_600_000) {
    const mins = Math.floor(diffMs / 60_000);
    return isEn ? `${mins}m ago` : `${mins}分钟前`;
  }

  if (diffDays === 0 && diffMs >= 3_600_000) {
    const hours = Math.floor(diffMs / 3_600_000);
    return isEn ? `${hours}h ago` : `${hours}小时前`;
  }

  if (diffDays === 1) {
    return isEn ? "Yesterday" : "昨天";
  }

  if (diffDays >= 2 && diffDays <= 7) {
    return isEn ? `${diffDays}d ago` : `${diffDays}天前`;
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
  const diffDays = localCalendarDayDiff(tsDate, nowDate);

  if (diffDays === 0) {
    return isEn ? "Today" : "今天";
  }
  if (diffDays === 1) {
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
 * Format a detailed message timestamp with Chinese day-period or English 12-hour clock,
 * adapting cleanly for today, yesterday, same-year, and cross-year messages.
 *
 * Examples (zh-CN):
 * - Today: `下午 15:12`, `晚上 21:42`, `早上 08:05`
 * - Yesterday: `昨天 下午 15:12`
 * - Same year: `12月7日 晚上 21:42`
 * - Different year: `2025年12月7日 晚上 21:42`
 *
 * Examples (en-US):
 * - Today: `3:12 PM`
 * - Yesterday: `Yesterday 3:12 PM`
 * - Same year: `Dec 7, 9:42 PM`
 * - Different year: `Dec 7, 2025, 9:42 PM`
 */
export function formatMessageTime(
  timestampMs: number,
  locale: Locale = "zh-CN",
  nowMs: number = Date.now()
): string {
  if (!isValidTimestamp(timestampMs)) return "";
  const isEn = locale === "en-US";
  const effectiveNow = Number.isFinite(nowMs) ? nowMs : Date.now();
  const tsDate = new Date(timestampMs);
  const nowDate = new Date(effectiveNow);
  const diffDays = localCalendarDayDiff(tsDate, nowDate);

  const year = tsDate.getFullYear();
  const monthIndex = tsDate.getMonth();
  const month = monthIndex + 1;
  const day = tsDate.getDate();
  const hour = tsDate.getHours();
  const minute = tsDate.getMinutes();

  if (isEn) {
    const time12 = formatEnglish12HourTime(hour, minute);
    if (diffDays === 0) return time12;
    if (diffDays === 1) return `Yesterday ${time12}`;
    if (year === nowDate.getFullYear()) {
      return `${EN_MONTHS_SHORT[monthIndex]} ${day}, ${time12}`;
    }
    return `${EN_MONTHS_SHORT[monthIndex]} ${day}, ${year}, ${time12}`;
  }

  const period = formatChineseDayPeriod(hour);
  const hhmm = `${pad2(hour)}:${pad2(minute)}`;
  if (diffDays === 0) return `${period} ${hhmm}`;
  if (diffDays === 1) return `昨天 ${period} ${hhmm}`;
  if (year === nowDate.getFullYear()) {
    return `${month}月${day}日 ${period} ${hhmm}`;
  }
  return `${year}年${month}月${day}日 ${period} ${hhmm}`;
}

/**
 * Format a detailed full date-time with Chinese day period or English 12-hour clock
 * (used for legacy session `.nx-legacy-activity-pill` and `SessionDetailCard`).
 *
 * Examples:
 * - zh-CN: `2026年12月7日 晚上 21:42`
 * - en-US: `Dec 7, 2026, 9:42 PM`
 */
export function formatDetailedDateTime(timestampMs: number, locale: Locale): string {
  if (!isValidTimestamp(timestampMs)) return "";
  const d = new Date(timestampMs);
  const year = d.getFullYear();
  const monthIndex = d.getMonth();
  const month = monthIndex + 1;
  const day = d.getDate();
  const hour = d.getHours();
  const minute = d.getMinutes();

  if (locale === "en-US") {
    return `${EN_MONTHS_SHORT[monthIndex]} ${day}, ${year}, ${formatEnglish12HourTime(hour, minute)}`;
  }

  const period = formatChineseDayPeriod(hour);
  return `${year}年${month}月${day}日 ${period} ${pad2(hour)}:${pad2(minute)}`;
}
