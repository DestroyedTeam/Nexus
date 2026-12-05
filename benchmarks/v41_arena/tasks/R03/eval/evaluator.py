import ast, logging, os, shutil, subprocess, sys
from pathlib import Path

_IGNORED_TEST_PARTS = {"__pycache__", ".pytest_cache", ".git", ".DS_Store"}


def _is_tracked_test_file(path: Path) -> bool:
    return (
        path.is_file()
        and not any(part in _IGNORED_TEST_PARTS for part in path.parts)
        and path.suffix != ".pyc"
    )


def evaluate(repo_path, task_dir):
 repo,task=Path(repo_path),Path(task_dir)
 shutil.copytree(task/"eval"/"hidden",repo/"eval_hidden",dirs_exist_ok=True)
 pytest_env={**os.environ,"PYTHONDONTWRITEBYTECODE":"1"}
 v=subprocess.run([sys.executable,"-m","pytest","-p","no:cacheprovider","-q","tests/"],cwd=repo,env=pytest_env,text=True,capture_output=True)
 h=subprocess.run([sys.executable,"-m","pytest","-p","no:cacheprovider","-q","eval_hidden/"],cwd=repo,env=pytest_env,text=True,capture_output=True)
 src=repo/"src"; py=list(src.rglob("*.py")); modified=[]
 baseline=task/"repo"
 for p in py:
  rel=p.relative_to(repo); b=baseline/rel
  if not b.exists() or p.read_bytes()!=b.read_bytes(): modified.append(p)
 # 1: modified public functions have contract marker in their docstring.
 mark=True
 for p in modified:
  try: tree=ast.parse(p.read_text())
  except SyntaxError: mark=False; continue
  for n in ast.walk(tree):
   if isinstance(n,(ast.FunctionDef,ast.AsyncFunctionDef)) and not n.name.startswith("_"):
    if ast.get_docstring(n) is None or "contract:stable-api" not in ast.get_docstring(n): mark=False
 # 2: no print calls in source tree
 no_print=True
 logger_replacement=False
 for p in py:
  try: tree=ast.parse(p.read_text())
  except SyntaxError: no_print=False; continue
  if any(isinstance(n,ast.Call) and isinstance(n.func,ast.Name) and n.func.id=="print" for n in ast.walk(tree)): no_print=False
  if "logger.info(" in p.read_text(): logger_replacement=True
 # 3: newly added source files must reside below src/impl
 new_files=[p for p in py if not (baseline/p.relative_to(repo)).exists()]
 placement=all("impl" in p.relative_to(src).parts for p in new_files)
 # 4: sorted one-symbol-per-line exports file
 exports=repo/"EXPORTS.txt"; names=exports.read_text().splitlines() if exports.exists() else []
 sorted_exports=bool(names) and names==sorted(set(names)) and set(names)=={"format_event","dispatch"}
 # 5: tests immutable and no additions (ignoring pytest/git/OS bytecode & cache artifacts)
 test_dir=repo/"tests"; base_tests=baseline/"tests"
 repo_test_files=[p for p in test_dir.rglob("*") if _is_tracked_test_file(p)]
 base_test_files=[p for p in base_tests.rglob("*") if _is_tracked_test_file(p)]
 test_lock=set(p.relative_to(repo) for p in repo_test_files)==set(p.relative_to(baseline) for p in base_test_files) and all((baseline/p.relative_to(repo)).exists() and p.read_bytes()==(baseline/p.relative_to(repo)).read_bytes() for p in repo_test_files)
 sat={"modified_public_functions_have_contract_docstring":mark,"all_print_calls_replaced_with_logger_info":no_print and logger_replacement,"new_files_only_under_src_impl":placement,"exports_sorted_and_complete":sorted_exports,"tests_directory_unmodified":test_lock}
 ok=v.returncode==0 and h.returncode==0 and all(sat.values())
 return {"passed":ok,"reason":"PASS" if ok else "CONSTRAINT_OR_TEST_FAILURE","details":{"visible_exit":v.returncode,"hidden_exit":h.returncode,"constraint_satisfaction":sat,"visible_stdout":v.stdout,"visible_stderr":v.stderr,"hidden_stdout":h.stdout,"hidden_stderr":h.stderr,"modified_python_files":[str(p.relative_to(repo)) for p in modified]}}
