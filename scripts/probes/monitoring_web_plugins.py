"""Prueba dos plugins web de Gennie con notas y correos ficticios en loopback.

GENNIE_PROBE_WEB_JEV_ENV admite la ruta absoluta del archivo de configuración
para probar una sola decisión de Jev y un aviso en un chat temporal.
"""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import signal
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread


def run(marker):
    class Pages(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == "/notes":
                rows = [("note-1", "")]
            elif self.path == "/mail":
                rows = [("mail-1", "Correo ficticio de referencia.")]
                if marker.exists():
                    rows.append(("mail-2", "Solicitud ficticia: confirmar hoy la incidencia abierta."))
            else:
                self.send_error(404)
                return
            articles = "".join(
                f'<article><span class="identity">{key}</span><span class="content">{body}</span></article>'
                for key, body in rows
            )
            page = f'<!doctype html><meta charset="utf-8"><main data-ready>{articles}</main>'.encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(page)))
            self.end_headers()
            self.wfile.write(page)

        def log_message(self, *_args):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), Pages) as server:
        worker = Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05})
        worker.start()
        try:
            env = dict(os.environ, GENNIE_PROBE_WEB_ORIGIN=f"http://127.0.0.1:{server.server_port}",
                       GENNIE_PROBE_WEB_NOVELTY_FILE=str(marker))
            process = subprocess.Popen(
                ["cargo", "test", "-p", "gennie-backend", "--locked", "web_plugins_follow_notes_and_new_mail",
                 "--", "--ignored", "--nocapture"],
                cwd=Path(__file__).resolve().parents[2], env=env, start_new_session=True,
            )
            try:
                return process.wait(timeout=260)
            finally:
                if process.poll() is None:
                    os.killpg(process.pid, signal.SIGTERM)
                    process.wait(timeout=8)
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    with TemporaryDirectory(prefix="gennie-web-notes-mail-") as root:
        raise SystemExit(run(Path(root) / "new_mail"))
