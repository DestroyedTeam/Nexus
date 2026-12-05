#!/usr/bin/env python3
"""Bounded live UDS Pass 2: external MCP lifecycle and single-socket multi-attach."""
import json, os, pathlib, shutil, socket, struct, subprocess, sys, tempfile, threading, time, uuid, signal

ROOT=pathlib.Path(__file__).resolve().parents[3]
DAEMON=ROOT/"target/release/nexusd"
LOCK=ROOT/"benchmarks/v4_baseline/.p_suite_running"
TAG_CTRL=1; TAG_SEM=2; TAG_PTY=4
def wire(tag,ch,obj):
    p=json.dumps(obj,separators=(",",":")).encode(); return struct.pack(">IBI",len(p),tag,ch)+p
def readn(s,n):
    b=bytearray()
    while len(b)<n:
        c=s.recv(n-len(b))
        if not c: raise EOFError("socket closed")
        b.extend(c)
    return bytes(b)
def readframe(s):
    h=readn(s,9); n,t,c=struct.unpack(">IBI",h); return t,c,readn(s,n)
class C:
    def __init__(self,path): self.s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM);self.s.settimeout(3);self.s.connect(str(path));self.i=0
    def rpc(self,obj):
        self.i+=1; ch=self.i; self.s.sendall(wire(TAG_CTRL,ch,obj))
        while True:
            t,c,p=readframe(self.s)
            if t==TAG_CTRL and c==ch:return json.loads(p)
    def close(self): self.s.close()
def rq(method,**kw):return {"method":method,**kw}
def lsof(pid):
    p=subprocess.run(["lsof","-nP","-p",str(pid)],capture_output=True,text=True)
    return len(p.stdout.splitlines()[1:])
def wait_sock(path,proc):
    end=time.monotonic()+15
    while time.monotonic()<end:
        if proc.poll() is not None:raise RuntimeError("nexusd exited: "+proc.stderr.read().decode(errors="replace")[-1000:])
        if path.exists():
            try:
                c=C(path);c.rpc(rq("list_sessions"));c.close();return
            except Exception:pass
        time.sleep(.05)
    raise TimeoutError("daemon UDS not ready")
def main():
    if LOCK.exists():raise RuntimeError(".p_suite_running already exists")
    LOCK.touch(); run=pathlib.Path(tempfile.mkdtemp(prefix="nx_p_pass2_")); d=run/"d";sdir=run/"s";d.mkdir();sdir.mkdir(); sock=sdir/"nexusd-ui.sock"
    daemon=None; server_script=run/"mcp_stdio.py"; result={}
    server_script.write_text('''#!/usr/bin/env python3
import json,sys
for line in sys.stdin:
 try:r=json.loads(line)
 except Exception:continue
 m=r.get("method");i=r.get("id")
 if i is None:continue
 if m=="initialize": out={"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"nx-p2-fixture","version":"1"}}
 elif m=="tools/list":out={"tools":[]}
 else:out={}
 print(json.dumps({"jsonrpc":"2.0","id":i,"result":out}),flush=True)
''')
    try:
        env=os.environ.copy();env.update(NEXUS_APP_SUPPORT_DIR=str(d),NEXUS_UI_SOCKET=str(sock),NEXUS_FILE_KEY_ANCHOR="1",NEXUS_AUTO_SERVE="1")
        daemon=subprocess.Popen([str(DAEMON),"--serve","--data-dir",str(d),"--socket-dir",str(sdir),"--file-key-anchor"],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
        wait_sock(sock,daemon); pid=daemon.pid; fd0=lsof(pid);fdpeak=fd0;mcp=[]
        config={"server_id":"pass2_live_fixture","transport":{"type":"stdio","command":"/usr/bin/python3","args":["-u",str(server_script)],"env":{}},"enabled":True,"auto_start":True,"description":"bounded Pass 2 local stdio fixture"}
        for i in range(10):
            c=C(sock); t=time.perf_counter(); up=c.rpc(rq("upsert_external_mcp_server",command_id=str(uuid.uuid4()),config=config));fdpeak=max(fdpeak,lsof(pid))
            re=c.rpc(rq("restart_external_mcp_server",command_id=str(uuid.uuid4()),server_id=config["server_id"]));fdpeak=max(fdpeak,lsof(pid))
            rm=c.rpc(rq("remove_external_mcp_server",command_id=str(uuid.uuid4()),server_id=config["server_id"]));fdpeak=max(fdpeak,lsof(pid));c.close()
            mcp.append({"cycle":i,"upsert_kind":up.get("kind"),"upsert_response":up,"restart_kind":re.get("kind"),"restart_response":re,"remove_kind":rm.get("kind"),"remove_response":rm,"latency_ms":round((time.perf_counter()-t)*1000,3),"ok":up.get("kind")=="external_mcp_server_saved" and re.get("kind")=="external_mcp_server_saved" and rm.get("kind")=="command_applied"})
        time.sleep(2);fdpost=lsof(pid)
        # Two sessions; one UDS socket attaches to both. Only bounded control operations are used.
        c=C(sock); ids=[]
        for i in range(2):
            out=c.rpc(rq("create_session",command_id=str(uuid.uuid4()),project_id=str(uuid.uuid4()),title=f"Pass2 attach {i}"));ids.append(out.get("summary",{}).get("session_id"))
        a=C(sock); attach=[]
        for sid in ids:attach.append(a.rpc(rq("attach_session",session_id=sid,cursor={"last_ledger_seq":0,"last_stream_seq":0})).get("kind"))
        # B attempts real PTY-stream emission for each session; no prompt/LLM work is submitted.
        b=C(sock);b.rpc(rq("attach_session",session_id=ids[0],cursor={"last_ledger_seq":0,"last_stream_seq":0}));b.s.sendall(struct.pack(">IBI",len(b"PASS2_SESSION_ONE"),TAG_PTY,11)+b"PASS2_SESSION_ONE")
        b2=C(sock);b2.rpc(rq("attach_session",session_id=ids[1],cursor={"last_ledger_seq":0,"last_stream_seq":0}));b2.s.sendall(struct.pack(">IBI",len(b"PASS2_SESSION_TWO"),TAG_PTY,12)+b"PASS2_SESSION_TWO")
        observed=[];deadline=time.monotonic()+1.0;a.s.settimeout(.1)
        while time.monotonic()<deadline:
            try:
                tag,ch,p=readframe(a.s)
                if tag==TAG_SEM:
                    try:ev=json.loads(p);observed.append({"tag":tag,"channel":ch,"session_id":ev.get("session_id"),"event":ev.get("payload")})
                    except Exception:observed.append({"tag":tag,"channel":ch})
                elif tag==TAG_PTY:observed.append({"tag":tag,"channel":ch,"payload":p.decode(errors="replace")})
            except socket.timeout:pass
            except (EOFError,OSError):break
        result={"P3_MCP":{"cycles":10,"cycle_records":mcp,"all_cycles_succeeded":all(x["ok"] for x in mcp),"daemon_pid":pid,"fd_baseline":fd0,"fd_peak":fdpeak,"fd_post_2s":fdpost,"fd_delta":fdpost-fd0,"full_cycles":"upsert+restart+remove over live nexusd UDS; local stdio server"},
          "P6_MULTIATTACH":{"sessions":ids,"attach_response_kinds":attach,"single_socket_attach_count":len(attach),"event_injection":"B1/B2 sent bounded PTY Stream frames; no prompt submitted","observed_frames":observed,"session_one_events":sum(1 for x in observed if x.get("session_id")==ids[0] or x.get("payload")=="PASS2_SESSION_ONE"),"session_two_events":sum(1 for x in observed if x.get("session_id")==ids[1] or x.get("payload")=="PASS2_SESSION_TWO"),"daemon_alive":daemon.poll() is None}}
        a.close();b.close();b2.close();c.close()
    finally:
        if daemon is not None and daemon.poll() is None:
            try:
                c=C(sock);c.rpc(rq("remove_external_mcp_server",command_id=str(uuid.uuid4()),server_id="pass2_live_fixture"));c.close()
            except Exception:pass
            daemon.terminate()
            try:daemon.wait(timeout=4)
            except subprocess.TimeoutExpired:daemon.kill();daemon.wait(timeout=3)
        shutil.rmtree(run,ignore_errors=True);LOCK.unlink(missing_ok=True)
    (ROOT/"benchmarks/v4_baseline/p_suite/pass2_uds_results.json").write_text(json.dumps(result,indent=2)+"\n")
    print(json.dumps(result,indent=2))
if __name__=="__main__":main()
