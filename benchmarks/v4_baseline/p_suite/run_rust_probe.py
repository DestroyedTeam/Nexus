#!/usr/bin/env python3
"""Build and run bounded crate-level probes; CAS mode refuses active H1 competitors."""
import argparse, json, pathlib, shutil, subprocess, tempfile

ROOT=pathlib.Path(__file__).resolve().parents[3]
SUITE=ROOT/"benchmarks/v4_baseline/p_suite"
LOCK=ROOT/"benchmarks/v4_baseline/.p_suite_running"
MANIFEST=SUITE/"rust_probe/Cargo.toml"
BIN=SUITE/"rust_probe/target/release/nexus-p-suite-probe"
H1=ROOT/"benchmarks/v4_baseline/h_suite/h1_h6_results.json"

def main():
    ap=argparse.ArgumentParser();ap.add_argument("mode",choices=["pty-only","cas-only","all"]);a=ap.parse_args()
    if a.mode=="cas-only":
        h=json.loads(H1.read_text()) if H1.exists() else {}
        h1=h.get("H1",{}).get("status")
        active=[]
        for pat in ("claude -p", "codex exec", "opencode run"):
            p=subprocess.run(["pgrep","-f",pat],capture_output=True,text=True)
            if p.returncode==0: active.extend(pat+":"+x for x in p.stdout.splitlines())
        if h1 not in ("not_run",None) or active:
            raise SystemExit(f"CAS burst held: H1={h1!r}; active competitors={active!r}")
    if LOCK.exists(): raise SystemExit(f"suite lock already exists: {LOCK}")
    build=subprocess.run(["cargo","build","--release","--offline","--manifest-path",str(MANIFEST)],cwd=ROOT,capture_output=True,text=True)
    if build.returncode: raise SystemExit(f"cargo build exit={build.returncode}\n{build.stdout}\n{build.stderr}")
    LOCK.touch();tmp=pathlib.Path(tempfile.mkdtemp(prefix="nx_p_")); run=None
    try:
        run=subprocess.run([str(BIN.resolve()),str(tmp),"--"+a.mode],cwd=ROOT,capture_output=True,text=True,timeout=180)
    finally:
        shutil.rmtree(tmp,ignore_errors=True);LOCK.unlink(missing_ok=True)
    record={"mode":a.mode,"build_exit":build.returncode,"build_stdout":build.stdout,"build_stderr":build.stderr,"probe_exit":run.returncode,"probe_stdout":run.stdout,"probe_stderr":run.stderr}
    if run.returncode==0:
        try: record["metrics"]=json.loads(run.stdout)
        except json.JSONDecodeError: pass
    suffix={"pty-only":"pty","cas-only":"cas","all":"all"}[a.mode]
    out=SUITE/f"pass2_rust_{suffix}_results.json";out.write_text(json.dumps(record,indent=2)+"\n")
    print(json.dumps(record,indent=2))
    if run.returncode: raise SystemExit(run.returncode)
if __name__=="__main__":main()
