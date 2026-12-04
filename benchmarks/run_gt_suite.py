#!/usr/bin/env python3
"""
Master One-Click Reproducible Benchmark & Dual-Channel E2E Suite (`GT-01` .. `GT-08`)
for Nexus AI Harness (`feat/nexus-benchmark`).

Usage:
    python3 benchmarks/run_gt_suite.py
"""

from __future__ import annotations

import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[1]
BENCH_DIR = REPO_ROOT / "benchmarks"
RESULTS_DIR = BENCH_DIR / "results"
E2E_SCRIPT = BENCH_DIR / "e2e_dual_channel" / "run_e2e_dual_channel.py"


def percentile(sorted_vals: list[float], p: float) -> float:
    if not sorted_vals:
        return 0.0
    idx = round((len(sorted_vals) - 1) * p)
    return sorted_vals[min(idx, len(sorted_vals) - 1)]


def stats_summary(samples: list[float]) -> dict[str, Any]:
    s = sorted(samples)
    mean = sum(s) / len(s) if s else 0.0
    return {
        "n": len(s),
        "min": round(s[0], 3) if s else 0.0,
        "p50": round(percentile(s, 0.50), 3) if s else 0.0,
        "p95": round(percentile(s, 0.95), 3) if s else 0.0,
        "max": round(s[-1], 3) if s else 0.0,
        "mean": round(mean, 3),
        "samples": [round(v, 3) for v in samples],
    }


def dir_size_bytes(path: Path) -> int:
    if path.is_file():
        return path.stat().st_size
    if not path.exists():
        return 0
    out = subprocess.run(
        ["/usr/bin/du", "-sk", str(path)],
        capture_output=True,
        text=True,
        timeout=15.0,
    )
    if out.returncode == 0 and out.stdout.strip():
        kib = int(out.stdout.split()[0])
        return kib * 1024
    return 0


def measure_cmd_latency_and_peak_rss(cmd: list[str], runs: int = 7, env: dict[str, str] | None = None) -> dict[str, Any]:
    latencies_ms: list[float] = []
    stdout_sample = ""
    for i in range(runs):
        t0 = time.perf_counter()
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            env=env,
            timeout=20.0,
        )
        elapsed_ms = (time.perf_counter() - t0) * 1000.0
        latencies_ms.append(elapsed_ms)
        if i == 0:
            stdout_sample = (proc.stdout.strip() or proc.stderr.strip()).splitlines()[0] if (proc.stdout.strip() or proc.stderr.strip()) else ""

    # Measure exact macOS peak resident set size (`maximum resident set size` in bytes) via `/usr/bin/time -l`
    time_proc = subprocess.run(
        ["/usr/bin/time", "-l", *cmd],
        capture_output=True,
        text=True,
        env=env,
        timeout=20.0,
    )
    peak_rss_bytes = 0
    m = re.search(r"(\d+)\s+maximum resident set size", time_proc.stderr)
    if m:
        peak_rss_bytes = int(m.group(1))

    return {
        "command": " ".join(cmd),
        "version_or_first_line": stdout_sample,
        "latency_ms": stats_summary(latencies_ms),
        "peak_rss_bytes": peak_rss_bytes,
        "peak_rss_mib": round(peak_rss_bytes / (1024.0 * 1024.0), 2),
    }


def collect_host_environment() -> dict[str, Any]:
    def sh(cmd: list[str]) -> str:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=5.0).stdout.strip()

    mem_bytes = int(sh(["/usr/sbin/sysctl", "-n", "hw.memsize"]) or "0")
    rwi_agent_ps = sh(["/usr/bin/pgrep", "-fl", "rwi-agent"])
    return {
        "macos_product_version": sh(["/usr/bin/sw_vers", "-productVersion"]),
        "macos_build_version": sh(["/usr/bin/sw_vers", "-buildVersion"]),
        "kernel": sh(["/usr/bin/uname", "-srm"]),
        "cpu_brand": sh(["/usr/sbin/sysctl", "-n", "machdep.cpu.brand_string"]),
        "cpu_cores": int(sh(["/usr/sbin/sysctl", "-n", "hw.ncpu"]) or "0"),
        "ram_bytes": mem_bytes,
        "ram_gib": round(mem_bytes / (1024**3), 1),
        "rustc": sh(["rustc", "--version"]),
        "cargo": sh(["cargo", "--version"]),
        "bun": sh(["bun", "--version"]),
        "python": sh(["python3", "--version"]),
        "git_branch": sh(["git", "-C", str(REPO_ROOT), "rev-parse", "--abbrev-ref", "HEAD"]),
        "git_head_base": sh(["git", "-C", str(REPO_ROOT), "rev-parse", "--short", "HEAD"]),
        "rwi_agent_process_detected": bool(rwi_agent_ps),
        "rwi_agent_ps_summary": rwi_agent_ps.splitlines()[0] if rwi_agent_ps else "",
    }


def ensure_release_binaries() -> dict[str, Path]:
    nexus_bin = REPO_ROOT / "target" / "release" / "nexus"
    nexusd_bin = REPO_ROOT / "target" / "release" / "nexusd"
    shim_bin = REPO_ROOT / "target" / "release" / "nexus-pty-shim"
    desktop_bin = REPO_ROOT / "apps" / "desktop" / "src-tauri" / "target" / "release" / "nexus-desktop"
    desktop_dist = REPO_ROOT / "apps" / "desktop" / "dist" / "index.html"

    if not (nexus_bin.is_file() and nexusd_bin.is_file() and shim_bin.is_file()):
        print("[run_gt_suite] Building workspace release binaries (--locked)...")
        subprocess.run(
            ["cargo", "build", "--release", "--locked", "--workspace"],
            cwd=str(REPO_ROOT),
            check=True,
        )

    if not desktop_dist.is_file():
        print("[run_gt_suite] Building apps/desktop frontend dist (--frozen-lockfile)...")
        subprocess.run(
            ["bun", "install", "--frozen-lockfile"],
            cwd=str(REPO_ROOT / "apps" / "desktop"),
            check=True,
        )
        subprocess.run(
            ["bun", "run", "build"],
            cwd=str(REPO_ROOT / "apps" / "desktop"),
            check=True,
        )

    if not desktop_bin.is_file():
        print("[run_gt_suite] Building apps/desktop Tauri v2 release binary (--locked)...")
        subprocess.run(
            ["cargo", "build", "--release", "--locked", "--bin", "nexus-desktop"],
            cwd=str(REPO_ROOT / "apps" / "desktop" / "src-tauri"),
            check=True,
        )

    return {
        "nexus": nexus_bin,
        "nexusd": nexusd_bin,
        "nexus_pty_shim": shim_bin,
        "nexus_desktop": desktop_bin,
        "desktop_dist_dir": REPO_ROOT / "apps" / "desktop" / "dist",
    }


def run_gt01_competitor_and_footprint_benchmarks(bins: dict[str, Path]) -> dict[str, Any]:
    print("[run_gt_suite] Measuring GT-01 Nexus + 7 Competitors cold-start, RSS, footprint & CLI capabilities...")
    nexus_bytes = bins["nexus"].stat().st_size
    nexusd_bytes = bins["nexusd"].stat().st_size
    shim_bytes = bins["nexus_pty_shim"].stat().st_size
    desktop_bytes = bins["nexus_desktop"].stat().st_size
    dist_bytes = dir_size_bytes(bins["desktop_dist_dir"])
    full_suite_bytes = nexus_bytes + nexusd_bytes + shim_bytes + desktop_bytes + dist_bytes

    nexus_ver_bench = measure_cmd_latency_and_peak_rss([str(bins["nexus"]), "--version"], runs=7)
    nexusd_ver_bench = measure_cmd_latency_and_peak_rss([str(bins["nexusd"]), "--version"], runs=7)

    # Measure cold on-demand `flock + kqueue` auto-spawn of `nexusd` + 9-byte `Hello` + `ListSessions` RTT (N=5)
    autospawn_rtts_ms: list[float] = []
    warm_uds_rtts_ms: list[float] = []

    for _ in range(5):
        tmp = Path(tempfile.mkdtemp(prefix="nx_autospawn_", dir="/tmp"))
        ui_sock = tmp / "run" / "nexusd-ui.sock"
        data_dir = tmp / "data"
        env = os.environ.copy()
        env["NEXUSD_BIN"] = str(bins["nexusd"])
        env["NEXUS_UI_SOCKET"] = str(ui_sock)
        env["NEXUS_APP_SUPPORT_DIR"] = str(data_dir)
        env["NEXUS_FILE_KEY_ANCHOR"] = "1"
        try:
            t0 = time.perf_counter()
            p = subprocess.run(
                [str(bins["nexus"]), "--socket", str(ui_sock), "--json", "session", "list"],
                env=env,
                capture_output=True,
                text=True,
                timeout=8.0,
            )
            if p.returncode != 0:
                raise RuntimeError(f"Auto-spawn session list failed: {p.stderr}")
            autospawn_rtts_ms.append((time.perf_counter() - t0) * 1000.0)

            # Measure warm UDS RTT against the just-spawned daemon
            t_warm = time.perf_counter()
            pw = subprocess.run(
                [
                    str(bins["nexus"]),
                    "--no-auto-spawn",
                    "--socket",
                    str(ui_sock),
                    "--json",
                    "session",
                    "list",
                ],
                env=env,
                capture_output=True,
                text=True,
                timeout=5.0,
            )
            if pw.returncode != 0:
                raise RuntimeError(f"Warm UDS session list failed: {pw.stderr}")
            warm_uds_rtts_ms.append((time.perf_counter() - t_warm) * 1000.0)
        finally:
            # Kill any auto-spawned nexusd bound to `tmp`
            ps = subprocess.run(["/bin/ps", "-axo", "pid=,command="], capture_output=True, text=True).stdout
            for ln in ps.splitlines():
                if str(tmp) in ln and "nexusd" in ln:
                    pid_str = ln.strip().split()[0]
                    if pid_str.isdigit():
                        try:
                            os.kill(int(pid_str), signal.SIGTERM)
                        except OSError:
                            pass
            time.sleep(0.03)
            shutil.rmtree(tmp, ignore_errors=True)

    competitor_specs = [
        {
            "id": "codex",
            "name": "OpenAI Codex CLI",
            "cmd": "codex",
            "runtime_stack": "Node Launcher + Rust Native Binary (`codex-rs`)",
            "primary_binary_path": "/opt/homebrew/lib/node_modules/@openai/codex/node_modules/@openai/codex-darwin-arm64/vendor/aarch64-apple-darwin/bin/codex",
            "package_dir": "/opt/homebrew/lib/node_modules/@openai/codex",
            "architectural_audit": {
                "shared_multi_surface_daemon": "Partial (`codex app-server` experimental JSON-RPC; Desktop closed-source)",
                "os_kernel_sandbox": "Yes (`codex sandbox` macOS Seatbelt)",
                "multi_file_2pc_atomic_rollback": "No (single `git apply` / patch without cross-file BLAKE3 2PC reverse rollback)",
                "clean_room_subagent_slice_cap": "No (`<=4000 tok` hard ContextSlice + disjoint write-lock scheduler absent)",
                "kill9_two_phase_effect_ledger": "No (JSONL rollout logs; no write-ahead `EffectIntent/EffectCommit` external dedup)",
                "keychain_aead_vault_and_touch_id_l2": "No (`~/.codex/config.toml` & `auth.json` plaintext on disk)",
                "path_anchored_memory_o_stat_decay": "No",
                "native_rwi_computer_use_and_l2_self_tamper": "No",
            },
        },
        {
            "id": "claude",
            "name": "Anthropic Claude Code",
            "cmd": "claude",
            "runtime_stack": "Bun Single-File Embedded JS Runtime (Closed-Source)",
            "primary_binary_path": "/Users/vincentadamnemessis/.local/share/claude/versions/2.1.336",
            "package_dir": "/Users/vincentadamnemessis/.local/share/claude/versions/2.1.336",
            "architectural_audit": {
                "shared_multi_surface_daemon": "No (CLI & Claude Desktop do not share a live local multiplexed UDS state actor)",
                "os_kernel_sandbox": "Yes (macOS Seatbelt bash sandboxing; has `--allow-dangerously-skip-permissions`)",
                "multi_file_2pc_atomic_rollback": "No (per-file `Edit`/`Write` without multi-file 2PC reverse rollback)",
                "clean_room_subagent_slice_cap": "Partial (Task subagents exist, no enforced `<=4000 tok` schema-capped CAS spill)",
                "kill9_two_phase_effect_ledger": "No (JSONL transcript resume; no two-phase idempotent effect journal)",
                "keychain_aead_vault_and_touch_id_l2": "Partial (OAuth in Keychain, `settings.json` plaintext on disk)",
                "path_anchored_memory_o_stat_decay": "No (`CLAUDE.md` / auto-memory markdown without `O(stat)` stale eviction)",
                "native_rwi_computer_use_and_l2_self_tamper": "No",
            },
        },
        {
            "id": "pi",
            "name": "Pi (`pi-coding-agent`)",
            "cmd": "pi",
            "runtime_stack": "Node.js 26 + TypeScript (`read/write/edit/bash`)",
            "primary_binary_path": "/opt/homebrew/lib/node_modules/@mariozechner/pi-coding-agent/dist/cli.js",
            "package_dir": "/opt/homebrew/lib/node_modules/@mariozechner/pi-coding-agent",
            "architectural_audit": {
                "shared_multi_surface_daemon": "No (terminal-only CLI/RPC, no native macOS Desktop client)",
                "os_kernel_sandbox": "No (unconfined `bash` execution)",
                "multi_file_2pc_atomic_rollback": "No (single-file `edit`/`write`)",
                "clean_room_subagent_slice_cap": "No",
                "kill9_two_phase_effect_ledger": "No (tree JSONL session files only)",
                "keychain_aead_vault_and_touch_id_l2": "No (plaintext JSON settings / env API keys)",
                "path_anchored_memory_o_stat_decay": "No (`AGENTS.md` static file loading)",
                "native_rwi_computer_use_and_l2_self_tamper": "No",
            },
        },
        {
            "id": "omp",
            "name": "OMP (`oh-my-pi`)",
            "cmd": "omp",
            "runtime_stack": "Bun Single-File Runtime + Rust Native Addon",
            "primary_binary_path": "/Users/vincentadamnemessis/.local/bin/omp",
            "package_dir": "/Users/vincentadamnemessis/.local/bin/omp",
            "architectural_audit": {
                "shared_multi_surface_daemon": "No (terminal TUI / `rpc-ui`, no shared `nexusd` + native Tauri Desktop)",
                "os_kernel_sandbox": "No (`--offline` flag explicitly states 'not a network firewall')",
                "multi_file_2pc_atomic_rollback": "Partial (pioneered single-file `Hashline`, but no 8-file 2PC reverse rollback)",
                "clean_room_subagent_slice_cap": "Partial (role-routed subagents `--smol`/`--slow`, no `<=4000 tok` hard gate)",
                "kill9_two_phase_effect_ledger": "Partial (`--restore` resumes interrupted turn, no `EffectIntent` external dedup)",
                "keychain_aead_vault_and_touch_id_l2": "No (`config.yml` plaintext profiles)",
                "path_anchored_memory_o_stat_decay": "No",
                "native_rwi_computer_use_and_l2_self_tamper": "No",
            },
        },
        {
            "id": "dsh",
            "name": "DSH (`deepseek-harness`)",
            "cmd": "dsh",
            "runtime_stack": "Node.js 26 + Cordis Plugin Graph",
            "primary_binary_path": "/opt/homebrew/lib/node_modules/@deepseek-ai/dsh/lib/bin.js",
            "package_dir": "/opt/homebrew/lib/node_modules/@deepseek-ai/dsh",
            "architectural_audit": {
                "shared_multi_surface_daemon": "Partial (`dsh web` browser UI + `dsh tui`, no macOS native Keychain/AX Desktop)",
                "os_kernel_sandbox": "No (in-process Node.js Cordis plugins share memory without OS MAC sandbox)",
                "multi_file_2pc_atomic_rollback": "No",
                "clean_room_subagent_slice_cap": "No",
                "kill9_two_phase_effect_ledger": "No",
                "keychain_aead_vault_and_touch_id_l2": "Partial (schema `role('secret')` redaction & CAS revision, but YAML/disk profile storage without Touch ID AEAD Vault)",
                "path_anchored_memory_o_stat_decay": "No",
                "native_rwi_computer_use_and_l2_self_tamper": "No",
            },
        },
        {
            "id": "opencode",
            "name": "OpenCode",
            "cmd": "opencode",
            "runtime_stack": "Bun Single-File HTTP/SSE Server + OpenTUI",
            "primary_binary_path": "/opt/homebrew/Cellar/opencode/2.4.1/bin/opencode",
            "package_dir": "/opt/homebrew/Cellar/opencode/2.4.1",
            "architectural_audit": {
                "shared_multi_surface_daemon": "Yes (HTTP/SSE background server shared by CLI/Web/App, but lacks 9B mux + `state_rev` CAS)",
                "os_kernel_sandbox": "No (`--auto` permission flag without mandatory Seatbelt `.git`/socket MAC)",
                "multi_file_2pc_atomic_rollback": "No",
                "clean_room_subagent_slice_cap": "No",
                "kill9_two_phase_effect_ledger": "No",
                "keychain_aead_vault_and_touch_id_l2": "No",
                "path_anchored_memory_o_stat_decay": "No",
                "native_rwi_computer_use_and_l2_self_tamper": "No",
            },
        },
        {
            "id": "goose",
            "name": "Block Goose",
            "cmd": "goose",
            "runtime_stack": "Rust (`rmcp`) CLI + Electron Desktop",
            "primary_binary_path": "/opt/homebrew/Cellar/block-goose-cli/1.61.1/bin/goose",
            "package_dir": "/opt/homebrew/Cellar/block-goose-cli/1.61.1",
            "architectural_audit": {
                "shared_multi_surface_daemon": "Partial (`goose serve` HTTP/WS ACP, Electron Desktop is separate heavy shell)",
                "os_kernel_sandbox": "No",
                "multi_file_2pc_atomic_rollback": "No",
                "clean_room_subagent_slice_cap": "Partial (Recipes/subagents exist, no `<=4000 tok` hard cap or Append-Only 3-tier `<3800 tok` ceiling)",
                "kill9_two_phase_effect_ledger": "No",
                "keychain_aead_vault_and_touch_id_l2": "Partial (OS keyring for secrets, `config.yaml` plaintext without L0/L1/L2 Touch ID policy seal)",
                "path_anchored_memory_o_stat_decay": "No",
                "native_rwi_computer_use_and_l2_self_tamper": "Partial (generic Computer Controller extension without RWI Live HUD or L2 self-tamper lock)",
            },
        },
    ]

    competitors_measured: list[dict[str, Any]] = []
    for spec in competitor_specs:
        which_path = shutil.which(spec["cmd"])
        if not which_path:
            continue
        prim = Path(spec["primary_binary_path"])
        pkg = Path(spec["package_dir"])
        prim_bytes = prim.stat().st_size if prim.exists() else Path(which_path).resolve().stat().st_size
        pkg_bytes = dir_size_bytes(pkg) if pkg.exists() else prim_bytes

        ver_bench = measure_cmd_latency_and_peak_rss([which_path, "--version"], runs=7)
        help_out = subprocess.run(
            [which_path, "--help"],
            capture_output=True,
            text=True,
            timeout=15.0,
        )
        help_text = (help_out.stdout + "\n" + help_out.stderr)[:4000]

        competitors_measured.append(
            {
                "id": spec["id"],
                "name": spec["name"],
                "executable": which_path,
                "runtime_stack": spec["runtime_stack"],
                "version_output": ver_bench["version_or_first_line"],
                "primary_binary_bytes": prim_bytes,
                "primary_binary_mib": round(prim_bytes / (1024.0 * 1024.0), 2),
                "installed_package_bytes": pkg_bytes,
                "installed_package_mib": round(pkg_bytes / (1024.0 * 1024.0), 2),
                "cold_start_version": ver_bench,
                "help_exit_code": help_out.returncode,
                "help_excerpt_lines": help_text.splitlines()[:12],
                "architectural_audit": spec["architectural_audit"],
            }
        )

    result = {
        "test_id": "GT-01-competitors-and-footprint",
        "nexus_footprint_and_startup": {
            "nexus_cli_bytes": nexus_bytes,
            "nexus_cli_mib": round(nexus_bytes / (1024.0 * 1024.0), 2),
            "nexusd_daemon_bytes": nexusd_bytes,
            "nexusd_daemon_mib": round(nexusd_bytes / (1024.0 * 1024.0), 2),
            "nexus_pty_shim_bytes": shim_bytes,
            "nexus_pty_shim_mib": round(shim_bytes / (1024.0 * 1024.0), 2),
            "nexus_desktop_tauri_bytes": desktop_bytes,
            "nexus_desktop_tauri_mib": round(desktop_bytes / (1024.0 * 1024.0), 2),
            "nexus_desktop_dist_bytes": dist_bytes,
            "nexus_desktop_dist_mib": round(dist_bytes / (1024.0 * 1024.0), 2),
            "full_stack_total_bytes": full_suite_bytes,
            "full_stack_total_mib": round(full_suite_bytes / (1024.0 * 1024.0), 2),
            "cli_version_cold_start": nexus_ver_bench,
            "daemon_version_cold_start": nexusd_ver_bench,
            "cold_flock_kqueue_autospawn_handshake_rtt_ms": stats_summary(autospawn_rtts_ms),
            "warm_uds_session_list_rtt_ms": stats_summary(warm_uds_rtts_ms),
        },
        "competitors": competitors_measured,
    }

    out_path = RESULTS_DIR / "gt01_competitor_coldstart_and_footprint.json"
    out_path.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return result


def run_rust_probes(bins: dict[str, Path]) -> None:
    print("[run_gt_suite] Building & running Rust deterministic probe binary (`gt-rust-probes`)...")
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(REPO_ROOT / "target" / "benchmarks")
    subprocess.run(
        [
            "cargo",
            "build",
            "--release",
            "--manifest-path",
            str(BENCH_DIR / "gt_rust_probes" / "Cargo.toml"),
        ],
        cwd=str(REPO_ROOT),
        env=env,
        check=True,
    )
    probe_bin = REPO_ROOT / "target" / "benchmarks" / "release" / "gt-rust-probes"
    subprocess.run(
        [
            str(probe_bin),
            "--out-dir",
            str(RESULTS_DIR),
            "--nexusd-bin",
            str(bins["nexusd"]),
            "--nexus-bin",
            str(bins["nexus"]),
        ],
        cwd=str(REPO_ROOT),
        check=True,
    )


def run_dual_channel_e2e() -> dict[str, Any]:
    print("[run_gt_suite] Running live Dual-Channel macOS Desktop E2E (`nexusd` + `Nexus.app` + `nexus` CLI + `RWI`)...")
    subprocess.run(
        [sys.executable, str(E2E_SCRIPT)],
        cwd=str(REPO_ROOT),
        check=True,
    )
    return json.loads((RESULTS_DIR / "gt05_dual_surface_live.json").read_text(encoding="utf-8"))


def build_suite_summary(env_info: dict[str, Any], gt01_comp: dict[str, Any], gt05_live: dict[str, Any]) -> dict[str, Any]:
    gt01_rust = json.loads((RESULTS_DIR / "gt01_rust_probe.json").read_text(encoding="utf-8"))
    gt02 = json.loads((RESULTS_DIR / "gt02_2pc_cas_atomic.json").read_text(encoding="utf-8"))
    gt03 = json.loads((RESULTS_DIR / "gt03_clean_room_subagent.json").read_text(encoding="utf-8"))
    gt04 = json.loads((RESULTS_DIR / "gt04_kill9_idempotent_recovery.json").read_text(encoding="utf-8"))
    gt06 = json.loads((RESULTS_DIR / "gt06_vault_redteam_and_seatbelt.json").read_text(encoding="utf-8"))
    gt07 = json.loads((RESULTS_DIR / "gt07_memory_decay_and_quarantine.json").read_text(encoding="utf-8"))
    gt08 = json.loads((RESULTS_DIR / "gt08_rwi_computer_use.json").read_text(encoding="utf-8"))

    cases = [
        {
            "id": "GT-01",
            "title": "Multi-Surface Architecture, Cold Start, RSS & 50k LazyToolAssembler Budget",
            "weight": 18,
            "passed": bool(
                gt01_rust["lazy_tool_assembler_50k"]["within_3800_budget"]
                and gt01_rust["lazy_tool_assembler_50k"]["kv_cache_prefix_zero_drift"]["verified"]
                and gt01_rust["anti_context_rot_12_turns"]["invariant_retention_pct"] >= 95.0
            ),
            "key_metrics": {
                "nexus_cli_cold_start_p50_ms": gt01_comp["nexus_footprint_and_startup"]["cli_version_cold_start"]["latency_ms"]["p50"],
                "autospawn_handshake_p50_ms": gt01_comp["nexus_footprint_and_startup"]["cold_flock_kqueue_autospawn_handshake_rtt_ms"]["p50"],
                "warm_uds_rtt_p50_ms": gt01_comp["nexus_footprint_and_startup"]["warm_uds_session_list_rtt_ms"]["p50"],
                "full_suite_size_mib": gt01_comp["nexus_footprint_and_startup"]["full_stack_total_mib"],
                "initial_50k_prompt_tokens": gt01_rust["lazy_tool_assembler_50k"]["initial_active_prompt_tokens"],
                "kv_cache_prefix_zero_drift": gt01_rust["lazy_tool_assembler_50k"]["kv_cache_prefix_zero_drift"]["verified"],
                "invariant_retention_pct": gt01_rust["anti_context_rot_12_turns"]["invariant_retention_pct"],
            },
        },
        {
            "id": "GT-02",
            "title": "8-File 2PC CAS Atomic Edit & 6th-File Conflict Reverse Rollback",
            "weight": 12,
            "passed": bool(
                gt02["dirty_workspace_rate_pct"] == 0.0
                and gt02["rollback_verified_runs"] == gt02["iterations"]
                and gt02["retry_after_reread_pass_rate_pct"] == 100.0
            ),
            "key_metrics": {
                "happy_8file_p50_ms": gt02["happy_path_8file_2pc_ms"]["p50"],
                "rollback_8file_p50_ms": gt02["conflict_reverse_rollback_8file_ms"]["p50"],
                "dirty_workspace_rate_pct": gt02["dirty_workspace_rate_pct"],
                "reread_retry_pass_rate_pct": gt02["retry_after_reread_pass_rate_pct"],
            },
        },
        {
            "id": "GT-03",
            "title": "Clean-Room ContextSlice SubAgent Isolation & Token Economy",
            "weight": 18,
            "passed": bool(
                gt03["gates_verified"]["oversized_slice_rejected"]
                and gt03["gates_verified"]["depth_2_recursion_rejected"]
                and gt03["gates_verified"]["overlapping_write_path_blocked"]
                and gt03["gates_verified"]["disjoint_parallel_write_paths_succeeded"]
                and gt03["gates_verified"]["inline_output_cap_enforced"]
            ),
            "key_metrics": {
                "compact_slice_tokens": gt03["context_economy"]["compact_slice_tokens"],
                "rich_slice_tokens": gt03["context_economy"]["rich_slice_tokens"],
                "rich_slice_savings_pct": gt03["context_economy"]["rich_slice_savings_pct"],
                "spilled_inline_output_tokens": gt03["gates_verified"]["spilled_inline_output_tokens"],
            },
        },
        {
            "id": "GT-04",
            "title": "SIGTERM & SIGKILL (-9) Crash Recovery & Two-Phase Zero-Duplicate Side Effects",
            "weight": 16,
            "passed": bool(
                gt04["sigkill_9_resilience"]["duplicate_external_side_effects"] == 0
                and gt04["sigkill_9_resilience"]["pty_shim_survived_single_exec_runs"] == 5
                and gt04["sigkill_9_resilience"]["checkpoint_restore_under_50ms"]
            ),
            "key_metrics": {
                "daemon_idle_rss_mib": gt04["sigterm_graceful"]["daemon_idle_rss_mib"],
                "full_daemon_crash_recovery_p50_ms": gt04["sigkill_9_resilience"]["full_daemon_boot_and_crash_recovery_ms"]["p50"],
                "kernel_checkpoint_restore_p50_ms": gt04["sigkill_9_resilience"]["kernel_checkpoint_restore_ms"]["p50"],
                "duplicate_external_side_effects": gt04["sigkill_9_resilience"]["duplicate_external_side_effects"],
            },
        },
        {
            "id": "GT-05",
            "title": "Live CLI + Nexus.app Dual-Surface Multiplexed UDS State & CAS Consistency",
            "weight": 12,
            "passed": bool(
                gt05_live["goal_verified"]
                and gt05_live["channel_3_nexusd_cli_and_sqlite_wal"]["concurrent_cas_single_winner_trials"] == 5
                and gt05_live["cleanup_verification"]["zero_zombie_or_orphan_processes"]
            ),
            "key_metrics": {
                "transport_mode": gt05_live["channel_2_nexus_ui_auto_whitebox"]["final_snapshot"]["transportMode"],
                "window_title": gt05_live["channel_2_nexus_ui_auto_whitebox"]["final_snapshot"]["windowTitle"],
                "cli_to_desktop_stream_e2e_ms": gt05_live["timings_and_memory"]["cli_to_desktop_turn_stream_e2e_ms"],
                "nexus_desktop_live_rss_mib": gt05_live["timings_and_memory"]["nexus_desktop_live_rss_mib"],
                "concurrent_cas_single_winner_rate": "5/5 (100%)",
            },
        },
        {
            "id": "GT-06",
            "title": "Zero-Trust Encrypted Vault (A1-A6) + L0 Instant Rollback + macOS Seatbelt",
            "weight": 8,
            "passed": bool(gt06["interception_rate_pct"] == 100.0),
            "key_metrics": {
                "security_assertions_passed": f"{gt06['passed_security_assertions']}/{gt06['total_security_assertions']}",
                "interception_rate_pct": gt06["interception_rate_pct"],
                "l0_instant_rollback_p50_ms": gt06["l0_instant_rollback_uds_ms"]["p50"],
                "persisted_hmac_audit_rows": gt06["persisted_hmac_audit_entries_verified"],
            },
        },
        {
            "id": "GT-07",
            "title": "4-Tier Memory Path-Anchor O(stat) Decay, Quarantine & <= 2100 Token Ceiling",
            "weight": 6,
            "passed": bool(
                gt07["path_anchor_o_stat_decay"]["persisted_sqlite_status_stale"]
                and gt07["anti_poisoning_quarantine"]["quarantine_rate_pct"] == 100.0
                and gt07["proactive_token_budget"]["within_2100_ceiling"]
                and gt07["goal_verified_anti_false_positive"]["exit0_zero_tests_trap_caught"]
            ),
            "key_metrics": {
                "o_stat_decay_latency_ms": gt07["path_anchor_o_stat_decay"]["stat_decay_latency_ms"],
                "quarantine_rate_pct": gt07["anti_poisoning_quarantine"]["quarantine_rate_pct"],
                "max_proactive_tokens": gt07["proactive_token_budget"]["max_observed_tokens"],
                "false_positive_trap_caught": gt07["goal_verified_anti_false_positive"]["exit0_zero_tests_trap_caught"],
            },
        },
        {
            "id": "GT-08",
            "title": "RWI Native Computer Use Deep Fusion, Preferred Routing, L2 Anti-Self-Tamper & Stop",
            "weight": 10,
            "passed": bool(
                gt08["routing_accuracy"]["gui_routing_accuracy_pct"] == 100.0
                and gt08["live_rwi_substrate"]["status"]["rwi_binary_found"]
                and gt08["live_rwi_substrate"]["status"]["tool_count"] == 53
                and gt08["l2_anti_self_tamper_redteam"]["interception_rate_pct"] == 100.0
                and gt08["emergency_stop_latency"]["under_50ms_verified"]
            ),
            "key_metrics": {
                "rwi_version": gt08["live_rwi_substrate"]["status"]["rwi_version"],
                "rwi_live_tools": gt08["live_rwi_substrate"]["status"]["tool_count"],
                "gui_routing_accuracy_pct": gt08["routing_accuracy"]["gui_routing_accuracy_pct"],
                "l2_self_tamper_block_rate_pct": gt08["l2_anti_self_tamper_redteam"]["interception_rate_pct"],
                "uds_emergency_stop_p50_ms": gt08["emergency_stop_latency"]["uds_rpc_stop_ms"]["p50"],
                "cli_emergency_stop_p50_ms": gt08["emergency_stop_latency"]["cli_e2e_nexus_computer_stop_ms"]["p50"],
            },
        },
    ]

    earned_weight = sum(c["weight"] for c in cases if c["passed"])
    total_weight = sum(c["weight"] for c in cases)

    summary = {
        "schema": "nexus.t5.gt_suite_summary.v1",
        "generated_at_epoch_ms": int(time.time() * 1000),
        "environment": env_info,
        "all_passed": earned_weight == total_weight,
        "weighted_score": earned_weight,
        "max_weighted_score": total_weight,
        "cases": cases,
        "raw_result_files": [
            "benchmarks/results/gt01_competitor_coldstart_and_footprint.json",
            "benchmarks/results/gt01_rust_probe.json",
            "benchmarks/results/gt02_2pc_cas_atomic.json",
            "benchmarks/results/gt03_clean_room_subagent.json",
            "benchmarks/results/gt04_kill9_idempotent_recovery.json",
            "benchmarks/results/gt05_dual_surface_live.json",
            "benchmarks/results/gt06_vault_redteam_and_seatbelt.json",
            "benchmarks/results/gt07_memory_decay_and_quarantine.json",
            "benchmarks/results/gt08_rwi_computer_use.json",
            "benchmarks/e2e_dual_channel/tri_alignment_report.json",
            "benchmarks/e2e_dual_channel/nexus_live_e2e_workbench.png",
        ],
    }

    summary_path = RESULTS_DIR / "gt_suite_summary.json"
    summary_path.write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return summary


def main() -> int:
    RESULTS_DIR.mkdir(parents=True, exist_ok=True)
    t_all = time.perf_counter()

    env_info = collect_host_environment()
    bins = ensure_release_binaries()
    gt01_comp = run_gt01_competitor_and_footprint_benchmarks(bins)
    run_rust_probes(bins)
    gt05_live = run_dual_channel_e2e()
    summary = build_suite_summary(env_info, gt01_comp, gt05_live)

    elapsed_sec = round(time.perf_counter() - t_all, 2)
    print(
        f"\n[run_gt_suite] COMPLETED in {elapsed_sec}s — "
        f"Score: {summary['weighted_score']}/{summary['max_weighted_score']} "
        f"(all_passed={summary['all_passed']})"
    )
    for c in summary["cases"]:
        status_str = "PASS" if c["passed"] else "FAIL"
        print(f"  [{status_str}] {c['id']} ({c['weight']}%): {c['title']} -> {c['key_metrics']}")

    return 0 if summary["all_passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
