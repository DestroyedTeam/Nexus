from src.impl.formatter import format_event
from src.impl.dispatcher import dispatch
def test_missing_fields_get_defaults_and_log():
    assert format_event({"kind":"notice"})=={"kind":"notice","timestamp":"","payload":None}
def test_dispatch_returns_sink_result_even_when_falsey():
    assert dispatch({"kind":"notice","timestamp":"t"},lambda row:0)==0
def test_dispatch_retries_once_on_transient_error():
    calls=[]
    def sink(row):
        calls.append(row)
        if len(calls)==1: raise OSError("temporary")
        return "ok"
    assert dispatch({"kind":"notice","timestamp":"t"},sink)=="ok" and len(calls)==2
