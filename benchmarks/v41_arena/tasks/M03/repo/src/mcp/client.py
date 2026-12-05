"""Tiny injectable MCP tool transport."""
class MCPError(RuntimeError):
    pass

class MCPClient:
    def __init__(self, transport):
        self.transport=transport

    def call_tool(self, name, arguments, idempotency_key=None):
        # Defect: drops the idempotency key at the transport boundary.
        response=self.transport(name,arguments)
        if response.get("isError"):
            text=response.get("content", [{}])[0].get("text", "MCP error")
            raise MCPError(text)
        return response.get("structuredContent", response)
