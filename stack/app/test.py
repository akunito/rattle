# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Hot reload in a real browser: `app serve` a new app in headless Chrome.

1. click the starter's counter three times;
2. edit a text node of index.html: the new text shows and the counter still
   reads three, in the same page (nothing reloaded);
3. edit the style sheet: it swaps in place and the counter stays;
4. add an element to the page: that needs a reload, which starts the counter
   over and shows the new element.

Run: python3 -B stack/app/test.py (CHROME picks the browser).
"""

import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
STACK = HERE.parent
sys.path.insert(0, str(STACK))
from chrome import Chrome  # noqa: E402


def build(out):
    """The `app` command, from the same rlibs `test.sh` builds."""
    env = {**os.environ, "STACK_OUT": str(out), "STACK_BUILD_ONLY": "1"}
    if sys.platform == "win32":
        subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", STACK / "test.ps1", "app"], check=True, env=env)
        return out / "app.exe"
    subprocess.run([STACK / "test.sh", "app"], check=True, env=env, cwd=STACK)
    program = out / "app"
    externs = []
    for name in ["http", "json", "crypto", "assets", "server", "datetime", "files", "compress", "app"]:
        externs += ["--extern", f"{name}={out / f'lib{name}.rlib'}"]
    subprocess.run(["rustc", "--edition", "2024", "-D", "warnings", "-L", out, *externs,
                    HERE / "src/main.rs", "-o", program], check=True)
    return program


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def edit(path, old, new):
    text = path.read_text(encoding="utf-8")
    assert text.count(old) == 1, f"{old!r} in {path}"
    path.write_text(text.replace(old, new), encoding="utf-8")


def main():
    # Chrome's children may still write to its profile for a moment after it was killed.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        work = Path(work)
        program = build(work / "out")
        subprocess.run([program, "new", "shop"], check=True, cwd=work, stdout=subprocess.DEVNULL)
        site = work / "shop"
        port = free_port()
        server = subprocess.Popen([program, "serve", "shop", "--port", str(port)], cwd=work,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        chrome = None
        try:
            chrome = Chrome(work / "profile")
            chrome.page("Runtime.enable")
            chrome.page("Page.navigate", {"url": f"http://127.0.0.1:{port}/"})
            button = "document.getElementById('count')?.textContent"
            chrome.wait(button, "Clicked 0 times", "first load")
            # The reload script fetches the markup it compares against.
            chrome.wait("performance.getEntriesByType('resource').some(e => e.name.endsWith('/index.html'))",
                        True, "the reload script started")
            # The page's own script adds the click listener; loading ends after it ran.
            chrome.wait("document.readyState", "complete", "the page's scripts ran")
            chrome.evaluate("window.same = true; for (let i = 0; i < 3; i++) document.getElementById('count').click()")
            chrome.wait(button, "Clicked 3 times", "three clicks")

            edit(site / "index.html", "<h1>shop</h1>", "<h1>Shop for tea</h1>")
            chrome.wait("document.querySelector('h1').textContent", "Shop for tea", "edited text shows")
            chrome.wait(button, "Clicked 3 times", "counter state kept across the text edit")
            chrome.wait("window.same", True, "the page did not reload for a text edit")
            print("ok text edit shows with the counter unchanged")

            edit(site / "assets/style.css", "padding: 1rem;", "padding: 1rem;\n  color: rgb(1, 2, 3);")
            chrome.wait("getComputedStyle(document.body).color", "rgb(1, 2, 3)", "edited style applies")
            chrome.wait(button + " + ' ' + window.same", "Clicked 3 times true", "style swapped in place")
            print("ok style edit swaps in place")

            edit(site / "index.html", "</main>", "<p id=\"new\">new</p>\n</main>")
            chrome.wait("document.getElementById('new')?.textContent", "new", "added element shows")
            chrome.wait(button + " + ' ' + window.same", "Clicked 0 times undefined", "a new element reloads")
            print("ok a new element reloads the page")
        finally:
            if chrome:
                chrome.close()
            server.kill()
            server.wait()


if __name__ == "__main__":
    main()
