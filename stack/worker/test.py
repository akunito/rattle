#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Runs `worker` in a local Worker runtime, `workerd`, and compares its answers with those of a socket. Then runs a
Worker with a D1 database and Durable Objects in Miniflare, the simulator around `workerd`, which needs `node`.

    WORKERD=/path/to/workerd MINIFLARE=/path/to/node_modules/miniflare python3 test.py

Everything stays on this machine: the Worker's own requests can only reach the server that this test starts.
What has no program to run it is not tested, and the exit code is then 2.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import http.client
import http.server
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

from build import HERE, build, compile_app

LIMIT = 1024 * 1024  # server::MAX_BODY

CONFIG = """using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "app", worker = (
      modules = [
        (name = "index.js", esModule = embed "index.js"),
        (name = "worker.js", esModule = embed "worker.js"),
        (name = "app.wasm", wasm = embed "app.wasm"),
      ],
      compatibilityDate = "2026-12-01",
      globalOutbound = "site",
    )),
    (name = "site", external = (address = "127.0.0.1:%d", http = ())),
  ],
  sockets = [(name = "http", address = "127.0.0.1:%d", http = (), service = "app")],
);
"""


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


@contextmanager
def running(command, **options):
    process = subprocess.Popen(command, **options)
    try:
        yield process
    finally:
        process.kill()
        process.wait()


@contextmanager
def worker(workerd, app, folder, site):
    """The port of `app` in the runtime. `site` is the port of what is behind it."""
    build(HERE / "examples" / app, folder)
    port = free_port()
    (folder / "config.capnp").write_text(CONFIG % (site, port))
    with running([workerd, "serve", "config.capnp"], cwd=folder, stderr=subprocess.DEVNULL) as process:
        for _ in range(100):
            assert process.poll() is None, "workerd ended"
            try:
                socket.create_connection(("127.0.0.1", port)).close()
                break
            except ConnectionRefusedError:
                time.sleep(0.1)
        yield port


def ask(port, method, target, headers={}, body=None):
    """(status, headers, body, whether the body was cut). Leaves out what belongs to the one connection."""
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    try:
        connection.putrequest(method, target)
        for name, value in {**headers, **({} if body is None else {"Content-Length": str(len(body))})}.items():
            connection.putheader(name, value)
        connection.endheaders()
        try:
            connection.send(body or b"")
        except (BrokenPipeError, ConnectionResetError):
            pass  # a body that is too large is refused before it is read
        response = connection.getresponse()
        try:
            text, cut = response.read(), False
        except http.client.IncompleteRead as error:
            text, cut = error.partial, True
        said = sorted((name.lower(), value) for name, value in response.getheaders() if name.lower() not in ("connection", "transfer-encoding"))
        return response.status, said, text, cut
    finally:
        connection.close()


REQUESTS = [
    *[(method, target, {}, None) for method in ("GET", "HEAD") for target in (
        "/", "/notes/a%20b?x=1&y=%C3%BC", "/notes/", "/notes/%ff", "/nothing", "/cookies", "/empty", "/reset", "/same", "/moved",
        "/stream", "/sized", "/fails-at-once", "/fails", "/panics", "/")],
    ("GET", "/cut", {}, None),
    ("GET", "/short", {}, None),
    ("GET", "/long", {}, None),
    ("GET", "/says", {"X-Say": "grün".encode()}, None),
    ("GET", "/says", {"X-Say": "x" * 17 * 1024}, None),
    ("POST", "/echo", {}, bytes(range(256))),
    ("POST", "/echo", {}, b""),
    ("POST", "/echo", {}, b"x" * LIMIT),
    ("POST", "/echo", {}, b"x" * (LIMIT + 1)),
    ("DELETE", "/echo", {}, None),
]


def test_the_answers_are_those_of_a_socket(workerd, work):
    compile_app(HERE / "examples/socket.rs", work / "socket", native=True)
    with running([work / "socket"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True) as process:
        there = int(process.stdout.readline().rsplit(":", 1)[1])
        with worker(workerd, "site.rs", work / "site", free_port()) as here:
            different = 0
            for method, target, headers, body in REQUESTS:
                want, got = ask(there, method, target, headers, body), ask(here, method, target, headers, body)
                if want[3] and got[3] and want[2].startswith(got[2]):
                    # The runtime may drop the last piece before a cut. The client sees in both that the body is not whole.
                    want, got = want[:2], got[:2]
                if want != got:
                    different += 1
                    print(f"{method} {target}\n  socket: {str(want)[:300]}\n  worker: {str(got)[:300]}")
            assert not different, f"{different} answers are different"
            assert ask(here, "GET", "/switch")[0] == 501, "only a socket can be handed over"
            print(f"ok: {len(REQUESTS)} answers of the Worker are those of a socket")


class Site(http.server.BaseHTTPRequestHandler):
    """What is behind the Worker. It says what reached it."""
    protocol_version = "HTTP/1.1"
    seen = []

    def answer(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        Site.seen.append((self.command, self.path, len(body)))
        text = f"the site: {self.command} {self.path} {len(body)}".encode()
        self.send_response(200)
        self.send_header("Set-Cookie", "site=1")
        self.send_header("X-Frame-Options", "SAMEORIGIN")
        self.send_header("Content-Length", str(len(text)))
        self.end_headers()
        self.wfile.write(text)

    do_GET = do_POST = answer

    def log_message(self, *_):
        pass


def test_a_worker_in_front_of_a_site(workerd, work):
    site = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
    threading.Thread(target=site.serve_forever, daemon=True).start()
    with worker(workerd, "front.rs", work / "front", site.server_port) as port:
        def seen(*request):
            Site.seen.clear()
            status, headers, body, cut = ask(port, *request)
            assert not cut
            return status, [value for name, value in headers if name in ("set-cookie", "x-frame-options")], body, list(Site.seen)

        assert seen("GET", "/hello") == (200, [], b"from the Worker", [])
        assert seen("GET", "/members/a") == (401, [], b"sign in first", [])
        assert seen("GET", "/members/a?p=2", {"Cookie": "id=1"}) == (
            200, ["seen=1", "site=1", "DENY"], b"the site: GET /members/a?p=2 0", [("GET", "/members/a?p=2", 0)])
        assert seen("GET", "/style.css?v=1") == (
            200, ["site=1", "SAMEORIGIN"], b"the site: GET /style.css?v=1 0", [("GET", "/style.css?v=1", 0)])
        # Another spelling of a guarded path never gets there, though the runtime has read the URL first. Another case does.
        for spelling in ("//members/a", "/members//a", "/%6dembers/a", "/members%2Fa", "/x/..%2Fmembers/a", "/members/%ff"):
            assert seen("GET", spelling)[::3] == (404, []), spelling
        assert seen("GET", "/members/a/") == (401, [], b"sign in first", [])
        assert seen("GET", "/x/%2e%2e/members/a") == (401, [], b"sign in first", [])
        assert seen("GET", "/Members/a")[3] == [("GET", "/Members/a", 0)]
        # The app has read this body, and the site gets it whole. One that it refuses never gets there.
        assert seen("POST", "/members/a", {}, b"four")[2:] == (b"the site: POST /members/a 4", [("POST", "/members/a", 4)])
        assert seen("POST", "/members/a", {}, b"spam")[::3] == (403, [])
        # A body on its way to the site has no limit of the app.
        assert seen("POST", "/upload", {}, b"x" * 3 * LIMIT)[2] == b"the site: POST /upload %d" % (3 * LIMIT)
    site.shutdown()
    print("ok: a Worker in front of a site answers its own paths and lets the others go on")


@contextmanager
def simulator(miniflare, folder, state):
    """The port of the Worker in `folder`, whose databases are kept in `state`."""
    process = subprocess.Popen(["node", HERE / "local.mjs", miniflare, folder, state], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    try:
        yield int(process.stdout.readline())
    finally:
        # It stops its runtime itself. Killed, it would leave that behind.
        process.stdin.close()
        process.wait(timeout=30)


def say(port, method, target, body=None):
    status, _, text, cut = ask(port, method, target, {}, body)
    assert not cut
    return status, text.decode()


# Whole numbers past 2^53 come back rounded, so not as whole ones. A whole number arrives in SQL as `real`.
VALUES = ('[("a", Null), ("b", Integer(-9007199254740991)), ("c", Real(0.5)), ("d", Text("grün\'; DROP TABLE notes; --")), '
          '("e", Blob([0, 255])), ("f", Real(9007199254740992.0)), ("g", Text("real"))]')


def test_a_d1_database_keeps_what_the_app_writes(miniflare, work):
    folder, state = work / "state", work / "d1"
    build(HERE / "examples/state.rs", folder, ["Counter"])
    with simulator(miniflare, folder, state) as port:
        assert say(port, "POST", "/notes", b"milk") == (201, "Some(1)")
        evil = "eggs'); DROP TABLE notes; --"
        assert say(port, "POST", "/notes", evil.encode()) == (201, "Some(2)")
        assert say(port, "GET", "/last") == (200, evil)
        assert ("x-added", "after") in ask(port, "GET", "/last")[1]
        # The second of two statements fails, so the first did not happen either.
        status, why = say(port, "POST", "/pairs", b"twice")
        assert status == 500 and "UNIQUE" in why, why
        assert say(port, "GET", "/last") == (200, evil)
        assert say(port, "GET", "/values") == (200, VALUES)
        assert say(port, "GET", "/no-binding") == (500, "no D1 database is bound as NOTHING")
    with simulator(miniflare, folder, state) as port:
        assert say(port, "GET", "/last") == (200, evil), "the notes are there after a new start"
    print("ok: a D1 database keeps what the app writes")


def test_a_durable_object_keeps_its_own_state(miniflare, work):
    folder, state = work / "state", work / "objects"
    build(HERE / "examples/state.rs", folder, ["Counter"])
    with simulator(miniflare, folder, state) as port:
        # Each request reads the number and writes the next. None sees a number that another is about to change.
        with ThreadPoolExecutor(20) as many:
            counted = list(many.map(lambda _: say(port, "POST", "/counters/a"), range(100)))
        assert sorted(int(n) for _, n in counted) == list(range(1, 101)), counted
        assert say(port, "GET", "/counters/a") == (200, "Some(100)")
        assert say(port, "GET", "/counters/b") == (200, "Some(0)"), "another name is another object"
        assert ("x-added", "by the Worker") in ask(port, "POST", "/counters/b")[1]
        status, why = say(port, "POST", "/counters/a", b"fail")
        assert status == 500 and "no such table" in why, why
        assert say(port, "GET", "/counters/a") == (200, "Some(100)"), "a write beside one that failed did not happen"
        assert say(port, "GET", "/counters/values") == (200, VALUES)
        assert say(port, "GET", "/no-object") == (500, "internal server error")
        assert say(port, "GET", "/no-storage") == (500, "only a Durable Object has storage")
    with simulator(miniflare, folder, state) as port:
        assert say(port, "GET", "/counters/a") == (200, "Some(100)"), "the number is there after a new start"
    print("ok: a Durable Object keeps its own state")


def main():
    code = 0
    workerd = os.environ.get("WORKERD") or shutil.which("workerd")
    miniflare = os.environ.get("MINIFLARE")
    with tempfile.TemporaryDirectory() as work:
        for program, name, tests in (
            (workerd, "WORKERD=/path/to/workerd", (test_the_answers_are_those_of_a_socket, test_a_worker_in_front_of_a_site)),
            (miniflare, "MINIFLARE=/path/to/node_modules/miniflare", (test_a_d1_database_keeps_what_the_app_writes, test_a_durable_object_keeps_its_own_state)),
        ):
            if not program:
                print(f"NOT RUN: {', '.join(test.__name__ for test in tests)}. Name the program with {name}")
                code = 2
                continue
            for test in tests:
                test(program, Path(work))
    return code


if __name__ == "__main__":
    sys.exit(main())
