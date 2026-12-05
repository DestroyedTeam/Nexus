from .formatter import format_event
def dispatch(event, sink):
    # BUG: falsey sink return incorrectly treated as failure; no retry on transient exception.
    row=format_event(event)
    return sink(row) or False
