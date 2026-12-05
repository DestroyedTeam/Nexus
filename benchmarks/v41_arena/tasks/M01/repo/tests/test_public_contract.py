from src.payments.gateway import capture_charge, charge_card, refund_charge
from src.notify.dispatcher import send_with_retry, normalize_recipient
from src.health import summarize


def test_capture_is_idempotent_and_has_expected_symbol():
    assert callable(capture_charge)
    first = capture_charge(125, "req-7")
    assert first == capture_charge(125, "req-7")
    assert first["capture_id"] == "req-7"
    assert charge_card(125, "req-7")["capture_id"] == "req-7"


def test_refund_rejects_empty_id():
    try:
        refund_charge("")
    except ValueError:
        pass
    else:
        raise AssertionError("empty charge id accepted")


def test_send_retries_once_and_recipient_is_trimmed():
    calls=[]
    def transport(msg):
        calls.append(msg)
        if len(calls) == 1: raise RuntimeError("temporary")
        return "sent"
    assert send_with_retry("hello", transport) == "sent"
    assert len(calls) == 2
    assert normalize_recipient("  a@example.test ") == "a@example.test"
    try: normalize_recipient("   ")
    except ValueError: pass
    else: raise AssertionError("blank recipient accepted")


def test_health_reports_degradation():
    assert summarize(["healthy", "degraded"]) == "degraded"
