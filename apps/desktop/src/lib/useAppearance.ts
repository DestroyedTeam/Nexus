import { useCallback, useEffect, useState } from "react";
import { nexusBridge } from "./tauriBridge";

export type ThemePreference = "auto" | "dark" | "light";
export type ResolvedTheme = "dark" | "light";

const THEME_STORAGE_KEY = "nx-theme-preference";

export function normalizeThemePreference(raw: unknown): ThemePreference | null {
  if (typeof raw !== "string") return null;
  const lower = raw.trim().toLowerCase();
  if (lower === "auto" || lower === "system") return "auto";
  if (lower === "dark") return "dark";
  if (lower === "light") return "light";
  return null;
}

function readInitialThemePreference(): ThemePreference {
  try {
    if (typeof window !== "undefined" && typeof window.localStorage?.getItem === "function") {
      const saved = normalizeThemePreference(window.localStorage.getItem(THEME_STORAGE_KEY));
      if (saved) return saved;
    }
  } catch {
    // ignore storage errors
  }
  return "auto";
}

function readOsPrefersDark(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return true;
  }
  return window.matchMedia("(prefers-color-scheme: dark)").matches;
}

/**
 * True 3-Mode (`auto` / `dark` / `light`) macOS appearance synchronization hook.
 * - Tracks OS appearance live via `window.matchMedia("(prefers-color-scheme: dark)")` AND
 *   Tauri's `getCurrentWindow().onThemeChanged(...)`.
 * - Updates `document.documentElement.dataset.theme` (`dark` | `light`) and `dataset.themeMode`.
 * - Invokes native `set_native_window_appearance` (`NSWindow::set_theme(None | Dark | Light)`)
 *   on mount and every preference change so macOS vibrancy never bleeds through.
 * - Syncs bidirectionally with `nexusd` `ui.theme`.
 */
export function useAppearance() {
  const [themePreference, setThemePreferenceState] = useState<ThemePreference>(
    readInitialThemePreference
  );
  const [osResolvedTheme, setOsResolvedTheme] = useState<ResolvedTheme>(() =>
    readOsPrefersDark() ? "dark" : "light"
  );

  const resolvedTheme: ResolvedTheme =
    themePreference === "auto" ? osResolvedTheme : themePreference;

  // Subscribe to WebKit media query + native Tauri NSWindow theme change events
  useEffect(() => {
    let cleanupMedia = () => {};
    if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
      const mq = window.matchMedia("(prefers-color-scheme: dark)");
      setOsResolvedTheme(mq.matches ? "dark" : "light");
      const onChange = (ev: MediaQueryListEvent) => {
        setOsResolvedTheme(ev.matches ? "dark" : "light");
      };
      mq.addEventListener("change", onChange);
      cleanupMedia = () => mq.removeEventListener("change", onChange);
    }

    let unlistenNative = () => {};
    let cancelled = false;
    void nexusBridge.listenNativeThemeChange((nativeTheme) => {
      if (!cancelled) {
        setOsResolvedTheme(nativeTheme);
      }
    }).then((unsub) => {
      if (cancelled) {
        unsub();
      } else {
        unlistenNative = unsub;
      }
    });

    return () => {
      cancelled = true;
      cleanupMedia();
      unlistenNative();
    };
  }, []);

  // Apply DOM attributes, localStorage cache, and native NSWindow theme on mount & change
  useEffect(() => {
    document.documentElement.dataset.theme = resolvedTheme;
    document.documentElement.dataset.themeMode = themePreference;
    try {
      if (typeof window !== "undefined" && typeof window.localStorage?.setItem === "function") {
        window.localStorage.setItem(THEME_STORAGE_KEY, themePreference);
      }
    } catch {
      // ignore storage errors
    }
    void nexusBridge.setNativeWindowAppearance(themePreference).catch(() => {
      // Ignore outside Tauri runtime
    });
  }, [resolvedTheme, themePreference]);

  // Initial pull from `nexusd` `ui.theme` so CLI and Desktop share appearance preference
  useEffect(() => {
    let cancelled = false;
    void nexusBridge.getConfig("ui.theme").then((resp) => {
      if (cancelled) return;
      if (resp.kind === "config_value") {
        const normalized = normalizeThemePreference(resp.value);
        if (normalized) {
          setThemePreferenceState(normalized);
        }
      }
    }).catch(() => {
      // Ignore if daemon config RPC unavailable
    });
    return () => {
      cancelled = true;
    };
  }, []);

  const setThemePreference = useCallback((next: ThemePreference) => {
    setThemePreferenceState(next);
    void nexusBridge.setConfig("ui.theme", next).catch(() => {
      // Ignore offline/loopback sync error
    });
  }, []);

  const cycleThemePreference = useCallback(() => {
    setThemePreferenceState((prev) => {
      const next: ThemePreference =
        prev === "auto" ? "dark" : prev === "dark" ? "light" : "auto";
      void nexusBridge.setConfig("ui.theme", next).catch(() => {});
      return next;
    });
  }, []);

  return {
    themePreference,
    resolvedTheme,
    setThemePreference,
    cycleThemePreference,
  };
}
