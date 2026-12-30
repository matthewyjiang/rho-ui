"""Run against Phone CI's disposable emulator after the empty-home smoke test."""

import base64
import hashlib
import http.server
import json
import os
from pathlib import Path
import re
import secrets
import ssl
import subprocess
import sys
import threading
import uuid
import xml.etree.ElementTree as ET


CONNECT_TIMEOUT = 15  # rho-ui-core connection::CONNECT_TIMEOUT, in seconds.


def adb(*args, stdin=None):
    return subprocess.run(
        ["adb", "-e", *map(str, args)], input=stdin, capture_output=True, check=True
    ).stdout


def find(label):
    failure = None
    for _ in range(10):  # Same UIAutomator budget as the empty-home smoke test.
        dump = adb("shell", "-tt", "uiautomator", "dump", "/dev/tty")
        xml, end, _ = dump.partition(b"</hierarchy>")
        if end:
            for node in ET.fromstring(xml + end).iter("node"):
                if any(label.casefold() == node.get(key, "").casefold() for key in ("text", "content-desc")):
                    return map(int, re.findall(r"\d+", node.get("bounds")))
                # Only classify known outcomes; the hierarchy can contain pairing data.
                failure = {
                    "Not a pairing code.": "invalid input",
                    "This code is damaged. Copy all of it.": "incomplete input",
                    "Can't access saved machines. Try again.": "storage preflight",
                    "Couldn't save the machine.": "storage commit",
                    "Couldn't reach the machine.": "connection failed",
                    "Pairing code": "editor still open",
                }.get(node.get("text"), failure)
    raise SystemExit(f"Missing control: {label} ({failure or 'unexpected screen'})")


def tap(label):
    left, top, right, bottom = find(label)
    adb("shell", "input", "tap", (left + right) // 2, (top + bottom) // 2)


def check_backup():
    apk, = Path("dist").glob("*.apk")

    def xml(*args):
        output = subprocess.run(["apkanalyzer", *args, apk], capture_output=True, check=True)
        return ET.fromstring(output.stdout)

    app = xml("manifest", "print").find("application")
    android = "{http://schemas.android.com/apk/res/android}"
    if app.get(android + "allowBackup") != "false":
        raise SystemExit("Backups enabled in APK")
    # apkanalyzer prints compiled references as @ref/0x…; resolve against this APK.
    tools = Path(os.environ["ANDROID_HOME"]) / "build-tools"
    aapt = max(tools.glob("*/aapt2"))
    resources = subprocess.run([aapt, "dump", "resources", apk], capture_output=True, text=True, check=True)
    resource = re.search(r"resource (0x[0-9a-f]+) xml/nsh_data_extraction_rules\b", resources.stdout)
    if not resource or app.get(android + "dataExtractionRules") != "@ref/" + resource[1]:
        raise SystemExit("APK does not reference the migration exclusions")
    rules = xml("resources", "xml", "--file", "res/xml/nsh_data_extraction_rules.xml")
    for mode in ("cloud-backup", "device-transfer"):
        if rules.find(f"{mode}/exclude[@domain='root'][@path='.']") is None:
            raise SystemExit("APK does not exclude private files from migration")


def untrusted_server():
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    with os.fdopen(os.memfd_create("fixture"), "wb") as pem:
        subprocess.run([
            "openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
            "-nodes", "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1",
            "-keyout", "-", "-out", "-",
        ], stdout=pem, stderr=subprocess.DEVNULL, check=True)
        context.load_cert_chain(f"/proc/self/fd/{pem.fileno()}")
    return context


class Bridge(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        client = uuid.UUID(request["client_id"])
        if not (
            self.path == "/pair"
            and request["code"] == self.server.code
            and request["device_name"] == "Android phone"
            and self.server.client in (None, client)
        ):
            self.send_error(403)
            return
        self.server.client = client
        self.server.code = None
        self.server.upgrade = True
        self.server.token = "rho_daemon_" + secrets.token_hex(32)
        body = json.dumps({"token": self.server.token, "name": "Phone"}).encode()
        self.close_connection = True
        self.send_response(200)
        self.send_header("Connection", "close")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path != "/ws" or self.headers.get("Authorization") != "Bearer " + self.server.token:
            self.server.failed = True
            self.send_error(403)
            return
        if not self.server.upgrade:
            # Refusal on relaunch exposes the normal Pair again action.
            self.server.presented.set()
            self.send_error(401)
            return
        key = self.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", base64.b64encode(hashlib.sha1(key.encode()).digest()).decode())
        self.end_headers()
        self.close_connection = True
        if self.rfile.read(1) in (b"\x81", b"\x82"):
            self.server.upgrade = False
            self.server.connected.set()


class Fixture(http.server.HTTPServer):
    client = None

    def handle_error(self, request, client_address):
        self.failed = True  # Never dump a request or its traceback.

    def get_request(self):
        sock, addr = super().get_request()
        sock.settimeout(CONNECT_TIMEOUT)
        if self.tls is not None:
            try:
                self.tls.wrap_socket(sock, server_side=True).close()
            except ssl.SSLError as error:
                self.refused = error.reason in ("TLSV1_ALERT_UNKNOWN_CA", "SSLV3_ALERT_BAD_CERTIFICATE", "SSLV3_ALERT_CERTIFICATE_UNKNOWN")
                raise
            self.failed = True
            raise OSError
        return sock, addr

    def pair(self, port, scheme="ws"):
        self.code = "rho_code_" + secrets.token_hex(16)
        body = {"url": f"{scheme}://127.0.0.1:{port}/ws", "code": self.code, "name": "Desk"}
        encoded = base64.urlsafe_b64encode(json.dumps(body).encode()).rstrip(b"=")
        tap("Enter code")
        tap("Pairing code")
        # Deliver one completed key sequence at a time, not a burst of shifted keys.
        text = b"rho_pair_2_" + encoded
        adb("shell", "-T", stdin=b"".join(b"input text %c\n" % char for char in text))
        adb("shell", "input", "keyevent", "KEYCODE_ENTER")
        if scheme == "wss":
            find("Connection refused.")
            if not self.refused:
                raise SystemExit("Expected a certificate refusal")
            self.tls = None
            return
        find("Settings")
        if self.code is not None or not self.connected.wait(CONNECT_TIMEOUT):
            raise SystemExit("Missing authenticated WebSocket handshake")
        self.connected.clear()

    def verify(self):
        tap("Settings")
        find("Desk, Pair again")
        if self.failed or not self.presented.is_set():
            raise SystemExit("Expected saved pairing was not presented")
        self.presented.clear()


def run(server, port, package):
    def restart():
        adb("shell", "am", "start", "-S", "-W", "-n", package + "/com.longbridge.nsh.AppActivity")

    adb("shell", "settings", "put", "system", "font_scale", 1)
    restart()
    tap("Pair a machine")
    server.pair(port, "wss")
    for action in ("Pair again", "Remove machine…"):
        server.pair(port)
        adb("shell", "am", "force-stop", package)
        server.presented.clear()
        restart()
        server.verify()
        tap("Desk, Pair again")
        tap(action)
    tap("Remove")
    find("Machines · 0")
    tap("Theme")
    tap("Dark")
    tap("rho Black")
    restart()
    find("Pair a machine")
    tap("Settings")
    find("rho Black")


def main():
    if os.environ.get("GITHUB_ACTIONS") != "true" or adb("shell", "getprop", "ro.kernel.qemu").strip() != b"1":
        raise SystemExit("Requires Phone CI's disposable emulator")
    check_backup()
    with Fixture(("127.0.0.1", 0), Bridge) as server:
        server.tls = untrusted_server()
        server.failed = server.refused = False
        server.connected = threading.Event()
        server.presented = threading.Event()
        port = int(adb("reverse", "tcp:0", f"tcp:{server.server_port}"))
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            run(server, port, sys.argv[1])
        finally:
            server.shutdown()
            thread.join()
            adb("reverse", "--remove", f"tcp:{port}")


if __name__ == "__main__":
    try:
        main()
    except Exception:
        raise SystemExit("Android pairing fixture failed") from None
