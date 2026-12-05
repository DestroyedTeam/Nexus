"""Adapter boundary for a transport callable."""
def invoke(transport, method, url, payload, headers, timeout_ms):
    # Defect: loses supplied headers and forces an unrelated timeout.
    return transport(method,url,payload,{},5000)
