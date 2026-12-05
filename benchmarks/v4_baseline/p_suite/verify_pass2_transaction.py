#!/usr/bin/env python3
"""Verify the four Pass 2 evidence roles and execute rollback on a disposable copy."""
import hashlib, json, pathlib, shutil, subprocess, tempfile, sys

ROOT=pathlib.Path(__file__).resolve().parents[3]
SUITE=ROOT/"benchmarks/v4_baseline/p_suite"
TARGET=SUITE/"p1_p6_results.json"
ROLES=SUITE/"pass2"
BASE=ROLES/"BASELINE_p1_p6_results.json"
DIFF=ROLES/"p1_p6_results.patch"
VERIFY=ROLES/"VERIFICATION.txt"
ROLLBACK=ROLES/"ROLLBACK.sh"
def sha(b): return hashlib.sha256(b).hexdigest()
def probe(path):
    code='import json,sys; d=json.load(open(sys.argv[1])); print("pass2_deep=present" if "pass2_deep" in d else "pass2_deep=absent")'
    p=subprocess.run([sys.executable,"-c",code,str(path)],capture_output=True,text=True)
    return {"cmd":f'python3 -c {code!r} {path}',"stdout":p.stdout.rstrip("\n"),"stderr":p.stderr,"exit":p.returncode}

baseline=BASE.read_bytes(); modified=TARGET.read_bytes(); base_hash=sha(baseline); mod_hash=sha(modified)
tmp=pathlib.Path(tempfile.mkdtemp(prefix="nx_p_txn_")); rollback_copy=tmp/"p1_p6_results.json"; diff_copy=tmp/"diffcheck";diff_copy.mkdir()
try:
    rollback_copy.write_bytes(modified)
    base_state=probe(BASE); mod_state=probe(TARGET)
    rb=subprocess.run(["sh",str(ROLLBACK),str(rollback_copy)],capture_output=True,text=True)
    rb_state=probe(rollback_copy); restored_hash=sha(rollback_copy.read_bytes())
    shutil.copyfile(BASE,diff_copy/"p1_p6_results.json")
    patch_run=subprocess.run(["patch","-p1","-s"],input=DIFF.read_bytes(),capture_output=True,cwd=diff_copy)
    diff_reconstructed=(patch_run.returncode==0 and sha((diff_copy/"p1_p6_results.json").read_bytes())==mod_hash)
    # Reapply the requested Pass 2 state after testing rollback against its own disposable copy.
    TARGET.write_bytes(modified)
    reopened={str(p.resolve()):len(p.read_bytes()) for p in (TARGET,DIFF,VERIFY,ROLLBACK,BASE)}
    record=f'''# Pass 2 transaction verification

TARGET/MODIFIED_FILE: {TARGET.resolve()}
DIFF_FILE: {DIFF.resolve()}
VERIFICATION.txt: {VERIFY.resolve()}
ROLLBACK.sh: {ROLLBACK.resolve()}
BASELINE_FILE: {BASE.resolve()}

Baseline SHA-256: {base_hash}
Modified SHA-256: {mod_hash}
Changed field: top-level JSON `pass2_deep`; original Pass 1 keys and values preserved.

Same command and input schema for each state: `python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print("pass2_deep=present" if "pass2_deep" in d else "pass2_deep=absent")' <JSON_PATH>`

BASELINE behavior:
  stdout: {base_state['stdout']}
  stderr: {base_state['stderr']!r}
  exit: {base_state['exit']}
MODIFIED behavior:
  stdout: {mod_state['stdout']}
  stderr: {mod_state['stderr']!r}
  exit: {mod_state['exit']}
ROLLBACK behavior (executed on separate modified copy):
  rollback command: `sh {ROLLBACK.resolve()} {rollback_copy}`
  rollback stdout: {rb.stdout!r}
  rollback stderr: {rb.stderr!r}
  rollback exit: {rb.returncode}
  same behavior probe stdout: {rb_state['stdout']}
  same behavior probe stderr: {rb_state['stderr']!r}
  same behavior probe exit: {rb_state['exit']}
  restored SHA-256: {restored_hash}
  equals original: {restored_hash==base_hash}

DIFF_FILE check:
  command: `patch -p1 -s` with baseline copied to a temporary `p1_p6_results.json`
  stdout: {patch_run.stdout.decode(errors='replace')!r}
  stderr: {patch_run.stderr.decode(errors='replace')!r}
  exit: {patch_run.returncode}
  reconstructed modified hash: {sha((diff_copy/'p1_p6_results.json').read_bytes()) if (diff_copy/'p1_p6_results.json').exists() else 'MISSING'}
  equals modified: {diff_reconstructed}

Observed state transitions retained in JSON: P1 capped allocator explicit kill/zero survivors; P2 20 CAS commits + 80 clean conflicts; P3 20 PTY cycles and 10 MCP lifecycle cycles with zero post-settle daemon FD delta; P4 detached PID survived shim kill and was then cleaned; P6 both attached-session PTY stream payloads arrived.

All role files reopened after rollback and modified target reapplication: {json.dumps(reopened,sort_keys=True)}
Target was restored to the modified Pass 2 bytes after rollback verification.
'''
    VERIFY.write_text(record)
    print(json.dumps({"baseline_sha256":base_hash,"modified_sha256":mod_hash,"baseline":base_state,"modified":mod_state,"rollback":{"exit":rb.returncode,"stdout":rb.stdout,"stderr":rb.stderr,"probe":rb_state,"restored_sha256":restored_hash,"matches_baseline":restored_hash==base_hash},"diff":{"exit":patch_run.returncode,"stderr":patch_run.stderr.decode(errors="replace"),"reconstructed_matches_modified":diff_reconstructed},"roles_reopened":reopened,"target_reapplied_sha256":sha(TARGET.read_bytes())},indent=2))
finally:
    shutil.rmtree(tmp,ignore_errors=True)
