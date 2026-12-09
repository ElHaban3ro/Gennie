"""Receptor externo de WhatsApp Business y fuente MCP de solo lectura."""

import argparse
from contextlib import closing
from datetime import datetime, timezone
import hashlib
import hmac
from http import HTTPStatus
import json
import os
from pathlib import Path
import re
import sqlite3
from urllib.parse import parse_qs
from uuid import uuid4
from wsgiref.simple_server import WSGIRequestHandler, make_server


MAX_WEBHOOK = 3 * 1024 * 1024
MAX_RPC = 16 * 1024
MAX_BODY = 16 * 1024
PAGE_SIZE = 50
TOOL = "read_whatsapp_messages"
SCOPE_FIELDS = ("account_id", "phone_number_id", "sender")
PROTOCOLS = ("2025-03-26", "2025-06-18", "2025-11-25")

DEFINITION = {
    "name": TOOL,
    "description": "Lee el siguiente tramo de mensajes de texto recibidos en un ámbito fijo de WhatsApp Business.",
    "annotations": {"readOnlyHint": True},
    "inputSchema": {
        "type": "object",
        "required": list(SCOPE_FIELDS),
        "additionalProperties": False,
        "properties": {
            **{name: {"type": "string", "maxLength": 128} for name in SCOPE_FIELDS},
            "cursor": {"type": "string", "maxLength": 64},
            "include_existing": {"type": "boolean"},
        },
    },
    "outputSchema": {
        "type": "object",
        "required": ["status", "tracking", "truncated", "data"],
        "properties": {
            "status": {"const": "ok"},
            "truncated": {"type": "boolean"},
            "tracking": {
                "type": "object",
                "properties": {
                    "coverage": {"enum": ["delta", "incomplete"]},
                    "cursor": {"type": "string"},
                },
            },
            "data": {
                "type": "object",
                "properties": {
                    "rows": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                name: {"type": "string"} for name in ("id", "body", "sent_at")
                            },
                        },
                    },
                },
            },
        },
    },
}


def matches(left, right):
    return hmac.compare_digest(left.encode(), right.encode())


def accepted_rows(payload, scope):
    if payload["object"] != "whatsapp_business_account":
        return
    account, phone, sender = scope
    sender_kind, sender_id = sender.split(":", 1)
    sender_key = "from_user_id" if sender_kind == "bsuid" else "from"
    for entry in payload["entry"]:
        if entry["id"] != account:
            continue
        for change in entry["changes"]:
            if change["field"] != "messages":
                continue
            value = change["value"]
            if value["metadata"]["phone_number_id"] != phone:
                continue
            for message in value.get("messages", []):
                if message.get(sender_key) != sender_id or message.get("type") != "text":
                    continue
                identity, body, timestamp = message["id"], message["text"]["body"], message["timestamp"]
                if not re.fullmatch(r"wamid.[A-Za-z0-9_+=./-]{1,480}", identity):
                    raise ValueError("Identidad de mensaje inválida")
                if not isinstance(body, str) or len(json.dumps(body, ensure_ascii=False).encode()) > MAX_BODY:
                    raise ValueError("Texto inválido")
                sent_at = datetime.fromtimestamp(int(timestamp), timezone.utc).isoformat()
                yield identity, body, sent_at.replace("+00:00", "Z")


def observation(rows=(), cursor=None):
    tracking = {"key": "id", "identity": "stable", "collection": "rows"}
    if cursor is None:
        tracking["coverage"] = "incomplete"
    else:
        tracking.update(coverage="delta", cursor=cursor)
    return {"status": "ok", "truncated": False, "tracking": tracking, "data": {"rows": list(rows)}}


class Inbox:
    def __init__(self, path, scope):
        self.path = Path(path)
        self.scope = scope
        try:
            descriptor = os.open(self.path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        except FileExistsError:
            pass
        else:
            os.close(descriptor)
        info = self.path.stat()
        if info.st_mode & 0o077 or info.st_uid != os.getuid():
            raise ValueError("La base del receptor debe pertenecer al usuario con permisos privados")
        with closing(self.connect()) as db, db:
            db.execute("BEGIN IMMEDIATE")
            tables = {
                name for (name,) in db.execute(
                    "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'"
                )
            }
            if tables and tables != {"inbox_scope", "inbox_messages"}:
                raise ValueError("Usa un archivo dedicado para la bandeja de WhatsApp")
            db.execute("CREATE TABLE IF NOT EXISTS inbox_scope (id INTEGER PRIMARY KEY CHECK(id=1), scope TEXT NOT NULL, stream TEXT NOT NULL)")
            db.execute("""CREATE TABLE IF NOT EXISTS inbox_messages (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
                body TEXT NOT NULL, sent_at TEXT NOT NULL)""")
            db.execute("INSERT OR IGNORE INTO inbox_scope VALUES(1,?,?)", (json.dumps(scope), uuid4().hex))
            bound, self.stream = db.execute("SELECT scope,stream FROM inbox_scope WHERE id=1").fetchone()
            if bound != json.dumps(scope):
                raise ValueError("El ámbito configurado pertenece a otra bandeja")

    def connect(self):
        return sqlite3.connect(self.path, timeout=5)

    def ingest(self, payload):
        with closing(self.connect()) as db, db:
            db.executemany(
                "INSERT INTO inbox_messages(id,body,sent_at) VALUES(?,?,?) ON CONFLICT(id) DO NOTHING",
                accepted_rows(payload, self.scope),
            )

    def read(self, cursor, historical):
        with closing(self.connect()) as db, db:
            db.row_factory = sqlite3.Row
            db.execute("BEGIN")
            head = db.execute("SELECT coalesce(max(sequence),0) FROM inbox_messages").fetchone()[0]
            after = 0 if historical else head
            if cursor is not None:
                token = re.fullmatch(r"([0-9a-f]{32}):([0-9]{1,19})", cursor)
                if not token or token[1] != self.stream or int(token[2]) > head:
                    return observation()
                after = int(token[2])
            rows = db.execute(
                "SELECT sequence,id,body,sent_at FROM inbox_messages WHERE sequence>? ORDER BY sequence LIMIT ?",
                (after, PAGE_SIZE),
            ).fetchall()
        next_at = rows[-1]["sequence"] if rows else after
        return observation(
            ({"id": row["id"], "body": row["body"], "sent_at": row["sent_at"]} for row in rows),
            f"{self.stream}:{next_at}",
        )


class Relay:
    def __init__(self, db, account_id, phone_number_id, sender, app_secret, verify_token, mcp_token):
        if not all(re.fullmatch(r"[0-9]{1,32}", value) for value in (account_id, phone_number_id)):
            raise ValueError("Identificadores de cuenta y número empresarial inválidos")
        if not re.fullmatch(r"(phone:[0-9]{1,32}|bsuid:[A-Za-z0-9._-]{1,100})", sender):
            raise ValueError("Indica un solo remitente phone: o bsuid:")
        if "" in (app_secret, verify_token, mcp_token) or len({app_secret, verify_token, mcp_token}) != 3:
            raise ValueError("Configura las tres credenciales del receptor con tokens distintos")
        self.inbox = Inbox(db, (account_id, phone_number_id, sender))
        self.app_secret = app_secret
        self.verify_token = verify_token
        self.mcp_token = mcp_token

    def __call__(self, environment, respond):
        try:
            code, headers, body = self.dispatch(environment)
        except (KeyError, ValueError, TypeError, AttributeError, OverflowError, OSError):
            code, headers, body = 400, [], b""
        except sqlite3.Error:
            code, headers, body = 503, [], b""
        status = HTTPStatus(code)
        respond(f"{status.value} {status.phrase}", [("Cache-Control", "no-store"), *headers])
        return [body]

    def dispatch(self, environment):
        path = environment["PATH_INFO"]
        verb = environment["REQUEST_METHOD"]
        if environment.get("HTTP_ORIGIN"):
            return 403, [], b""
        if path == "/webhook":
            if verb == "GET":
                return self.challenge(environment["QUERY_STRING"])
            if verb == "POST":
                return self.webhook(environment)
        elif path == "/mcp":
            if not matches(environment.get("HTTP_AUTHORIZATION", ""), "Bearer " + self.mcp_token):
                return 401, [("WWW-Authenticate", "Bearer")], b""
            if verb == "POST":
                return self.rpc(json.loads(self.body(environment, MAX_RPC)))
        else:
            return 404, [], b""
        return 405, [], b""

    @staticmethod
    def body(environment, maximum):
        size = int(environment["CONTENT_LENGTH"])
        if not 0 < size <= maximum:
            raise ValueError("Longitud inválida")
        raw = environment["wsgi.input"].read(size)
        if len(raw) != size:
            raise ValueError("Cuerpo incompleto")
        return raw

    def challenge(self, query):
        params = parse_qs(query, max_num_fields=8)
        token, = params.get("hub.verify_token", [""])
        challenge, = params.get("hub.challenge", [""])
        if (params.get("hub.mode") != ["subscribe"] or not matches(token, self.verify_token)
                or not re.fullmatch(r"[0-9]{1,128}", challenge)):
            return 403, [], b""
        return 200, [("Content-Type", "text/plain")], challenge.encode()

    def webhook(self, environment):
        raw = self.body(environment, MAX_WEBHOOK)
        signed = "sha256=" + hmac.new(self.app_secret.encode(), raw, hashlib.sha256).hexdigest()
        if not matches(environment.get("HTTP_X_HUB_SIGNATURE_256", ""), signed):
            return 403, [], b""
        self.inbox.ingest(json.loads(raw))
        return 200, [], b""

    def rpc(self, request):
        if request["jsonrpc"] != "2.0":
            return 400, [], b""
        method = request["method"]
        if "id" not in request:
            return (202 if method == "notifications/initialized" else 400), [], b""
        params = request.get("params", {})
        if method == "initialize":
            version = params.get("protocolVersion")
            response = {"result": {
                "protocolVersion": version if version in PROTOCOLS else PROTOCOLS[-1],
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "gennie-whatsapp-business", "version": "1"},
            }}
        elif method == "ping":
            response = {"result": {}}
        elif method == "tools/list":
            response = {"result": {"tools": [DEFINITION]}}
        elif method == "tools/call":
            response = self.read_tool(params)
        else:
            response = {"error": {"code": -32601, "message": "Método no disponible"}}
        body = json.dumps({"jsonrpc": "2.0", "id": request["id"], **response}, ensure_ascii=False).encode()
        return 200, [("Content-Type", "application/json")], body

    def read_tool(self, params):
        args = params.get("arguments", {})
        scope = tuple(args.get(name) for name in SCOPE_FIELDS)
        cursor, historical = args.get("cursor"), args.get("include_existing", False)
        if (params.get("name") != TOOL or scope != self.inbox.scope
                or set(args) - set(SCOPE_FIELDS + ("cursor", "include_existing"))
                or not isinstance(historical, bool)
                or ("cursor" in args and (not isinstance(cursor, str) or len(cursor) > 64))
                or (cursor is not None and historical)):
            return {"error": {"code": -32602, "message": "Ámbito o cursor inválido"}}
        return {"result": {
            "content": [],
            "structuredContent": self.inbox.read(cursor, historical),
            "isError": False,
        }}


class PrivateRequestHandler(WSGIRequestHandler):
    def log_message(self, *_args):
        """Evita escribir la URL del desafío o identificadores de la fuente."""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("db", "account-id", "phone-number-id", "sender"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--port", type=int, default=8765)
    args = parser.parse_args()
    relay = Relay(
        args.db, args.account_id, args.phone_number_id, args.sender,
        os.environ.get("GENNIE_WHATSAPP_APP_SECRET", ""),
        os.environ.get("GENNIE_WHATSAPP_VERIFY_TOKEN", ""),
        os.environ.get("GENNIE_WHATSAPP_MCP_TOKEN", ""),
    )
    with make_server("127.0.0.1", args.port, relay, handler_class=PrivateRequestHandler) as server:
        print(server.server_port, flush=True)
        server.serve_forever()


if __name__ == "__main__":
    main()
