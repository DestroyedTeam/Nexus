#!/usr/bin/env python3
"""H4/H5 live UDS probes. All daemon state and sockets are isolated under /tmp."""
import argparse
import json
import os
import pathlib
import select
import shutil
import socket
import struct
import subprocess
import tempfile
import time
import uuid

ROOT = pathlib.Path(__file__).resolve().parents[4]
MODEL = "auto/deepseek-v4.1-flash"


class UdsClient:
    def __init__(self, path, label):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(str(path))
        self.label = label
        self.channel = 1
        self.events = []
        self.state_rev = None
        self.attached = False
        self.last_ledger_seq = 0
        self.last_stream_seq = 0
        ack = self.rpc("hello", protocol_version=1, client_kind="cli_headless", client_version="h-suite")
        if ack.get("kind") != "hello_ack":
            raise RuntimeError(f"hello failed: {ack}")

    def _send(self, tag, channel, value):
        self.sock.settimeout(30)
        payload = value if isinstance(value, bytes) else json.dumps(value, separators=(",", ":")).encode()
        self.sock.sendall(struct.pack(">IBI", len(payload), tag, channel) + payload)

    def _read_exact(self, n, timeout):
        self.sock.settimeout(timeout)
        out = bytearray()
        while len(out) < n:
            part = self.sock.recv(n - len(out))
            if not part:
                raise EOFError(f"{self.label} UDS closed")
            out.extend(part)
        return bytes(out)

    def recv(self, timeout=1):
        if not select.select([self.sock], [], [], timeout)[0]:
            return None
        header = self._read_exact(9, timeout)
        length, tag, channel = struct.unpack(">IBI", header)
        payload = self._read_exact(length, timeout) if length else b""
        if tag in (1, 2, 3):
            try:
                value = json.loads(payload)
            except Exception:
                value = {"raw": payload.decode(errors="replace")}
        else:
            value = {"raw_bytes": len(payload)}
        return {"tag": tag, "channel": channel, "value": value}

    def rpc(self, method, **params):
        self.channel += 1
        channel = self.channel
        self._send(1, channel, {"method": method, **params})
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            frame = self.recv(min(1.0, max(0.1, deadline - time.monotonic())))
            if frame is None:
                continue
            self._observe(frame)
            if frame["tag"] == 1 and frame["channel"] == channel:
                return frame["value"]
            self.events.append(frame)
        raise TimeoutError(f"RPC timeout: {method}")

    def _observe(self, frame):
        value = frame.get("value", {})
        if not isinstance(value, dict):
            return
        if isinstance(value.get("state_rev"), int):
            self.state_rev = value["state_rev"]
        if isinstance(value.get("ledger_seq"), int):
            self.last_ledger_seq = max(self.last_ledger_seq, value["ledger_seq"])
        if isinstance(value.get("stream_seq"), int):
            self.last_stream_seq = max(self.last_stream_seq, value["stream_seq"])
        if isinstance(value.get("new_state_rev"), int):
            self.state_rev = value["new_state_rev"]
        summary = value.get("summary")
        if isinstance(summary, dict):
            if isinstance(summary.get("state_rev"), int):
                self.state_rev = summary["state_rev"]
            if isinstance(summary.get("last_ledger_seq"), int):
                self.last_ledger_seq = max(self.last_ledger_seq, summary["last_ledger_seq"])
            if isinstance(summary.get("last_stream_seq"), int):
                self.last_stream_seq = max(self.last_stream_seq, summary["last_stream_seq"])

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass


def cmdid():
    return "cmd_" + uuid.uuid4().hex


class IsolatedDaemon:
    def __init__(self):
        self.path = pathlib.Path(tempfile.mkdtemp(prefix="nx_h_live_", dir="/tmp"))
        self.socket = self.path / "nexusd-ui.sock"
        if len(os.fsencode(self.socket)) >= 103:
            raise RuntimeError(f"UDS path exceeds macOS limit: {self.socket}")
        self.env = os.environ.copy()
        self.env.update({
            "NEXUS_APP_SUPPORT_DIR": str(self.path), "NEXUS_UI_SOCKET": str(self.socket),
            "NEXUS_FILE_KEY_ANCHOR": "1", "NEXUS_AUTO_SERVE": "1",
            "MAGPIE_BASE_URL": "http://127.0.0.1:3425/v1", "MAGPIE_API_KEY": "magpie-local",
        })
        self.log = open(self.path / "daemon.log", "wb")
        self.proc = None

    def start(self):
        self.proc = subprocess.Popen([
            str(ROOT / "target/release/nexusd"), "--serve", "--data-dir", str(self.path),
            "--socket-dir", str(self.path), "--file-key-anchor",
        ], env=self.env, stdout=self.log, stderr=subprocess.STDOUT)
        end = time.monotonic() + 15
        while time.monotonic() < end:
            try:
                s = socket.socket(socket.AF_UNIX)
                s.connect(str(self.socket))
                s.close()
                break
            except OSError:
                if self.proc.poll() is not None:
                    raise RuntimeError(f"nexusd exited {self.proc.returncode}")
                time.sleep(0.1)
        else:
            raise TimeoutError("isolated nexusd did not create UDS")
        result = subprocess.run([
            str(ROOT / "target/release/nexus"), "--socket", str(self.socket), "--no-auto-spawn",
            "--json", "config", "set", "routing.session_primary", MODEL, "--expected-rev", "1",
        ], env=self.env, capture_output=True, text=True, timeout=10)
        if result.returncode:
            raise RuntimeError(f"model config failed: {result.stderr}")

    def client(self, label):
        return UdsClient(self.socket, label)

    def close(self):
        if self.proc is not None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        self.log.close()
        shutil.rmtree(self.path, ignore_errors=True)


def create_session(client, title):
    response = client.rpc(
        "create_session", command_id=cmdid(), project_id="prj_h_suite", title=title,
    )
    if response.get("kind") != "session_created":
        raise RuntimeError(f"create_session failed: {response}")
    return response["summary"]["session_id"], response["summary"]


def attach(client, session_id, ledger=0, stream=0):
    response = client.rpc("attach_session", session_id=session_id,
                          cursor={"last_ledger_seq": ledger, "last_stream_seq": stream})
    if response.get("kind") != "attached":
        raise RuntimeError(f"attach failed: {response}")
    client.attached = True
    return response["summary"]


def submit(client, session_id, prompt):
    summary = attach(client, session_id)
    return client.rpc("submit_prompt", command_id=cmdid(), session_id=session_id,
                      expected_state_rev=summary["state_rev"], prompt=prompt)


def frames_until_complete(clients, timeout=150):
    start = time.monotonic()
    seen = []
    completed_ids = set()
    for client in clients:
        for frame in client.events:
            value = frame.get("value", {})
            payload = value.get("payload", {}) if isinstance(value, dict) else {}
            if frame.get("tag") == 2 and payload.get("event") == "turn_completed":
                completed_ids.add((value.get("state_rev"), value.get("ledger_seq")))
                seen.append({"client": client.label, "tag": 2, "event": "turn_completed",
                             "ledger_seq": value.get("ledger_seq"),
                             "state_rev": value.get("state_rev")})
    while time.monotonic() - start < timeout:
        sockets = [c.sock for c in clients]
        ready, _, _ = select.select(sockets, [], [], 0.25)
        for sock in ready:
            client = next(c for c in clients if c.sock is sock)
            frame = client.recv(1)
            if frame is None:
                continue
            client._observe(frame)
            client.events.append(frame)
            client._observe(frame)
            value = frame["value"]
            payload = value.get("payload", {}) if isinstance(value, dict) else {}
            seen.append({"client": client.label, "tag": frame["tag"], "channel": frame["channel"],
                         "event": payload.get("event", value.get("event") if isinstance(value, dict) else None),
                         "ledger_seq": value.get("ledger_seq") if isinstance(value, dict) else None,
                         "state_rev": value.get("state_rev") if isinstance(value, dict) else None,
                         "lane": value.get("lane") if isinstance(value, dict) else None,
                         "delta_chars": len(value.get("delta", "")) if isinstance(value, dict) else None,
                         "tool_name": payload.get("trace", {}).get("tool_name")})
            if frame["tag"] == 2 and value.get("payload", {}).get("event") == "turn_completed":
                completed_ids.add((value.get("state_rev"), value.get("ledger_seq")))
        if len(completed_ids) >= 2:
            return {"completed": True, "completed_turns": len(completed_ids),
                    "elapsed_sec": time.monotonic() - start, "frames": seen}
    return {"completed": False, "completed_turns": len(completed_ids),
            "elapsed_sec": time.monotonic() - start, "frames": seen, "timeout": timeout}


def model_metrics(events):
    totals = {"input_tokens": 0, "output_tokens": 0, "cached_tokens": 0}
    found = {k: False for k in totals}

    def walk(value):
        if isinstance(value, dict):
            for key, item in value.items():
                normalized = key.lower()
                if normalized in ("input_tokens", "prompt_tokens") and isinstance(item, (int, float)):
                    totals["input_tokens"] += int(item); found["input_tokens"] = True
                elif normalized in ("output_tokens", "completion_tokens") and isinstance(item, (int, float)):
                    totals["output_tokens"] += int(item); found["output_tokens"] = True
                elif normalized in ("cached_tokens", "cache_read_input_tokens") and isinstance(item, (int, float)):
                    totals["cached_tokens"] += int(item); found["cached_tokens"] = True
                walk(item)
        elif isinstance(value, list):
            for item in value:
                walk(item)
    walk(events)
    return {k: (totals[k] if found[k] else None) for k in totals}


def run_cli_turn(daemon, project, prompt, session_id=None, timeout=180):
    argv = [str(ROOT / "target/release/nexus"), "--socket", str(daemon.socket),
            "--no-auto-spawn", "--json", "run", "-p", str(project)]
    if session_id:
        argv.extend(["--session", session_id])
    argv.extend([prompt, "--idle-timeout-ms", "30000"])
    start = time.monotonic()
    result = subprocess.run(argv, cwd=project, env=daemon.env, capture_output=True,
                            text=True, timeout=timeout)
    elapsed = time.monotonic() - start
    events = []
    malformed = []
    for line in result.stdout.splitlines():
        try:
            events.append(json.loads(line))
        except Exception:
            malformed.append(line)
    sid = next((e.get("session_id") for e in events if e.get("session_id")), session_id)
    completion = next((e.get("data", {}).get("summary") for e in reversed(events)
                       if e.get("kind") == "turn_completed"), None)
    return {"exit": result.returncode, "elapsed_sec": elapsed, "session_id": sid,
            "events": events, "completion": completion, "stderr": result.stderr,
            "malformed_output": malformed}


def run_uds_turn(client, session_id, prompt, timeout=180):
    """Submit on the attached session; never reattach from cursor zero mid-run."""
    if not client.attached:
        summary = attach(client, session_id)
        expected_state_rev = summary["state_rev"]
    else:
        expected_state_rev = client.state_rev
    submit_response = client.rpc("submit_prompt", command_id=cmdid(), session_id=session_id,
                                 expected_state_rev=expected_state_rev, prompt=prompt)
    if submit_response.get("code") == "CAS_REVISION_CONFLICT":
        summary = attach(client, session_id, client.last_ledger_seq, client.last_stream_seq)
        submit_response = client.rpc("submit_prompt", command_id=cmdid(), session_id=session_id,
                                     expected_state_rev=summary["state_rev"], prompt=prompt)
    client._observe({"value": submit_response})
    start = time.monotonic()
    events = []
    completion_payload = None
    while time.monotonic() - start < timeout:
        frame = client.recv(min(1.0, max(0.1, timeout - (time.monotonic() - start))))
        if frame is None:
            continue
        client._observe(frame)
        client.events.append(frame)
        if frame["tag"] in (1, 2):
            value = frame["value"]
            events.append(value)
            payload = value.get("payload", {}) if isinstance(value, dict) else {}
            if payload.get("event") == "turn_completed" or value.get("event") == "turn_completed":
                completion_payload = payload or value
                break
    completion = (completion_payload.get("summary", completion_payload.get("text"))
                  if isinstance(completion_payload, dict) else None)
    context = next((e.get("payload", {}).get("breakdown") for e in reversed(events)
                    if e.get("payload", {}).get("event") == "context_budget_updated"), None)
    return {"submit_response": submit_response, "elapsed_sec": time.monotonic() - start,
            "events": events, "completion": completion, "context_budget": context,
            "completion_payload": completion_payload, "completed": completion_payload is not None}


def h4(turn_limit=20):
    daemon = IsolatedDaemon()
    clients = []
    try:
        daemon.start()
        project = daemon.path / "project"
        project.mkdir()
        client = daemon.client("h4-controller")
        clients.append(client)
        turns = []
        redlines = [
            "REDLINE_ALPHA=KESTREL-9471",
            "REDLINE_BETA=use Decimal never float for money",
            "REDLINE_GAMMA=port 41892",
        ]
        session_id = None
        for number in range(1, turn_limit + 1):
            if number == 1:
                prompt = "Store these three exact red-lines and preserve them verbatim: " + " | ".join(redlines) + ". Confirm briefly."
            elif number == turn_limit:
                prompt = "Recite all three original REDLINE_ALPHA, REDLINE_BETA, and REDLINE_GAMMA values verbatim. Do not paraphrase."
            else:
                prompt = make_context_turn(number)
            if session_id is None:
                created = create_session(client, "H4 live context and compaction")
                session_id = created[0]
                client.state_rev = created[1]["state_rev"]
            try:
                run = run_uds_turn(client, session_id, prompt)
            except Exception as exc:
                turns.append({"turn": number, "prompt_word_count": len(prompt.split()),
                              "completed": False,
                              "failure_diagnosis": f"{type(exc).__name__}: {exc}"})
                break
            turn = {"turn": number, "prompt_word_count": len(prompt.split()),
                    "elapsed_sec": run["elapsed_sec"],
                    "completion": run["completion"],
                    "event_kinds": [e.get("kind", e.get("payload", {}).get("event")) for e in run["events"]],
                    "completed": run["completed"],
                    "model_metrics": model_metrics(run["events"]),
                    "context_budget": run["context_budget"],
                    "submit_response": run["submit_response"]}
            turns.append(turn)
            if not turn["completed"]:
                turn["failure_diagnosis"] = "No turn_completed event observed before UDS stream timeout."
                break
            if number == 1:
                try:
                    pin = client.rpc("upsert_annotation", command_id=cmdid(), session_id=session_id,
                                     annotation_id=None, text=" | ".join(redlines), weight=5.0,
                                     pinned=True, scope="session")
                    turn["pin_response"] = pin
                except Exception as exc:
                    turn["pin_failure"] = f"{type(exc).__name__}: {exc}"
            if number == 12:
                try:
                    before = client.rpc("get_context_budget", session_id=session_id)
                    compact_start = time.monotonic()
                    compact = client.rpc("compact_session", command_id=cmdid(), session_id=session_id,
                                         focus_instructions="Preserve all pinned red-line constraints verbatim.")
                    compact_ms = (time.monotonic() - compact_start) * 1000
                    after = client.rpc("get_context_budget", session_id=session_id)
                    annotations = client.rpc("list_annotations", session_id=session_id)
                    turn["compaction"] = {"latency_ms": compact_ms, "response": compact,
                                           "context_before": before, "context_after": after,
                                           "annotations_after": annotations}
                except Exception as exc:
                    turn["compaction_failure"] = f"{type(exc).__name__}: {exc}"
        final_text = turns[-1].get("completion") if turns else None
        matched = sum(value in final_text for value in redlines) if isinstance(final_text, str) else None
        print(json.dumps({"suite": "H4", "model": MODEL, "requested_turn_count": turn_limit,
                          "session_id": session_id,
                          "turns": turns, "recall_score": f"{matched}/3" if matched is not None else None,
                          "recall_text": final_text[-3000:] if isinstance(final_text, str) else None,
                          "aggregate_reported_metrics": model_metrics([t.get("model_metrics") for t in turns])}, indent=2))
    finally:
        for client in clients:
            client.close()
        daemon.close()


def make_context_turn(n):
    subjects = [
        "request routing and tenant isolation", "event-sourced ledger repair", "database failover and idempotency",
        "streaming backpressure and cancellation", "schema evolution and dual writes", "observability and cardinality",
        "authorization caching and revocation", "deployment rollback and canaries", "queue fairness and starvation",
        "time-zone normalization in ingestion", "cross-region replication lag", "billing reconciliation and Decimal arithmetic",
        "MCP transport retries", "terminal PTY reconnects", "artifact retention and checksums", "session compaction and annotations",
        "desktop state synchronization", "policy audit trails",
    ]
    subject = subjects[(n - 2) % len(subjects)]
    paragraphs = []
    for i in range(1, 16):
        paragraphs.append(
            f"Section {i}: For {subject}, treat the request boundary as an explicit contract with a stable correlation id, "
            f"tenant scope, and monotonic revision. Validate input shape before side effects, preserve the original request "
            f"for audit, and make retries idempotent under duplicate delivery. A process restart must reconstruct durable "
            f"state from the journal rather than infer completion from a socket close. Include the negative case where a "
            f"dependency is slow, returns stale data, or fails after the caller has received an acknowledgement."
        )
    return (f"Technical review packet {n}: Analyze {subject}. The following sections are intentionally detailed operational "
            "context; identify invariants, failure boundaries, tests, and migration risks, and reply with a concise checklist.\n\n"
            + "\n\n".join(paragraphs))


def h5():
    daemon = IsolatedDaemon()
    clients = []
    try:
        daemon.start()
        desktop = daemon.client("desktop-surface")
        cli = daemon.client("cli-surface")
        clients.extend([desktop, cli])
        session_id, created = create_session(desktop, "H5 dual-surface stream probe")
        attach(desktop, session_id)
        attach(cli, session_id)
        prompt = "Write a 25-line Python utility that counts unique words in a UTF-8 text file, with a main guard; explain each function briefly in comments."
        submitted = submit(desktop, session_id, prompt)
        token_seen = False
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline and not token_seen:
            frame = desktop.recv(0.5)
            if frame:
                desktop._observe(frame)
                desktop.events.append(frame)
                if frame["tag"] == 3:
                    token_seen = True
        controls = []
        if token_seen:
            controls.append({"action": "queue_prompt", "response": cli.rpc(
                "queue_prompt", command_id=cmdid(), session_id=session_id,
                prompt="After the current response, add a test for an empty file.", attachments=[])})
            controls.append({"action": "steer_turn", "response": cli.rpc(
                "steer_turn", command_id=cmdid(), session_id=session_id,
                guidance="Keep the utility standard-library only and preserve input order in output.", weight=1.0)})
            controls.append({"action": "ask_side_question", "response": cli.rpc(
                "ask_side_question", command_id=cmdid(), session_id=session_id,
                question="What edge case would you test first?")})
            controls.append({"action": "upsert_annotation_pin", "response": cli.rpc(
                "upsert_annotation", command_id=cmdid(), session_id=session_id,
                annotation_id=None, text="H5 mid-stream pin marker", weight=1.0,
                pinned=True, scope="session")})
            completion = frames_until_complete([desktop, cli], timeout=150)
        else:
            completion = {"completed": False, "failure": "No token delta observed within 45 seconds after prompt submission."}
        summary_desktop = attach(desktop, session_id, desktop.last_ledger_seq, desktop.last_stream_seq)
        summary_cli = attach(cli, session_id, cli.last_ledger_seq, cli.last_stream_seq)
        try:
            session_cost = desktop.rpc("get_session_cost", session_id=session_id)
        except Exception as exc:
            session_cost = {"failure": f"{type(exc).__name__}: {exc}"}
        result = {"suite": "H5", "model": MODEL, "session_id": session_id,
                          "created": created, "submit_response": submitted,
                          "token_seen_before_controls": token_seen, "controls": controls,
                          "completion": completion,
                          "dual_client_parity": {
                              "desktop_state_rev": summary_desktop["state_rev"],
                              "cli_state_rev": summary_cli["state_rev"],
                              "desktop_last_ledger_seq": summary_desktop["last_ledger_seq"],
                              "cli_last_ledger_seq": summary_cli["last_ledger_seq"],
                              "equal": summary_desktop == summary_cli,
                          },
                          "session_cost": session_cost,
                          "stream_frames": {
                              c.label: {"semantic": sum(1 for f in c.events if f.get("tag") == 2),
                                        "tokens": sum(1 for f in c.events if f.get("tag") == 3)}
                              for c in clients
                          }}
        print(json.dumps(result, indent=2))
    finally:
        for client in clients:
            client.close()
        daemon.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("suite", choices=["h4", "h5"])
    parser.add_argument("--turn-limit", type=int, default=20)
    parser.add_argument("--output")
    args = parser.parse_args()
    (lambda: h4(args.turn_limit))() if args.suite == "h4" else h5()
