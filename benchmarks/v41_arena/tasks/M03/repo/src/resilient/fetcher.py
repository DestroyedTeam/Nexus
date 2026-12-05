"""Fetch records from eval_server."""
from src.mcp.client import MCPClient

class RecordFetcher:
    def __init__(self, client, sleeper=lambda seconds: None):
        self.client=client
        self.sleeper=sleeper

    def fetch(self, record_id, idempotency_key="record-fetch"):
        # Defect: a transient first-call error is immediately propagated.
        return self.client.call_tool("flaky_record", {"id":record_id}, idempotency_key)
