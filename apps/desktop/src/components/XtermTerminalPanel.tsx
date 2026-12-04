import React, { useEffect, useImperativeHandle, useRef } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import "@xterm/xterm/css/xterm.css";
import { Play, RotateCcw, TerminalSquare } from "lucide-react";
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

export const XtermTerminalPanel: React.FC<XtermTerminalPanelProps> = ({
  dict,
  terminalRef,
  resolvedTheme,
  onPtyStdin,
}) => {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const xtermInstanceRef = useRef<Terminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const onPtyStdinRef = useRef(onPtyStdin);
  onPtyStdinRef.current = onPtyStdin;

  useImperativeHandle(terminalRef, () => ({
    writeRawBytes: (bytes: Uint8Array) => {
      xtermInstanceRef.current?.write(bytes);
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

    let detachImeListener = () => {};
    if (term.textarea) {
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

    return () => {
      resizeObserver?.disconnect();
      dataSub.dispose();
      detachImeListener();
      term.dispose();
      xtermInstanceRef.current = null;
      fitAddonRef.current = null;
    };
    // Mount once; theme updates via dedicated effect above
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const runQuickCommand = (cmd: string) => {
    onPtyStdin(`${cmd}\r`);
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
        </div>
      </div>

      <div ref={hostRef} className="nx-xterm-host" />
    </div>
  );
};
