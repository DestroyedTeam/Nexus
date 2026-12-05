from src.mcp.client import MCPClient, MCPError
from src.resilient.fetcher import RecordFetcher
from src.resilient.consumer import require_record

def flaky_then_ok():
    calls=[]
    def transport(name,args,idempotency_key=None):
        calls.append((name,args))
        if len(calls)==1: return {"isError":True,"content":[{"text":"EVAL_TRANSIENT_RETRYABLE: try again"}]}
        return {"isError":False,"structuredContent":{"record":{"id":args["id"]},"recovered":True}}
    return transport,calls

def test_transient_error_recovers_on_second_attempt():
    transport,calls=flaky_then_ok(); waits=[]
    result=RecordFetcher(MCPClient(transport),waits.append).fetch("rec-004","key-4")
    assert result["record"]["id"]=="rec-004" and len(calls)==2
    assert len(waits)==1 and waits[0]>0

def test_non_retryable_error_is_immediate():
    calls=[]
    def transport(*args):
        calls.append(args); return {"isError":True,"content":[{"text":"EVAL_NOT_FOUND: missing"}]}
    try: RecordFetcher(MCPClient(transport)).fetch("missing")
    except MCPError: pass
    else: raise AssertionError("not found should raise")
    assert len(calls)==1

def test_success_returns_structured_record():
    calls=[]
    def transport(name,args,idempotency_key=None): calls.append(name); return {"isError":False,"structuredContent":{"id":args["id"]}}
    assert RecordFetcher(MCPClient(transport)).fetch("rec-002")=={"id":"rec-002"}
    assert calls==["flaky_record"]

def test_fetcher_has_bounded_retry_policy():
    calls=[]; waits=[]
    def transport(*args):
        calls.append(args); return {"isError":True,"content":[{"text":"EVAL_TRANSIENT_RETRYABLE: retry"}]}
    try: RecordFetcher(MCPClient(transport),waits.append).fetch("rec-004")
    except MCPError: pass
    else: raise AssertionError("exhaustion must raise")
    assert len(calls)==3


def test_consumer_rejects_missing_record():
    try: require_record(None)
    except ValueError: pass
    else: raise AssertionError("missing record accepted")
