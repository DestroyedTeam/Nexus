/**
 * Single-ownership "Zero-Steal" Scroll State Machine for `ConversationCanvas`.
 *
 * Strictly two resting states:
 * - `PINNED`: follows the live streaming edge (batched at most once per animation frame).
 * - `DETACHED`: user owns the viewport. Any content/DOM height growth preserves the
 *   recorded viewport anchor (drift <= 4px) and NEVER snaps to bottom.
 *
 * User upward intent (`wheel deltaY < 0`, touch drag up, scrollbar pointerdown,
 * `PageUp`/`ArrowUp`/`Home`, or minimap anchor navigation) transitions synchronously
 * to `DETACHED` BEFORE any subsequent scroll/resize event.
 */

export type ScrollFollowState = "pinned" | "detached";

export interface ScrollAnchorSnapshot {
  anchorId: string;
  /** Offset of the anchor element's top relative to the scroll container's top. */
  offsetTop: number;
  scrollTop: number;
}

export type ScrollMachineAction =
  | { type: "USER_INTENT_UP"; anchor: ScrollAnchorSnapshot | null }
  | {
      type: "USER_SCROLL_POSITION";
      distanceFromBottom: number;
      movedDown: boolean;
      anchor: ScrollAnchorSnapshot | null;
    }
  | { type: "NEW_PROMPT" }
  | { type: "JUMP_TO_LIVE" }
  | { type: "ANCHOR_NAVIGATE"; anchor: ScrollAnchorSnapshot | null }
  | { type: "CONTENT_GROWN"; newActivityDelta?: number }
  | { type: "SESSION_SWITCHED" };

export interface ScrollMachineSnapshot {
  state: ScrollFollowState;
  unseenCount: number;
  anchor: ScrollAnchorSnapshot | null;
  shouldFollowLiveEdge: boolean;
  shouldRestoreAnchor: boolean;
}

export const LIVE_EDGE_THRESHOLD_PX = 48;

export function createInitialScrollMachine(): ScrollMachineSnapshot {
  return {
    state: "pinned",
    unseenCount: 0,
    anchor: null,
    shouldFollowLiveEdge: true,
    shouldRestoreAnchor: false,
  };
}

export function reduceScrollMachine(
  current: ScrollMachineSnapshot,
  action: ScrollMachineAction
): ScrollMachineSnapshot {
  switch (action.type) {
    case "USER_INTENT_UP":
      return {
        state: "detached",
        unseenCount: current.unseenCount,
        anchor: action.anchor ?? current.anchor,
        shouldFollowLiveEdge: false,
        shouldRestoreAnchor: false,
      };

    case "ANCHOR_NAVIGATE":
      return {
        state: "detached",
        unseenCount: current.unseenCount,
        anchor: action.anchor,
        shouldFollowLiveEdge: false,
        shouldRestoreAnchor: false,
      };

    case "USER_SCROLL_POSITION": {
      if (action.movedDown && action.distanceFromBottom <= LIVE_EDGE_THRESHOLD_PX) {
        return {
          state: "pinned",
          unseenCount: 0,
          anchor: null,
          shouldFollowLiveEdge: false,
          shouldRestoreAnchor: false,
        };
      }
      return {
        state: "detached",
        unseenCount: current.unseenCount,
        anchor: action.anchor ?? current.anchor,
        shouldFollowLiveEdge: false,
        shouldRestoreAnchor: false,
      };
    }

    case "NEW_PROMPT":
    case "JUMP_TO_LIVE":
    case "SESSION_SWITCHED":
      return {
        state: "pinned",
        unseenCount: 0,
        anchor: null,
        shouldFollowLiveEdge: true,
        shouldRestoreAnchor: false,
      };

    case "CONTENT_GROWN": {
      if (current.state === "pinned") {
        return {
          ...current,
          shouldFollowLiveEdge: true,
          shouldRestoreAnchor: false,
        };
      }
      const delta = action.newActivityDelta ?? 0;
      return {
        state: "detached",
        unseenCount: current.unseenCount + Math.max(0, delta),
        anchor: current.anchor,
        shouldFollowLiveEdge: false,
        shouldRestoreAnchor: current.anchor !== null,
      };
    }
  }
}

/**
 * Captures the first visible turn/message anchor inside the scroll viewport
 * so detached reads stay pinned to the exact line the user is reading even when
 * elements above or below change height.
 */
export function captureViewportAnchor(scroller: HTMLElement | null): ScrollAnchorSnapshot | null {
  if (!scroller) return null;
  const scrollerRect = scroller.getBoundingClientRect();
  const anchors = scroller.querySelectorAll<HTMLElement>("[data-scroll-anchor]");
  for (let i = 0; i < anchors.length; i++) {
    const el = anchors[i];
    const rect = el.getBoundingClientRect();
    if (rect.bottom >= scrollerRect.top) {
      const anchorId = el.dataset.scrollAnchor;
      if (anchorId) {
        return {
          anchorId,
          offsetTop: rect.top - scrollerRect.top,
          scrollTop: scroller.scrollTop,
        };
      }
    }
  }
  return {
    anchorId: "",
    offsetTop: 0,
    scrollTop: scroller.scrollTop,
  };
}

/**
 * Compensates `scroller.scrollTop` when detached so the captured anchor stays
 * at the same visual offset (drift <= 4px). Never jumps to the bottom.
 */
export function restoreViewportAnchor(
  scroller: HTMLElement | null,
  anchor: ScrollAnchorSnapshot | null,
  lastScrollTopRef?: { current: number }
): number {
  if (!scroller || !anchor) return 0;
  if (!anchor.anchorId) return 0;
  const target = scroller.querySelector<HTMLElement>(
    `[data-scroll-anchor="${CSS.escape ? CSS.escape(anchor.anchorId) : anchor.anchorId}"]`
  );
  if (!target) return 0;
  const scrollerRect = scroller.getBoundingClientRect();
  const currentOffset = target.getBoundingClientRect().top - scrollerRect.top;
  const drift = currentOffset - anchor.offsetTop;
  if (Math.abs(drift) > 0.5) {
    scroller.scrollTop += drift;
    if (lastScrollTopRef) {
      lastScrollTopRef.current = scroller.scrollTop;
    }
  }
  return Math.abs(drift);
}
