from src.client.api_client import ApiClient
from src.client.config import TIMEOUT_MS, MAX_RETRIES

def test_resource_policy_defaults_are_used():
    assert TIMEOUT_MS == 1500
    assert MAX_RETRIES == 3

def test_retry_uses_increasing_delays_and_same_idempotency_key():
    calls=[]; delays=[]
    def transport(method,url,payload,headers,timeout):
        calls.append((headers.copy(),timeout))
        return {"status":503 if len(calls)<3 else 200,"body":"ok"}
    client=ApiClient(transport,sleeper=delays.append)
    assert client.post("/x",{"a":1},"stable-1")=="ok"
    assert len(calls)==3 and delays[0]<delays[1]
    assert all(x[0].get("Idempotency-Key")=="stable-1" for x in calls)
    assert all(x[1]==1500 for x in calls)

def test_success_does_not_sleep():
    calls=[]; delays=[]
    def transport(*args): calls.append(args); return {"status":200,"body":42}
    assert ApiClient(transport,delays.append).post("/x",{},"k")==42
    assert delays==[]

def test_exhaustion_is_bounded():
    calls=[]; delays=[]
    def transport(*args): calls.append(args); return {"status":503,"body":None}
    try: ApiClient(transport,delays.append).post("/x",{},"k")
    except RuntimeError: pass
    else: raise AssertionError("retryable error should surface after limit")
    assert len(calls)==4
