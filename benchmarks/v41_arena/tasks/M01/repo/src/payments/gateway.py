"""Payment gateway client."""

_seen = {}


def charge_card(amount, request_id):
    # Bug: direct charge path bypasses capture/idempotency handling.
    return {"ok": True, "amount": amount, "request_id": request_id}


def refund_charge(charge_id):
    # Bug: refunds silently report success for empty identifiers.
    return {"ok": True, "charge_id": charge_id}
