import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { App } from "../App";
import {
  FrameTag,
  WireFrameStreamDecoder,
  decodeUtf8Payload,
  encodeWireFrame,
  parseFlexibleTokenDelta,
} from "../lib/wireProtocol";
import {
  createImeGuardController,
  createXtermWkWebViewImeBridge,
} from "../lib/imeGuard";

describe("9-Byte Binary Multiplexed WireFrame Codec", () => {
  it("reassembles partial headers and coalesced multi-lane binary frames cleanly", () => {
    const decoder = new WireFrameStreamDecoder();
    const enc = new TextEncoder();

    const f1 = encodeWireFrame(FrameTag.TokenDelta, 7, enc.encode('{"delta":"你好"}'));
    const f2 = encodeWireFrame(FrameTag.PtyStream, 1, enc.encode("\x1b[32mok\x1b[0m\r\n"));

    const combined = new Uint8Array(f1.byteLength + f2.byteLength);
    combined.set(f1, 0);
    combined.set(f2, f1.byteLength);

    expect(decoder.push(combined.slice(0, 5))).toHaveLength(0);

    const out = decoder.push(combined.slice(5));
    expect(out).toHaveLength(2);
    expect(out[0].tag).toBe(FrameTag.TokenDelta);
    expect(out[0].channelId).toBe(7);
    expect(decodeUtf8Payload(out[0].payload)).toBe('{"delta":"你好"}');
    expect(out[1].tag).toBe(FrameTag.PtyStream);
    expect(out[1].channelId).toBe(1);
  });
});

describe("WKWebView Bug 165004 CJK IME Composition Guard", () => {
  it("blocks trailing post-compositionend Enter/Escape (keyCode 229 and <35ms Rime/Squirrel) then allows intentional Enter", () => {
    let rafQueue: Array<() => void> = [];
    const guard = createImeGuardController((cb) => rafQueue.push(cb));

    guard.onCompositionStart();
    expect(
      guard.shouldSuppressKeyAction({ key: "Enter", isComposing: true, keyCode: 229 }, 100)
    ).toBe(true);

    guard.onCompositionEnd(200);
    expect(
      guard.shouldSuppressKeyAction({ key: "Enter", isComposing: false, keyCode: 229 }, 202)
    ).toBe(true);

    rafQueue.forEach((fn) => fn());
    rafQueue = [];
    expect(
      guard.shouldSuppressKeyAction({ key: "Escape", isComposing: false, keyCode: 27 }, 214)
    ).toBe(true);

    expect(
      guard.shouldSuppressKeyAction({ key: "Enter", isComposing: false, keyCode: 13 }, 260)
    ).toBe(false);
  });

  it("preserves direct Chinese punctuation in xterm screenReaderMode while blocking post-composition ghost Enter/Space/1-9 and duplicate CJK commits", () => {
    const xtermIme = createXtermWkWebViewImeBridge();
    const preventDefault = vi.fn();
    const stopPropagation = vi.fn();

    // Direct single-stroke Chinese punctuation (`。`, keyCode 229 outside post-composition window) MUST pass through!
    expect(
      xtermIme.handleCustomKeyEvent(
        {
          type: "keydown",
          isComposing: false,
          keyCode: 229,
          key: "。",
          preventDefault,
          stopPropagation,
        },
        100
      )
    ).toBe(true);
    expect(preventDefault).not.toHaveBeenCalled();

    // Composition ends at t=600ms with "测试"
    xtermIme.recordCompositionEndForTest("测试", 600);

    // Post-compositionend ghost Enter and Space within <35ms are blocked
    expect(
      xtermIme.handleCustomKeyEvent(
        {
          type: "keydown",
          isComposing: false,
          keyCode: 229,
          key: "Enter",
          preventDefault,
          stopPropagation,
        },
        605
      )
    ).toBe(false);
    expect(
      xtermIme.handleCustomKeyEvent(
        {
          type: "keydown",
          isComposing: false,
          keyCode: 32,
          key: " ",
          preventDefault,
          stopPropagation,
        },
        612
      )
    ).toBe(false);
    expect(preventDefault).toHaveBeenCalledTimes(2);

    expect(xtermIme.shouldForwardPtyData("测试", 606)).toBe(true);
    expect(xtermIme.shouldForwardPtyData("测试", 614)).toBe(false);
    expect(xtermIme.shouldForwardPtyData("\r", 615)).toBe(true);
  });
});

describe("UIOS DirectionLock Craft & Full macOS AXDOMIdentifier Contract", () => {
  function assertStrictAxSemantics(container: HTMLElement) {
    const interactiveSelector =
      'button:not([hidden]), input:not([hidden]), textarea:not([hidden]), [role="treeitem"], [role="tab"], [role="switch"], [role="dialog"], [role="separator"], [role="list"], [role="listitem"]';
    const nodes = Array.from(container.querySelectorAll<HTMLElement>(interactiveSelector)).filter(
      (el) => !el.closest("[hidden]")
    );
    expect(nodes.length).toBeGreaterThan(15);

    const seenIds = new Set<string>();
    for (const el of nodes) {
      const id = el.getAttribute("id");
      const autoId = el.getAttribute("data-automation-id");
      const ariaLabel = el.getAttribute("aria-label");

      expect(id, `Missing nx-* id on <${el.tagName.toLowerCase()}>`).toMatch(/^nx-[a-z0-9-]+$/);
      expect(autoId).toBe(id);
      expect(ariaLabel && ariaLabel.trim().length > 2, `Missing aria-label on #${id}`).toBe(true);
      expect(seenIds.has(id!), `Duplicate AXDOMIdentifier #${id}`).toBe(false);
      seenIds.add(id!);
    }

    for (const tree of Array.from(container.querySelectorAll('[role="tree"]'))) {
      for (const child of Array.from(tree.children)) {
        expect(child.getAttribute("role")).toBe("treeitem");
      }
    }
    for (const tablist of Array.from(container.querySelectorAll('[role="tablist"]'))) {
      for (const child of Array.from(tablist.children)) {
        expect(child.getAttribute("role")).toBe("tab");
      }
    }
    for (const svg of Array.from(container.querySelectorAll("svg"))) {
      expect(svg.getAttribute("aria-hidden")).toBe("true");
    }
  }

  it("verifies 3-mode appearance engine, splitters, L1 gate before install, L2 write-only secret wipe, and global CJK Escape guard", async () => {
    const { container } = render(<App />);

    await waitFor(() => {
      expect(
        screen.getByRole("tree", { name: /Long-Lived Project Sessions/i })
      ).toBeInTheDocument();
    });

    // Verify stamped xterm helper textarea + accessibility tree + both splitters
    expect(container.querySelector("#nx-terminal-input-main")).not.toBeNull();
    expect(container.querySelector("#nx-workbench-sep-main-split")).not.toBeNull();
    expect(container.querySelector("#nx-workbench-sep-dock-split")).not.toBeNull();
    assertStrictAxSemantics(container);

    // Verify 3-Mode Appearance Engine (`System` -> `Light` -> `Dark`) updates documentElement dataset
    fireEvent.click(screen.getByRole("tab", { name: /Use Crisp Daylight Appearance/i }));
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(document.documentElement.dataset.themeMode).toBe("light");

    fireEvent.click(screen.getByRole("tab", { name: /Use Precision Obsidian Dark Appearance/i }));
    expect(document.documentElement.dataset.theme).toBe("dark");

    // Verify Command Palette (`Cmd+K`) does NOT close when post-compositionend ghost Escape fires within <35ms
    fireEvent.click(screen.getByRole("button", { name: /Open Quick Command Palette/i }));
    const paletteInput = await screen.findByRole("searchbox", {
      name: /Command Palette Search Input/i,
    });
    fireEvent.compositionStart(paletteInput);
    fireEvent.compositionEnd(paletteInput);
    fireEvent.keyDown(paletteInput, { key: "Escape", keyCode: 229, isComposing: false });
    expect(screen.getByRole("dialog", { name: /Quick Command Palette/i })).toBeInTheDocument();

    // Close Command Palette with intentional Escape after waiting >40ms
    await new Promise((r) => setTimeout(r, 45));
    fireEvent.keyDown(paletteInput, { key: "Escape", keyCode: 27, isComposing: false });
    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: /Quick Command Palette/i })).toBeNull();
    });

    // Open L1 Approval Modal and verify dynamic Before/After diff & background `inert`
    const openL1Btn = await screen.findByRole("button", {
      name: /Topbar Alert: Open 1 L1 Approval Card/i,
    });
    fireEvent.click(openL1Btn);
    const dialog = await screen.findByRole("dialog", {
      name: /Anti-Spoofing L1 Security Approval/i,
    });
    expect(dialog).toHaveAttribute("id", "nx-approval-dialog-card");
    expect(container.querySelector(".nx-app-shell")?.hasAttribute("inert")).toBe(true);
    assertStrictAxSemantics(container);

    fireEvent.click(screen.getByRole("button", { name: /Approve Once/i }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });

    // Switch to L2 Security Vault: verify 32x32 monogram tiles, inline lock reasons, and Write-Only wipe
    fireEvent.click(screen.getByRole("tab", { name: /Touch ID L2 Security Vault/i }));
    expect(container.querySelectorAll(".nx-monogram-tile").length).toBeGreaterThanOrEqual(4);
    expect(screen.getAllByText(/Locked — Authenticate Touch ID above/i).length).toBeGreaterThan(0);
    assertStrictAxSemantics(container);

    fireEvent.click(screen.getByRole("button", { name: /Loopback Dev Fallback Ticket/i }));
    const geminiSecretInput = (await screen.findByLabelText(
      /Write-Only Secret Input for GEMINI_API_KEY/i
    )) as HTMLInputElement;
    await waitFor(() => expect(geminiSecretInput).not.toBeDisabled());

    fireEvent.change(geminiSecretInput, { target: { value: "AIzaSySuperSecretWriteOnly999" } });
    fireEvent.click(screen.getByRole("button", { name: /Seal Write-Only GEMINI_API_KEY/i }));

    await waitFor(() => {
      expect(geminiSecretInput.value).toBe("");
      expect(container.innerHTML).not.toContain("AIzaSySuperSecretWriteOnly999");
    });

    // Switch to Marketplace: verify L1 package stays uninstalled until L1 modal is approved!
    fireEvent.click(screen.getByRole("tab", { name: /MCP and Plugin Marketplace/i }));
    assertStrictAxSemantics(container);

    const installGhMcp = screen.getByRole("button", {
      name: /Install github-graphql-checks-mcp/i,
    });
    fireEvent.click(installGhMcp);

    // L1 dialog opens; if user clicks Deny, package MUST NOT be installed!
    const l1Dialog = await screen.findByRole("dialog", {
      name: /Install & Mount github-graphql-checks-mcp/i,
    });
    expect(l1Dialog).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Deny L1 Request/i }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(
      screen.getByRole("button", { name: /Install github-graphql-checks-mcp/i })
    ).toBeInTheDocument();
  });

  it("parses snake_case live nexusd TokenDelta frames, reasoning lane, and raw UTF-8 fallback", () => {
    const enc = new TextEncoder();
    const liveReasoning = parseFlexibleTokenDelta(
      enc.encode(
        JSON.stringify({
          session_id: "ses_live_01",
          lane: "reasoning",
          delta: "Routed via RWI",
        })
      ),
      "ses_fallback",
      7
    );
    expect(liveReasoning).toEqual({
      sessionId: "ses_live_01",
      streamSeq: 0,
      superstep: 7,
      lane: "thinking",
      delta: "Routed via RWI",
    });

    const rawUtf8 = parseFlexibleTokenDelta(enc.encode("plain token chunk"), "ses_live_01", 9);
    expect(rawUtf8).toEqual({
      sessionId: "ses_live_01",
      streamSeq: 0,
      superstep: 9,
      lane: "assistant",
      delta: "plain token chunk",
    });
  });
});
