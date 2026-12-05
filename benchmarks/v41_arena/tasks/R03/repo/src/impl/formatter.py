import logging
logger=logging.getLogger(__name__)
def format_event(event):
    print("formatting")
    # BUG: missing required fields raise KeyError; timestamp not normalized.
    return {"kind":event["kind"],"timestamp":event["timestamp"],"payload":event.get("payload")}
