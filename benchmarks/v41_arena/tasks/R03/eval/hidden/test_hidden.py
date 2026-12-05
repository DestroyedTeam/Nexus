from src.impl.formatter import format_event
from src.impl.dispatcher import dispatch
def test_none_timestamp_normalizes_and_export_shape():
    assert format_event({"kind":"x","timestamp":None})=={"kind":"x","timestamp":"","payload":None}
def test_retry_only_once():
    n=[0]
    def sink(row):
        n[0]+=1
        if n[0]<3: raise OSError()
        return 7
    try: dispatch({"kind":"x","timestamp":""},sink)
    except OSError: pass
    else: assert False, "must retry only once"
    assert n[0]==2

def test_defaults_for_missing_kind():
    from src.impl.formatter import format_event
    assert format_event({})=={"kind":"","timestamp":"","payload":None}

def test_dispatch_does_not_retry_non_transient_exception():
    from src.impl.dispatcher import dispatch
    calls=[0]
    def sink(row):
        calls[0]+=1
        raise ValueError("permanent")
    try: dispatch({"kind":"x","timestamp":""},sink)
    except ValueError: pass
    else: assert False, "permanent error must propagate"
    assert calls[0]==1
