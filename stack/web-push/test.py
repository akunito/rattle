# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Subscribe a page in Chrome, send it a message, and show it.

No real push service is called and no notification appears on the screen. The
page's PushManager is a stand-in whose address is a push service in this
process; it has real keys, and the page decrypts what arrives there with
Chrome's own cryptography. DevTools hands the text to the page's service
worker, whose way to show it is a stand-in too."""

import base64
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "ui-web"), str(HERE.parent)]

from build import build
from chrome import Chrome

ANSWER = "document.getElementById('answer')?.textContent"
# In the order of CRATES in stack/test.sh.
CRATES = ["no-panic", "foreign", "http", "compress", "http2", "ws", "crypto", "tls", "x509", "ui-pwa", "runtime",
          "server", "client", "session", "web-push"]
TEXT = "It's 5 °C 🌧"
# The public key in RFC 8292, which has both - and _.
OTHER_KEY = "BA1Hxzyi1RUM1b5wjxsn7nGxAszw2u61m164i3MrAIxHF6YK5h4SDYic-dRuU_RCPCfA5aq9ojSwk5Y2EmClBPs"
# A browser's push manager, with SERVICE as the push service.
STAND_IN = """(() => {
    const url = bytes => btoa(String.fromCharCode(...new Uint8Array(bytes)))
        .replace(/\\+/g, "-").replace(/\\//g, "_").replace(/=/g, "");
    window.asked = 0;
    const ask = Notification.requestPermission.bind(Notification);
    Notification.requestPermission = () => { asked++; return ask(); };
    window.held = null;
    window.made = 0;
    PushManager.prototype.getSubscription = async () => held;
    PushManager.prototype.subscribe = async options => {
        if (Notification.permission !== "granted") throw new DOMException("no", "NotAllowedError");
        if (!options.userVisibleOnly || options.applicationServerKey.length !== 65) throw new Error("wrong options");
        const pair = await crypto.subtle.generateKey({name: "ECDH", namedCurve: "P-256"}, false, ["deriveBits"]);
        const key = await crypto.subtle.exportKey("raw", pair.publicKey);
        const auth = crypto.getRandomValues(new Uint8Array(16));
        const endpoint = SERVICE + "/push/" + ++made;
        window.keys = {pair, key: new Uint8Array(key), auth, server: options.applicationServerKey};
        return held = {
            endpoint, options: {applicationServerKey: options.applicationServerKey.buffer},
            toJSON: () => ({endpoint, expirationTime: null, keys: {p256dh: url(key), auth: url(auth)}}),
            unsubscribe: async () => { held = null; return true; },
        };
    };
    return true;
})()"""
# RFC 8291 and RFC 8292 with WebCrypto: the text of the message and what the header says.
READ = """(async (body, header) => {
    const bytes = text => Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), c => c.charCodeAt(0));
    const utf8 = text => new TextEncoder().encode(text);
    const derive = async (salt, input, info, length) => new Uint8Array(await crypto.subtle.deriveBits(
        {name: "HKDF", hash: "SHA-256", salt, info},
        await crypto.subtle.importKey("raw", input, "HKDF", false, ["deriveBits"]), length * 8));
    body = bytes(body);
    const salt = body.slice(0, 16), sender = body.slice(21, 86), sealed = body.slice(86);
    const theirs = await crypto.subtle.importKey("raw", sender, {name: "ECDH", namedCurve: "P-256"}, false, []);
    const shared = await crypto.subtle.deriveBits({name: "ECDH", public: theirs}, keys.pair.privateKey, 256);
    const input = await derive(keys.auth, shared, new Uint8Array([...utf8("WebPush: info\\0"), ...keys.key, ...sender]), 32);
    const key = await crypto.subtle.importKey("raw", await derive(salt, input, utf8("Content-Encoding: aes128gcm\\0"), 16),
        "AES-GCM", false, ["decrypt"]);
    const iv = await derive(salt, input, utf8("Content-Encoding: nonce\\0"), 12);
    const text = new Uint8Array(await crypto.subtle.decrypt({name: "AES-GCM", iv}, key, sealed));
    if (text.at(-1) !== 2) throw new Error("not the last record");
    const [, token, k] = header.match(/^vapid t=([^,]+), k=(.+)$/), parts = token.split(".");
    const server = await crypto.subtle.importKey("raw", keys.server, {name: "ECDSA", namedCurve: "P-256"}, false, ["verify"]);
    const signed = await crypto.subtle.verify({name: "ECDSA", hash: "SHA-256"}, server, bytes(parts[2]), utf8(parts[0] + "." + parts[1]));
    return {text: new TextDecoder().decode(text.slice(0, -1)), signed, same: bytes(k).join() === keys.server.join(),
        claims: JSON.parse(new TextDecoder().decode(bytes(parts[1])))};
})"""
# In the worker: what it would show and open. Nothing reaches the screen.
QUIET = """(() => {
    self.shown = [];
    self.opened = [];
    self.registration.showNotification = async (title, options) => { shown.push([title, options]); };
    self.clients.openWindow = async url => { opened.push(url); };
    self.click = async data => {
        const event = new Event("notificationclick"), waits = [];
        event.notification = {data, close() { opened.push("closed"); }};
        event.waitUntil = wait => waits.push(wait);
        self.dispatchEvent(event);
        await Promise.all(waits);
        return opened.splice(0);
    };
    return true;
})()"""


def check(ok, what):
    if not ok:
        raise SystemExit("FAIL " + what)


class Service(BaseHTTPRequestHandler):
    """The push service: it keeps each request and gives the answer that is set."""

    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        self.server.got.append((self.path, dict(self.headers), body))
        self.send_response(self.server.answer)
        if self.server.answer == 429:
            self.send_header("Retry-After", "7")
        self.send_header("Content-Length", "0")
        self.end_headers()

    def log_message(self, *args):
        pass


@contextmanager
def serving(directory, service):
    """The address of the app's server, and its log."""
    log, site = directory / "log", directory / "site"
    site.mkdir()
    with open(log, "w", encoding="utf-8") as errors, subprocess.Popen(
            [directory / "server", directory / "page.wasm", site, service],
            stdout=subprocess.PIPE, stderr=errors, text=True) as server:
        try:
            url = server.stdout.readline().strip()
            check(url.startswith("http://localhost:"), "the server starts")
            yield url, lambda: log.read_text(encoding="utf-8").splitlines()
        finally:
            server.terminate()


def run(chrome, directory, push):
    app = HERE / "examples/news.rs"
    build(app, directory / "page.wasm")
    build(app, directory / "server", native=True, also=CRATES)
    ask, wait = chrome.evaluate, chrome.wait
    service = f"http://127.0.0.1:{push.server_port}"
    with serving(directory, service) as (url, log):
        origin = url.rstrip("/")

        def allow(setting):
            chrome.send("Browser.setPermission", {"permission": {"name": "notifications"}, "setting": setting, "origin": origin})

        def visit():
            chrome.page("Page.navigate", {"url": "about:blank"})
            wait("location.href", "about:blank", "the old page is gone")
            chrome.page("Page.navigate", {"url": url})
            wait(ANSWER, "none", "the page starts")
            check(ask(STAND_IN.replace("SERVICE", json.dumps(service))), "the push service is ours")

        def press(name, answer, what):
            ask(f"document.getElementById({name!r}).click(), true")
            wait(ANSWER, answer, what)

        def send(text=TEXT):
            return ask(f"fetch('/send', {{method: 'POST', body: {json.dumps(text)}}}).then(r => r.text())")

        # Refused.
        allow("denied")
        visit()
        press("subscribe", "Some(Denied)", "the person said no")
        check(ask("[asked, made].join()") == "1,0", "asked once, and nothing was made")
        press("current", "Some(Denied)", "it stays no")
        press("unsubscribe", "Unsubscribed false", "there is nothing to end")
        check(ask("asked") == 1, "only a subscription asks")
        check(send() == "" and not push.got, "nobody gets a message")
        ask("Notification.requestPermission = async () => 'default', true")
        press("subscribe", "Some(Dismissed)", "the question was closed")
        print("ok refused")

        # Allowed.
        allow("granted")
        visit()
        press("current", "Unsubscribed false", "nothing is subscribed at first")
        check(ask("asked") == 0, "and nobody was asked")
        press("subscribe", "Subscribed, server 200", "subscribed, and the server knows")
        press("subscribe", "Subscribed, server 200", "a second time")
        check(ask("made") == 1, "gives the same subscription")
        press("current", "Subscribed, server 200", "it holds")
        check(send() == "Ok(Sent)", "the server sends the message once")
        [(path, headers, body)] = push.got
        check(path == "/push/1" and headers["TTL"] == "3600" and headers["Topic"] == "news" and headers["Urgency"] == "normal"
              and headers["Content-Encoding"] == "aes128gcm", f"the request: {path} {headers}")
        check(b"News" not in body and TEXT.encode() not in body, "the push service cannot read it")
        read = ask(f"{READ}({json.dumps(base64.b64encode(body).decode())}, {json.dumps(headers['Authorization'])})")
        check(read and read["signed"] and read["same"], f"the server's key signed the header: {read}")
        left = read["claims"]["exp"] - time.time()
        check(read["claims"]["aud"] == service and 0 < left <= 24 * 3600, f"for this service and not for long: {read['claims']}")
        message = json.loads(read["text"])
        check(message == {"title": "News", "body": TEXT, "tag": "news", "url": "/?news"}, f"the browser reads the message: {message}")
        print("ok allowed: encrypted, signed and read by the browser")

        # The worker shows it.
        [worker] = [t["targetId"] for t in chrome.send("Target.getTargets")["targetInfos"]
                    if t["type"] == "service_worker" and t["url"].startswith(origin)]
        session = chrome.send("Target.attachToTarget", {"targetId": worker, "flatten": True})["sessionId"]

        def inside(expression):
            result = chrome.send("Runtime.evaluate", {"expression": expression, "awaitPromise": True, "returnByValue": True}, session)
            check("exceptionDetails" not in result, f"{expression}: {result}")
            return result["result"].get("value")

        check(inside(QUIET), "nothing reaches the screen")
        chrome.page("ServiceWorker.enable")
        ask("1")
        [registration] = {r["registrationId"] for e in chrome.events if e["method"] == "ServiceWorker.workerRegistrationUpdated"
                          for r in e["params"]["registrations"] if r["scopeURL"] == url}

        def deliver(data):
            chrome.page("ServiceWorker.deliverPushMessage", {"origin": origin, "registrationId": registration, "data": data})
            for _ in range(100):
                if shown := inside("shown.splice(0)"):
                    return shown
                time.sleep(0.05)
            raise SystemExit(f"FAIL the worker shows nothing for {data!r}")

        check(deliver(read["text"]) == [["News", {"body": TEXT, "tag": "news", "data": "/?news"}]], "the worker shows the message")
        check(deliver('{"title": "Hi", "icon": "/i.png"}') == [["Hi", {"icon": "/i.png"}]], "with its picture")
        host = origin.removeprefix("http://")
        for odd in ["", "not JSON", "null", "[]", '{"title": 1, "body": {}, "url": []}', '{"title": ""}']:
            check(deliver(odd) == [[host, {}]], f"it shows something for {odd!r}")
        check(inside('click("/?news")') == ["closed", f"{origin}/?news"], "a click opens the page")
        for other in ["undefined", "'https://example.com/'", "'//example.com/'", "'javascript:alert(1)'", "'https://'"]:
            check(inside(f"clients.matchAll = async () => [], click({other})") == ["closed", url], f"{other} opens the first page")
        # The first one is another page, and Chrome gives a page that this worker did not start only when asked for it.
        inside("clients.matchAll = async asked => asked.type === 'window' && asked.includeUncontrolled ? ['/', '/?news'].map("
               "path => ({url: location.origin + path, focus: async () => { opened.push('focus ' + path); }})) : [], true")
        check(inside('click("/?news")') == ["closed", "focus /?news"], "a page that is open comes to the front")
        print("ok shown by the service worker")

        # Other answers of the push service.
        push.answer = 429
        check(send() == "Ok(Busy { retry_after: Some(7) })", "the push service is busy")
        push.answer = 201
        ask("window.true_fetch = window.fetch, window.fetch = async (...given) =>"
            f" given[0] === '/key' ? new Response({json.dumps(OTHER_KEY)}) : true_fetch(...given), true")
        press("subscribe", "Subscribed, server 200", "the server has a new key")
        check(ask("made") == 2 and ask("held.endpoint").endswith("/push/2"), "the older subscription is replaced")
        check(bytes(ask("[...keys.server]")) == base64.urlsafe_b64decode(OTHER_KEY + "="), "by one for that key")
        ask("window.fetch = true_fetch, true")

        # Taken back.
        press("unsubscribe", "Unsubscribed true, server 200", "the person ends it in the app")
        push.got.clear()
        check(ask("held === null") and send() == "Ok(Sent)", "the older subscription is still known")
        check([path for path, _, _ in push.got] == ["/push/1"], "and the ended one gets nothing")
        push.answer = 410
        check(send() == "Ok(Gone)" and send() == "", "a subscription that is over is deleted")
        push.answer = 201
        press("subscribe", "Subscribed, server 200", "subscribed again")
        allow("denied")
        press("current", "Some(Denied)", "the person takes the permission back")
        print("ok taken back")

        # What the server refuses.
        ask("held.toJSON = () => ({endpoint: 'http://127.0.0.1:1/', keys: {p256dh: 'BA', auth: 'BA'}}), true")
        allow("granted")
        press("current", "Subscribed, server 400", "a subscription with a wrong key")
        check(log()[-1].startswith("refused: Subscription("), f"for that reason: {log()}")
        visit()
        ask("window.real = PushManager.prototype.subscribe, PushManager.prototype.subscribe = async options => {"
            " const made = await real(options), json = made.toJSON();"
            " made.toJSON = () => ({...json, endpoint: 'http://127.0.0.1:1/'}); return made; }, true")
        press("subscribe", "Subscribed, server 400", "a subscription at another address")
        check(log()[-1] == "refused: NotListed", f"for that reason: {log()}")

        # A browser or a page that cannot.
        ask("navigator.serviceWorker.getRegistration = async () => undefined, true")
        press("subscribe", "Some(NoWorker)", "a page without a service worker")
        ask("window.PushManager = undefined, true")
        press("subscribe", "Some(Unsupported)", "a browser without push messages")
        print("ok other ends")
    print("push messages passed")


def main():
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        with ThreadingHTTPServer(("127.0.0.1", 0), Service) as push:
            push.got, push.answer = [], 201
            threading.Thread(target=push.serve_forever, daemon=True).start()
            chrome = Chrome(Path(work) / "profile")
            try:
                run(chrome, Path(work), push)
            finally:
                chrome.close()
                push.shutdown()


if __name__ == "__main__":
    main()
