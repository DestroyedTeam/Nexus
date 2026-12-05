#!/usr/bin/env python3
"""Small MCP 2025-03-26 stdio fixture used by H3."""
import json
import sys


def reply(message):
    sys.stdout.write(json.dumps(message, separators=(",", ":")) + "\n")
    sys.stdout.flush()


def handle(req):
    method, params = req.get("method"), req.get("params", {})
    if method == "initialize":
        return {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}, "resources": {}, "prompts": {}}, "serverInfo": {"name": "h3-fixture", "version": "1.0.0"}}
    if method == "ping":
        return {}
    if method == "tools/list":
        return {"tools": [{"name": "calc_checksum", "description": "Return SHA-256 hex digest of text", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}]}
    if method == "tools/call":
        import hashlib
        value = params.get("arguments", {}).get("text", "")
        return {"content": [{"type": "text", "text": hashlib.sha256(value.encode()).hexdigest()}], "isError": False}
    if method == "resources/list":
        return {"resources": [{"uri": "h3://fixture/readme", "name": "Fixture instructions", "mimeType": "text/plain"}]}
    if method == "resources/read":
        if params.get("uri") != "h3://fixture/readme":
            raise ValueError("unknown resource URI")
        return {"contents": [{"uri": "h3://fixture/readme", "mimeType": "text/plain", "text": "Use calc_checksum on the exact string H3-MCP-REAL."}]}
    if method == "prompts/list":
        return {"prompts": [{"name": "checksum_task", "description": "Request a checksum", "arguments": [{"name": "text", "required": True}]}]}
    if method == "prompts/get":
        value = params.get("arguments", {}).get("text", "")
        return {"description": "Checksum prompt", "messages": [{"role": "user", "content": {"type": "text", "text": "Calculate the SHA-256 checksum of: " + value}}]}
    raise KeyError("method not found: " + str(method))


for line in sys.stdin:
    try:
        request = json.loads(line)
        if "id" not in request:
            continue
        try:
            result = handle(request)
            reply({"jsonrpc": "2.0", "id": request["id"], "result": result})
        except Exception as exc:
            reply({"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32603, "message": str(exc)}})
    except Exception:
        continue
