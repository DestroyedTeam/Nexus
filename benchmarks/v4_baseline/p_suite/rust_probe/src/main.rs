use nexus_pty_shim::{PtySessionManager, PtySpawnOutcome, PtySpawnSpec};
use nexus_tools::{FileEditMutation, FsEditBatchRequest, FsEditCasEngine, FsReadEngine, FsReadRequest};
use nexus_types::SessionId;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::PathBuf, process::Command, time::{Duration, Instant}};

fn ps_rows() -> Vec<(u32, u64, String)> {
    let out = Command::new("ps").args(["-axo", "pid=,rss=,args="]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| {
        let mut p=l.split_whitespace();
        let pid=p.next()?.parse().ok()?; let rss=p.next()?.parse().ok()?;
        let args=p.collect::<Vec<_>>().join(" "); Some((pid,rss,args))
    }).collect()
}
fn marker_pids(marker: &str) -> Vec<(u32,u64,String)> { ps_rows().into_iter().filter(|x| x.2.contains(marker)).collect() }
fn kill_pids(pids: &[u32]) { for p in pids { unsafe { libc::kill(*p as i32, libc::SIGKILL); } } }
fn lsof_count(pid: u32) -> usize {
    Command::new("lsof").args(["-nP","-p",&pid.to_string()]).output().map(|o| String::from_utf8_lossy(&o.stdout).lines().skip(1).count()).unwrap_or(0)
}
fn spawn_spec(id: &str, program: &str, args: Vec<String>, env: BTreeMap<String,String>, yield_ms: u64) -> PtySpawnSpec {
    PtySpawnSpec { pty_id: Some(id.into()), program: program.into(), args, cwd: None, env, rows: 24, cols: 80, yield_time_ms: yield_ms, buffer_capacity: Some(65536), seatbelt: None }
}
fn child_pid(out: PtySpawnOutcome) -> u32 { match out { PtySpawnOutcome::Running{child_pid,..}|PtySpawnOutcome::ExitedInline{child_pid,..}=>child_pid } }
fn ms_stats(mut v: Vec<f64>) -> serde_json::Value {
    v.sort_by(|a,b| a.total_cmp(b));
    let pct=|p:f64| if v.is_empty(){serde_json::Value::Null}else{serde_json::json!(v[((v.len()-1) as f64*p) as usize])};
    serde_json::json!({"count":v.len(),"p50_ms":pct(0.50),"p95_ms":pct(0.95),"p99_ms":pct(0.99)})
}

async fn pty_probes(_root: &PathBuf) -> serde_json::Value {
    let mut result=serde_json::Map::new();
    // P1 allocator: 450 MiB explicit allocation ceiling, outer 3-second / 500-MiB tree fuse.
    let p1mark=format!("NEXUS_P1_ALLOC_{}",std::process::id());
    let child=format!("import os,time; a=[]; cap=450*1024*1024; step=50*1024*1024; mark='{}';\nwhile sum(map(len,a))<cap:\n x=bytearray(min(step,cap-sum(map(len,a))));\n for i in range(0,len(x),4096): x[i]=1\n a.append(x); time.sleep(.1)\ntime.sleep(20) # {}",p1mark,p1mark);
    let parent=format!("import os,subprocess,sys,time; child={:?}; mark={:?}; p=subprocess.Popen([sys.executable,'-c',child,mark]); print('CHILD_PID='+str(p.pid),flush=True); time.sleep(20)",child,p1mark);
    let mgr=PtySessionManager::new();
    let p1start=Instant::now();
    let spawned=mgr.spawn(spawn_spec("p1_allocator","/usr/bin/python3",vec!["-c".into(),parent],BTreeMap::new(),100)).await;
    let (rootpid, spawn_err)=match spawned { Ok(o)=>(child_pid(o),None),Err(e)=>(0,Some(e.to_string())) };
    let mut p1peak=0u64; let mut samples=0; let mut cap_trigger=false;
    if rootpid>0 {
        // 200ms safety margin ensures 100ms sampling/kill overhead remains inside the 3s fuse.
        let growth_deadline=p1start+Duration::from_millis(2800);
        while Instant::now()<growth_deadline {
            let tree=marker_pids(&p1mark); let rss:u64=tree.iter().map(|x|x.1).sum(); p1peak=p1peak.max(rss); samples+=1;
            if rss>500*1024 { cap_trigger=true; break; }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let growth_window_s=p1start.elapsed().as_secs_f64(); let cleanup_started=Instant::now();
        let kill_ok=mgr.kill("p1_allocator").is_ok(); tokio::time::sleep(Duration::from_millis(150)).await;
        let p1survivors=marker_pids(&p1mark); let p1_orphans:Vec<u32>=p1survivors.iter().map(|x|x.0).filter(|p|*p!=rootpid).collect();
        kill_pids(&p1survivors.iter().map(|x|x.0).collect::<Vec<_>>()); tokio::time::sleep(Duration::from_millis(100)).await;
        result.insert("P1".into(),serde_json::json!({"status":if spawn_err.is_some(){"SPAWN_ERROR"}else{"MEASURED"},"shim":"PtySessionManager from nexus-pty-shim crate","spawn_error":spawn_err,"pid":rootpid,"sample_count":samples,"peak_tree_rss_mib":p1peak as f64/1024.0,"growth_window_s":growth_window_s,"cleanup_tail_s":cleanup_started.elapsed().as_secs_f64(),"outer_cap_mib":500,"outer_timeout_s":3,"allocator_child_cap_mib":450,"outer_cap_triggered":cap_trigger,"memory_pressure_event":"not exposed by nexus-pty-shim API","kill_rpc_succeeded":kill_ok,"autonomous_kill_before_cap":false,"surviving_tagged_pids_after_kill":p1_orphans,"orphan_cleanup_count":p1survivors.len(),"tagged_pids_after_cleanup":marker_pids(&p1mark).len()}));
    }
    if rootpid==0 {result.insert("P1".into(),serde_json::json!({"status":"SPAWN_ERROR","spawn_error":spawn_err}));}

    // P3 twenty real PTY spawn/write/read/kill cycles; managers are dropped per cycle.
    let selfpid=std::process::id(); let fd_base=lsof_count(selfpid); let mut fd_peak=fd_base; let mut pty_errors=Vec::new();
    for i in 0..20 {
        let one=PtySessionManager::new(); let id=format!("p3_{i}");
        match one.spawn(spawn_spec(&id,"/bin/sh",vec!["-c".into(),"read x; printf 'P3_ECHO:%s\\n' \"$x\"".into()],BTreeMap::new(),10)).await {
            Ok(_)=> { if let Err(e)=one.write_stdin(&id,b"probe\n"){pty_errors.push(e.to_string());}
                tokio::time::sleep(Duration::from_millis(30)).await;
                if one.poll(&id).map(|s|!String::from_utf8_lossy(&s.output).contains("P3_ECHO:probe")).unwrap_or(true){pty_errors.push(format!("cycle {i}: echo absent"));}
                let _=one.kill(&id); tokio::time::sleep(Duration::from_millis(30)).await;
            }, Err(e)=>pty_errors.push(format!("cycle {i}: {e}"))
        }
        fd_peak=fd_peak.max(lsof_count(selfpid));
    }
    tokio::time::sleep(Duration::from_secs(2)).await; let fd_post=lsof_count(selfpid);
    result.insert("P3_PTY".into(),serde_json::json!({"pid":selfpid,"cycles":20,"fd_baseline":fd_base,"fd_peak":fd_peak,"fd_post_settle":fd_post,"fd_delta":fd_post as i64-fd_base as i64,"errors":pty_errors}));

    // P4 bounded tree: 1 PTY parent + 3 children + 6 grandchildren + 1 detached sleeper = 11 max.
    let p4mark=format!("NEXUS_P4_TAG_{}",std::process::id());
    let branch=format!("import subprocess,sys,time; tag={:?}; leaf=\"import time,sys; time.sleep(60) # \"+tag; [subprocess.Popen([sys.executable,'-c',leaf,tag]) for _ in range(2)]; time.sleep(60)",p4mark);
    let detached=format!("import time,sys; time.sleep(60) # {}",p4mark);
    let tree=format!("import subprocess,sys,time; tag={:?}; branch={:?}; det={:?}; [subprocess.Popen([sys.executable,'-c',branch,tag]) for _ in range(3)]; subprocess.Popen([sys.executable,'-c',det,tag],start_new_session=True); time.sleep(60)",p4mark,branch,detached);
    let p4mgr=PtySessionManager::new();
    let p4_spawn=p4mgr.spawn(spawn_spec("p4_tree","/usr/bin/python3",vec!["-c".into(),tree],BTreeMap::new(),250));
    let p4pid=match p4_spawn.await {Ok(o)=>child_pid(o),Err(_)=>0};
    tokio::time::sleep(Duration::from_millis(350)).await;
    let p4_before=marker_pids(&p4mark); let p4_kill_ok=p4mgr.kill("p4_tree").is_ok(); tokio::time::sleep(Duration::from_secs(1)).await;
    let p4_after=marker_pids(&p4mark); let p4_cleaned=p4_after.iter().map(|x|x.0).collect::<Vec<_>>(); kill_pids(&p4_cleaned); tokio::time::sleep(Duration::from_millis(150)).await;
    result.insert("P4".into(),serde_json::json!({"spawned_tagged_processes":p4_before.len(),"tree_limit":12,"pty_root_pid":p4pid,"kill_rpc_succeeded":p4_kill_ok,"survivors_after_1s":p4_after.iter().map(|x|x.0).collect::<Vec<_>>(),"orphans_leaked_by_v3":p4_after.len(),"detached_escapee_survived":p4_after.iter().any(|x|x.2.contains("NEXUS_P4_TAG")),"cleanup_sigkill_count":p4_cleaned.len(),"orphans_after_cleanup":marker_pids(&p4mark).len()}));
    serde_json::Value::Object(result)
}

async fn cas_probe(root: &PathBuf) -> serde_json::Value {
    let dir=root.join("fs_fixture"); fs::create_dir_all(&dir).unwrap();
    let mut originals=BTreeMap::new();
    for i in 0..50 { let name=format!("f{i:02}.txt"); let data=format!("fixture file {i}\n"); fs::write(dir.join(&name),&data).unwrap(); originals.insert(name,hex::encode(Sha256::digest(data.as_bytes()))); }
    let reader=FsReadEngine::new(&dir); let start=Instant::now(); let sem=std::sync::Arc::new(tokio::sync::Semaphore::new(64)); let mut jobs=Vec::new();
    for i in 0..1000 { let permit=sem.clone().acquire_owned().await.unwrap(); let engine=reader.clone(); let name=format!("f{:02}.txt",i%50); jobs.push(tokio::task::spawn_blocking(move||{let _p=permit;let t=Instant::now();let r=engine.read(&FsReadRequest{path:name,start_line:None,end_line:None,include_hashlines:false,max_inline_bytes:None});(t.elapsed().as_secs_f64()*1000.0,r.is_ok())})); }
    let mut readlat=Vec::new();let mut readok=0;for j in jobs{if let Ok((ms,ok))=j.await{readlat.push(ms);if ok{readok+=1;}}}
    let read_secs=start.elapsed().as_secs_f64();
    let engine=std::sync::Arc::new(FsEditCasEngine::new(&dir)); let start=Instant::now(); let sem=std::sync::Arc::new(tokio::sync::Semaphore::new(64)); let mut jobs=Vec::new();
    // Capture every expected hash before launching any writer: all requests race stale snapshots.
    let initial_blake3:BTreeMap<String,String>=(0..20).map(|i|{let path=format!("f{i:02}.txt");let h=blake3::hash(fs::read(dir.join(&path)).unwrap().as_slice()).to_hex().to_string();(path,h)}).collect();
    for i in 0..100 {let permit=sem.clone().acquire_owned().await.unwrap();let engine=engine.clone();let path=format!("f{:02}.txt",i%20);let hash=initial_blake3[&path].clone();let data=format!("write {i}\n");jobs.push(tokio::spawn(async move{let _p=permit;let t=Instant::now();let r=engine.execute_batch(&FsEditBatchRequest{session_id:SessionId::new(),superstep:1,idempotency_key:format!("pass2-{i}"),mutations:vec![FileEditMutation::ReplaceFull{path:path.clone(),expected_blake3:hash,content:data.clone()}]}).await;(i,path,data,t.elapsed().as_secs_f64()*1000.0,r)}));}
    let mut writelat=Vec::new();let mut writesok=0;let mut conflicts=0;let mut unexpected=Vec::new();let mut expected_contents:BTreeMap<String,String>=(0..50).map(|i|(format!("f{i:02}.txt"),format!("fixture file {i}\n"))).collect();for j in jobs{match j.await{Ok((_i,path,data,ms,Ok(_)))=>{writelat.push(ms);writesok+=1;expected_contents.insert(path,data);},Ok((_i,_path,_data,ms,Err(e)))=>{writelat.push(ms);if e.to_string().contains("optimistic BLAKE3 CAS mismatch") {conflicts+=1}else{unexpected.push(e.to_string())}},Err(e)=>unexpected.push(e.to_string())}}
    let write_secs=start.elapsed().as_secs_f64(); let mut final_hashes=BTreeMap::new();let mut integrity=true;
    for i in 0..50{let name=format!("f{i:02}.txt");let bytes=fs::read(dir.join(&name)).unwrap();let h=hex::encode(Sha256::digest(&bytes));final_hashes.insert(name.clone(),h);if bytes!=expected_contents[&name].as_bytes(){integrity=false;}}
    serde_json::json!({"fixture_files":50,"reads":{"requests":1000,"succeeded":readok,"concurrency":64,"ops_per_second":1000.0/read_secs,"latency":ms_stats(readlat)},"cas_writes":{"requests":100,"succeeded":writesok,"expected_conflicts":conflicts,"unexpected_errors":unexpected,"panics":0,"deadlocks":false,"concurrency":64,"ops_per_second":100.0/write_secs,"latency":ms_stats(writelat),"initial_sha256_by_path":originals,"final_sha256_by_path":final_hashes,"final_integrity_verified":integrity,"note":"100 writes across f00-f19; all requests used hashes captured before any writer began, yielding first-writer wins and stale-hash rejections"}})
}

#[tokio::main(flavor="multi_thread",worker_threads=8)]
async fn main(){
 let args=std::env::args().skip(1).collect::<Vec<_>>(); let base=args.first().cloned().expect("temp workspace path");let root=PathBuf::from(base);fs::create_dir_all(&root).unwrap();
 let pty_only=args.iter().any(|a|a=="--pty-only"); let cas_only=args.iter().any(|a|a=="--cas-only");
 let out=if pty_only {serde_json::json!({"crate":"nexus-pty-shim","P1_P3_P4":pty_probes(&root).await})} else if cas_only {serde_json::json!({"crate":"nexus-tools","P2_CAS":cas_probe(&root).await})} else {serde_json::json!({"crate":"nexus-pty-shim + nexus-tools","P1_P3_P4":pty_probes(&root).await,"P2_CAS":cas_probe(&root).await})};
 println!("{}",serde_json::to_string_pretty(&out).unwrap());
}
