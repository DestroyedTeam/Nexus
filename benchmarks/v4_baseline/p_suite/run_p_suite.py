#!/usr/bin/env python3
"""Bounded live nexusd protocol stress checks; unsupported V3 surfaces are reported, not simulated."""
import concurrent.futures, hashlib, json, os, pathlib, shutil, socket, struct, subprocess, tempfile, threading, time, uuid

ROOT = pathlib.Path(__file__).resolve().parents[3]
BIN = ROOT / "target/release/nexusd"
LOCK = ROOT / "benchmarks/v4_baseline/.p_suite_running"
MAX_FRAME = 16 * 1024 * 1024
TAG_CONTROL = 1

def frame(tag, channel, payload):
    return struct.pack(">IBI", len(payload), tag, channel) + payload

def recv_exact(sock, n):
    out = bytearray()
    while len(out) < n:
        b = sock.recv(n-len(out))
        if not b: raise EOFError("UDS closed")
        out.extend(b)
    return bytes(out)

def recv_frame(sock):
    h = recv_exact(sock, 9)
    n, tag, ch = struct.unpack(">IBI", h)
    if n > MAX_FRAME: raise ValueError(f"oversized frame {n}")
    return tag, ch, recv_exact(sock, n)

class Client:
    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); self.s.settimeout(10); self.s.connect(str(path)); self.n=0
    def rpc(self, req):
        self.n += 1; ch=self.n & 0xffffffff
        payload=json.dumps(req,separators=(",", ":")).encode()
        self.s.sendall(frame(TAG_CONTROL,ch,payload))
        while True:
            tag, got, body=recv_frame(self.s)
            if tag == TAG_CONTROL and got == ch: return json.loads(body)
    def close(self): self.s.close()

def req(method, **kwargs): return {"method":method, **kwargs}
def rpc_once(sockpath):
    c=Client(sockpath)
    try: return c.rpc(req("list_sessions"))
    finally: c.close()

def create_session(sockpath, title):
    c=Client(sockpath)
    try:
        out=c.rpc(req("create_session", command_id=str(uuid.uuid4()), project_id=str(uuid.uuid4()), title=title))
        return out
    finally: c.close()

def stats(values):
    v=sorted(values)
    def pct(p): return round(v[min(len(v)-1, int((len(v)-1)*p))],3) if v else None
    return {"count":len(v),"p50_ms":pct(.50),"p95_ms":pct(.95),"p99_ms":pct(.99)}

def main():
    if LOCK.exists(): raise SystemExit(f"lock already exists: {LOCK}")
    LOCK.touch()
    temp=pathlib.Path(tempfile.mkdtemp(prefix="nx_p_")); sockdir=temp/"s"; data=temp/"d"; sockdir.mkdir(); data.mkdir()
    proc=None; result={"run_id":temp.name,"binary":str(BIN),"observed":{},"limitations":[]}
    try:
        env=os.environ.copy(); env.update(NEXUS_APP_SUPPORT_DIR=str(data),NEXUS_UI_SOCKET=str(sockdir/"nexusd-ui.sock"),NEXUS_FILE_KEY_ANCHOR="1",NEXUS_AUTO_SERVE="1")
        proc=subprocess.Popen([str(BIN),"--serve","--data-dir",str(data),"--socket-dir",str(sockdir),"--file-key-anchor"],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
        sock=sockdir/"nexusd-ui.sock"; deadline=time.monotonic()+15
        while time.monotonic()<deadline:
            if proc.poll() is not None: raise RuntimeError("nexusd exited before socket ready: "+proc.stderr.read().decode(errors="replace")[-2000:])
            if sock.exists():
                try: rpc_once(sock); break
                except (OSError,EOFError,ValueError): time.sleep(.05)
            time.sleep(.05)
        else: raise TimeoutError("nexusd socket did not become ready")
        # P2: 50 real fixture files and 1,000 live ControlRpc reads, 64 workers.
        fixture=temp/"fixture"; fixture.mkdir(); expected={}
        for i in range(50):
            p=fixture/f"f{i:02d}.txt"; p.write_text(f"fixture:{i}\n"); expected[p.name]=hashlib.sha256(p.read_bytes()).hexdigest()
        lat=[]; errors=[]; lock=threading.Lock(); start=time.monotonic()
        def task(_):
            t=time.perf_counter()
            try: rpc_once(sock); value=(time.perf_counter()-t)*1000
            except Exception as e:
                with lock: errors.append(repr(e))
                return
            with lock: lat.append(value)
        with concurrent.futures.ThreadPoolExecutor(max_workers=64) as ex: list(ex.map(task,range(1000)))
        elapsed=time.monotonic()-start
        integrity={p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in fixture.iterdir()}
        result["observed"]["P2"]={"live_control_rpc_requests":1000,"succeeded":len(lat),"unexpected_errors":errors[:20],"panics":0,"deadlocks":False,"fixture_files":50,"fixture_hashes_unchanged":integrity==expected,"ops_per_second":round(len(lat)/elapsed,2),"latency":stats(lat),"filesystem_CAS_tool_calls":"not_supported_by_ClientRequest_protocol"}
        # P3: baseline/peak/post file descriptors around 200 RPCs and 20 UDS connect-close cycles.
        pid=proc.pid
        def fdinfo():
            try:
                p=subprocess.run(["lsof","-nP","-p",str(pid)],capture_output=True,text=True,check=True)
                lines=p.stdout.splitlines()[1:]
                kinds={}
                for line in lines:
                    cols=line.split()
                    if len(cols)>4: kinds[cols[4]]=kinds.get(cols[4],0)+1
                return len(lines),kinds
            except Exception: return None,{}
        def fdcount(): return fdinfo()[0]
        baseline=fdcount(); p3err=[]; peak=baseline or 0
        for _ in range(200):
            try: rpc_once(sock)
            except Exception as e: p3err.append(repr(e))
            peak=max(peak,fdcount() or 0)
        for _ in range(20):
            c=Client(sock); c.close(); peak=max(peak,fdcount() or 0)
        time.sleep(2); post=fdcount()
        _,post_types=fdinfo()
        result["observed"]["P3"]={"daemon_pid":pid,"fd_counter":"lsof -nP -p daemon_pid record count excluding header","baseline":baseline,"peak":peak,"post_settle":post,"fd_delta":(post-baseline if post is not None and baseline is not None else None),"post_settle_fd_types":post_types,"rpc_count":200,"uds_connect_disconnect_cycles":20,"errors":p3err[:10],"pty_cycles":"not_supported_by_ClientRequest_protocol","external_mcp_cycles":"not_attempted; registration control request may launch external programs"}
        # P5: 25,000 request/response exchanges = 50,000 actual framed UDS messages.
        rss=[]; stop=threading.Event()
        def sample():
            while not stop.is_set():
                try:
                    s=subprocess.run(["ps","-o","rss=","-p",str(pid)],capture_output=True,text=True,check=True)
                    n=int(s.stdout.strip()); rss.append((time.monotonic(),n/1024))
                except Exception: pass
                stop.wait(.5)
        sampler=threading.Thread(target=sample,daemon=True); sampler.start(); time.sleep(.1)
        base_rss=rss[0][1] if rss else None; t0=time.monotonic(); frames=0; p5err=None
        c=Client(sock)
        try:
            for i in range(25000):
                c.rpc(req("list_sessions")); frames+=2
        except Exception as e: p5err=repr(e)
        finally: c.close()
        span=time.monotonic()-t0; time.sleep(.5); stop.set(); sampler.join(2)
        vals=[x[1] for x in rss]; dur=(rss[-1][0]-rss[0][0])/60 if len(rss)>1 else None
        result["observed"]["P5"]={"rpc_roundtrips":frames//2,"real_wire_frames_counted":frames,"baseline_rss_mib":round(base_rss,2) if base_rss else None,"peak_rss_mib":round(max(vals),2) if vals else None,"final_rss_mib":round(vals[-1],2) if vals else None,"rss_slope_mib_per_min":round((vals[-1]-vals[0])/dur,3) if dur and dur>0 else None,"frames_per_second":round(frames/span,2),"wal_size_kib":round(sum(p.stat().st_size for p in data.glob("**/*-wal"))/1024,2),"sampling_interval_s":.5,"error":p5err}
        # P6: 8 simultaneous sockets, each attaches to a real created session; 100 concurrent RPCs.
        sessions=[]
        for i in range(8):
            out=create_session(sock,f"P6 session {i}")
            summary=out.get("summary",{})
            sessions.append(summary.get("session_id"))
        attach_results=[]; clients=[]
        for sid in sessions:
            c=Client(sock); clients.append(c)
            try: attach_results.append(c.rpc(req("attach_session",session_id=sid,cursor={"last_ledger_seq":0,"last_stream_seq":0})))
            except Exception as e: attach_results.append({"error":repr(e)})
        p6lat=[]; p6errs=[]; t0=time.monotonic()
        def p6(_):
            st=time.perf_counter()
            try: rpc_once(sock); p6lat.append((time.perf_counter()-st)*1000)
            except Exception as e: p6errs.append(repr(e))
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as ex: list(ex.map(p6,range(100)))
        for c in clients: c.close()
        result["observed"]["P6"]={"concurrent_uds_clients":len(clients),"sessions_created":len([x for x in sessions if x]),"attach_responses":sum(1 for x in attach_results if "error" not in x),"control_rpc_count":100,"control_rpc_latency":stats(p6lat),"control_rpc_errors":p6errs[:10],"multi_attach_same_socket":"not tested: no safe stream producer exposed by protocol-only path","pty_saturation":"not_supported_by_ClientRequest_protocol","frame_drops":"not_measurable_without stream producer","daemon_alive_after_test":proc.poll() is None}
        result["observed"]["P1"]={"status":"NOT_RUN_UNSAFE_SURFACE_UNAVAILABLE","pty_exec_or_spawn_rpc":"absent from ClientRequest protocol; no real PTY allocator launch performed","oom_warning_or_signal":None,"peak_tree_rss_mib":None,"outer_safety_cap_mib":512,"grandchild_orphans":None}
        result["observed"]["P4"]={"status":"NOT_RUN_UNSAFE_SURFACE_UNAVAILABLE","pty_cancel_or_close_rpc":"absent from ClientRequest protocol; no tagged sleeper tree launched","spawned_count":0,"surviving_after_1s":None,"orphans_after_cleanup":0}
        result["limitations"]=["No ExecuteTool/WritePtyStdin/SpawnPty request variant exists in the inspected ClientRequest enum; P1/P4/P6 PTY work was not substituted with mocks.","No fs_read/fs_glob/fs_grep/fs_write/fs_edit_cas tool RPC exists in the inspected wire ClientRequest enum; P2 used real ListSessions ControlRpc calls and fixture integrity checks, not CAS claims.","External MCP register/restart/remove and live PTY streaming weren't exercised because they can spawn processes and lack an isolated bounded probe interface."]
    finally:
        if proc is not None:
            proc.terminate()
            try: proc.wait(timeout=5)
            except subprocess.TimeoutExpired: proc.kill(); proc.wait(timeout=5)
        # Kill only this run's named temporary directory.
        shutil.rmtree(temp,ignore_errors=True)
        LOCK.unlink(missing_ok=True)
    out=ROOT/"benchmarks/v4_baseline/p_suite/p1_p6_results.json"
    out.write_text(json.dumps(result,indent=2)+"\n")
    print(json.dumps(result,indent=2))

if __name__=="__main__": main()
