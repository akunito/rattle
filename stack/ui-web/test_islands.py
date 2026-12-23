# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Serve a page of plain HTML with one island, and use it in Chrome.

The Wasm file must have the counter and nothing of the page around it, which
the same page built as one app has."""

from functools import partial
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import threading

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent)]

from build import build
from chrome import Chrome

MARK = b"@body@"
PAGE = b"""<!doctype html><meta charset="utf-8"><title>Bread</title>@body@
<script type="module">
    import {startIslands} from "/islands.js";
    window.told = [];
    window.reports = [];
    const page = document.querySelector("main");
    window.plain = page.outerHTML;
    window.button = page.querySelector("button");
    // Whatever changes outside the islands is told.
    new MutationObserver(all => told.push(...all.filter(change =>
        !change.target.parentElement?.closest("[data-ui-island]") && !change.target.closest?.("[data-ui-island]"))
        .map(change => "changed " + change.target.nodeName)))
        .observe(page, {childList: true, subtree: true, characterData: true, attributes: true});
    page.addEventListener("baked", event => told.push(event.target.id + " baked " + event.detail));
    window.start = () => startIslands(document, {
        onReady: host => told.push(host.id + " ready"),
        onError: (host, error) => told.push(host.id + ": " + error.message),
        report: (path, why) => reports.push(why),
    });
    window.told_all = () => told.splice(0).sort().join("; ");
    // An island like the first, with another file or another state.
    window.add = (id, place, change = {}) => {
        const host = document.createElement("div");
        host.id = id;
        host.innerHTML = "<button data-on-click=bake>Loaves baked: 7</button>";
        host.dataset.uiIsland = "islands.wasm";
        host.dataset.uiState = '["loaves",7]';
        Object.assign(host.dataset, change);
        place.append(host);
        return host;
    };
    window.text = id => document.getElementById(id).textContent;
    window.press = id => document.getElementById(id).firstElementChild.click();
    document.querySelector("aside").id = "first";
    told.length = 0;
    window.loaded = true;
</script>"""


class Site(BaseHTTPRequestHandler):
    def __init__(self, files, asked, *args):
        self.files, self.asked = files, asked
        super().__init__(*args)

    def do_GET(self):
        self.asked.append(self.path)
        kind, body = self.files.get(self.path, ("text/plain", None))
        self.send_response(200 if body else 404)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body or b"")))
        self.end_headers()
        self.wfile.write(body or b"")

    def log_message(self, *_):
        pass


def check(ok, what):
    if not ok:
        raise SystemExit("FAIL " + what)


def sizes(work, html):
    """The island's file has the counter and none of the page's own code."""
    page, whole = HERE / "examples/islands.rs", HERE / "tests/whole_page.rs"
    files = {}
    for name, source in ("island", page), ("whole", whole):
        for names in False, True:
            out = work / f"{name}-{names}.wasm"
            build(source, out, names=names)
            files[name, names] = out.read_bytes()
    texts = [text.encode() for text in re.findall("<(?:h2|p)>([^<]+)<", html)]
    check(len(texts) == 20, "the page has ten parts, each with a title and a text")
    # The names of the functions, then what they would write.
    for name, has in ("island", False), ("whole", True):
        check((b"plain_part" in files[name, True]) == has, f"plain_part in the {name} file")
        check(b"Loaves baked" in files[name, False], f"the counter's text in the {name} file")
        for text in texts:
            check((text in files[name, False]) == has, f"{text} in the {name} file")
    check(b"6Loaves" in files["island", True], "the counter's code in the island file")
    island, all_of_it = len(files["island", False]), len(files["whole", False])
    check(all_of_it - island > sum(map(len, texts)), f"the island's file is smaller: {island} and {all_of_it} bytes")
    return files["island", False], all_of_it


def use(chrome, url, asked):
    chrome.page("Page.navigate", {"url": url})
    chrome.wait("window.loaded", True, "the page")
    check("/islands.wasm" not in asked, "no code is loaded before the islands start")

    # One island: it takes over the button that the server wrote.
    chrome.evaluate("window.stop = start(), 0")
    chrome.wait("told.join()", "first ready", "the island starts")
    chrome.evaluate("told_all()")
    check(chrome.evaluate("button.isConnected && reports.length === 0"), "the server's button is the island's")
    check(chrome.evaluate("(button.click(), button.click(), button.textContent)") == "Loaves baked: 5", "it counts on")
    check(chrome.evaluate("told_all()") == "first baked 4; first baked 5", "the page hears of it, and is not changed")
    check(chrome.evaluate("document.querySelector('main').outerHTML.replace(' id=\"first\"', '').replace(': 5', ': 3') === plain"),
          "the rest is as it was")

    # More of them later, some of which cannot start.
    chrome.evaluate("""(async () => {
        const main = document.querySelector("main");
        add("second", main);
        add("missing", main, {uiIsland: "none.wasm"});
        add("spoiled", main, {uiState: '["loaves",-1]'});
        add("unknown", main, {uiState: '["rolls",7]'});
        add("inner", add("outer", main).firstElementChild);
        add("mended", main).firstElementChild.textContent = "Loaves baked: 9";
        await 0; // what this changed in the page is told first
        told.length = 0;
        window.stop_later = start();
    })()""")
    chrome.wait("told.length", 7, "the later ones")
    told = chrome.evaluate("told_all()").split("; ")
    missing = url + "none.wasm"
    check(told == [
        "inner: ui-web: an island inside another app",
        "mended ready", f"missing: ui-lazy: {missing}: HTTP 404",
        "outer ready", "second ready",
        "spoiled: ui-web: invalid server state", "unknown: ui-web: invalid server state"], f"what each did: {told}")
    check(chrome.evaluate("(press('second'), press('first'), text('second') + text('first'))")
          == "Loaves baked: 8Loaves baked: 6", "each counts for itself")
    check(chrome.evaluate("text('missing') + text('spoiled')") == "Loaves baked: 7" * 2, "what cannot start stays as HTML")
    mended = chrome.evaluate("reports.join() + '; ' + text('mended')")
    # The outer one had the inner one in its button.
    check(mended == "extra child,different text; Loaves baked: 7", f"HTML that differs is told and mended: {mended}")
    check(asked.count("/islands.wasm") == 1, "the file is loaded once")

    # One that could not start is put right, and nothing was stopped before.
    chrome.evaluate("""(async () => {
        document.getElementById("missing").dataset.uiIsland = "islands.wasm";
        await 0;
        told.length = 0;
        start();
    })()""")
    chrome.wait("told.includes('missing ready')", True, "what could not start is tried again")

    # Stopping some empties them and leaves the others. They can start again.
    chrome.evaluate("(stop_later(), told.length = 0)")
    check(chrome.evaluate("(press('first'), text('second') + text('first'))") == "Loaves baked: 7", "only the later ones are stopped")
    chrome.evaluate("""(async () => {
        const main = document.querySelector("main");
        for (const id of ["unknown", "outer", "mended"]) document.getElementById(id).remove();
        document.getElementById("spoiled").dataset.uiState = '["loaves",2]';
        add("late", main, {uiIsland: "late.wasm"});
        const gone = add("gone", main);
        await 0; // what this changed in the page is told first
        told.length = 0;
        start()(); // stopped before it had begun: nothing is told
        start();
        gone.remove(); // taken out while it loads
        await 0;
        told.splice(0, told.length, ...told.filter(line => !line.startsWith("changed")));
    })()""")
    chrome.wait("told.some(line => line.startsWith('late'))", True, "the last one has answered")
    check(chrome.evaluate("told_all()") == f"late: ui-lazy: {url}late.wasm: HTTP 404; second ready; spoiled ready",
          "what was stopped starts again, once")
    check(chrome.evaluate("(press('second'), press('first'), text('second') + text('first'))")
          == "Loaves baked: 8Loaves baked: 8", "from the state in the page")


def run(work):
    native = work / "page"
    build(HERE / "examples/islands.rs", native, native=True)
    html = subprocess.run([native], capture_output=True, check=True, text=True).stdout
    wasm, whole = sizes(work, html)
    script = "text/javascript"
    files = {"/": ("text/html", PAGE.replace(MARK, html.encode())), "/islands.wasm": ("application/wasm", wasm),
             "/ui.js": (script, (HERE / "src/ui.js").read_bytes())}
    for name in "islands.js", "hydrate.js", "lazy.js", "element.js":
        files["/" + name] = (script, (HERE / name).read_bytes())
    asked = []
    with ThreadingHTTPServer(("127.0.0.1", 0), partial(Site, files, asked)) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        chrome = Chrome(work / "profile")
        try:
            use(chrome, f"http://127.0.0.1:{server.server_address[1]}/", asked)
        finally:
            chrome.close()
            server.shutdown()
    print(f"islands: one counter in a page of ten plain parts; {len(wasm)} bytes, {whole} as one app")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as directory:
        run(Path(directory))
