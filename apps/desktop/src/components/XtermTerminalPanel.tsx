import React, { useEffect, useImperativeHandle, useRef } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import "@xterm/xterm/css/xterm.css";
import {
  ChevronDown,
  PanelBottom,
  PanelRight,
  Play,
  Plus,
  RotateCcw,
  TerminalSquare,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { createXtermWkWebViewImeBridge } from "../lib/imeGuard";

export interface XtermHandle {
  writeRawBytes: (bytes: Uint8Array, ptyId?: number) => void;
  clearTerminal: () => void;
  fit: () => void;
  focus: () => void;
}

export interface XtermTerminalPanelProps {
  dict: Dictionary;
  terminalRef: React.Ref<XtermHandle>;
  resolvedTheme: "dark" | "light";
  onPtyStdin: (data: string) => void;
  tabs: Array<{ ptyId: number; title: string; outputChunks?: Uint8Array[] }>;
  activePtyId: number | null;
  onSelectPty: (ptyId: number) => void;
  onCreatePty: () => void;
  onClosePty: (ptyId: number) => void;
  dockPosition?: "bottom" | "right";
  onToggleDock?: () => void;
  onCollapse?: () => void;
  /** Keep mounted and hide via CSS when false so xterm parser/scrollback/alt-screen survive collapse. */
  visible?: boolean;
  /** Debounced resize callback forwarding `(ptyId, rows, cols)` to `ResizeSessionPty` RPC. */
  onResizePty?: (ptyId: number, rows: number, cols: number) => void;
  /** Optional ref-backed chunk getter so PTY bytes never churn React state. */
  getBufferedChunks?: (ptyId: number) => Uint8Array[];
}

const DARK_XTERM_THEME = {
  background: "#111216",
  foreground: "#e8eaed",
  cursor: "#6ea8fe",
  selectionBackground: "rgba(110, 168, 254, 0.25)",
  black: "#181a20",
  green: "#4ade80",
  cyan: "#38bdf8",
  blue: "#60a5fa",
  yellow: "#fbbf24",
  red: "#f87171",
};

const LIGHT_XTERM_THEME = {
  background: "#f8f9fb",
  foreground: "#17191c",
  cursor: "#0066cc",
  selectionBackground: "rgba(0, 102, 204, 0.18)",
  black: "#17191c",
  green: "#15803d",
  cyan: "#0369a1",
  blue: "#2563eb",
  yellow: "#b45309",
  red: "#dc2626",
};

function hardenWkWebViewTextareaLayout(textarea: HTMLTextAreaElement) {
  textarea.style.position = "absolute";
  textarea.style.left = "8px";
  textarea.style.top = "8px";
  textarea.style.width = "24px";
  textarea.style.height = "24px";
  textarea.style.minWidth = "24px";
  textarea.style.minHeight = "24px";
  textarea.style.opacity = "0.01";
  textarea.style.zIndex = "1";
  textarea.style.pointerEvents = "none";
  textarea.style.caretColor = "transparent";
  textarea.style.color = "transparent";
  textarea.style.background = "transparent";
  textarea.style.border = "0";
  textarea.style.resize = "none";
  textarea.style.overflow = "hidden";
}

function concatUint8Arrays(chunks: Uint8Array[]): Uint8Array {
  if (chunks.length === 1) return chunks[0];
  let total = 0;
  for (const c of chunks) total += c.byteLength;
  const out = new Uint8Array(total);
  let offset = 0;
  for (const c of chunks) {
    out.set(c, offset);
    offset += c.byteLength;
  }
  return out;
}

export const XtermTerminalPanel: React.FC<XtermTerminalPanelProps> = React.memo(
  ({
    dict,
    terminalRef,
    resolvedTheme,
    onPtyStdin,
    tabs,
    activePtyId,
    onSelectPty,
    onCreatePty,
    onClosePty,
    dockPosition = "right",
    onToggleDock,
    onCollapse,
    visible = true,
    onResizePty,
    getBufferedChunks,
  }) => {
    const hostRef = useRef<HTMLDivElement | null>(null);
    const xtermInstanceRef = useRef<Terminal | null>(null);
    const fitAddonRef = useRef<FitAddon | null>(null);
    const onPtyStdinRef = useRef(onPtyStdin);
    const onResizePtyRef = useRef(onResizePty);
    const getBufferedChunksRef = useRef(getBufferedChunks);
    const tabsRef = useRef(tabs);
    const activePtyIdRef = useRef(activePtyId);
    const visibleRef = useRef(visible);
    const replayedPtyIdRef = useRef<number | null>(null);
    const replayedChunkCountRef = useRef<number>(0);

    // rAF write coalescing queue (zero React state churn per PTY frame)
    const pendingWriteChunksRef = useRef<Uint8Array[]>([]);
    const flushRafRef = useRef<number | null>(null);

    // Debounced resize RPC state
    const resizeTimerRef = useRef<number | null>(null);
    const lastSentResizeRef = useRef<{ ptyId: number; rows: number; cols: number } | null>(null);

    onPtyStdinRef.current = onPtyStdin;
    onResizePtyRef.current = onResizePty;
    getBufferedChunksRef.current = getBufferedChunks;
    tabsRef.current = tabs;
    activePtyIdRef.current = activePtyId;
    visibleRef.current = visible;

    const scheduleResizeRpc = (immediate = false) => {
      const container = hostRef.current;
      const term = xtermInstanceRef.current;
      const ptyId = activePtyIdRef.current;
      if (!visibleRef.current || !container || !term || ptyId === null) return;
      if (container.clientWidth === 0 || container.clientHeight === 0) return;

      const emitIfChanged = () => {
        const curTerm = xtermInstanceRef.current;
        const curPty = activePtyIdRef.current;
        const cb = onResizePtyRef.current;
        if (!curTerm || curPty === null || !cb || !visibleRef.current) return;
        const rows = curTerm.rows;
        const cols = curTerm.cols;
        if (!Number.isFinite(rows) || !Number.isFinite(cols) || rows <= 0 || cols <= 0) return;
        const prev = lastSentResizeRef.current;
        if (prev && prev.ptyId === curPty && prev.rows === rows && prev.cols === cols) return;
        lastSentResizeRef.current = { ptyId: curPty, rows, cols };
        cb(curPty, rows, cols);
      };

      if (resizeTimerRef.current !== null) {
        window.clearTimeout(resizeTimerRef.current);
        resizeTimerRef.current = null;
      }
      if (immediate) {
        emitIfChanged();
      } else {
        resizeTimerRef.current = window.setTimeout(() => {
          resizeTimerRef.current = null;
          emitIfChanged();
        }, 120);
      }
    };

    const safeFitAndResize = (immediate = false) => {
      const container = hostRef.current;
      if (!visibleRef.current || !container) return;
      if (container.clientWidth === 0 || container.clientHeight === 0) return;
      try {
        fitAddonRef.current?.fit();
        scheduleResizeRpc(immediate);
      } catch {
        // Ignore hidden or zero-dimension frame
      }
    };

    const flushPendingWrites = () => {
      flushRafRef.current = null;
      const term = xtermInstanceRef.current;
      const queued = pendingWriteChunksRef.current;
      if (!term || queued.length === 0) return;
      pendingWriteChunksRef.current = [];
      const payload = concatUint8Arrays(queued);
      term.write(payload);
    };

    const getTabChunks = (ptyId: number): Uint8Array[] => {
      if (getBufferedChunksRef.current) {
        return getBufferedChunksRef.current(ptyId);
      }
      return tabsRef.current.find((item) => item.ptyId === ptyId)?.outputChunks ?? [];
    };

    useImperativeHandle(terminalRef, () => ({
      writeRawBytes: (bytes: Uint8Array, ptyId?: number) => {
        const term = xtermInstanceRef.current;
        if (!term || bytes.byteLength === 0) return;
        if (ptyId !== undefined && activePtyIdRef.current !== null && ptyId !== activePtyIdRef.current) {
          return;
        }
        pendingWriteChunksRef.current.push(bytes);
        if (replayedPtyIdRef.current !== null && replayedPtyIdRef.current === activePtyIdRef.current) {
          replayedChunkCountRef.current += 1;
        }
        if (flushRafRef.current === null) {
          if (typeof requestAnimationFrame === "function") {
            flushRafRef.current = requestAnimationFrame(flushPendingWrites);
          } else {
            flushPendingWrites();
          }
        }
      },
      clearTerminal: () => {
        pendingWriteChunksRef.current = [];
        xtermInstanceRef.current?.clear();
      },
      fit: () => {
        safeFitAndResize(false);
      },
      focus: () => {
        try {
          xtermInstanceRef.current?.focus();
        } catch {
          // ignore focus failures in detached/headless trees
        }
      },
    }));

    // 1. Mount xterm.js instance once; preserve across collapse/dock visibility changes
    useEffect(() => {
      const container = hostRef.current;
      if (!container) return;

      const imeBridge = createXtermWkWebViewImeBridge();
      const term = new Terminal({
        cursorBlink: true,
        screenReaderMode: true,
        fontSize: 12,
        lineHeight: 1.4,
        fontFamily:
          "'SF Mono', 'JetBrains Mono', Menlo, 'PingFang SC', 'Hiragino Sans GB', 'Noto Sans CJK SC', monospace",
        scrollback: 5000,
        allowProposedApi: true,
        theme: resolvedTheme === "light" ? LIGHT_XTERM_THEME : DARK_XTERM_THEME,
      });

      const fitAddon = new FitAddon();
      fitAddonRef.current = fitAddon;
      term.loadAddon(fitAddon);
      term.open(container);
      container.style.flex = "1 1 auto";
      container.style.minHeight = dockPosition === "bottom" ? "80px" : "180px";
      container.style.height = "100%";

      let detachImeListener = () => {};
      if (term.textarea) {
        hardenWkWebViewTextareaLayout(term.textarea);
        detachImeListener = imeBridge.hardenHelperTextarea(
          term.textarea,
          "nx-terminal-input-main",
          dict.inspector.terminalInputAria
        );
      }

      term.attachCustomKeyEventHandler((ev) => imeBridge.handleCustomKeyEvent(ev));

      let webglAddon: WebglAddon | null = null;
      try {
        const probeCanvas = document.createElement("canvas");
        if (probeCanvas.getContext("webgl2")) {
          webglAddon = new WebglAddon();
          webglAddon.onContextLoss(() => {
            webglAddon?.dispose();
            webglAddon = null;
          });
          term.loadAddon(webglAddon);
        }
      } catch {
        webglAddon?.dispose();
        webglAddon = null;
      }

      try {
        if (container.clientWidth > 0 && container.clientHeight > 0) {
          fitAddon.fit();
        }
      } catch {
        // Ignore zero-size container in jsdom
      }

      const dataSub = term.onData((data) => {
        if (imeBridge.shouldForwardPtyData(data)) {
          onPtyStdinRef.current(data);
        }
      });

      const resizeObserver =
        typeof ResizeObserver !== "undefined"
          ? new ResizeObserver(() => {
              safeFitAndResize(false);
            })
          : null;
      resizeObserver?.observe(container);

      xtermInstanceRef.current = term;

      // Replay active tab's buffered chunks immediately on initial mount (no blank terminal!)
      const initialPtyId = activePtyIdRef.current;
      if (initialPtyId !== null) {
        const chunks = getTabChunks(initialPtyId);
        for (const chunk of chunks) {
          term.write(chunk);
        }
        replayedPtyIdRef.current = initialPtyId;
        replayedChunkCountRef.current = chunks.length;
      }

      // Fit without stealing focus from composer/inspector
      const mountFitRaf = requestAnimationFrame(() => {
        safeFitAndResize(false);
      });

      return () => {
        cancelAnimationFrame(mountFitRaf);
        if (flushRafRef.current !== null) {
          cancelAnimationFrame(flushRafRef.current);
          flushRafRef.current = null;
        }
        if (resizeTimerRef.current !== null) {
          window.clearTimeout(resizeTimerRef.current);
          resizeTimerRef.current = null;
        }
        pendingWriteChunksRef.current = [];
        resizeObserver?.disconnect();
        dataSub.dispose();
        detachImeListener();
        webglAddon?.dispose();
        term.dispose();
        xtermInstanceRef.current = null;
        fitAddonRef.current = null;
        replayedPtyIdRef.current = null;
        replayedChunkCountRef.current = 0;
        lastSentResizeRef.current = null;
      };
      // Mount once; theme & visibility update via dedicated effects below
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);

    // 2. Sync xterm theme when resolvedTheme changes
    useEffect(() => {
      try {
        if (xtermInstanceRef.current) {
          xtermInstanceRef.current.options.theme =
            resolvedTheme === "light" ? LIGHT_XTERM_THEME : DARK_XTERM_THEME;
        }
      } catch {
        // Guard against headless renderer transitions
      }
    }, [resolvedTheme]);

    // 3. Re-fit and sync PTY dimensions when hidden terminal becomes visible again (without stealing focus)
    useEffect(() => {
      if (!visible) return;
      const raf = requestAnimationFrame(() => {
        safeFitAndResize(false);
      });
      return () => cancelAnimationFrame(raf);
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [visible, dockPosition]);

    // 4. Replay output buffer when switching activePtyId (never steal focus!)
    useEffect(() => {
      const term = xtermInstanceRef.current;
      if (!term || activePtyId === null) return;
      const chunks = getTabChunks(activePtyId);

      if (replayedPtyIdRef.current !== activePtyId) {
        pendingWriteChunksRef.current = [];
        term.reset();
        for (const chunk of chunks) {
          term.write(chunk);
        }
        replayedPtyIdRef.current = activePtyId;
        replayedChunkCountRef.current = chunks.length;
        lastSentResizeRef.current = null;
        requestAnimationFrame(() => {
          safeFitAndResize(false);
        });
        return;
      }

      if (chunks.length > replayedChunkCountRef.current) {
        for (let i = replayedChunkCountRef.current; i < chunks.length; i++) {
          term.write(chunks[i]);
        }
        replayedChunkCountRef.current = chunks.length;
      }
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [activePtyId, tabs]);

    const focusTerminal = () => {
      try {
        xtermInstanceRef.current?.focus();
      } catch {
        // ignore focus failures in detached/headless trees
      }
    };

    const runQuickCommand = (cmd: string) => {
      onPtyStdin(`${cmd}\r`);
      focusTerminal();
    };

    return (
      <div
        className={`nx-terminal-pane ${visible ? "" : "is-hidden"}`}
        data-hidden={visible ? undefined : "true"}
        aria-hidden={visible ? undefined : true}
        {...axProps("nx-terminal-region-main", dict.inspector.terminalTitle)}
      >
        <div className="nx-terminal-bar">
          <div className="nx-terminal-bar-title">
            <TerminalSquare size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.inspector.terminalTitle}</span>
          </div>

          <div className="nx-terminal-bar-actions">
            <button
              type="button"
              className="nx-mini-btn"
              onClick={() => runQuickCommand("nexus status")}
              {...axProps("nx-terminal-btn-status", dict.inspector.terminalRunStatus)}
            >
              <Play size={11} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.inspector.terminalRunStatus}</span>
            </button>
            <button
              type="button"
              className="nx-mini-btn"
              onClick={() => runQuickCommand("clear")}
              {...axProps("nx-terminal-btn-clear", dict.inspector.terminalClear)}
            >
              <RotateCcw size={11} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.inspector.terminalClear}</span>
            </button>

            {onToggleDock && (
              <button
                type="button"
                className="nx-bottom-terminal-dock-btn"
                onClick={onToggleDock}
                title={
                  dockPosition === "bottom"
                    ? dict.inspector.terminalDockRight
                    : dict.inspector.terminalDockBottom
                }
                {...axProps(
                  "nx-terminal-btn-dock",
                  dockPosition === "bottom"
                    ? dict.inspector.terminalDockRight
                    : dict.inspector.terminalDockBottom
                )}
              >
                {dockPosition === "bottom" ? (
                  <PanelRight size={12} strokeWidth={1.85} aria-hidden="true" focusable="false" />
                ) : (
                  <PanelBottom size={12} strokeWidth={1.85} aria-hidden="true" focusable="false" />
                )}
                <span>
                  {dockPosition === "bottom"
                    ? dict.inspector.terminalDockRight
                    : dict.inspector.terminalDockBottom}
                </span>
              </button>
            )}

            {onCollapse && (
              <button
                type="button"
                className="nx-bottom-terminal-collapse-btn"
                onClick={onCollapse}
                title={dict.inspector.terminalCollapseAria}
                {...axProps("nx-terminal-btn-collapse", dict.inspector.terminalCollapseAria)}
              >
                <ChevronDown size={13} strokeWidth={2} aria-hidden="true" focusable="false" />
              </button>
            )}
          </div>
        </div>

        <div className="nx-terminal-tabs" role="tablist" aria-label={dict.inspector.terminalTabsAria}>
          {tabs.map((tab) => (
            <div key={tab.ptyId} className={`nx-terminal-tab ${tab.ptyId === activePtyId ? "is-active" : ""}`}>
              <button
                type="button"
                role="tab"
                aria-selected={tab.ptyId === activePtyId}
                style={{ border: 0, background: "transparent", color: "inherit", padding: 0 }}
                onClick={() => onSelectPty(tab.ptyId)}
                {...axProps(`nx-terminal-tab-${tab.ptyId}`, tab.title)}
              >
                {tab.title}
              </button>
              {tabs.length > 1 && (
                <button
                  type="button"
                  className="nx-terminal-tab-close"
                  style={{ border: 0, background: "transparent", color: "inherit", padding: 2 }}
                  onClick={() => onClosePty(tab.ptyId)}
                  {...axProps(`nx-terminal-tab-close-${tab.ptyId}`, dict.inspector.terminalCloseTab)}
                >
                  <X size={10} aria-hidden="true" />
                </button>
              )}
            </div>
          ))}
          <button
            type="button"
            className="nx-terminal-btn-new-tab"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: 4,
              border: 0,
              background: "transparent",
              color: "inherit",
            }}
            onClick={onCreatePty}
            {...axProps("nx-terminal-btn-new-tab", dict.inspector.terminalNewTab)}
          >
            <Plus size={11} aria-hidden="true" />
            <span>{dict.inspector.terminalNewTab}</span>
          </button>
        </div>

        <div
          ref={hostRef}
          className="nx-xterm-host"
          onMouseDown={focusTerminal}
          onClick={focusTerminal}
        />
      </div>
    );
  }
);
XtermTerminalPanel.displayName = "XtermTerminalPanel";
