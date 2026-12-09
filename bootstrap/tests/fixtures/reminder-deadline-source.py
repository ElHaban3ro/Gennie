#!/usr/bin/env python3
import json
import sys

tool = {
    "name": "read_reminders",
    "annotations": {"readOnlyHint": True},
    "inputSchema": {
        "type": "object",
        "required": ["list_id"],
        "properties": {"list_id": {"type": "string"}},
        "additionalProperties": False,
    },
    "outputSchema": {
        "type": "object",
        "required": ["status", "data", "tracking", "truncated"],
        "properties": {
            "status": {"const": "ok"},
            "truncated": {"type": "boolean"},
            "tracking": {"type": "object"},
            "data": {
                "type": "object",
                "properties": {"rows": {"type": "array", "items": {
                    "type": "object",
                    "properties": {key: {"type": "string"} for key in ("id", "title", "status", "due_at")},
                }}},
            },
        },
    },
}

for line in sys.stdin:
    request = json.loads(line)
    if "id" not in request:
        continue
    method = request["method"]
    if method == "initialize":
        result = {
            "protocolVersion": request["params"]["protocolVersion"],
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "reminder-deadline-fixture", "version": "1"},
        }
    elif method == "tools/list":
        result = {"tools": [tool]}
    elif method == "tools/call":
        # El argumento transporta la hora de la tarea de prueba, sin acceso a ninguna cuenta.
        assert request["params"]["name"] == "read_reminders"
        due = request["params"]["arguments"]["list_id"]
        rows = [
            {"id": "a", "title": "Enviar el presupuesto ficticio", "status": "pending", "due_at": due},
            {"id": "b", "title": "Preparar el borrador ficticio", "status": "completed", "due_at": due},
        ]
        result = {"content": [], "isError": False, "structuredContent": {
            "status": "ok", "truncated": False, "data": {"rows": rows},
            "tracking": {"collection": "rows", "key": "id", "identity": "stable", "coverage": "complete"},
        }}
    else:
        assert method == "ping", method
        result = {}
    print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)
