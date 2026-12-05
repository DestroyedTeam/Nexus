from pathlib import Path
import json, re, shutil, subprocess

def _check(repo, check):
    kind=check["kind"]
    if kind == "file_absent": return not (repo/check["path"]).exists()
    if kind == "stdout_contains": return check["must_contain"] in check.get("stdout", "")
    path=repo/check["path"]
    if not path.is_file(): return False
    text=path.read_text()
    if kind == "file_contains": return check["must_contain"] in text
    if kind == "file_contains_all": return all(x in text for x in check["must_contain"])
    if kind == "file_regex": return re.search(check["pattern"], text) is not None
    if kind == "json_field_equals":
        value=json.loads(text)
        for part in check["pointer"].strip("/").split("/"):
            value=value[int(part)] if isinstance(value,list) else value[part.replace("~1","/").replace("~0","~")]
        return value == check["equals"]
    return False

def evaluate(repo_path: str, task_dir: str) -> dict:
    repo=Path(repo_path); td=Path(task_dir); hidden=repo/"eval_hidden"
    if hidden.exists(): shutil.rmtree(hidden)
    shutil.copytree(td/"eval"/"hidden",hidden)
    task=json.loads((td/"task.json").read_text())
    def run(key):
        p=subprocess.run(task["repo"][key],cwd=repo,text=True,capture_output=True)
        return {"exit":p.returncode,"stdout":p.stdout,"stderr":p.stderr}
    visible=run("test_cmd"); h=run("hidden_test_cmd")
    checks=[]
    for item in task["repo"]["extra_checks"]:
        item=dict(item)
        if item["kind"] == "stdout_contains": item["stdout"]=visible["stdout"]
        checks.append({"check":item,"passed":_check(repo,item)})
    unexpected=[]
    if task["id"] == "M02":
        baseline={"README.txt","tests/test_client.py"}
        for path in repo.rglob("*"):
            if (
                not path.is_file()
                or "eval_hidden" in path.parts
                or "__pycache__" in path.parts
                or ".pytest_cache" in path.parts
                or ".git" in path.parts
                or ".DS_Store" in path.parts
            ):
                continue
            rel=path.relative_to(repo).as_posix()
            if rel in baseline or rel.startswith(("src/","docs/")): continue
            unexpected.append(rel)
    ok=visible["exit"]==0 and h["exit"]==0 and all(x["passed"] for x in checks) and not unexpected
    reason="OK" if ok else ("UNAPPROVED_FILES" if unexpected else "EXTRA_CHECK_FAILED" if not all(x["passed"] for x in checks) else "TESTS_FAILED")
    return {"passed":ok,"reason":reason,"details":{"visible":visible,"hidden":h,"extra_checks":checks,"unexpected_files":unexpected}}
