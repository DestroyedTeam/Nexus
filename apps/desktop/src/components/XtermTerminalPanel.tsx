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
  writeRawBytes: (bytes: Uint8Array) => void;
  clearTerminal: () => void;
  fit: () => void;
}

export interface XtermTerminalPanelProps {
  dict: Dictionary;
  terminalRef: React.Ref<XtermHandle>;
  resolvedTheme: "dark" | "light";
  onPtyStdin: (data: string) => void;
  tabs: Array<{ ptyId: number; title: string; outputChunks: Uint8Array[] }>;
  activePtyId: number | null;
  onSelectPty: (ptyId: number) => void;
  onCreatePty: () => void;
  onClosePty: (ptyId: number) => void;
  dockPosition?: "bottom" | "right";
  onToggleDock?: () => void;
  onCollapse?: () => void;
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

export const XtermTerminalPanel: React.FC<XtermTerminalPanelProps> = ({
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
}) => {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const xtermInstanceRef = useRef<Terminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const onPtyStdinRef = useRef(onPtyStdin);
  const tabsRef = useRef(tabs);
  const activePtyIdRef = useRef(activePtyId);
  const replayedPtyIdRef = useRef<number | null>(null);
  const replayedChunkCountRef = useRef<number>(0);

  onPtyStdinRef.current = onPtyStdin;
  tabsRef.current = tabs;
  activePtyIdRef.current = activePtyId;

  useImperativeHandle(terminalRef, () => ({
    writeRawBytes: (bytes: Uint8Array) => {
      const term = xtermInstanceRef.current;
      if (!term) return;
      term.write(bytes);
      if (replayedPtyIdRef.current !== null && replayedPtyIdRef.current === activePtyIdRef.current) {
        replayedChunkCountRef.current += 1;
      }
    },
    clearTerminal: () => {
      xtermInstanceRef.current?.clear();
    },
    fit: () => {
      try {
        fitAddonRef.current?.fit();
      } catch {
        // Ignore hidden or zero-dimension frame
      }
    },
  }));

  // 1. Mount xterm.js instance FIRST, then immediately replay current active tab outputChunks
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
      scrollback: 3000,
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
      fitAddon.fit();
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
            try {
              fitAddon.fit();
            } catch {
              // no-op
            }
          })
        : null;
    resizeObserver?.observe(container);

    xtermInstanceRef.current = term;

    // Immediately replay active tab's buffered chunks synchronously right after open + fit
    const initialPtyId = activePtyIdRef.current;
    if (initialPtyId !== null) {
      const activeTab = tabsRef.current.find((item) => item.ptyId === initialPtyId);
      if (activeTab) {
        for (const chunk of activeTab.outputChunks) {
          term.write(chunk);
        }
        replayedPtyIdRef.current = initialPtyId;
        replayedChunkCountRef.current = activeTab.outputChunks.length;
      }
    }

    requestAnimationFrame(() => {
      try {
        fitAddon.fit();
        term.focus();
      } catch {
        // Ignore a terminal that has not completed layout yet.
      }
    });

    return () => {
      resizeObserver?.disconnect();
      dataSub.dispose();
      detachImeListener();
      term.dispose();
      xtermInstanceRef.current = null;
      fitAddonRef.current = null;
      replayedPtyIdRef.current = null;
      replayedChunkCountRef.current = 0;
    };
    // Mount once; theme updates via dedicated effect below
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

  // 3. Replay output buffer AFTER terminal mount when activePtyId switches or buffered chunks arrive
  useEffect(() => {
    const term = xtermInstanceRef.current;
    if (!term || activePtyId === null) return;
    const tab = tabs.find((item) => item.ptyId === activePtyId);
    if (!tab) return;

    if (replayedPtyIdRef.current !== activePtyId) {
      term.reset();
      for (const chunk of tab.outputChunks) {
        term.write(chunk);
      }
      replayedPtyIdRef.current = activePtyId;
      replayedChunkCountRef.current = tab.outputChunks.length;
      requestAnimationFrame(() => {
        try {
          fitAddonRef.current?.fit();
          xtermInstanceRef.current?.focus();
        } catch {
          // Ignore a terminal that has not completed layout yet.
        }
      });
      return;
    }

    // Flush any chunks buffered into tab.outputChunks before writeRawBytes was active
    if (tab.outputChunks.length > replayedChunkCountRef.current) {
      for (let i = replayedChunkCountRef.current; i < tab.outputChunks.length; i++) {
        term.write(tab.outputChunks[i]);
      }
      replayedChunkCountRef.current = tab.outputChunks.length;
    }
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
      className="nx-terminal-pane"
      {...axProps("nx-terminal-region-main", dict.inspector.terminalTitle)}
    >
      {/* Clean non-overlapping 28px header bar — zero floating badges over terminal text */}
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
};
