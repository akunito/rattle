# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Keep an app's content clear of a notch and of the on-screen keyboard in
Chrome.

Chrome is told that the screen has a notch. A headless Chrome has no
on-screen keyboard, so the visual viewport, which is how a browser tells of
one, is replaced by one the test sets."""

import base64
import json
from pathlib import Path
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent)]

from build import build
from chrome import Chrome

SETUP = """(async () => {
    document.body.innerHTML = "<main></main>";
    const seen = new EventTarget();
    Object.assign(seen, {scale: 1, offsetTop: 0, height: document.documentElement.clientHeight});
    Object.defineProperty(window, "visualViewport", {value: seen, configurable: true});
    window.sees = (height, offsetTop = 0, scale = 1, event = "resize") => {
        Object.assign(seen, {height: document.documentElement.clientHeight - height, offsetTop, scale});
        if (scale > 1) seen.height = (document.documentElement.clientHeight - height) / scale;
        seen.dispatchEvent(new Event(event));
        return true;
    };
    const {mount} = await import(URL.createObjectURL(new Blob([UI_JS], {type: "text/javascript"})));
    const bytes = Uint8Array.from(atob(WASM), c => c.charCodeAt(0));
    const {instance} = await WebAssembly.instantiate(bytes);
    window.unmount = mount(document.querySelector("main"), instance.exports);
    return true;
})()"""
ANSWER = "document.getElementById('answer').textContent"
# How far the bar is from the bottom, and the text from the other three edges.
CLEAR = """(() => {
    const bar = document.getElementById("bar").getBoundingClientRect();
    const text = document.getElementById("answer").getBoundingClientRect();
    return [text.top, innerWidth - text.right, innerHeight - bar.bottom, text.left].map(Math.round).join(" ");
})()"""


def check(ok, what):
    if not ok:
        raise SystemExit("FAIL " + what)


def run(chrome, directory):
    build(HERE / "examples/safe_area.rs", directory / "safe_area.wasm")
    wasm = base64.b64encode((directory / "safe_area.wasm").read_bytes()).decode()
    ui_js = (HERE / "src/ui.js").read_text(encoding="utf-8")
    ask = chrome.evaluate

    def notch(top, right, bottom, left):
        chrome.page("Emulation.setSafeAreaInsetsOverride",
                    {"insets": {"top": top, "right": right, "bottom": bottom, "left": left}})

    chrome.page("Emulation.setDeviceMetricsOverride", {"width": 400, "height": 800, "deviceScaleFactor": 1, "mobile": False})
    notch(47, 0, 34, 0)
    ask(f"window.UI_JS = {json.dumps(ui_js)}; window.WASM = {json.dumps(wasm)}; true")
    check(ask(SETUP), "the app starts")
    check(ask(CLEAR) == "0 0 0 0", "before it watches, the app reaches every edge")
    ask("document.getElementById('bar').click()")
    chrome.wait(ANSWER, "47 0 34 0, keyboard 0", "the app hears of the notch")
    chrome.wait(CLEAR, "47 0 34 0", "and its content keeps clear of it")
    check(ask("document.querySelector('meta[name=viewport]').content")
          == "width=device-width, initial-scale=1, viewport-fit=cover", "the page may reach the edges")

    ask("sees(336)")
    chrome.wait(ANSWER, "47 0 34 0, keyboard 336", "the keyboard comes")
    check(ask(CLEAR) == "47 0 336 0", "the bar is right above it, not above the notch's space too")
    ask("sees(336, 100, 1, 'scroll')")
    chrome.wait(ANSWER, "47 0 34 0, keyboard 236", "the page moved up under the keyboard")
    ask("sees(336, 100, 2)")
    chrome.wait(ANSWER, "47 0 34 0, keyboard 336", "zoomed in with the keyboard up")
    ask("sees(0, 80, 2)")
    chrome.wait(ANSWER, "47 0 34 0, keyboard 0", "zoomed in with no keyboard")
    ask("sees(-60)")
    check(ask("document.documentElement.style.getPropertyValue('--ui-keyboard')") == "0px", "a larger view covers nothing")
    ask("sees(20)")
    chrome.wait(ANSWER, "47 0 34 0, keyboard 20", "nor does it stop the reports")

    notch(0, 47, 21, 46)
    ask("dispatchEvent(new Event('resize'))")
    chrome.wait(ANSWER, "0 47 21 46, keyboard 20", "the phone turned")
    ask("sees(0)")
    chrome.wait(ANSWER, "0 47 21 46, keyboard 0", "and the keyboard went")
    check(ask(CLEAR) == "0 47 21 46", "the content follows")

    # A second watch takes the place of the first, and stopping ends it.
    ask("document.querySelector('meta[name=viewport]').content = 'width=500, viewport-fit=contain'")
    ask("document.getElementById('bar').click()")
    ask("sees(50)")
    chrome.wait(ANSWER, "0 47 21 46, keyboard 50", "it still hears")
    check(ask("document.querySelector('meta[name=viewport]').content") == "width=500, viewport-fit=contain",
          "a page that chose for itself keeps its choice")
    ask("unmount(); sees(70)")
    check(ask("document.documentElement.style.getPropertyValue('--ui-keyboard')") == "50px", "a stopped app measures no more")
    print("safe areas and the on-screen keyboard passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        chrome = Chrome(Path(work) / "profile")
        try:
            run(chrome, Path(work))
        finally:
            chrome.close()
