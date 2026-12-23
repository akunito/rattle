#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Runs the Worker for Cloudflare Containers in a local Worker runtime, `workerd`.

    stack/test.sh deploy
    WORKERD=/path/to/workerd DEPLOY=$STACK_OUT/deploy python3 worker_test.py

`workerd` alone starts no container. So a stand-in takes its place: it writes down what the Worker asks of a
container, and its port is a server of this test. Everything stays on this machine.
Without `WORKERD` and `DEPLOY` nothing is tested, and the exit code is 2.
"""
import base64
import hashlib
import http.client
import http.server
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import threading
import time

CONFIG = """using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "front", worker = (
      modules = [
        (name = "test.js", esModule = embed "test.js"),
        (name = "index.js", esModule = embed "index.js"),
      ],
      compatibilityDate = "%s",
      durableObjectNamespaces = [(className = "App", uniqueKey = "app")],
      durableObjectStorage = (inMemory = void),
      bindings = [
        (name = "APP", durableObjectNamespace = "App"),
        (name = "SITE", service = "site"),
        (name = "DATABASE", text = "postgres://db"),
        (name = "PORT", text = "1"),
      ],
      globalOutbound = "site",
    )),
    (name = "site", external = (address = "127.0.0.1:%d", http = ())),
  ],
  sockets = [
    (name = "http", address = "127.0.0.1:%d", service = "front", http = (forwardedProtoHeader = "X-Outer-Proto")),
  ],
);
"""

# The container of the test: what is asked of it goes to the server of the test as a request to the host "control".
STAND_IN = """
import front, { App as Real } from "./index.js";
class Container {
  constructor(env) { this.env = env; this.running = false; this.images = { app: "the image" }; }
  tell(what, value) { return this.env.SITE.fetch("http://control/" + what, { method: "POST", body: JSON.stringify(value ?? null) }); }
  start(options) { if (this.running) throw new Error("runs already"); this.running = true; this.told = this.tell("start", options); }
  async setInactivityTimeout(ms) { await this.told; await this.tell("idle", ms); }
  async destroy() { this.running = false; await this.tell("destroy"); }
  getTcpPort(port) {
    return { fetch: async (what, init) => {
      // As the real one: TLS to a container is refused.
      if (new URL(what.url ?? what).protocol !== "http:") throw new Error("no TLS to a container");
      const answer = await this.env.SITE.fetch(what, init);
      if (answer.headers.has("X-Ends")) this.running = false;
      if (answer.headers.has("X-Breaks")) throw new Error("the connection was lost");
      if (answer.webSocket) return answer;
      const seen = new Response(answer.body, answer);
      seen.headers.set("X-Port", port);
      return seen;
    } };
  }
}
export class App extends Real {
  constructor(state, env) { super({ container: new Container(env) }, env); }
}
export default front;
"""


class Site:
    """The app in the container, and what the Worker asked of the container."""

    def __init__(self):
        self.calls, self.seen, self.lock = [], [], threading.Lock()
        self.health = lambda: (200, {})
        self.answer = lambda: (200, {})

    def handler(site):
        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self):
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                host = self.headers["Host"]
                if self.headers["Upgrade"] == "websocket":
                    return self.greet()
                with site.lock:
                    if host == "control":
                        site.calls.append((self.path[1:], json.loads(body)))
                        status, headers = 200, {}
                    elif self.path == "/health":
                        site.calls.append(("health", host))
                        status, headers = site.health()
                    else:
                        site.seen.append((self.command, self.path, dict(self.headers), body))
                        status, headers = site.answer()
                self.send_response(status)
                for name, value in headers.items():
                    self.send_header(name, value)
                self.send_header("Content-Length", "2")
                self.end_headers()
                self.wfile.write(b"ok")

            do_POST = do_GET

            def greet(self):
                """Takes a WebSocket and sends one message, "hi"."""
                key = self.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
                self.send_response(101)
                self.send_header("Upgrade", "websocket")
                self.send_header("Connection", "Upgrade")
                self.send_header("Sec-WebSocket-Accept", base64.b64encode(hashlib.sha1(key.encode()).digest()).decode())
                self.end_headers()
                self.wfile.write(b"\x81\x02hi")
                self.close_connection = True

            def log_message(self, *_):
                pass

        return Handler

    def asked(self, what):
        with self.lock:
            return [value for name, value in self.calls if name == what]


def ask(port, target="/", proto="https", method="GET", body=None, headers={}):
    client = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    try:
        client.request(method, target, body, {"Host": "notes.example", "X-Outer-Proto": proto, **headers})
        answer = client.getresponse()
        return answer.status, answer.headers, answer.read()
    finally:
        client.close()


def with_worker(check, workerd, deploy, instances=1):
    """Runs `check(site, port)` against a new runtime with a new container."""
    image = "registry.cloudflare.com/you/notes@sha256:" + "a" * 64
    write = lambda host: subprocess.run([deploy, host, "notes", image], check=True, capture_output=True, text=True).stdout
    script = write("cloudflare-containers-worker")
    # One container, so that every request meets the same; and a start that is given up soon.
    for old, new in [("INSTANCES = 3;", f"INSTANCES = {instances};"), ("START_MS = 30 * 1000;", "START_MS = 1000;")]:
        assert script.count(old) == 1, old
        script = script.replace(old, new)
    date = json.loads(write("cloudflare-containers"))["compatibility_date"]
    site = Site()
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), site.handler())
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        (folder / "index.js").write_text(script)
        (folder / "test.js").write_text(STAND_IN)
        (folder / "config.capnp").write_text(CONFIG % (date, server.server_port, port))
        process = subprocess.Popen([workerd, "serve", "config.capnp"], cwd=folder, stdout=subprocess.DEVNULL)
        try:
            for _ in range(100):
                assert process.poll() is None, "workerd ended"
                try:
                    socket.create_connection(("127.0.0.1", port)).close()
                    break
                except ConnectionRefusedError:
                    time.sleep(0.1)
            check(site, port)
        finally:
            process.kill()
            process.wait()
            server.shutdown()
            server.server_close()


def a_request_starts_the_container_and_reaches_the_app(site, port):
    sent = {"Cookie": "a=b", "X-Forwarded-Proto": "gopher", "X-Forwarded-For": "6.6.6.6", "CF-Connecting-IP": "203.0.113.7"}
    status, headers, body = ask(port, "/notes?a=1&b=%20", method="POST", body=b"text", headers=sent)
    assert (status, body, headers["X-Port"]) == (200, b"ok", "8080"), (status, body)
    variables = {"DATABASE": "postgres://db", "PORT": "8080"}
    started = {"image": "the image", "instance": "lite", "env": variables, "enableInternet": True}
    assert site.asked("start") == [started], site.asked("start")
    assert site.asked("idle") == [600000]
    [(method, path, seen, got)] = site.seen
    assert (method, path, got) == ("POST", "/notes?a=1&b=%20", b"text")
    assert seen["Host"] == "notes.example" and seen["Cookie"] == "a=b", seen
    assert seen["X-Forwarded-Proto"] == "https" and seen["X-Forwarded-For"] == "203.0.113.7", seen
    # The container runs and was healthy, so the next request asks for neither.
    assert ask(port, headers={"X-Forwarded-For": "6.6.6.6"})[0] == 200
    assert "X-Forwarded-For" not in site.seen[1][2]
    assert len(site.asked("start")) == len(site.asked("health")) == 1


def plain_http_is_sent_to_https(site, port):
    status, headers, _ = ask(port, "/a?b=c", proto="http")
    assert (status, headers["Location"]) == (308, "https://notes.example/a?b=c")
    assert site.calls == site.seen == []
    assert ask(port, proto="http", headers={"Host": "localhost"})[0] == 200
    assert site.seen[0][2]["X-Forwarded-Proto"] == "http"


def requests_at_once_share_one_start(site, port):
    tries = iter([503, 302, 200])
    site.health = lambda: (next(tries), {"Location": "/elsewhere"})
    answers = []
    threads = [threading.Thread(target=lambda: answers.append(ask(port)[0])) for _ in range(8)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert answers == [200] * 8, answers
    assert len(site.asked("start")) == 1 and len(site.asked("health")) == 3, site.calls


def an_app_that_does_not_get_healthy_is_stopped(site, port):
    site.health = lambda: (500, {})
    status, headers, _ = ask(port)
    assert (status, headers["Retry-After"]) == (503, "5")
    assert len(site.asked("destroy")) == 1 and site.seen == []
    site.health = lambda: (200, {})
    assert ask(port)[0] == 200
    assert len(site.asked("start")) == 2


def an_app_that_ends_at_the_start_is_not_waited_for(site, port):
    site.health = lambda: (500, {"X-Ends": "1"})
    assert ask(port)[0] == 503
    assert len(site.asked("health")) == 1 and site.asked("destroy") == []


def a_container_that_ended_is_started_again(site, port):
    site.answer = lambda: (200, {"X-Ends": "1"})
    assert ask(port)[0] == 200
    site.answer = lambda: (200, {})
    assert ask(port)[0] == 200
    assert len(site.asked("start")) == 2


def a_lost_connection_is_told_and_the_request_not_sent_again(site, port):
    site.answer = lambda: (200, {"X-Breaks": "1"})
    assert ask(port, method="POST", body=b"pay")[0] == 502
    assert len(site.seen) == 1
    site.answer = lambda: (200, {})
    assert ask(port)[0] == 200
    # It still ran, so it was asked for its health and not started again.
    assert len(site.asked("start")) == 1 and len(site.asked("health")) == 2


def an_answer_that_sends_elsewhere_goes_to_the_client(site, port):
    site.answer = lambda: (302, {"Location": "/login", "Set-Cookie": "s=1"})
    status, headers, _ = ask(port)
    assert (status, headers["Location"], headers["Set-Cookie"]) == (302, "/login", "s=1")
    assert len(site.seen) == 1


def a_websocket_reaches_the_app(site, port):
    with socket.create_connection(("127.0.0.1", port), timeout=30) as client:
        client.sendall(
            b"GET /socket HTTP/1.1\r\nHost: notes.example\r\nX-Outer-Proto: https\r\nConnection: Upgrade\r\n"
            b"Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\n\r\n"
        )
        got = b""
        while b"\x81\x02hi" not in got:
            more = client.recv(4096)
            assert more, got
            got += more
    assert got.startswith(b"HTTP/1.1 101 "), got


def the_requests_are_spread(site, port):
    for _ in range(60):
        assert ask(port)[0] == 200
    # 60 requests that all miss one of three: about one run in ten thousand million.
    assert len(site.asked("start")) == 3


CHECKS = [
    (a_request_starts_the_container_and_reaches_the_app, 1),
    (plain_http_is_sent_to_https, 1),
    (requests_at_once_share_one_start, 1),
    (an_app_that_does_not_get_healthy_is_stopped, 1),
    (an_app_that_ends_at_the_start_is_not_waited_for, 1),
    (a_container_that_ended_is_started_again, 1),
    (a_lost_connection_is_told_and_the_request_not_sent_again, 1),
    (an_answer_that_sends_elsewhere_goes_to_the_client, 1),
    (a_websocket_reaches_the_app, 1),
    (the_requests_are_spread, 3),
]


def main():
    workerd, deploy = os.environ.get("WORKERD"), os.environ.get("DEPLOY")
    if not workerd or not deploy:
        print("deploy: nothing tested; set WORKERD to a workerd program and DEPLOY to the deploy program")
        return 2
    failed = 0
    for check, instances in CHECKS:
        try:
            with_worker(check, os.path.abspath(workerd), os.path.abspath(deploy), instances)
            print("ok   " + check.__name__)
        except Exception as error:
            failed += 1
            print(f"FAIL {check.__name__}: {error!r}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
