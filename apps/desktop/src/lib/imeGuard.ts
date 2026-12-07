/**
 * Foolproof macOS `WKWebView` CJK IME Composition Guard (WebKit Bug 165004 + xterm.js).
 *
 * Hardened per independent Red-Team audit (H1 & H2):
 * 1. Consumes (`preventDefault` + `stopPropagation`) post-`compositionend` ghost `Enter`/`Escape`
 *    without blocking active `isComposing === true` IME navigation;
 * 2. Preserves direct single-stroke Chinese punctuation (`。，、！？`) in `xterm.js`
 *    (`screenReaderMode: true`, where `CompositionHelper` relies on `keyCode === 229` outside
 *    the `<35ms` post-composition window) while blocking `<35ms` post-composition `229`,
 *    `Enter`, `Escape`, `Space`, and `1..9` candidate commit ghosts across `keydown` & `keypress`;
 * 3. Deduplicates `<20ms` identical multi-byte CJK double commits on `term.onData`.
 */

import { useCallback, useRef } from "react";

export const IME_POST_COMPOSITION_GUARD_MS = 35;
export const XTERM_DUPLICATE_CJK_WINDOW_MS = 20;

export interface KeyLikeEvent {
  isComposing?: boolean;
  keyCode?: number;
  which?: number;
  key?: string;
  type?: string;
}

export interface ImeGuardController {
  readonly isComposing: () => boolean;
  onCompositionStart: () => void;
  onCompositionUpdate: () => void;
  onCompositionEnd: (nowTs?: number) => void;
  reset: () => void;
  shouldSuppressKeyAction: (ev: KeyLikeEvent, nowTs?: number) => boolean;
}

export function createImeGuardController(
  scheduleNextFrame: (cb: () => void) => void = (cb) => {
    if (typeof requestAnimationFrame === "function") {
      requestAnimationFrame(cb);
    } else {
      setTimeout(cb, 16);
    }
  }
): ImeGuardController {
  let composing = false;
  let justEnded = false;
  let lastCompositionEndTs = -10_000;

  return {
    isComposing: () => composing,
    onCompositionStart: () => {
      composing = true;
      justEnded = false;
    },
    onCompositionUpdate: () => {
      composing = true;
    },
    onCompositionEnd: (nowTs = performance.now()) => {
      composing = false;
      justEnded = true;
      lastCompositionEndTs = nowTs;
      scheduleNextFrame(() => {
        justEnded = false;
      });
    },
    reset: () => {
      composing = false;
      justEnded = false;
    },
    shouldSuppressKeyAction: (ev: KeyLikeEvent, nowTs = performance.now()) => {
      const key = ev.key ?? "";
      const isCommandKey =
        key === "Enter" ||
        key === "Escape" ||
        (key === "" && (ev.keyCode === 13 || ev.keyCode === 27 || ev.which === 13 || ev.which === 27));
      if (!isCommandKey) return false;
      return Boolean(
        ev.isComposing === true ||
          composing ||
          justEnded ||
          nowTs - lastCompositionEndTs < IME_POST_COMPOSITION_GUARD_MS
      );
    },
  };
}

export function useWkWebViewImeGuard() {
  const controllerRef = useRef<ImeGuardController | null>(null);
  if (!controllerRef.current) {
    controllerRef.current = createImeGuardController();
  }

  const onCompositionStart = useCallback(() => {
    controllerRef.current?.onCompositionStart();
  }, []);

  const onCompositionUpdate = useCallback(() => {
    controllerRef.current?.onCompositionUpdate();
  }, []);

  const onCompositionEnd = useCallback(() => {
    controllerRef.current?.onCompositionEnd(performance.now());
  }, []);

  /**
   * Returns `true` when shortcut/submit/escape/search-clear must be aborted.
   * For post-`compositionend` ghost events (`!e.nativeEvent.isComposing`), also calls
   * `preventDefault()` and `stopPropagation()` so WebKit `<input type="search">` doesn't wipe
   * committed text and `window` `keydown` doesn't close active modals!
   */
  const shouldSuppressKeyDown = useCallback(
    (e: {
      nativeEvent: KeyLikeEvent;
      preventDefault?: () => void;
      stopPropagation?: () => void;
    }): boolean => {
      const suppressed =
        controllerRef.current?.shouldSuppressKeyAction(e.nativeEvent, performance.now()) ?? false;
      const activeComposition =
        e.nativeEvent.isComposing === true || controllerRef.current?.isComposing() === true;
      if (suppressed && !activeComposition) {
        e.preventDefault?.();
        e.stopPropagation?.();
      }
      return suppressed;
    },
    []
  );

  const isComposing = useCallback((): boolean => {
    return controllerRef.current?.isComposing() ?? false;
  }, []);

  const reset = useCallback(() => {
    controllerRef.current?.reset();
  }, []);

  return {
    onCompositionStart,
    onCompositionUpdate,
    onCompositionEnd,
    shouldSuppressKeyDown,
    isComposing,
    reset,
  };
}

function containsNonAscii(str: string): boolean {
  for (let i = 0; i < str.length; i++) {
    if (str.charCodeAt(i) > 0x7f) {
      return true;
    }
  }
  return false;
}

export function createXtermWkWebViewImeBridge() {
  let lastCompEndTs = -10_000;
  let lastCompText = "";
  let lastForwardedCompText = "";
  let lastForwardedCompTs = -10_000;

  return {
    hardenHelperTextarea(textarea: HTMLTextAreaElement, id: `nx-${string}`, ariaLabel: string) {
      textarea.id = id;
      textarea.setAttribute("data-automation-id", id);
      textarea.setAttribute("aria-label", ariaLabel);
      textarea.setAttribute("autocorrect", "off");
      textarea.setAttribute("autocapitalize", "off");
      textarea.setAttribute("autocomplete", "off");
      textarea.setAttribute("spellcheck", "false");

      const onCompEnd = (ev: CompositionEvent) => {
        lastCompEndTs = performance.now();
        lastCompText = ev.data ?? "";
      };
      textarea.addEventListener("compositionend", onCompEnd, true);
      return () => textarea.removeEventListener("compositionend", onCompEnd, true);
    },

    recordCompositionEndForTest(data: string, nowTs: number) {
      lastCompEndTs = nowTs;
      lastCompText = data;
    },

    handleCustomKeyEvent(
      ev: Pick<
        KeyboardEvent,
        "type" | "isComposing" | "keyCode" | "key" | "preventDefault" | "stopPropagation"
      >,
      nowTs = performance.now()
    ): boolean {
      if (ev.type !== "keydown" && ev.type !== "keypress") {
        return true;
      }
      // Active composition MUST pass through to xterm's CompositionHelper
      if (ev.isComposing) {
        return true;
      }
      const withinPostCompWindow = nowTs - lastCompEndTs < IME_POST_COMPOSITION_GUARD_MS;
      const keyVal = ev.key ?? "";
      const isCandidateCommitKey =
        keyVal === "Enter" ||
        keyVal === "Escape" ||
        keyVal === " " ||
        /^[1-9]$/.test(keyVal);

      // Preserve direct single-stroke Chinese punctuation (`keyCode === 229` outside post-comp window
      // when key is NOT Enter/Escape), while blocking post-compositionend ghost commits!
      const isGhostPostComposition =
        (withinPostCompWindow && (ev.keyCode === 229 || isCandidateCommitKey)) ||
        (ev.keyCode === 229 && (keyVal === "Enter" || keyVal === "Escape"));

      if (isGhostPostComposition) {
        ev.preventDefault();
        ev.stopPropagation();
        return false;
      }
      return true;
    },

    shouldForwardPtyData(data: string, nowTs = performance.now()): boolean {
      if (!data) {
        return false;
      }
      // Never filter single ASCII keystrokes or terminal control sequences (CR, Ctrl-C, DEL, arrows)
      if (!containsNonAscii(data)) {
        return true;
      }
      if (
        lastCompText.length > 0 &&
        data === lastCompText &&
        data === lastForwardedCompText &&
        nowTs - lastForwardedCompTs < XTERM_DUPLICATE_CJK_WINDOW_MS
      ) {
        return false;
      }
      if (data === lastCompText && nowTs - lastCompEndTs < 80) {
        lastForwardedCompText = data;
        lastForwardedCompTs = nowTs;
      }
      return true;
    },
  };
}
