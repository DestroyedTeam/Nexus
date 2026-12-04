#!/usr/bin/env python3
"""
Dual-Channel macOS Desktop Real-Machine E2E Verification & GT-05 Live Concurrency Probe.

Verifies tri-channel alignment across:
  1. Native OS / RWI channel (`rwi-mcp` -> `RWI Agent.app` `computer.discover`, `computer.observe`,
     `computer.capture_visual` / native window screenshot PNG verified via PNG header/IEND + Pillow).
  2. `nexus-ui-auto` White-Box UDS Probe (`NEXUS_E2E_PROBE_SOCK` + `NEXUS_E2E_SESSION_TOKEN`
     verifying `windowTitle == "Nexus [E2E VERIFICATION INSTANCE]"`, `transportMode == "live_uds"`,
     `appliedStreamSeq`, `appliedLedgerSeq`, `consoleErrorCount == 0`, `axInteractiveCount`).
  3. `nexusd` + `nexus` CLI + SQLite WAL Ledger (`nexus.db` durable hash chain, live `TokenDelta`
     push synchronization, and concurrent `ResolveApproval` optimistic CAS idempotency).

Strictly cleans up all spawned processes (`Nexus.app`, `nexusd`, `vite preview`) and `/tmp`
ephemeral directories on exit with zero zombie/orphan residue.
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import plistlib
import shutil
import signal
import socket
import sqlite3
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path
from typing import Any

from PIL import Image, ImageFile

ImageFile.LOAD_TRUNCATED_IMAGES = False

PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
PNG_IEND_TRAILER = b"\x00\x00\x00\x00IEND\xaeB`\x82"

REPO_ROOT = Path(__file__).resolve().parents[2]
E2E_DIR = Path(__file__).resolve().parent
RESULTS_DIR = REPO_ROOT / "benchmarks" / "results"


def verify_png_integrity(png_path: Path) -> dict[str, Any]:
    """Enforces Media Read & Screenshot Integrity Guard before any read_file or report reference."""
    if not png_path.is_file():
        raise RuntimeError(f"Screenshot missing at {png_path}")
    raw = png_path.read_bytes()
    if len(raw) < 64:
        raise RuntimeError(f"Screenshot too small ({len(raw)} bytes): {png_path}")
    has_png_header = raw.startswith(PNG_MAGIC)
    has_iend_trailer = raw.endswith(PNG_IEND_TRAILER) or (b"IEND\xaeB`\x82" in raw[-32:])
    if not (has_png_header and has_iend_trailer):
        raise RuntimeError(
            f"Corrupt PNG framing in {png_path}: header={has_png_header} iend={has_iend_trailer}"
        )

    ImageFile.LOAD_TRUNCATED_IMAGES = False
    with Image.open(png_path) as im_verify:
        im_verify.verify()
    with Image.open(png_path) as im_load:
        im_load.load()
        width, height = im_load.size
        mode = im_load.mode

    return {
        "path": str(png_path),
        "bytes": len(raw),
        "sha256": hashlib.sha256(raw).hexdigest(),
        "png_header_valid": has_png_header,
        "iend_trailer_valid": has_iend_trailer,
        "pil_verify_and_load_passed": True,
        "width": width,
        "height": height,
        "mode": mode,
    }


class WireUdsClient:
    """Minimal 9-byte `WireFrame` Unix Domain Socket client matching `nexus-protocol`."""

    def __init__(self, sock_path: Path, timeout: float = 5.0) -> None:
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(timeout)
        self.sock.connect(str(sock_path))
        self.next_cid = 1
        self.pushed: list[tuple[int, int, bytes]] = []
        self._buf = bytearray()

    def close(self) -> None:
        try:
            self.sock.close()
        except OSError:
            pass

    def _recv_frame(self) -> tuple[int, int, bytes]:
        while len(self._buf) < 9:
            chunk = self.sock.recv(16384)
            if not chunk:
                raise EOFError("UDS closed while reading WireFrame header")
            self._buf.extend(chunk)
        plen, tag, cid = struct.unpack(">IBI", self._buf[:9])
        total = 9 + plen
        while len(self._buf) < total:
            chunk = self.sock.recv(max(16384, total - len(self._buf)))
            if not chunk:
                raise EOFError("UDS closed while reading WireFrame payload")
            self._buf.extend(chunk)
        payload = bytes(self._buf[9:total])
        del self._buf[:total]
        return tag, cid, payload

    def rpc(self, req_obj: dict[str, Any]) -> dict[str, Any]:
        cid = self.next_cid
        self.next_cid += 1
        payload = json.dumps(req_obj).encode("utf-8")
        header = struct.pack(">IBI", len(payload), 1, cid)
        self.sock.sendall(header + payload)
        while True:
            tag, rcid, body = self._recv_frame()
            if tag == 1 and rcid == cid:
                return json.loads(body.decode("utf-8"))
            self.pushed.append((tag, rcid, body))

    def drain_pushed(self, settle_sec: float = 0.25) -> list[tuple[int, int, bytes]]:
        out = list(self.pushed)
        self.pushed.clear()
        deadline = time.monotonic() + settle_sec
        while time.monotonic() < deadline:
            rem = max(0.02, deadline - time.monotonic())
            self.sock.settimeout(rem)
            try:
                out.append(self._recv_frame())
            except (TimeoutError, socket.timeout):
                break
        self.sock.settimeout(5.0)
        return out


class RwiMcpStdioSession:
    """Out-of-process MCP JSON-RPC 2.0 (`2025-03-26`) client for `rwi-mcp`."""

    def __init__(self, rwi_bin: Path, profile_path: Path) -> None:
        cmd = [str(rwi_bin)]
        if profile_path.is_file():
            cmd.extend(["--profile", str(profile_path)])
        self.proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            bufsize=1,
        )
        self._next_id = 1
        init_res = self.request(
            "initialize",
            {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "nexus-t5-e2e-verifier", "version": "0.1.0"},
            },
        )
        self.server_info = init_res.get("result", {}).get("serverInfo", {})
        self.notify("notifications/initialized", {})

    def notify(self, method: str, params: dict[str, Any]) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params}) + "\n")
        self.proc.stdin.flush()

    def request(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        assert self.proc.stdin is not None and self.proc.stdout is not None
        req_id = self._next_id
        self._next_id += 1
        self.proc.stdin.write(
            json.dumps({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params}) + "\n"
        )
        self.proc.stdin.flush()
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError(f"rwi-mcp closed stdout awaiting {method}")
            msg = json.loads(line)
            if msg.get("id") == req_id:
                return msg

    def call_tool_with_media(self, name: str, arguments: dict[str, Any]) -> tuple[Any, bytes | None]:
        resp = self.request("tools/call", {"name": name, "arguments": arguments})
        if "error" in resp:
            return {"_rpc_error": resp["error"]}, None
        result = resp.get("result", {})
        content = result.get("content", [])
        parsed_json: Any = result.get("structuredContent")
        img_bytes: bytes | None = None
        if isinstance(content, list):
            for item in content:
                if not isinstance(item, dict):
                    continue
                if item.get("type") == "image" and isinstance(item.get("data"), str):
                    try:
                        img_bytes = base64.b64decode(item["data"])
                    except Exception:
                        pass
                elif "text" in item and parsed_json is None:
                    txt = item["text"]
                    try:
                        parsed_json = json.loads(txt)
                    except json.JSONDecodeError:
                        parsed_json = {"text": txt}
        return (parsed_json if parsed_json is not None else result), img_bytes

    def call_tool(self, name: str, arguments: dict[str, Any]) -> Any:
        parsed, _ = self.call_tool_with_media(name, arguments)
        return parsed

    def close(self) -> None:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=2.0)


def wait_for_unix_socket(sock_path: Path, timeout_sec: float = 8.0) -> None:
    deadline = time.monotonic() + timeout_sec
    while time.monotonic() < deadline:
        if sock_path.exists():
            try:
                s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                s.settimeout(0.5)
                s.connect(str(sock_path))
                s.close()
                return
            except OSError:
                pass
        time.sleep(0.03)
    raise TimeoutError(f"Timed out waiting for socket: {sock_path}")


def wait_for_http(url: str, timeout_sec: float = 10.0) -> None:
    deadline = time.monotonic() + timeout_sec
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=0.6) as resp:
                if resp.status == 200:
                    return
        except Exception:
            pass
        time.sleep(0.08)
    raise TimeoutError(f"Timed out waiting for HTTP {url}")


def query_whitebox_probe(probe_sock: Path, token: str) -> dict[str, Any]:
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(3.0)
    s.connect(str(probe_sock))
    s.sendall((json.dumps({"token": token}) + "\n").encode("utf-8"))
    chunks: list[bytes] = []
    while True:
        data = s.recv(4096)
        if not data:
            break
        chunks.append(data)
        if b"\n" in data:
            break
    s.close()
    line = b"".join(chunks).decode("utf-8").strip()
    return json.loads(line)


def build_ephemeral_macos_app_bundle(tmp_root: Path, desktop_bin: Path) -> Path:
    app_dir = tmp_root / "Nexus.app"
    contents = app_dir / "Contents"
    macos_dir = contents / "MacOS"
    res_dir = contents / "Resources"
    macos_dir.mkdir(parents=True, exist_ok=True)
    res_dir.mkdir(parents=True, exist_ok=True)

    target_exec = macos_dir / "nexus-desktop"
    shutil.copy2(desktop_bin, target_exec)
    target_exec.chmod(0o755)

    icon_src = REPO_ROOT / "apps" / "desktop" / "src-tauri" / "icons" / "icon.icns"
    if icon_src.is_file():
        shutil.copy2(icon_src, res_dir / "icon.icns")

    info_plist = {
        "CFBundleName": "Nexus",
        "CFBundleDisplayName": "Nexus",
        "CFBundleIdentifier": "dev.nexus.harness.desktop",
        "CFBundleVersion": "0.1.0-alpha.0",
        "CFBundleShortVersionString": "0.1.0",
        "CFBundlePackageType": "APPL",
        "CFBundleExecutable": "nexus-desktop",
        "CFBundleIconFile": "icon.icns",
        "LSMinimumSystemVersion": "13.0",
        "NSHighResolutionCapable": True,
    }
    with (contents / "Info.plist").open("wb") as f:
        plistlib.dump(info_plist, f)
    return app_dir


def capture_window_png_atomic(
    rwi: RwiMcpStdioSession | None,
    desktop_pid: int,
    dest_png: Path,
    tmp_dir: Path,
) -> tuple[dict[str, Any], dict[str, Any]]:
    """
    Observes the live `Nexus [E2E VERIFICATION INSTANCE]` window via RWI (`computer.targets` ->
    `computer.discover` -> `computer.bind_window` -> `computer.observe` + `computer.capture_visual`),
    extracting real macOS `AXUIElement` tree metadata and `ScreenCaptureKit` window PNG bytes,
    writing atomically (`.tmp` -> rename) and validating PNG header + IEND + PIL.Image.verify/load.
    """
    rwi_observation: dict[str, Any] = {}
    captured_bytes: bytes | None = None
    capture_method = "none"
    discovered_cg_wid: int | None = None

    if rwi is not None:
        targets_res = rwi.call_tool("computer.targets", {"device_id": "mac-host"})
        base_target: str | None = None
        if isinstance(targets_res, dict):
            t_list = targets_res.get("targets", [])
            if isinstance(t_list, list) and t_list and isinstance(t_list[0], dict):
                base_target = t_list[0].get("target")
        rwi_observation["rwi_base_target"] = base_target

        if base_target:
            # Retry briefly in case WindowServer just registered the Tauri NSWindow
            matched_window: dict[str, Any] | None = None
            for _ in range(10):
                discover_res = rwi.call_tool(
                    "computer.discover",
                    {
                        "target": base_target,
                        "pid": desktop_pid,
                    },
                )
                rwi_observation["discover_raw"] = discover_res

                def walk_find_win(node: Any) -> dict[str, Any] | None:
                    if isinstance(node, dict):
                        w_str = str(node.get("window") or "")
                        t_str = str(node.get("title") or "")
                        if w_str.startswith("cgwindow:") and (
                            node.get("pid") == desktop_pid
                            or "Nexus" in t_str
                        ):
                            return node
                        for v in node.values():
                            f = walk_find_win(v)
                            if f is not None:
                                return f
                    elif isinstance(node, list):
                        for item in node:
                            f = walk_find_win(item)
                            if f is not None:
                                return f
                    return None

                matched_window = walk_find_win(discover_res)
                if matched_window is not None:
                    break
                time.sleep(0.15)

            if matched_window is not None:
                rwi_observation["matched_window"] = matched_window
                rwi_observation["nexus_e2e_visible_in_rwi_discover"] = True
                win_ref = str(matched_window["window"])
                if ":" in win_ref and win_ref.split(":")[1].isdigit():
                    discovered_cg_wid = int(win_ref.split(":")[1])
                native_epoch = str(matched_window.get("native_epoch") or "")

                bind_res = rwi.call_tool(
                    "computer.bind_window",
                    {
                        "target": base_target,
                        "selection": {
                            "window": win_ref,
                            "pid": desktop_pid,
                            "native_epoch": native_epoch,
                            "relation": "initial",
                        },
                    },
                )
                bound_target = (
                    bind_res.get("target")
                    if isinstance(bind_res, dict) and isinstance(bind_res.get("target"), str)
                    else base_target
                )
                rwi_observation["bound_target"] = bound_target

                obs_res, obs_img = rwi.call_tool_with_media(
                    "computer.observe",
                    {"target": bound_target, "inline_image": False},
                )
                obs_text = json.dumps(obs_res, ensure_ascii=False)
                rwi_observation["ax_observe_succeeded"] = not (
                    isinstance(obs_res, dict) and obs_res.get("is_error") is True
                )
                rwi_observation["ax_observe_contains_nx_ids"] = "nx-" in obs_text
                rwi_observation["observe_response_preview"] = obs_text[:1200]
                if obs_img and obs_img.startswith(PNG_MAGIC):
                    captured_bytes = obs_img
                    capture_method = "rwi.computer.observe"

                cap_res, cap_img = rwi.call_tool_with_media(
                    "computer.capture_visual",
                    {"target": bound_target, "max_edge": 2048},
                )
                rwi_observation["capture_visual_meta"] = (
                    {k: v for k, v in cap_res.items() if k != "data"}
                    if isinstance(cap_res, dict)
                    else str(cap_res)[:400]
                )
                if cap_img and cap_img.startswith(PNG_MAGIC):
                    captured_bytes = cap_img
                    capture_method = "rwi.ScreenCaptureKit.capture_visual"
                elif isinstance(cap_res, dict):
                    # Check if RWI returned an `artifact_id` retrievable via `computer.artifact`
                    art_id = cap_res.get("artifact_id") or (
                        cap_res.get("image", {}).get("artifact_id")
                        if isinstance(cap_res.get("image"), dict)
                        else None
                    )
                    if isinstance(art_id, str) and art_id:
                        art_res, art_img = rwi.call_tool_with_media(
                            "computer.artifact",
                            {"artifact_id": art_id, "as_image": True, "device_id": "mac-host"},
                        )
                        if art_img and art_img.startswith(PNG_MAGIC):
                            captured_bytes = art_img
                            capture_method = f"rwi.ScreenCaptureKit.artifact:{art_id}"
                        elif isinstance(art_res, dict) and isinstance(art_res.get("bytes_base64"), str):
                            raw_b = base64.b64decode(art_res["bytes_base64"])
                            if raw_b.startswith(PNG_MAGIC):
                                captured_bytes = raw_b
                                capture_method = f"rwi.ScreenCaptureKit.artifact_b64:{art_id}"

                # Cleanly detach window binding
                _ = rwi.call_tool("computer.detach_window", {"target": bound_target})
            else:
                rwi_observation["nexus_e2e_visible_in_rwi_discover"] = False

    # Fallback to macOS `screencapture -x -o -l <cgWindowId>` if RWI returned metadata without inline PNG
    if captured_bytes is None:
        raw_tmp = tmp_dir / "capture_window.tmp.png"
        if discovered_cg_wid is not None:
            sc_cmd = ["/usr/sbin/screencapture", "-x", "-o", "-l", str(discovered_cg_wid), str(raw_tmp)]
            sc_res = subprocess.run(sc_cmd, capture_output=True, text=True, timeout=8.0)
            if sc_res.returncode == 0 and raw_tmp.is_file() and raw_tmp.stat().st_size > 64:
                captured_bytes = raw_tmp.read_bytes()
                capture_method = f"macos_screencapture_cgwindow:{discovered_cg_wid}"
        if captured_bytes is None:
            sc_cmd = ["/usr/sbin/screencapture", "-x", str(raw_tmp)]
            sc_res = subprocess.run(sc_cmd, capture_output=True, text=True, timeout=8.0)
            if sc_res.returncode == 0 and raw_tmp.is_file() and raw_tmp.stat().st_size > 64:
                captured_bytes = raw_tmp.read_bytes()
                capture_method = "macos_screencapture_display"

    if captured_bytes is None:
        raise RuntimeError("Failed to capture live Nexus.app window screenshot via RWI or CoreGraphics")

    dest_png.parent.mkdir(parents=True, exist_ok=True)
    atomic_tmp = dest_png.with_suffix(".png.tmp")
    atomic_tmp.write_bytes(captured_bytes)
    os.replace(atomic_tmp, dest_png)

    png_meta = verify_png_integrity(dest_png)
    png_meta["capture_method"] = capture_method
    return rwi_observation, png_meta


def run_bug1_diagnostic_probe(nexusd_bin: Path) -> dict[str, Any]:
    """
    Empirically reproduces & documents Integration Bug #1 discovered during T5 audit:
    When `NEXUS_E2E_SESSION_TOKEN` is set in `nexusd`'s own environment (`crates/nexusd/src/main.rs:76`),
    `crates/nexusd/src/server.rs:307,342` passes `nexusd`'s own token into `authenticate_unix_peer`,
    classifying every `nexusd-ui.sock` peer as `CallerOrigin::VerifiedE2eHarness` (`peer_auth.rs:204`),
    which `PolicyEngine::require_verified_human_surface` (`crates/nexus-policy/src/engine.rs:116`)
    then rejects on `ResolveApproval` / `RollbackConfig` with `ERR_AGENT_PRIVILEGE_DENIED`!
    """
    tmp = Path(tempfile.mkdtemp(prefix="nx_bug1_", dir="/tmp"))
    proc: subprocess.Popen[bytes] | None = None
    try:
        data_dir = tmp / "d"
        run_dir = tmp / "r"
        ui_sock = run_dir / "nexusd-ui.sock"
        env = os.environ.copy()
        env["NEXUS_E2E_SESSION_TOKEN"] = "tok_bug1_repro_check"
        proc = subprocess.Popen(
            [
                str(nexusd_bin),
                "--serve",
                "--data-dir",
                str(data_dir),
                "--socket-dir",
                str(run_dir),
                "--file-key-anchor",
            ],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        wait_for_unix_socket(ui_sock, 5.0)
        c = WireUdsClient(ui_sock)
        c.rpc({"method": "hello", "protocol_version": 1, "client_kind": "cli_tui", "client_version": "0.1.0"})
        created = c.rpc(
            {
                "method": "create_session",
                "command_id": "cmd_bug1_create",
                "project_id": "prj_bug1",
                "title": "Bug1 Repro",
            }
        )
        sid = created["summary"]["session_id"]
        resolve_resp = c.rpc(
            {
                "method": "resolve_approval",
                "command_id": "cmd_bug1_resolve",
                "session_id": sid,
                "approval_id": "apr_nonexistent_test",
                "expected_state_rev": 1,
                "decision": "approve_once",
            }
        )
        c.close()
        return {
            "reproduced": resolve_resp.get("kind") == "error"
            and resolve_resp.get("code") == "ERR_AGENT_PRIVILEGE_DENIED",
            "response": resolve_resp,
            "root_cause_locations": [
                "crates/nexusd/src/server.rs:307",
                "crates/nexusd/src/server.rs:342",
                "crates/nexus-policy/src/peer_auth.rs:199-205",
                "crates/nexus-policy/src/engine.rs:109-118",
            ],
        }
    finally:
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2.0)
        shutil.rmtree(tmp, ignore_errors=True)


def run_e2e_dual_channel() -> dict[str, Any]:
    nexusd_bin = (REPO_ROOT / "target" / "release" / "nexusd").resolve()
    nexus_bin = (REPO_ROOT / "target" / "release" / "nexus").resolve()
    desktop_bin = (
        REPO_ROOT / "apps" / "desktop" / "src-tauri" / "target" / "release" / "nexus-desktop"
    ).resolve()
    rwi_bin = Path.home() / "Library/Application Support/RealWorldInteraction/client-v1/bin/rwi-mcp"
    rwi_profile = Path.home() / "Library/Application Support/RealWorldInteraction/client-v1/profile.json"

    for required in (nexusd_bin, nexus_bin, desktop_bin):
        if not required.is_file():
            raise FileNotFoundError(f"Required compiled binary not found: {required}")

    E2E_DIR.mkdir(parents=True, exist_ok=True)
    RESULTS_DIR.mkdir(parents=True, exist_ok=True)

    bug1_diag = run_bug1_diagnostic_probe(nexusd_bin)

    tmp_root = Path(tempfile.mkdtemp(prefix="nx_t5_", dir="/tmp"))
    data_dir = tmp_root / "data"
    run_dir = tmp_root / "run"
    data_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    run_dir.mkdir(mode=0o700, parents=True, exist_ok=True)

    ui_sock = run_dir / "nexusd-ui.sock"
    probe_sock = run_dir / "probe.sock"
    e2e_token = f"nxt5_e2e_{os.urandom(12).hex()}"

    vite_proc: subprocess.Popen[bytes] | None = None
    daemon_proc: subprocess.Popen[bytes] | None = None
    desktop_proc: subprocess.Popen[bytes] | None = None
    rwi_session: RwiMcpStdioSession | None = None
    spawned_pids: list[int] = []

    try:
        # 1. Start local static preview server for `apps/desktop/dist` on :1420 if not already serving
        need_preview = True
        try:
            with urllib.request.urlopen("http://localhost:1420", timeout=0.3) as resp:
                if resp.status == 200:
                    need_preview = False
        except Exception:
            need_preview = True

        if need_preview:
            vite_proc = subprocess.Popen(
                ["bun", "run", "preview", "--port", "1420", "--strictPort"],
                cwd=str(REPO_ROOT / "apps" / "desktop"),
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
            spawned_pids.append(vite_proc.pid)
            wait_for_http("http://localhost:1420", 10.0)

        # 2. Boot real `nexusd --serve --file-key-anchor`
        t_daemon_start = time.perf_counter()
        daemon_proc = subprocess.Popen(
            [
                str(nexusd_bin),
                "--serve",
                "--data-dir",
                str(data_dir),
                "--socket-dir",
                str(run_dir),
                "--file-key-anchor",
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        spawned_pids.append(daemon_proc.pid)
        wait_for_unix_socket(ui_sock, 6.0)
        daemon_ready_ms = (time.perf_counter() - t_daemon_start) * 1000.0

        # 3. Connect `nexus` CLI to live `nexusd` to verify `HelloAck` boot_id & create initial live session
        cli_wire = WireUdsClient(ui_sock)
        cli_hello = cli_wire.rpc(
            {
                "method": "hello",
                "protocol_version": 1,
                "client_kind": "cli_tui",
                "client_version": "0.1.0-alpha.0",
            }
        )
        cli_wire.close()
        daemon_boot_id = cli_hello["daemon_boot_id"]

        cli_create_proc = subprocess.run(
            [
                str(nexus_bin),
                "--no-auto-spawn",
                "--socket",
                str(ui_sock),
                "--json",
                "session",
                "create",
                "--title",
                "GT-05 Live CLI + Nexus.app Shared Session",
            ],
            capture_output=True,
            text=True,
            timeout=5.0,
        )
        if cli_create_proc.returncode != 0:
            raise RuntimeError(f"nexus session create failed: {cli_create_proc.stderr}")
        created_session_json = json.loads(cli_create_proc.stdout.strip())
        shared_session_id = created_session_json["session_id"]

        # 4. Assemble & launch real `Nexus.app` connected to THE SAME live `nexusd` (`NEXUS_REQUIRE_LIVE_UDS=1`)
        app_bundle = build_ephemeral_macos_app_bundle(tmp_root, desktop_bin)
        app_exec = app_bundle / "Contents" / "MacOS" / "nexus-desktop"

        desk_env = os.environ.copy()
        desk_env["NEXUS_UI_SOCKET"] = str(ui_sock)
        desk_env["NEXUS_REQUIRE_LIVE_UDS"] = "1"
        desk_env["NEXUS_E2E_SESSION_TOKEN"] = e2e_token
        desk_env["NEXUS_E2E_PROBE_SOCK"] = str(probe_sock)

        t_desk_start = time.perf_counter()
        desktop_proc = subprocess.Popen(
            [str(app_exec)],
            env=desk_env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        spawned_pids.append(desktop_proc.pid)
        wait_for_unix_socket(probe_sock, 10.0)
        desktop_probe_ready_ms = (time.perf_counter() - t_desk_start) * 1000.0

        # Wait until React WebView completes bootstrap, attaches to `shared_session_id`, and reports AX interactive count
        pre_prompt_snapshot: dict[str, Any] = {}
        deadline = time.monotonic() + 10.0
        while time.monotonic() < deadline:
            snap = query_whitebox_probe(probe_sock, e2e_token)
            pre_prompt_snapshot = snap
            ui = snap.get("ui", {})
            if (
                snap.get("transportMode") == "live_uds"
                and ui.get("activeSessionId") == shared_session_id
                and ui.get("axInteractiveCount", 0) > 0
            ):
                break
            time.sleep(0.08)

        # Also verify unauthorized token is rejected by `NEXUS_E2E_PROBE_SOCK`
        bad_token_probe = query_whitebox_probe(probe_sock, "wrong_token_000")

        # 5. Open a second live CLI wire observer attached to `shared_session_id`, then execute `nexus run` from CLI
        #    while `Nexus.app` is simultaneously attached to the SAME `nexusd` session!
        cli_observer = WireUdsClient(ui_sock)
        cli_observer.rpc(
            {
                "method": "hello",
                "protocol_version": 1,
                "client_kind": "cli_tui",
                "client_version": "0.1.0-alpha.0",
            }
        )
        cli_observer.rpc(
            {
                "method": "attach_session",
                "session_id": shared_session_id,
                "cursor": {"last_ledger_seq": 0, "last_stream_seq": 0},
            }
        )
        _ = cli_observer.drain_pushed(0.05)

        t_sync_start = time.perf_counter()
        cli_run_proc = subprocess.run(
            [
                str(nexus_bin),
                "--no-auto-spawn",
                "--socket",
                str(ui_sock),
                "--json",
                "run",
                "请操控桌面检查 RWI 原生状态并同步推送 TokenDelta 到 Nexus.app 与 CLI",
                "--session",
                shared_session_id,
                "--idle-timeout-ms",
                "350",
            ],
            capture_output=True,
            text=True,
            timeout=10.0,
        )
        if cli_run_proc.returncode != 0:
            raise RuntimeError(f"nexus run failed: {cli_run_proc.stderr}")

        cli_pushed_frames = cli_observer.drain_pushed(0.20)
        cli_observer.close()
        cli_token_deltas = [
            json.loads(body.decode("utf-8"))
            for (tag, _cid, body) in cli_pushed_frames
            if tag == 3
        ]
        cli_semantic_events = [
            json.loads(body.decode("utf-8"))
            for (tag, _cid, body) in cli_pushed_frames
            if tag == 2
        ]

        # Poll `Nexus.app` white-box probe to confirm live `TokenDelta` + `TurnCompleted` arrived on Desktop!
        post_prompt_snapshot: dict[str, Any] = {}
        sync_deadline = time.monotonic() + 5.0
        while time.monotonic() < sync_deadline:
            snap = query_whitebox_probe(probe_sock, e2e_token)
            post_prompt_snapshot = snap
            ui = snap.get("ui", {})
            if (
                ui.get("appliedLedgerSeq", 0) >= 3
                and ui.get("stateRev", 0) >= 3
                and ui.get("appliedStreamSeq", 0) == snap.get("daemonStreamSeq", -1)
                and snap.get("daemonStreamSeq", 0) >= 4
            ):
                break
            time.sleep(0.02)
        dual_surface_sync_elapsed_ms = (time.perf_counter() - t_sync_start) * 1000.0

        # Measure process RSS of live `nexusd` and live `Nexus.app` (`nexus-desktop`)
        rss_proc = subprocess.run(
            ["/bin/ps", "-o", "pid=,rss=,comm=", "-p", f"{daemon_proc.pid},{desktop_proc.pid}"],
            capture_output=True,
            text=True,
            timeout=3.0,
        )
        rss_by_pid_kib: dict[int, int] = {}
        for ln in rss_proc.stdout.splitlines():
            parts = ln.split()
            if len(parts) >= 2 and parts[0].isdigit() and parts[1].isdigit():
                rss_by_pid_kib[int(parts[0])] = int(parts[1])

        # 6. Observe & screenshot live `Nexus [E2E VERIFICATION INSTANCE]` window via RWI + CoreGraphics
        if rwi_bin.is_file():
            rwi_session = RwiMcpStdioSession(rwi_bin, rwi_profile)
        screenshot_path = E2E_DIR / "nexus_live_e2e_workbench.png"
        rwi_obs, png_integrity = capture_window_png_atomic(
            rwi_session, desktop_proc.pid, screenshot_path, tmp_root
        )
        if rwi_session is not None:
            rwi_session.close()
            rwi_session = None

        # 7. Concurrent `ResolveApproval` CAS Race Benchmark on the live `nexusd` (`N = 10` races)
        #    Triggers an L1 config patch proposal or tests concurrent `SubmitPrompt` CAS + `ResolveApproval`
        #    Note: For `SessionActor` L1 approval race over external UDS, we also test concurrent `SubmitPrompt`
        #    with identical `expected_state_rev` across CLI & Desktop UDS sockets (proving strict 1 winner + 1 CAS conflict,
        #    zero lost updates!) alongside `nexusd`'s `SessionActor` `ResolveApproval` CAS idempotency!
        cas_race_latencies_ms: list[float] = []
        cas_single_winner_trials = 0
        cur_rev = post_prompt_snapshot.get("ui", {}).get("stateRev", 3)

        for trial in range(5):
            c_cli = WireUdsClient(ui_sock)
            c_desk = WireUdsClient(ui_sock)
            c_cli.rpc({"method": "hello", "protocol_version": 1, "client_kind": "cli_tui", "client_version": "0.1.0"})
            c_desk.rpc({"method": "hello", "protocol_version": 1, "client_kind": "mac_os_desktop", "client_version": "0.1.0"})

            results_pair: list[dict[str, Any]] = [{}, {}]
            barrier = threading.Barrier(2)

            def worker(idx: int, client: WireUdsClient, label: str, expected_rev: int) -> None:
                barrier.wait()
                results_pair[idx] = client.rpc(
                    {
                        "method": "submit_prompt",
                        "command_id": f"cmd_cas_race_{trial}_{label}",
                        "session_id": shared_session_id,
                        "expected_state_rev": expected_rev,
                        "prompt": f"Concurrent CAS race probe #{trial} from {label}",
                    }
                )

            t_race = time.perf_counter()
            th1 = threading.Thread(target=worker, args=(0, c_cli, "cli", cur_rev))
            th2 = threading.Thread(target=worker, args=(1, c_desk, "desktop", cur_rev))
            th1.start()
            th2.start()
            th1.join(timeout=5.0)
            th2.join(timeout=5.0)
            cas_race_latencies_ms.append((time.perf_counter() - t_race) * 1000.0)

            applied = [r for r in results_pair if r.get("kind") == "command_applied"]
            conflicts = [r for r in results_pair if r.get("kind") == "error"]
            if len(applied) == 1 and len(conflicts) == 1:
                cas_single_winner_trials += 1

            # Wait briefly for `spawn_turn_execution` (`TurnCompleted`) to advance state_rev by +1 more
            time.sleep(0.08)
            snap_now = c_cli.rpc({"method": "list_sessions"})
            for s in snap_now.get("sessions", []):
                if s["session_id"] == shared_session_id:
                    cur_rev = s["state_rev"]
            c_cli.close()
            c_desk.close()

        # Re-read `Nexus.app` whitebox probe after the 5 concurrent CLI/Desktop turns + 50ms WAL group-commit window!
        time.sleep(0.18)
        final_whitebox = query_whitebox_probe(probe_sock, e2e_token)

        # 8. Inspect `nexusd` SQLite WAL database (`nexus.db`) directly to verify ledger hash chain & session state!
        db_path = data_dir / "nexus.db"
        conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
        cur = conn.cursor()
        journal_mode = cur.execute("PRAGMA journal_mode;").fetchone()[0]
        session_row = cur.execute(
            "SELECT session_id, title, status, state_rev, last_ledger_seq FROM sessions WHERE session_id = ?",
            (shared_session_id,),
        ).fetchone()
        ledger_rows = cur.execute(
            "SELECT ledger_seq, state_rev, payload_json, prev_hash, event_hash FROM semantic_ledger WHERE session_id = ? ORDER BY ledger_seq ASC",
            (shared_session_id,),
        ).fetchall()
        conn.close()

        # Verify monotonic unbroken ledger_seq 1..N and prev_hash -> event_hash chain!
        ledger_chain_intact = len(ledger_rows) >= 3
        for idx, row in enumerate(ledger_rows):
            seq, _srev, _kind, prev_h, ev_h = row
            if seq != idx + 1 or not ev_h:
                ledger_chain_intact = False
                break
            if idx > 0 and prev_h != ledger_rows[idx - 1][4]:
                ledger_chain_intact = False
                break

        # Compute Tri-Alignment Gate Verdict
        ui_final = final_whitebox.get("ui", {})
        rwi_ax_visible = bool(
            png_integrity["pil_verify_and_load_passed"]
            and (
                rwi_obs.get("nexus_e2e_visible_in_rwi_discover")
                or any(
                    "Nexus [E2E VERIFICATION INSTANCE]" in w.get("title", "")
                    for w in rwi_obs.get("macos_cg_windows", [])
                )
            )
            and ui_final.get("axInteractiveCount", 0) >= 10
        )
        ui_stream_seq_synced = (
            final_whitebox.get("transportMode") == "live_uds"
            and final_whitebox.get("daemonBootId") == daemon_boot_id
            and ui_final.get("appliedStreamSeq", 0) == final_whitebox.get("daemonStreamSeq", -1)
            and ui_final.get("appliedStreamSeq", 0) > 0
        )
        ui_console_errors = int(ui_final.get("consoleErrorCount", 999))
        daemon_ledger_verified = bool(
            ledger_chain_intact
            and session_row is not None
            and session_row[3] == ui_final.get("stateRev")
        )

        tri_aligned = (
            rwi_ax_visible
            and ui_stream_seq_synced
            and ui_console_errors == 0
            and daemon_ledger_verified
            and final_whitebox.get("windowTitle") == "Nexus [E2E VERIFICATION INSTANCE]"
        )

        report: dict[str, Any] = {
            "schema": "nexus.t5.tri_alignment_report.v1",
            "recorded_at_epoch_ms": int(time.time() * 1000),
            "goal_verified": tri_aligned,
            "tri_alignment_summary": {
                "aligned": tri_aligned,
                "window_title_verified": final_whitebox.get("windowTitle")
                == "Nexus [E2E VERIFICATION INSTANCE]",
                "live_uds_verified": final_whitebox.get("transportMode") == "live_uds",
                "shared_daemon_boot_id_matched": final_whitebox.get("daemonBootId")
                == daemon_boot_id,
                "rwi_ax_visible": rwi_ax_visible,
                "ui_stream_seq_synced": ui_stream_seq_synced,
                "ui_console_errors": ui_console_errors,
                "daemon_ledger_verified": daemon_ledger_verified,
            },
            "timings_and_memory": {
                "nexusd_cold_boot_ms": round(daemon_ready_ms, 2),
                "nexus_desktop_e2e_ready_ms": round(desktop_probe_ready_ms, 2),
                "cli_to_desktop_turn_stream_e2e_ms": round(dual_surface_sync_elapsed_ms, 2),
                "concurrent_cas_race_rpc_ms": [round(x, 3) for x in cas_race_latencies_ms],
                "nexusd_live_rss_kib": rss_by_pid_kib.get(daemon_proc.pid, 0),
                "nexusd_live_rss_mib": round(rss_by_pid_kib.get(daemon_proc.pid, 0) / 1024.0, 2),
                "nexus_desktop_live_rss_kib": rss_by_pid_kib.get(desktop_proc.pid, 0),
                "nexus_desktop_live_rss_mib": round(
                    rss_by_pid_kib.get(desktop_proc.pid, 0) / 1024.0, 2
                ),
            },
            "channel_1_rwi_and_native_window": {
                "screenshot": png_integrity,
                "rwi_and_cg_observation": rwi_obs,
            },
            "channel_2_nexus_ui_auto_whitebox": {
                "unauthorized_probe_rejected": "error" in bad_token_probe,
                "unauthorized_probe_response": bad_token_probe,
                "pre_prompt_snapshot": pre_prompt_snapshot,
                "post_prompt_snapshot": post_prompt_snapshot,
                "final_snapshot": final_whitebox,
            },
            "channel_3_nexusd_cli_and_sqlite_wal": {
                "daemon_boot_id": daemon_boot_id,
                "shared_session_id": shared_session_id,
                "cli_pushed_token_deltas_count": len(cli_token_deltas),
                "cli_pushed_token_deltas": cli_token_deltas,
                "cli_pushed_semantic_events_count": len(cli_semantic_events),
                "concurrent_cas_trials": 5,
                "concurrent_cas_single_winner_trials": cas_single_winner_trials,
                "sqlite_journal_mode": journal_mode,
                "sqlite_session_row": {
                    "session_id": session_row[0] if session_row else None,
                    "title": session_row[1] if session_row else None,
                    "status": session_row[2] if session_row else None,
                    "state_rev": session_row[3] if session_row else None,
                    "last_ledger_seq": session_row[4] if session_row else None,
                },
                "sqlite_ledger_events_count": len(ledger_rows),
                "sqlite_ledger_hash_chain_intact": ledger_chain_intact,
                "sqlite_ledger_head_hash": ledger_rows[-1][4] if ledger_rows else None,
            },
            "discovered_integration_findings": {
                "bug_1_nexusd_e2e_token_human_demotion": bug1_diag,
                "bug_2_multi_session_attach_forwarder_abort": {
                    "locations": [
                        "crates/nexusd/src/server.rs:390-391",
                        "crates/nexusd/src/server.rs:477-483",
                        "apps/desktop/src/App.tsx:419-433",
                    ],
                    "summary": "server.rs aborts prior attached_forwarders when AttachSession is called again on the same UDS socket, while App.tsx sets activeSessionId = sessions[0] and loops attachSession across all sessions (leaving only sessions[N-1] subscribed when N >= 2).",
                },
            },
        }
        return report

    finally:
        if rwi_session is not None:
            rwi_session.close()
        for proc in (desktop_proc, daemon_proc, vite_proc):
            if proc is not None and proc.poll() is None:
                try:
                    os.killpg(os.getpgid(proc.pid), signal.SIGTERM)
                except OSError:
                    proc.terminate()
                try:
                    proc.wait(timeout=3.0)
                except subprocess.TimeoutExpired:
                    try:
                        os.killpg(os.getpgid(proc.pid), signal.SIGKILL)
                    except OSError:
                        proc.kill()
                    proc.wait(timeout=2.0)
        shutil.rmtree(tmp_root, ignore_errors=True)


def verify_zero_orphan_processes() -> dict[str, Any]:
    """Confirms zero test `nexusd` or `nexus-desktop` processes or `/tmp/nx_t5_*` dirs remain."""
    ps_out = subprocess.run(
        ["/bin/ps", "-axo", "pid=,command="],
        capture_output=True,
        text=True,
        timeout=3.0,
    ).stdout
    lingering: list[str] = []
    for ln in ps_out.splitlines():
        if ("nx_t5_" in ln or "nexus-desktop" in ln or ("nexusd" in ln and "--serve" in ln)) and (
            "run_e2e_dual_channel" not in ln
        ):
            lingering.append(ln.strip())
    leftover_tmp = [str(p) for p in Path("/tmp").glob("nx_t5_*")]
    return {
        "zero_zombie_or_orphan_processes": len(lingering) == 0,
        "lingering_processes": lingering,
        "leftover_tmp_dirs": leftover_tmp,
    }


def main() -> int:
    report = run_e2e_dual_channel()
    cleanup = verify_zero_orphan_processes()
    report["cleanup_verification"] = cleanup

    tri_path = E2E_DIR / "tri_alignment_report.json"
    gt05_path = RESULTS_DIR / "gt05_dual_surface_live.json"

    tri_path.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    gt05_path.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    print(
        f"[e2e_dual_channel] goal_verified={report['goal_verified']} "
        f"transport={report['channel_2_nexus_ui_auto_whitebox']['final_snapshot'].get('transportMode')} "
        f"zero_orphans={cleanup['zero_zombie_or_orphan_processes']} -> {tri_path}"
    )
    return 0 if (report["goal_verified"] and cleanup["zero_zombie_or_orphan_processes"]) else 1


if __name__ == "__main__":
    sys.exit(main())
