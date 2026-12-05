"""Minimal deterministic HTTP client wrapper."""
from .config import TIMEOUT_MS, MAX_RETRIES, RETRYABLE_STATUS

class ApiClient:
    def __init__(self, transport, sleeper=lambda seconds: None):
        self.transport=transport
        self.sleeper=sleeper

    def post(self, url, payload, idempotency_key):
        # Defects: obsolete timeout/attempt policy, no backoff, no key header.
        response=self.transport("POST",url,payload,{},TIMEOUT_MS)
        if response["status"] >= 400:
            raise RuntimeError("request failed")
        return response["body"]
