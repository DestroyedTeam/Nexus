import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { App, failCurrentTurn, sealCancelledTurn } from "../App";
import {
  ConversationCanvas,
  type ConversationCanvasProps,
  type ConversationMessage,
} from "../components/ConversationCanvas";
import { SessionDetailCard } from "../components/SessionDetailCard";
import { SidebarNav, type SidebarNavProps } from "../components/SidebarNav";
import { DICTIONARIES } from "../lib/i18n";
import { nexusBridge } from "../lib/tauriBridge";
import {
  formatChineseDayPeriod,
  formatDateDividerLabel,
  formatDetailedDateTime,
  formatFullDateTime,
  formatMessageTime,
  formatSessionRelativeTime,
  getLocalDayKey,
} from "../lib/timeFormat";
import type { ProjectRecord, SessionSummary } from "../lib/wireProtocol";

function localMs(
  year: number,
  month1Based: number,
  day: number,
  hour = 0,
  minute = 0,
  second = 0
): number {
  return new Date(year, month1Based - 1, day, hour, minute, second, 0).getTime();
}

function makeCanvasProps(
  overrides: Partial<ConversationCanvasProps> = {}
): ConversationCanvasProps {
  return {
    dict: DICTIONARIES["zh-CN"],
    sessionId: "ses_timeline_01",
    sessionStatus: "idle",
    projectName: "nexus",
    projectRootPath: "/workspace/nexus",
    branchLabel: "main",
    messages: [],
    toolTraces: [],
    stagedBatches: [],
    pendingQuestions: [],
    answeredQuestionIds: [],
    plugins: [],
    skills: [],
    queuedPrompts: [],
    activePlan: null,
    todoSteps: [],
    selectedModel: "group/chatgpt-auto",
    permissionMode: "ask",
    fontSizePx: 14,
    rwiModeEnabled: false,
    rwiStatus: null,
    composerInputRef: createRef<HTMLTextAreaElement>(),
    onSelectModel: vi.fn(),
    onSelectPermissionMode: vi.fn(),
    onToggleRwiMode: vi.fn(),
    onSubmitPrompt: vi.fn().mockResolvedValue(undefined),
    onCancelTurn: vi.fn().mockResolvedValue(undefined),
    onSteerTurn: vi.fn().mockResolvedValue(undefined),
    onQueuePrompt: vi.fn().mockResolvedValue(undefined),
    onEditQueuedPrompt: vi.fn().mockResolvedValue(undefined),
    onCancelQueuedPrompt: vi.fn().mockResolvedValue(undefined),
    onReorderQueuedPrompt: vi.fn().mockResolvedValue(undefined),
    onPromoteQueuedPrompt: vi.fn().mockResolvedValue(undefined),
    onApprovePlan: vi.fn().mockResolvedValue(undefined),
    onRejectPlan: vi.fn().mockResolvedValue(undefined),
    onPinAnnotation: vi.fn().mockResolvedValue(undefined),
    onUndoLastTurn: vi.fn().mockResolvedValue(undefined),
    onForkAtMessage: vi.fn(),
    onCopyCliRelay: vi.fn(),
    onInspectDiffBatch: vi.fn(),
    onRollbackDiffBatch: vi.fn().mockResolvedValue(undefined),
    onAnswerUserQuestion: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

function makeSidebarProps(overrides: Partial<SidebarNavProps> = {}): SidebarNavProps {
  const project: ProjectRecord = {
    project_id: "prj_01",
    name: "nexus",
    root_path: "/workspace/nexus",
    git_branch: "main",
    updated_at_ms: localMs(2026, 12, 9, 10, 0, 0),
  };
  return {
    collapsed: false,
    widthPx: 252,
    dict: DICTIONARIES["zh-CN"],
    locale: "zh-CN",
    themePreference: "dark",
    transportMode: "live_uds",
    projects: [project],
    sections: [],
    sessions: [],
    sessionMetaById: {},
    activeSessionId: "",
    searchInputRef: createRef<HTMLInputElement>(),
    onToggleSidebar: vi.fn(),
    onSelectSession: vi.fn(),
    onCreateSession: vi.fn(),
    onForkSession: vi.fn(),
    onTogglePinSession: vi.fn(),
    onMoveSessionToSection: vi.fn(),
    onCreateSection: vi.fn().mockResolvedValue(undefined),
    onToggleSectionCollapse: vi.fn(),
    onOpenMarketplace: vi.fn(),
    onOpenRag: vi.fn(),
    onOpenSettings: vi.fn(),
    onToggleLocale: vi.fn(),
    onSelectTheme: vi.fn(),
    ...overrides,
  };
}

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("v0.2.7 G11-H Refined 7-Day Relative & Detailed Period Timestamps + V6 Zero Fabrication", () => {
  describe("1. timeFormat.ts bilingual utilities", () => {
    const now = localMs(2026, 12, 9, 15, 30, 0);

    it("returns empty string for 0, negative, or NaN timestamps across all formatters", () => {
      for (const bad of [0, -1, -999999, Number.NaN]) {
        expect(formatSessionRelativeTime(bad, "zh-CN", now)).toBe("");
        expect(formatSessionRelativeTime(bad, "en-US", now)).toBe("");
        expect(formatFullDateTime(bad)).toBe("");
        expect(formatFullDateTime(bad, true)).toBe("");
        expect(getLocalDayKey(bad)).toBe("");
        expect(formatDateDividerLabel(bad, "zh-CN", now)).toBe("");
        expect(formatDateDividerLabel(bad, "en-US", now)).toBe("");
        expect(formatMessageTime(bad, "zh-CN", now)).toBe("");
        expect(formatMessageTime(bad, "en-US", now)).toBe("");
        expect(formatDetailedDateTime(bad, "zh-CN")).toBe("");
        expect(formatDetailedDateTime(bad, "en-US")).toBe("");
      }
    });

    it("formats all 7-day relative buckets accurately in zh-CN and en-US", () => {
      const justNow = now - 30_000;
      const fiveMinsAgo = now - 5 * 60_000;
      const twoHoursAgo = now - 2 * 3_600_000;
      const yesterdayEvening = localMs(2026, 12, 8, 22, 15, 0);
      const twoDaysAgo = localMs(2026, 12, 7, 9, 5, 0);
      const threeDaysAgo = localMs(2026, 12, 6, 18, 0, 0);
      const sevenDaysAgo = localMs(2026, 12, 2, 11, 20, 0);
      const eightDaysAgoSameYear = localMs(2026, 12, 1, 14, 0, 0);
      const prevYear = localMs(2025, 12, 1, 9, 5, 0);

      expect(formatSessionRelativeTime(justNow, "zh-CN", now)).toBe("刚刚");
      expect(formatSessionRelativeTime(justNow, "en-US", now)).toBe("Just now");

      expect(formatSessionRelativeTime(fiveMinsAgo, "zh-CN", now)).toBe("5分钟前");
      expect(formatSessionRelativeTime(fiveMinsAgo, "en-US", now)).toBe("5m ago");

      expect(formatSessionRelativeTime(twoHoursAgo, "zh-CN", now)).toBe("2小时前");
      expect(formatSessionRelativeTime(twoHoursAgo, "en-US", now)).toBe("2h ago");

      expect(formatSessionRelativeTime(yesterdayEvening, "zh-CN", now)).toBe("昨天");
      expect(formatSessionRelativeTime(yesterdayEvening, "en-US", now)).toBe("Yesterday");

      // Cross-midnight <24h (e.g. 00:30 today vs 23:00 yesterday) resolves to Yesterday, not hours
      const earlyToday = localMs(2026, 12, 9, 0, 30, 0);
      const lateYesterday = localMs(2026, 12, 8, 23, 0, 0);
      expect(formatSessionRelativeTime(lateYesterday, "zh-CN", earlyToday)).toBe("昨天");
      expect(formatSessionRelativeTime(lateYesterday, "en-US", earlyToday)).toBe("Yesterday");

      // 2..7 calendar days ago -> N天前 / Nd ago
      expect(formatSessionRelativeTime(twoDaysAgo, "zh-CN", now)).toBe("2天前");
      expect(formatSessionRelativeTime(twoDaysAgo, "en-US", now)).toBe("2d ago");
      expect(formatSessionRelativeTime(threeDaysAgo, "zh-CN", now)).toBe("3天前");
      expect(formatSessionRelativeTime(threeDaysAgo, "en-US", now)).toBe("3d ago");
      expect(formatSessionRelativeTime(sevenDaysAgo, "zh-CN", now)).toBe("7天前");
      expect(formatSessionRelativeTime(sevenDaysAgo, "en-US", now)).toBe("7d ago");

      // > 7 days ago -> MM/DD (same year) or YYYY/MM/DD (other year)
      expect(formatSessionRelativeTime(eightDaysAgoSameYear, "zh-CN", now)).toBe("12/01");
      expect(formatSessionRelativeTime(eightDaysAgoSameYear, "en-US", now)).toBe("Dec 1");

      expect(formatSessionRelativeTime(prevYear, "zh-CN", now)).toBe("2025/12/01");
      expect(formatSessionRelativeTime(prevYear, "en-US", now)).toBe("2025-12-01");
    });

    it("maps all 6 Chinese day periods accurately across 00-23 hours", () => {
      expect(formatChineseDayPeriod(0)).toBe("凌晨");
      expect(formatChineseDayPeriod(5)).toBe("凌晨");
      expect(formatChineseDayPeriod(6)).toBe("早上");
      expect(formatChineseDayPeriod(8)).toBe("早上");
      expect(formatChineseDayPeriod(9)).toBe("上午");
      expect(formatChineseDayPeriod(11)).toBe("上午");
      expect(formatChineseDayPeriod(12)).toBe("中午");
      expect(formatChineseDayPeriod(13)).toBe("中午");
      expect(formatChineseDayPeriod(14)).toBe("下午");
      expect(formatChineseDayPeriod(17)).toBe("下午");
      expect(formatChineseDayPeriod(18)).toBe("晚上");
      expect(formatChineseDayPeriod(23)).toBe("晚上");
    });

    it("formats detailed message timestamps across today, yesterday, same-year, and cross-year in zh-CN & en-US", () => {
      const todayEarly = localMs(2026, 12, 9, 0, 5, 0);
      const todayMorning = localMs(2026, 12, 9, 8, 5, 0);
      const todayNoon = localMs(2026, 12, 9, 12, 30, 0);
      const todayAfternoon = localMs(2026, 12, 9, 15, 12, 0);
      const yesterdayAfternoon = localMs(2026, 12, 8, 15, 12, 0);
      const sameYearEvening = localMs(2026, 12, 7, 21, 42, 0);
      const crossYearEvening = localMs(2025, 12, 7, 21, 42, 0);

      // zh-CN (and default locale)
      expect(formatMessageTime(todayEarly, "zh-CN", now)).toBe("凌晨 00:05");
      expect(formatMessageTime(todayMorning, "zh-CN", now)).toBe("早上 08:05");
      expect(formatMessageTime(todayNoon, "zh-CN", now)).toBe("中午 12:30");
      expect(formatMessageTime(todayAfternoon, "zh-CN", now)).toBe("下午 15:12");
      expect(formatMessageTime(todayAfternoon, undefined, now)).toBe("下午 15:12");
      expect(formatMessageTime(yesterdayAfternoon, "zh-CN", now)).toBe("昨天 下午 15:12");
      expect(formatMessageTime(sameYearEvening, "zh-CN", now)).toBe("12月7日 晚上 21:42");
      expect(formatMessageTime(crossYearEvening, "zh-CN", now)).toBe("2025年12月7日 晚上 21:42");

      // en-US 12-hour clock
      expect(formatMessageTime(todayEarly, "en-US", now)).toBe("12:05 AM");
      expect(formatMessageTime(todayMorning, "en-US", now)).toBe("8:05 AM");
      expect(formatMessageTime(todayNoon, "en-US", now)).toBe("12:30 PM");
      expect(formatMessageTime(todayAfternoon, "en-US", now)).toBe("3:12 PM");
      expect(formatMessageTime(yesterdayAfternoon, "en-US", now)).toBe("Yesterday 3:12 PM");
      expect(formatMessageTime(sameYearEvening, "en-US", now)).toBe("Dec 7, 9:42 PM");
      expect(formatMessageTime(crossYearEvening, "en-US", now)).toBe("Dec 7, 2025, 9:42 PM");

      // Detailed full datetime (for legacy pill & SessionDetailCard)
      expect(formatDetailedDateTime(sameYearEvening, "zh-CN")).toBe("2026年12月7日 晚上 21:42");
      expect(formatDetailedDateTime(sameYearEvening, "en-US")).toBe("Dec 7, 2026, 9:42 PM");
    });

    it("formats full date-time, day key, and date dividers cleanly", () => {
      const dec7 = localMs(2026, 12, 7, 9, 3, 7);
      const dec8 = localMs(2026, 12, 8, 21, 45, 12);
      const dec9 = localMs(2026, 12, 9, 8, 5, 59);

      expect(formatFullDateTime(dec7)).toBe("2026-12-07 09:03");
      expect(formatFullDateTime(dec7, true)).toBe("2026-12-07 09:03:07");
      expect(getLocalDayKey(dec7)).toBe("2026-12-07");

      expect(formatDateDividerLabel(dec9, "zh-CN", now)).toBe("今天");
      expect(formatDateDividerLabel(dec9, "en-US", now)).toBe("Today");

      expect(formatDateDividerLabel(dec8, "zh-CN", now)).toBe("昨天");
      expect(formatDateDividerLabel(dec8, "en-US", now)).toBe("Yesterday");

      expect(formatDateDividerLabel(dec7, "zh-CN", now)).toBe("2026年12月7日");
      expect(formatDateDividerLabel(dec7, "en-US", now)).toBe("Dec 7, 2026");
    });
  });

  describe("2. SidebarNav 7-day relative timestamps", () => {
    it("renders right-aligned 7-day relative time with exact YYYY-MM-DD HH:mm title and omits for updated_at_ms=0", () => {
      vi.useFakeTimers();
      const fixedNow = localMs(2026, 12, 9, 15, 30, 0);
      vi.setSystemTime(fixedNow);

      const recentTs = fixedNow - 5 * 60_000; // 2026-12-09 15:25
      const twoDaysTs = localMs(2026, 12, 7, 21, 3, 0);
      const tenDaysTs = localMs(2026, 11, 29, 10, 15, 0);
      const sessions: SessionSummary[] = [
        {
          session_id: "ses_recent",
          project_id: "prj_01",
          title: "Recent Session",
          worktree_path: "/workspace/nexus",
          branch: "main",
          status: "idle",
          state_rev: 2,
          last_ledger_seq: 4,
          last_stream_seq: 0,
          updated_at_ms: recentTs,
        },
        {
          session_id: "ses_two_days",
          project_id: "prj_01",
          title: "Two Days Session",
          worktree_path: "/workspace/nexus",
          branch: "main",
          status: "idle",
          state_rev: 2,
          last_ledger_seq: 4,
          last_stream_seq: 0,
          updated_at_ms: twoDaysTs,
        },
        {
          session_id: "ses_ten_days",
          project_id: "prj_01",
          title: "Ten Days Session",
          worktree_path: "/workspace/nexus",
          branch: "main",
          status: "idle",
          state_rev: 2,
          last_ledger_seq: 4,
          last_stream_seq: 0,
          updated_at_ms: tenDaysTs,
        },
        {
          session_id: "ses_zero",
          project_id: "prj_01",
          title: "Zero Timestamp Session",
          worktree_path: "/workspace/nexus",
          branch: "main",
          status: "idle",
          state_rev: 1,
          last_ledger_seq: 1,
          last_stream_seq: 0,
          updated_at_ms: 0,
        },
      ];

      const { container, rerender } = render(
        <SidebarNav
          {...makeSidebarProps({
            sessions,
            activeSessionId: "ses_recent",
            locale: "zh-CN",
            dict: DICTIONARIES["zh-CN"],
          })}
        />
      );

      const timeNodes = Array.from(container.querySelectorAll("time.nx-session-time"));
      expect(timeNodes).toHaveLength(3);
      expect(timeNodes[0].textContent).toBe("5分钟前");
      expect(timeNodes[0].getAttribute("title")).toBe("2026-12-09 15:25");
      expect(timeNodes[0].getAttribute("datetime")).toBe(new Date(recentTs).toISOString());

      expect(timeNodes[1].textContent).toBe("2天前");
      expect(timeNodes[1].getAttribute("title")).toBe("2026-12-07 21:03");

      expect(timeNodes[2].textContent).toBe("11/29");
      expect(timeNodes[2].getAttribute("title")).toBe("2026-11-29 10:15");

      // Advance clock by 1 minute so interval refreshes relative label
      act(() => {
        vi.advanceTimersByTime(60_000);
      });
      expect(container.querySelectorAll("time.nx-session-time")[0].textContent).toBe("6分钟前");

      // Bilingual switch to en-US
      rerender(
        <SidebarNav
          {...makeSidebarProps({
            sessions,
            activeSessionId: "ses_recent",
            locale: "en-US",
            dict: DICTIONARIES["en-US"],
          })}
        />
      );
      const enTimes = Array.from(container.querySelectorAll("time.nx-session-time"));
      expect(enTimes[0].textContent).toBe("6m ago");
      expect(enTimes[1].textContent).toBe("2d ago");
      expect(enTimes[2].textContent).toBe("Nov 29");
    });
  });

  describe("3. ConversationCanvas detailed period timestamps on completed, cancelled, and failed turns", () => {
    it("renders date dividers and detailed period timestamps on user, completed, cancelled, and failed replies", () => {
      vi.useFakeTimers();
      vi.setSystemTime(localMs(2026, 12, 9, 16, 0, 0));

      const day1User = localMs(2026, 12, 7, 10, 15, 30);
      const day1AsstCompleted = localMs(2026, 12, 7, 21, 42, 45);
      const day2User = localMs(2026, 12, 8, 15, 12, 10);
      const day2AsstCancelled = localMs(2026, 12, 8, 15, 13, 22);
      const day3User = localMs(2026, 12, 9, 8, 5, 5);
      const day3AsstFailed = localMs(2026, 12, 9, 15, 12, 11);

      const messages: ConversationMessage[] = [
        { id: "m1", role: "user", content: "Day 1 prompt", stateRev: 2, ledgerSeq: 2, createdAtMs: day1User },
        { id: "m2", role: "assistant", content: "Day 1 completed reply", stateRev: 2, ledgerSeq: 3, createdAtMs: day1AsstCompleted },
        { id: "m3", role: "user", content: "Day 2 prompt", stateRev: 3, ledgerSeq: 4, createdAtMs: day2User },
        {
          id: "m4",
          role: "assistant",
          content: "Partial cancelled reply",
          stateRev: 3,
          ledgerSeq: 5,
          streaming: false,
          createdAtMs: day2AsstCancelled,
          timeline: [
            { kind: "assistant_text", id: "m4:t1", text: "Partial cancelled reply", streaming: false },
          ],
        },
        { id: "m5", role: "user", content: "Day 3 prompt", stateRev: 4, ledgerSeq: 6, createdAtMs: day3User },
        {
          id: "m6",
          role: "assistant",
          content: "provider_error: Timeout after 30s",
          stateRev: 4,
          ledgerSeq: 7,
          streaming: false,
          createdAtMs: day3AsstFailed,
          timeline: [
            { kind: "assistant_text", id: "m6:f1", text: "provider_error: Timeout after 30s", streaming: false, isFinal: true },
          ],
        },
      ];

      const { container, rerender } = render(
        <ConversationCanvas
          {...makeCanvasProps({
            dict: DICTIONARIES["zh-CN"],
            messages,
            sessionUpdatedAtMs: day3AsstFailed,
            sessionCreatedAtMs: day1User,
          })}
        />
      );

      // Zero legacy banner when real timestamps exist
      expect(container.querySelector(".nx-legacy-activity-pill")).toBeNull();

      // 3 distinct calendar days -> 3 centered date dividers
      const dividers = Array.from(container.querySelectorAll(".nx-date-divider"));
      expect(dividers).toHaveLength(3);
      expect(dividers.map((el) => el.getAttribute("data-day-key"))).toEqual([
        "2026-12-07",
        "2026-12-08",
        "2026-12-09",
      ]);
      expect(dividers.map((el) => el.textContent)).toEqual(["2026年12月7日", "昨天", "今天"]);

      // Both user and assistant (completed, cancelled, failed) have detailed zh-CN period timestamps + full tooltips
      const userTimes = Array.from(container.querySelectorAll(".nx-msg-row.is-user time.nx-msg-time"));
      const asstTimes = Array.from(
        container.querySelectorAll(".nx-msg-row.is-assistant time.nx-msg-time")
      );
      expect(userTimes).toHaveLength(3);
      expect(asstTimes).toHaveLength(3);

      expect(userTimes.map((el) => el.textContent)).toEqual([
        "12月7日 上午 10:15",
        "昨天 下午 15:12",
        "早上 08:05",
      ]);
      expect(userTimes[0].getAttribute("title")).toBe("2026-12-07 10:15:30");

      expect(asstTimes.map((el) => el.textContent)).toEqual([
        "12月7日 晚上 21:42",
        "昨天 下午 15:13",
        "下午 15:12",
      ]);
      expect(asstTimes[2].getAttribute("title")).toBe("2026-12-09 15:12:11");

      // English locale check
      rerender(
        <ConversationCanvas
          {...makeCanvasProps({
            dict: DICTIONARIES["en-US"],
            messages,
            sessionUpdatedAtMs: day3AsstFailed,
            sessionCreatedAtMs: day1User,
          })}
        />
      );
      const enDividers = Array.from(container.querySelectorAll(".nx-date-divider"));
      expect(enDividers.map((el) => el.textContent)).toEqual([
        "Dec 7, 2026",
        "Yesterday",
        "Today",
      ]);
      const enUserTimes = Array.from(container.querySelectorAll(".nx-msg-row.is-user time.nx-msg-time"));
      const enAsstTimes = Array.from(
        container.querySelectorAll(".nx-msg-row.is-assistant time.nx-msg-time")
      );
      expect(enUserTimes.map((el) => el.textContent)).toEqual([
        "Dec 7, 10:15 AM",
        "Yesterday 3:12 PM",
        "8:05 AM",
      ]);
      expect(enAsstTimes.map((el) => el.textContent)).toEqual([
        "Dec 7, 9:42 PM",
        "Yesterday 3:13 PM",
        "3:12 PM",
      ]);
    });
  });

  describe("4. V6 Zero-Fabrication Legacy Session Honesty", () => {
    it("renders ZERO .nx-msg-time and ZERO .nx-date-divider for legacy messages and shows detailed .nx-legacy-activity-pill", () => {
      const updatedAt = localMs(2026, 12, 7, 21, 42, 0);
      const legacyMessages: ConversationMessage[] = [
        { id: "leg-1", role: "user", content: "Old pre-upgrade question", stateRev: 2, ledgerSeq: 2 },
        { id: "leg-2", role: "assistant", content: "Old pre-upgrade answer", stateRev: 2, ledgerSeq: 3 },
      ];

      const { container, rerender } = render(
        <ConversationCanvas
          {...makeCanvasProps({
            dict: DICTIONARIES["zh-CN"],
            messages: legacyMessages,
            sessionUpdatedAtMs: updatedAt,
          })}
        />
      );

      expect(container.querySelectorAll(".nx-msg-time")).toHaveLength(0);
      expect(container.querySelectorAll(".nx-date-divider")).toHaveLength(0);

      const pill = container.querySelector(".nx-legacy-activity-pill");
      expect(pill).not.toBeNull();
      expect(pill?.textContent).toBe("最近活动：2026年12月7日 晚上 21:42");
      expect(pill?.getAttribute("title")).toBe("2026-12-07 21:42");

      // English locale
      rerender(
        <ConversationCanvas
          {...makeCanvasProps({
            dict: DICTIONARIES["en-US"],
            messages: legacyMessages,
            sessionUpdatedAtMs: updatedAt,
          })}
        />
      );
      expect(container.querySelectorAll(".nx-msg-time")).toHaveLength(0);
      expect(container.querySelectorAll(".nx-date-divider")).toHaveLength(0);
      const enPill = container.querySelector(".nx-legacy-activity-pill");
      expect(enPill?.textContent).toBe("Last active: Dec 7, 2026, 9:42 PM");
      expect(enPill?.getAttribute("title")).toBe("2026-12-07 21:42");
    });
  });

  describe("5. SessionDetailCard detailed activity & created timestamps", () => {
    it("renders detailed bilingual timestamps with YYYY-MM-DD HH:mm titles and hides created when 0", () => {
      const createdAt = localMs(2026, 12, 7, 9, 30, 0);
      const updatedAt = localMs(2026, 12, 9, 21, 42, 0);

      const { rerender } = render(
        <SessionDetailCard
          dict={DICTIONARIES["zh-CN"]}
          sessionId="ses_detail_ts"
          sessionStatus="idle"
          selectedModelLabel="group/chatgpt-auto"
          reasoningEffort="medium"
          projectName="nexus"
          branchLabel="main"
          turnCount={3}
          toolCallCount={5}
          totalToolDurationMs={1200}
          estimatedTokens={4200}
          sessionUpdatedAtMs={updatedAt}
          sessionCreatedAtMs={createdAt}
        />
      );

      fireEvent.click(screen.getByRole("button", { name: DICTIONARIES["zh-CN"].sessionDetail.pillAria }));
      expect(screen.getByText("最近活动")).toBeInTheDocument();
      const zhUpdated = screen.getByText("2026年12月9日 晚上 21:42");
      expect(zhUpdated).toBeInTheDocument();
      expect(zhUpdated.getAttribute("title")).toBe("2026-12-09 21:42");

      expect(screen.getByText("创建时间")).toBeInTheDocument();
      const zhCreated = screen.getByText("2026年12月7日 上午 09:30");
      expect(zhCreated).toBeInTheDocument();
      expect(zhCreated.getAttribute("title")).toBe("2026-12-07 09:30");

      // Switch to en-US and omit created timestamp
      rerender(
        <SessionDetailCard
          dict={DICTIONARIES["en-US"]}
          sessionId="ses_detail_ts"
          sessionStatus="idle"
          selectedModelLabel="group/chatgpt-auto"
          reasoningEffort="medium"
          projectName="nexus"
          branchLabel="main"
          turnCount={3}
          toolCallCount={5}
          totalToolDurationMs={1200}
          estimatedTokens={4200}
          sessionUpdatedAtMs={updatedAt}
          sessionCreatedAtMs={0}
        />
      );

      expect(screen.getByText("Last active")).toBeInTheDocument();
      const enUpdated = screen.getByText("Dec 9, 2026, 9:42 PM");
      expect(enUpdated).toBeInTheDocument();
      expect(enUpdated.getAttribute("title")).toBe("2026-12-09 21:42");
      expect(screen.queryByText("Created")).not.toBeInTheDocument();
    });
  });

  describe("6. App replay & lifecycle coverage (completed, cancelled, failed + V6 zero fabrication)", () => {
    it("sealCancelledTurn and failCurrentTurn preserve real createdAtMs and keep undefined for legacy sessions", () => {
      const tsCancel = localMs(2026, 12, 9, 15, 12, 0);
      const tsFail = localMs(2026, 12, 9, 15, 20, 0);

      const baseTurn: ConversationMessage[] = [
        { id: "u1", role: "user", content: "Run check", stateRev: 2, ledgerSeq: 2, createdAtMs: localMs(2026, 12, 9, 15, 10, 0) },
        { id: "a1", role: "assistant", content: "Working...", stateRev: 2, streaming: true },
      ];
      const cancelled = sealCancelledTurn(baseTurn, tsCancel, 2, 4);
      expect(cancelled[1].streaming).toBe(false);
      expect(cancelled[1].createdAtMs).toBe(tsCancel);
      expect(cancelled[1].ledgerSeq).toBe(4);

      const legacyTurn: ConversationMessage[] = [
        { id: "u-leg", role: "user", content: "Old run", stateRev: 2, ledgerSeq: 2 },
        { id: "a-leg", role: "assistant", content: "Old partial", stateRev: 2, streaming: true },
      ];
      const cancelledLegacy = sealCancelledTurn(legacyTurn, undefined, 2, 4);
      expect(cancelledLegacy[1].streaming).toBe(false);
      expect(cancelledLegacy[1].createdAtMs).toBeUndefined();

      const failed = failCurrentTurn(
        [{ id: "u2", role: "user", content: "Fail check", stateRev: 3, ledgerSeq: 5 }],
        "ses_unit",
        "upstream_500",
        "Gateway timeout",
        null,
        3,
        6,
        tsFail
      );
      expect(failed[1].streaming).toBe(false);
      expect(failed[1].createdAtMs).toBe(tsFail);

      const failedLegacy = failCurrentTurn(
        [{ id: "u3", role: "user", content: "Old fail", stateRev: 3, ledgerSeq: 5 }],
        "ses_unit_leg",
        "upstream_500",
        "Gateway timeout",
        null,
        3,
        6,
        undefined
      );
      expect(failedLegacy[1].createdAtMs).toBeUndefined();
    });

    it("hydrates persisted ledger timestamps for completed, cancelled, and failed turns on replay while enforcing V6 on legacy sessions", async () => {
      const todayRef = localMs(2026, 12, 9, 16, 0, 0);
      vi.spyOn(Date, "now").mockReturnValue(todayRef);

      const legacyUpdatedAt = localMs(2026, 12, 6, 18, 22, 0);
      const modernCreatedAt = localMs(2026, 12, 7, 10, 0, 0);
      const t1User = localMs(2026, 12, 7, 10, 5, 12);
      const t1Completed = localMs(2026, 12, 7, 21, 42, 33);
      const t2User = localMs(2026, 12, 8, 15, 12, 0);
      const t2Cancelled = localMs(2026, 12, 8, 15, 14, 0);
      const t3User = localMs(2026, 12, 9, 8, 5, 0);
      const t3Failed = localMs(2026, 12, 9, 15, 12, 0);

      const sessions: SessionSummary[] = [
        {
          session_id: "ses_modern_replay",
          project_id: "prj_01JNXS0000COREHARNESS00001",
          title: "Modern Hydrated Session",
          worktree_path: "/workspace/nexus",
          branch: "main",
          status: "idle",
          state_rev: 4,
          last_ledger_seq: 9,
          last_stream_seq: 0,
          updated_at_ms: t3Failed,
        },
        {
          session_id: "ses_legacy_replay",
          project_id: "prj_01JNXS0000COREHARNESS00001",
          title: "Legacy Hydrated Session",
          worktree_path: "/workspace/nexus",
          branch: "main",
          status: "idle",
          state_rev: 4,
          last_ledger_seq: 9,
          last_stream_seq: 0,
          updated_at_ms: legacyUpdatedAt,
        },
      ];

      vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
        kind: "session_list",
        sessions,
      });
      vi.spyOn(nexusBridge, "attachSession").mockImplementation(async (sessionId) => {
        const summary = sessions.find((s) => s.session_id === sessionId) ?? sessions[0];
        return {
          kind: "attached",
          summary,
          missed_events: [
            {
              session_id: sessionId,
              ledger_seq: 2,
              state_rev: 2,
              payload: { event: "user_prompt_committed", prompt: `Prompt 1 for ${sessionId}` },
            },
            {
              session_id: sessionId,
              ledger_seq: 3,
              state_rev: 2,
              payload: { event: "turn_completed", summary: `Completed reply for ${sessionId}` },
            },
            {
              session_id: sessionId,
              ledger_seq: 4,
              state_rev: 3,
              payload: { event: "user_prompt_committed", prompt: `Prompt 2 cancel for ${sessionId}` },
            },
            {
              session_id: sessionId,
              ledger_seq: 5,
              state_rev: 3,
              payload: {
                event: "assistant_segment",
                segment_id: `seg-cancel-${sessionId}`,
                superstep: 3,
                text: `Partial cancelled answer for ${sessionId}`,
                is_final: false,
              },
            },
            {
              session_id: sessionId,
              ledger_seq: 6,
              state_rev: 3,
              payload: { event: "turn_cancelled", reason: "user_requested", partial_summary: null },
            },
            {
              session_id: sessionId,
              ledger_seq: 7,
              state_rev: 4,
              payload: { event: "user_prompt_committed", prompt: `Prompt 3 fail for ${sessionId}` },
            },
            {
              session_id: sessionId,
              ledger_seq: 8,
              state_rev: 4,
              payload: {
                event: "turn_failed",
                code: "provider_timeout",
                message: `Provider failed for ${sessionId}`,
                partial_summary: null,
              },
            },
          ],
        };
      });
      vi.spyOn(nexusBridge, "getSessionTimelineMeta").mockImplementation(async (sessionId) => {
        if (sessionId === "ses_modern_replay") {
          return {
            kind: "session_timeline_meta",
            session_id: sessionId,
            created_at_ms: modernCreatedAt,
            updated_at_ms: t3Failed,
            event_timestamps: [
              { ledger_seq: 2, created_at_ms: t1User },
              { ledger_seq: 3, created_at_ms: t1Completed },
              { ledger_seq: 4, created_at_ms: t2User },
              // Intentionally omit ledger_seq 5 so turn_cancelled (ledger_seq 6) must stamp the cancelled reply
              { ledger_seq: 6, created_at_ms: t2Cancelled },
              { ledger_seq: 7, created_at_ms: t3User },
              { ledger_seq: 8, created_at_ms: t3Failed },
            ],
          };
        }
        return {
          kind: "session_timeline_meta",
          session_id: sessionId,
          created_at_ms: 0,
          updated_at_ms: legacyUpdatedAt,
          event_timestamps: [],
        };
      });

      const { container } = render(<App />);

      // Modern session (active by default) hydrates all 6 message timestamps across 3 days (completed + cancelled + failed)
      await waitFor(() => {
        expect(container.querySelectorAll(".nx-msg-time")).toHaveLength(6);
      });
      expect(container.querySelectorAll(".nx-date-divider")).toHaveLength(3);
      expect(container.querySelector(".nx-legacy-activity-pill")).toBeNull();
      const modernTimes = Array.from(container.querySelectorAll(".nx-msg-time")).map(
        (el) => el.textContent
      );
      expect(modernTimes).toEqual([
        "12月7日 上午 10:05",
        "12月7日 晚上 21:42",
        "昨天 下午 15:12",
        "昨天 下午 15:14",
        "早上 08:05",
        "下午 15:12",
      ]);

      // Switch to legacy session -> V6 zero fabrication strictly enforced across completed, cancelled, and failed turns
      fireEvent.click(screen.getByText("Legacy Hydrated Session"));
      await waitFor(() => {
        expect(screen.getByText("Prompt 3 fail for ses_legacy_replay")).toBeInTheDocument();
      });
      expect(container.querySelectorAll(".nx-msg-time")).toHaveLength(0);
      expect(container.querySelectorAll(".nx-date-divider")).toHaveLength(0);
      const legacyPill = container.querySelector(".nx-legacy-activity-pill");
      expect(legacyPill?.textContent).toBe("最近活动：2026年12月6日 晚上 18:22");
      expect(legacyPill?.getAttribute("title")).toBe("2026-12-06 18:22");
    });
  });
});
