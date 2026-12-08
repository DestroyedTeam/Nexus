import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { App } from "../App";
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
  formatDateDividerLabel,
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

describe("v0.2.7 G11-H Session Timeline Timestamps & V6 Zero Fabrication", () => {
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
        expect(formatMessageTime(bad)).toBe("");
      }
    });

    it("formats all relative buckets accurately in zh-CN and en-US", () => {
      const justNow = now - 30_000;
      const fiveMinsAgo = now - 5 * 60_000;
      const twoHoursAgo = now - 2 * 3_600_000;
      const yesterdayEvening = localMs(2026, 12, 8, 22, 15, 0);
      const sameYearOlder = localMs(2026, 12, 7, 9, 5, 0);
      const prevYear = localMs(2025, 12, 7, 9, 5, 0);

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

      expect(formatSessionRelativeTime(sameYearOlder, "zh-CN", now)).toBe("12/07");
      expect(formatSessionRelativeTime(sameYearOlder, "en-US", now)).toBe("Dec 7");

      expect(formatSessionRelativeTime(prevYear, "zh-CN", now)).toBe("2025/12/07");
      expect(formatSessionRelativeTime(prevYear, "en-US", now)).toBe("2025-12-07");
    });

    it("formats full date-time, day key, message HH:mm, and date dividers cleanly", () => {
      const dec7 = localMs(2026, 12, 7, 9, 3, 7);
      const dec8 = localMs(2026, 12, 8, 21, 45, 12);
      const dec9 = localMs(2026, 12, 9, 8, 5, 59);

      expect(formatFullDateTime(dec7)).toBe("2026-12-07 09:03");
      expect(formatFullDateTime(dec7, true)).toBe("2026-12-07 09:03:07");
      expect(getLocalDayKey(dec7)).toBe("2026-12-07");
      expect(formatMessageTime(dec7)).toBe("09:03");

      expect(formatDateDividerLabel(dec9, "zh-CN", now)).toBe("今天");
      expect(formatDateDividerLabel(dec9, "en-US", now)).toBe("Today");

      expect(formatDateDividerLabel(dec8, "zh-CN", now)).toBe("昨天");
      expect(formatDateDividerLabel(dec8, "en-US", now)).toBe("Yesterday");

      expect(formatDateDividerLabel(dec7, "zh-CN", now)).toBe("2026年12月7日");
      expect(formatDateDividerLabel(dec7, "en-US", now)).toBe("Dec 7, 2026");
    });
  });

  describe("2. SidebarNav session active timestamps", () => {
    it("renders right-aligned relative time with exact YYYY-MM-DD HH:mm title and omits for updated_at_ms=0", () => {
      vi.useFakeTimers();
      const fixedNow = localMs(2026, 12, 9, 15, 30, 0);
      vi.setSystemTime(fixedNow);

      const recentTs = fixedNow - 5 * 60_000; // 2026-12-09 15:25
      const olderTs = localMs(2026, 12, 7, 21, 3, 0);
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
          session_id: "ses_older",
          project_id: "prj_01",
          title: "Older Session",
          worktree_path: "/workspace/nexus",
          branch: "main",
          status: "idle",
          state_rev: 2,
          last_ledger_seq: 4,
          last_stream_seq: 0,
          updated_at_ms: olderTs,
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
      expect(timeNodes).toHaveLength(2);
      expect(timeNodes[0].textContent).toBe("5分钟前");
      expect(timeNodes[0].getAttribute("title")).toBe("2026-12-09 15:25");
      expect(timeNodes[0].getAttribute("datetime")).toBe(new Date(recentTs).toISOString());

      expect(timeNodes[1].textContent).toBe("12/07");
      expect(timeNodes[1].getAttribute("title")).toBe("2026-12-07 21:03");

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
      expect(enTimes[1].textContent).toBe("Dec 7");
    });
  });

  describe("3. ConversationCanvas cross-day dividers & message timestamps", () => {
    it("renders date dividers at day boundaries and HH:mm timestamps with YYYY-MM-DD HH:mm:ss tooltips on user and assistant messages", () => {
      vi.useFakeTimers();
      vi.setSystemTime(localMs(2026, 12, 9, 14, 0, 0));

      const day1User = localMs(2026, 12, 7, 10, 15, 30);
      const day1Asst = localMs(2026, 12, 7, 10, 16, 45);
      const day2User = localMs(2026, 12, 8, 19, 5, 10);
      const day2Asst = localMs(2026, 12, 8, 19, 6, 22);
      const day3User = localMs(2026, 12, 9, 9, 2, 5);
      const day3Asst = localMs(2026, 12, 9, 9, 3, 11);

      const messages: ConversationMessage[] = [
        { id: "m1", role: "user", content: "Day 1 prompt", stateRev: 2, ledgerSeq: 2, createdAtMs: day1User },
        { id: "m2", role: "assistant", content: "Day 1 reply", stateRev: 2, ledgerSeq: 3, createdAtMs: day1Asst },
        { id: "m3", role: "user", content: "Day 2 prompt", stateRev: 3, ledgerSeq: 4, createdAtMs: day2User },
        { id: "m4", role: "assistant", content: "Day 2 reply", stateRev: 3, ledgerSeq: 5, createdAtMs: day2Asst },
        { id: "m5", role: "user", content: "Day 3 prompt", stateRev: 4, ledgerSeq: 6, createdAtMs: day3User },
        { id: "m6", role: "assistant", content: "Day 3 reply", stateRev: 4, ledgerSeq: 7, createdAtMs: day3Asst },
      ];

      const { container, rerender } = render(
        <ConversationCanvas
          {...makeCanvasProps({
            dict: DICTIONARIES["zh-CN"],
            messages,
            sessionUpdatedAtMs: day3Asst,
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
      expect(dividers[0].getAttribute("role")).toBe("separator");
      expect(dividers[0].getAttribute("aria-label")).toBe("2026年12月7日");

      // Both user and assistant messages have HH:mm and full YYYY-MM-DD HH:mm:ss tooltip
      const userTimes = Array.from(container.querySelectorAll(".nx-msg-row.is-user time.nx-msg-time"));
      const asstTimes = Array.from(
        container.querySelectorAll(".nx-msg-row.is-assistant time.nx-msg-time")
      );
      expect(userTimes).toHaveLength(3);
      expect(asstTimes).toHaveLength(3);

      expect(userTimes.map((el) => el.textContent)).toEqual(["10:15", "19:05", "09:02"]);
      expect(userTimes[0].getAttribute("title")).toBe("2026-12-07 10:15:30");

      expect(asstTimes.map((el) => el.textContent)).toEqual(["10:16", "19:06", "09:03"]);
      expect(asstTimes[2].getAttribute("title")).toBe("2026-12-09 09:03:11");

      // English locale check
      rerender(
        <ConversationCanvas
          {...makeCanvasProps({
            dict: DICTIONARIES["en-US"],
            messages,
            sessionUpdatedAtMs: day3Asst,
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
    });
  });

  describe("4. V6 Zero-Fabrication Legacy Session Honesty", () => {
    it("renders ZERO .nx-msg-time and ZERO .nx-date-divider for legacy messages and shows honest .nx-legacy-activity-pill", () => {
      const updatedAt = localMs(2026, 12, 7, 21, 3, 0);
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
      expect(pill?.textContent).toBe("最近活动：2026-12-07 21:03");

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
      expect(container.querySelector(".nx-legacy-activity-pill")?.textContent).toBe(
        "Last active: 2026-12-07 21:03"
      );
    });
  });

  describe("5. SessionDetailCard activity & created timestamps", () => {
    it("renders last active and created timestamps when present and hides created when 0", () => {
      const createdAt = localMs(2026, 12, 7, 9, 30, 0);
      const updatedAt = localMs(2026, 12, 9, 11, 45, 0);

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
      expect(screen.getByText("2026-12-09 11:45")).toBeInTheDocument();
      expect(screen.getByText("创建时间")).toBeInTheDocument();
      expect(screen.getByText("2026-12-07 09:30")).toBeInTheDocument();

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
      expect(screen.getByText("2026-12-09 11:45")).toBeInTheDocument();
      expect(screen.queryByText("Created")).not.toBeInTheDocument();
    });
  });

  describe("6. App attachSession + getSessionTimelineMeta hydration & V6 replay guard", () => {
    it("maps persisted ledger timestamps on replay and never fabricates timestamps for legacy sessions", async () => {
      const legacyUpdatedAt = localMs(2026, 12, 6, 18, 22, 0);
      const modernCreatedAt = localMs(2026, 12, 7, 10, 0, 0);
      const modernUserAt = localMs(2026, 12, 7, 10, 5, 12);
      const modernAsstAt = localMs(2026, 12, 8, 9, 40, 33);

      const sessions: SessionSummary[] = [
        {
          session_id: "ses_modern_replay",
          project_id: "prj_01JNXS0000COREHARNESS00001",
          title: "Modern Hydrated Session",
          worktree_path: "/workspace/nexus",
          branch: "main",
          status: "idle",
          state_rev: 2,
          last_ledger_seq: 3,
          last_stream_seq: 0,
          updated_at_ms: modernAsstAt,
        },
        {
          session_id: "ses_legacy_replay",
          project_id: "prj_01JNXS0000COREHARNESS00001",
          title: "Legacy Hydrated Session",
          worktree_path: "/workspace/nexus",
          branch: "main",
          status: "idle",
          state_rev: 2,
          last_ledger_seq: 3,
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
              payload: { event: "user_prompt_committed", prompt: `Prompt for ${sessionId}` },
            },
            {
              session_id: sessionId,
              ledger_seq: 3,
              state_rev: 2,
              payload: { event: "turn_completed", summary: `Reply for ${sessionId}` },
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
            updated_at_ms: modernAsstAt,
            event_timestamps: [
              { ledger_seq: 2, created_at_ms: modernUserAt },
              { ledger_seq: 3, created_at_ms: modernAsstAt },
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

      // Modern session (active by default) hydrates real timestamps across two days
      await waitFor(() => {
        expect(container.querySelectorAll(".nx-msg-time")).toHaveLength(2);
      });
      expect(container.querySelectorAll(".nx-date-divider")).toHaveLength(2);
      expect(container.querySelector(".nx-legacy-activity-pill")).toBeNull();
      const modernTimes = Array.from(container.querySelectorAll(".nx-msg-time")).map(
        (el) => el.textContent
      );
      expect(modernTimes).toEqual(["10:05", "09:40"]);

      // Switch to legacy session -> V6 zero fabrication strictly enforced
      fireEvent.click(screen.getByText("Legacy Hydrated Session"));
      await waitFor(() => {
        expect(screen.getByText("Prompt for ses_legacy_replay")).toBeInTheDocument();
      });
      expect(container.querySelectorAll(".nx-msg-time")).toHaveLength(0);
      expect(container.querySelectorAll(".nx-date-divider")).toHaveLength(0);
      expect(container.querySelector(".nx-legacy-activity-pill")?.textContent).toBe(
        "最近活动：2026-12-06 18:22"
      );
    });
  });
});
