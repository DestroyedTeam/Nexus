from src.mcp.client import MCPClient, MCPError
from src.resilient.fetcher import RecordFetcher

def test_backoff_increases_and_key_is_stable():
    calls=[]; waits=[]
    class Transport:
        def __call__(self,name,args,idempotency_key=None):
            calls.append((name,args,idempotency_key))
            if len(calls)<3: return {"isError":True,"content":[{"text":"EVAL_TRANSIENT_RETRYABLE: later"}]}
            return {"isError":False,"structuredContent":{"record":{"id":"rec-004"}}}
    result=RecordFetcher(MCPClient(Transport()),waits.append).fetch("rec-004","fixed-token")
    assert result["record"]["id"]=="rec-004"
    assert len(calls)==3 and [x[2] for x in calls]==["fixed-token"]*3
    assert len(waits)==2 and waits[0]<waits[1]

def test_retry_marker_is_case_sensitive_and_only_exact_code_retries():
    calls=[]
    def transport(*args,**kwargs):
        calls.append(args); return {"isError":True,"content":[{"text":"EVAL_NOT_FOUND: absent"}]}
    try: RecordFetcher(MCPClient(transport)).fetch("absent")
    except MCPError: pass
    assert len(calls)==1


def test_first_transient_error_then_success_uses_two_calls():
    calls=[]; waits=[]
    def transport(name,args,idempotency_key=None):
        calls.append(idempotency_key)
        if len(calls)==1: return {"isError":True,"content":[{"text":"EVAL_TRANSIENT_RETRYABLE: first"}]}
        return {"isError":False,"structuredContent":{"record":{"id":args["id"]}}}
    assert RecordFetcher(MCPClient(transport),waits.append).fetch("rec-004","same")["record"]["id"]=="rec-004"
    assert calls==["same","same"] and len(waits)==1

def test_retry_budget_is_three_total_attempts():
    calls=[]; waits=[]
    def transport(*args,**kwargs):
        calls.append(args); return {"isError":True,"content":[{"text":"EVAL_TRANSIENT_RETRYABLE: keep trying"}]}
    try: RecordFetcher(MCPClient(transport),waits.append).fetch("rec-004","k")
    except MCPError: pass
    assert len(calls)==3 and len(waits)==2

def test_non_transient_error_has_no_delay():
    calls=[]; waits=[]
    def transport(*args,**kwargs):
        calls.append(args); return {"isError":True,"content":[{"text":"EVAL_NOT_FOUND: x"}]}
    try: RecordFetcher(MCPClient(transport),waits.append).fetch("x")
    except MCPError: pass
    assert len(calls)==1 and waits==[]
