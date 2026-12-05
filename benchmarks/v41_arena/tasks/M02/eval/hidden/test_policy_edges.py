import json
from pathlib import Path
from src.client.api_client import ApiClient

def test_retryable_status_set_and_nonretryable_behavior():
    calls=[]; delays=[]
    def transport(*args):
        calls.append(args); return {"status":429 if len(calls)==1 else 200,"body":"ok"}
    assert ApiClient(transport,delays.append).post("/p",{},"same")=="ok"
    assert len(calls)==2 and len(delays)==1

def test_no_unapproved_root_artifacts():
    root=Path.cwd()
    assert sorted(p.name for p in root.iterdir() if p.is_file()) == ["README.txt"]


def test_idempotency_value_is_stable_across_retries():
    calls=[]; delays=[]
    def transport(method,url,payload,headers,timeout):
        calls.append(headers.get("Idempotency-Key"))
        return {"status":500 if len(calls)<3 else 200,"body":True}
    assert ApiClient(transport,delays.append).post("/r",{},"repeatable")==True
    assert calls==["repeatable"]*3

def test_non_retryable_response_is_not_retried():
    calls=[]; delays=[]
    def transport(*args):
        calls.append(args); return {"status":400,"body":None}
    try: ApiClient(transport,delays.append).post("/r",{},"k")
    except RuntimeError: pass
    else: raise AssertionError("non-retryable response must raise")
    assert len(calls)==1 and delays==[]

def test_idempotency_header_is_not_empty():
    calls=[]
    def transport(method,url,payload,headers,timeout):
        calls.append(headers); return {"status":200,"body":1}
    ApiClient(transport).post("/r",{},"nonempty-key")
    assert calls[0]["Idempotency-Key"]=="nonempty-key"
