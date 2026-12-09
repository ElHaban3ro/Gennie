from contextlib import contextmanager
import hashlib
import hmac
import json
import os
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
import threading
import unittest
from urllib.error import HTTPError
from urllib.request import Request, urlopen
from wsgiref.simple_server import make_server

from whatsapp_business import PAGE_SIZE, PrivateRequestHandler, Relay, TOOL


SCOPE = {"account_id": "111", "phone_number_id": "222", "sender": "bsuid:US.fixture"}
KEY = "fixture-secret"


def message(identity, text, sender="US.fixture", timestamp="1749416383"):
    return {"id": f"wamid.{identity}", "type": "text", "from_user_id": sender,
            "timestamp": timestamp, "text": {"body": text}}


def payload(*messages, phone="222", account="111"):
    return {"object": "whatsapp_business_account", "entry": [{
        "id": account, "changes": [{
            "field": "messages", "value": {"metadata": {"phone_number_id": phone}, "messages": list(messages)},
        }],
    }]}


class WhatsAppRelayTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.db = Path(directory.name) / "fixture.sqlite3"

    def relay(self, database=None):
        return Relay(database or self.db, **SCOPE, app_secret=KEY, verify_token="fixture-verify", mcp_token="fixture-reader")

    @contextmanager
    def connect(self, relay):
        with make_server("127.0.0.1", 0, relay, handler_class=PrivateRequestHandler) as server:
            worker = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.02})
            worker.start()
            self.base = f"http://127.0.0.1:{server.server_port}"
            try:
                yield
            finally:
                server.shutdown()
                worker.join(2)
                self.assertFalse(worker.is_alive())

    def request(self, path, payload=None, **headers):
        body = None if payload is None else json.dumps(payload).encode()
        if body is not None:
            headers.setdefault("Content-Type", "application/json")
        try:
            with urlopen(Request(self.base + path, data=body, headers=headers), timeout=3) as response:
                return response.status, response.read()
        except HTTPError as error:
            with error:
                return error.code, error.read()

    def push(self, notification, key=KEY):
        signature = "sha256=" + hmac.new(key.encode(), json.dumps(notification).encode(), hashlib.sha256).hexdigest()
        return self.request("/webhook", notification, **{"X-Hub-Signature-256": signature})[0]

    def rpc(self, method, params=None, token="fixture-reader"):
        status, encoded = self.request(
            "/mcp", {"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}},
            Authorization=f"Bearer {token}",
        )
        return status, json.loads(encoded) if encoded else None

    def read(self, **kwargs):
        params = {"name": TOOL, "arguments": {**SCOPE, **kwargs}}
        status, data = self.rpc("tools/call", params)
        self.assertEqual(status, 200)
        return data["result"]["structuredContent"]

    @staticmethod
    def ids(observation):
        return [row["id"] for row in observation["data"]["rows"]]

    def test_receive_deduplicate_and_reconnect_without_using_message_timestamp_as_cursor(self):
        with self.connect(self.relay()):
            self.assertEqual(self.push(payload(message("baseline", "Anterior"))), 200)
            baseline = self.read()
            self.assertEqual(baseline["tracking"]["coverage"], "delta")
            self.assertEqual(self.ids(baseline), [])
            before = baseline["tracking"]["cursor"]
            self.assertEqual(self.push(payload(message("new", "Nuevo"))), 200)
            self.assertEqual(self.push(payload(message("new", "Una repetición tampoco corrige el original"))), 200)
            first = self.read(cursor=before)
            self.assertEqual(first["data"]["rows"][0]["body"], "Nuevo")
            self.assertEqual(self.ids(first), ["wamid.new"])
        with self.connect(self.relay()):
            self.assertEqual(self.read(cursor=before), first)
            self.assertEqual(self.push(payload(message("late", "Llegó después", timestamp="1749400000"))), 200)
            after = self.read(cursor=first["tracking"]["cursor"])
            self.assertEqual(self.ids(after), ["wamid.late"])
            heartbeat = self.read(cursor=after["tracking"]["cursor"])
            self.assertEqual(heartbeat["tracking"]["cursor"], after["tracking"]["cursor"])
            self.assertEqual(self.ids(heartbeat), [])
        with self.connect(self.relay(self.db.with_name("replacement.sqlite3"))):
            after_replacement = self.read(cursor=before)
            self.assertEqual(after_replacement["tracking"]["coverage"], "incomplete")
            self.assertNotIn("cursor", after_replacement["tracking"])

    def test_validates_source_signature_scope_credentials_and_declares_coverage(self):
        with self.connect(self.relay()):
            challenge = "/webhook?hub.mode=subscribe&hub.challenge=42&hub.verify_token="
            self.assertEqual(self.request(challenge + "fixture-verify"), (200, b"42"))
            self.assertEqual(self.request(challenge + "another")[0], 403)
            self.assertEqual(self.rpc("tools/list", token="another")[0], 401)
            self.assertEqual(self.request("/mcp", {}, Origin="https://unrelated.example")[0], 403)
            self.assertEqual(self.push(payload(message("forged", "No debe guardarse")), key="other-key"), 403)
            self.assertEqual(self.push(payload(message("wrong-sender", "No debe guardarse", sender="other"))), 200)
            self.assertEqual(self.push(payload(message("wrong-number", "No debe guardarse"), phone="900")), 200)
            self.assertEqual(self.push(payload(message("wrong-account", "No debe guardarse"), account="900")), 200)
            self.assertEqual(self.ids(self.read(include_existing=True)), [])
            _, catalog = self.rpc("tools/list")
            tool, = catalog["result"]["tools"]
            self.assertEqual(tool["annotations"], {"readOnlyHint": True})
            self.assertEqual(tool["outputSchema"]["properties"]["tracking"]["properties"]["coverage"]["enum"],
                             ["delta", "incomplete"])
            _, result = self.rpc("tools/call", {"name": TOOL, "arguments": {**SCOPE, "sender": "phone:999"}})
            self.assertEqual(result["error"]["code"], -32602)
        with self.assertRaisesRegex(ValueError, "otra bandeja"):
            Relay(self.db, **{**SCOPE, "sender": "phone:999"}, app_secret=KEY, verify_token="verify", mcp_token="reader")

    def test_pages_history_on_opt_in_and_acknowledges_only_committed_webhooks(self):
        relay = self.relay()
        with self.connect(relay):
            invalid = message("invalid", "Inválido")
            invalid["timestamp"] = "not-a-timestamp"
            self.assertEqual(self.push(payload(message("rollback", "Revertir"), invalid)), 400)
            self.assertEqual(self.ids(self.read(include_existing=True)), [])
            with sqlite3.connect(self.db) as db:
                db.execute("CREATE TRIGGER reject_fixture BEFORE INSERT ON inbox_messages BEGIN SELECT RAISE(ABORT,'fixture'); END")
            self.assertEqual(self.push(payload(message("retry", "Reprocesar"))), 503)
            with sqlite3.connect(self.db) as db:
                db.execute("DROP TRIGGER reject_fixture")
            self.assertEqual(self.push(payload(*(message(str(i), "Ficticio") for i in range(PAGE_SIZE + 1)))), 200)
            first = self.read(include_existing=True)
            self.assertEqual(len(self.ids(first)), PAGE_SIZE)
            self.assertFalse(first["truncated"])
            second = self.read(cursor=first["tracking"]["cursor"])
            self.assertEqual(self.ids(second), [f"wamid.{PAGE_SIZE}"])
            self.assertEqual(self.ids(self.read()), [])

    def test_rejects_an_existing_database_from_another_module(self):
        path = self.db.parent / "other.sqlite3"
        with sqlite3.connect(path) as db:
            db.execute("CREATE TABLE existing (id INTEGER)")
        path.chmod(0o600)
        with self.assertRaisesRegex(ValueError, "archivo dedicado"):
            self.relay(path)
        with sqlite3.connect(path) as db:
            self.assertEqual(db.execute("SELECT name FROM sqlite_schema").fetchall(), [("existing",)])

    @unittest.skipUnless(os.environ.get("GENNIE_PROBE_WHATSAPP_MCP") == "1", "Requiere Codex instalado")
    def test_installed_gennie_reads_and_reconnects_through_mcp(self):
        with self.connect(self.relay()):
            self.assertEqual(self.push(payload(*(message(str(i), "Ficticio") for i in range(PAGE_SIZE + 1)))), 200)
            self.assertEqual(self.push(payload(message("0", "Entrega repetida"))), 200)
            subprocess.run(
                ["cargo", "test", "-p", "gennie-backend", "--locked",
                 "installed_whatsapp_business_mcp_resumes_without_consuming_the_cursor",
                 "--", "--ignored", "--nocapture"],
                cwd=Path(__file__).resolve().parents[2], check=True, timeout=120,
                env=dict(os.environ, GENNIE_PROBE_WHATSAPP_ENDPOINT=self.base + "/mcp",
                         GENNIE_PROBE_WHATSAPP_READER="fixture-reader"),
            )


if __name__ == "__main__":
    unittest.main()
