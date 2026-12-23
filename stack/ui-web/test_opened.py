# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Open an app at the page its address names, in Chrome.

Every path is answered with the same page, as a server does for an app that
has its own routes. Chrome keeps the addresses that open an installed app to
apps that were installed by hand, so the test hands those over itself."""

from functools import partial
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
import tempfile
import threading

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent)]

from build import build
from chrome import Chrome

PAGE = b"""<!doctype html><title>Notes</title><main></main>
<script>
    let consumer = null;
    window.errors = [];
    document.addEventListener("opened", event => event.detail.error && errors.push(event.detail.error), true);
    const early = location.search === "?installed" ? [location.href] : [];
    const queue = {setConsumer(take) { consumer = take; early.splice(0).forEach(open_with); }};
    function open_with(targetURL) { consumer({targetURL}); }
    const plain = location.search === "?plain";
    Object.defineProperty(window, "launchQueue", {value: plain ? undefined : queue});
</script>
<script type="module">
    import {mount} from "/ui.js";
    const {instance} = await WebAssembly.instantiateStreaming(fetch("/app.wasm"));
    window.unmount = mount(document.querySelector("main"), instance.exports);
    document.getElementById("start").click();
</script>"""
SHOWN = "document.getElementById('page').textContent + ' | ' + document.getElementById('answer').textContent"


class Site(BaseHTTPRequestHandler):
    def __init__(self, files, *args):
        self.files = files
        super().__init__(*args)

    def do_GET(self):
        kind, body = self.files.get(self.path, ("text/html", PAGE))
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def check(ok, what):
    if not ok:
        raise SystemExit("FAIL " + what)


def run(chrome, site):
    def visit(path, want, what):
        chrome.page("Page.navigate", {"url": site + path})
        chrome.wait(SHOWN, want, what)

    visit("/note/7?from=mail#top", "Note 7 | 1 /note/7?from=mail#top Ok(())", "the page opens at its route")
    visit("/nowhere", "Home | 1 /nowhere Err(Unknown)", "a page the app does not know is refused")
    visit("//evil.test/note/7", "Home | 1 //evil.test/note/7 Err(Unknown)", "so is one that looks like another site")
    visit("/open?link=web%2Bnotes%3A%2F%2Fnote%2F5", "Note 5 | 1 /open?link=web%2Bnotes%3A%2F%2Fnote%2F5 Ok(())",
          "a link of the app's scheme, as the browser hands it over")
    visit("/note/3?plain", "Note 3 | 1 /note/3?plain Ok(())", "a browser that installs no apps opens it too")

    check(chrome.evaluate("errors.length") == 0, "and nothing fails there")

    visit("/note/7?installed", "Note 7 | 1 /note/7?installed Ok(())", "an installed app starts at one address, not two")
    hand = lambda address: chrome.evaluate(f"open_with({address}); true")
    for address, want in [
        ("location.origin + '/note/8?a=1#b'", "Note 8 | 2 /note/8?a=1#b Ok(())"),
        ("location.origin + '/note/many'", "Note 8 | 3 /note/many Err(Unknown)"),
        ("'https://evil.test/note/9'", "Note 8 | 4 https://evil.test/note/9 Err(Foreign)"),
        ("location.origin + '.evil.test/note/9'", f"Note 8 | 5 {site}.evil.test/note/9 Err(Foreign)"),
        ("'web+notes://note/9'", "Note 9 | 6 web+notes://note/9 Ok(())"),
        ("location.href", "Note 7 | 7 /note/7?installed Ok(())"),
    ]:
        hand(address)
        chrome.wait(SHOWN, want, "an address while the app runs")
    check(hand("undefined"), "an app started with no address goes on")
    chrome.evaluate("document.getElementById('back').click()")
    chrome.wait(SHOWN, "Note 9 | 7 /note/7?installed Ok(())", "going back returns to where the person was")
    print("links that open the app passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        work = Path(work)
        build(HERE / "examples/opened.rs", work / "opened.wasm")
        files = {"/app.wasm": ("application/wasm", (work / "opened.wasm").read_bytes()),
                 "/ui.js": ("text/javascript", (HERE / "src/ui.js").read_bytes())}
        server = ThreadingHTTPServer(("127.0.0.1", 0), partial(Site, files))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        chrome = Chrome(work / "profile")
        try:
            run(chrome, f"http://127.0.0.1:{server.server_port}")
        finally:
            chrome.close()
            server.shutdown()
