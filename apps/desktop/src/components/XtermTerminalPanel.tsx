import React, { useEffect, useImperativeHandle, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import "@xterm/xterm/css/xterm.css";
import { Play, RotateCcw, TerminalSquare } from "lucide-react";
import { axProps } from "../lib/axContract";
import { createXtermWkWebViewImeBridge } from "../lib/imeGuard";

export interface XtermHandle {
  writeRawBytes: (bytes: Uint8Array) => void;
  clearTerminal: () => void;
  fit: () => void;
}

export interface XtermTerminalPanelProps {
  terminalRef: React.Ref<XtermHandle>;
  resolvedTheme: "dark" | "light";
  onPtyStdin: (data: string) => void;
}

const DARK_XTERM_THEME = {
  background: "#080a0f",
  foreground: "#f3f1ea",
  cursor: "#2de1c2",
  selectionBackground: "rgba(45, 225, 194, 0.24)",
  black: "#111520",
  green: "#3dd68c",
  cyan: "#2de1c2",
  blue: "#5e9eff",
  yellow: "#ffb400",
  red: "#ff5c39",
};

const LIGHT_XTERM_THEME = {
  background: "#e6ebf4",
  foreground: "#0f1420",
  cursor: "#0d9488",
  selectionBackground: "rgba(13, 148, 136, 0.22)",
  black: "#0f1420",
  green: "#15803d",
  cyan: "#0f766e",
  blue: "#2563eb",
  yellow: "#b45309",
  red: "#dc2626",
};

function stampXtermAccessibilityNodes(container: HTMLElement) {
  const tree = container.querySelector<HTMLElement>(".xterm-accessibility-tree");
  if (tree) {
    tree.id = "nx-terminal-list-a11y";
    tree.setAttribute("data-automation-id", "nx-terminal-list-a11y");
    tree.setAttribute("aria-label", "Terminal Screen Reader Output Rows");
    const rows = Array.from(tree.querySelectorAll<HTMLElement>('[role="listitem"]'));
    rows.forEach((row, idx) => {
      const rowId = `nx-terminal-listitem-row-${idx + 1}`;
      row.id = rowId;
      row.setAttribute("data-automation-id", rowId);
      if (!row.getAttribute("aria-label")) {
        row.setAttribute("aria-label", `Terminal Row ${idx + 1}`);
      }
    });
  }

  const live = container.querySelector<HTMLElement>(".live-region");
  if (live) {
    live.id = "nx-terminal-status-live";
    live.setAttribute("data-automation-id", "nx-terminal-status-live");
    live.setAttribute("aria-label", "Terminal Live Output Announcement");
    live.setAttribute("aria-live", "polite");
  }
}

export const XtermTerminalPanel: React.FC<XtermTerminalPanelProps> = ({
  terminalRef,
  resolvedTheme,
  onPtyStdin,
}) => {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const xtermInstanceRef = useRef<Terminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const onPtyStdinRef = useRef(onPtyStdin);
  onPtyStdinRef.current = onPtyStdin;

  const [rendererMode, setRendererMode] = useState<"webgl" | "dom">("dom");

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
        // Ignore hidden or zero-dimension layout frame
      }
    },
  }));

    // Sync xterm palette live with 3-Mode System / Dark / Light Appearance Engine (`WO-01`)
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
      lineHeight: 1.38,
      fontFamily:
        "'JetBrains Mono', 'SF Mono', Menlo, 'PingFang SC', 'Hiragino Sans GB', 'Noto Sans CJK SC', monospace",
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
        "Embedded Shared PTY Terminal Input (screenReaderMode Active)"
      );
    }

    stampXtermAccessibilityNodes(container);
    const resizeSub = term.onResize(() => stampXtermAccessibilityNodes(container));

    term.attachCustomKeyEventHandler((ev) => imeBridge.handleCustomKeyEvent(ev));

    let webglAddon: WebglAddon | null = null;
    try {
      const probeCanvas = document.createElement("canvas");
      if (probeCanvas.getContext("webgl2")) {
        webglAddon = new WebglAddon();
        webglAddon.onContextLoss(() => {
          webglAddon?.dispose();
          webglAddon = null;
          setRendererMode("dom");
        });
        term.loadAddon(webglAddon);
        setRendererMode("webgl");
      } else {
        setRendererMode("dom");
      }
    } catch {
      webglAddon?.dispose();
      webglAddon = null;
      setRendererMode("dom");
    }

    try {
      fitAddon.fit();
    } catch {
      // Ignore zero-size container during jsdom unit tests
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
              stampXtermAccessibilityNodes(container);
            } catch {
              // no-op
            }
          })
        : null;
    resizeObserver?.observe(container);

    xtermInstanceRef.current = term;

    return () => {
      resizeObserver?.disconnect();
      resizeSub.dispose();
      dataSub.dispose();
      detachImeListener();
      term.dispose();
      xtermInstanceRef.current = null;
      fitAddonRef.current = null;
    };
    // Mount once; theme updates dynamically via dedicated effect above!
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const runQuickCommand = (cmd: string) => {
    onPtyStdin(`${cmd}\r`);
  };

  return (
    <section
      role="region"
      className="nx-dock-card nx-terminal-card"
      {...axProps(
        "nx-terminal-region-main",
        "Shared nexus-pty-shim Live Terminal (screenReaderMode Enabled)"
      )}
    >
      <header className="nx-dock-header">
        <div className="nx-dock-title-group">
          <TerminalSquare
            size={14}
            className="nx-accent-text"
            aria-hidden="true"
            focusable="false"
          />
          <span className="nx-dock-title">Shared PTY · nexus-pty-shim</span>
          <span className="nx-mono-tag">
            {rendererMode === "webgl" ? "WebGL2 + AX Reader" : "AX ScreenReader Mode"}
          </span>
        </div>

        <div
          role="toolbar"
          className="nx-dock-actions"
          {...axProps("nx-terminal-toolbar-quick", "Quick PTY Diagnostic Commands")}
        >
          <button
            type="button"
            className="nx-ghost-btn"
            onClick={() => runQuickCommand("nexus status")}
            {...axProps("nx-terminal-btn-status", "Run nexus status in Shared PTY")}
          >
            <Play size={11} aria-hidden="true" focusable="false" />
            <span>nexus status</span>
          </button>
          <button
            type="button"
            className="nx-ghost-btn"
            onClick={() => runQuickCommand("cargo test")}
            {...axProps("nx-terminal-btn-cargo-test", "Run cargo test in Shared PTY")}
          >
            <Play size={11} aria-hidden="true" focusable="false" />
            <span>cargo test</span>
          </button>
          <button
            type="button"
            className="nx-ghost-btn"
            onClick={() => runQuickCommand("clear")}
            {...axProps("nx-terminal-btn-clear", "Clear Shared PTY Terminal")}
          >
            <RotateCcw size={11} aria-hidden="true" focusable="false" />
            <span>Clear</span>
          </button>
        </div>
      </header>

      <div ref={hostRef} className="nx-xterm-host" />
    </section>
  );
};
