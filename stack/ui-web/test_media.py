# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Use the camera and the microphone from an app in Chrome.

Chrome brings devices of its own for tests: a picture that moves and a sound
that beeps. No real camera or microphone is opened. The permission is
Chrome's own too, and the test changes it as the person would."""

from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import shutil
import sys
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent)]

from build import build
from chrome import Chrome

FAKE = "--use-fake-device-for-media-stream"
PAGE = """<!doctype html><meta charset="utf-8"><title>Booth</title><body><script type="module">
import {mount} from "./ui.js";
// Every stream the browser gave, and a gate that holds back its answer.
const devices = navigator.mediaDevices, real = devices.getUserMedia.bind(devices);
window.asked = 0;
window.streams = [];
window.gate = null;
devices.getUserMedia = async wanted => {
    asked++;
    const stream = await real(wanted);
    streams.push(stream);
    await gate;
    return stream;
};
window.live = () => streams.flatMap(s => s.getTracks()).filter(t => t.readyState === "live").length;
const module = await WebAssembly.compileStreaming(fetch("camera.wasm"));
window.start = root => {
    window.home = root.appendChild(document.createElement("main"));
    window.unmount = mount(home, new WebAssembly.Instance(module).exports);
    return true;
};
window.find = id => home.querySelector("#" + id);
window.ready = start(document.body);
</script>"""
LOG = "find('log').textContent"
OPEN = "Open { camera: true, microphone: true }"


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


class Booth:
    """The app in a page of its own, with the permission as given."""

    def __init__(self, chrome, origin, setting="granted"):
        self.chrome, self.origin = chrome, origin
        self.allow(setting)
        chrome.page("Page.navigate", {"url": "about:blank"})
        chrome.wait("location.href", "about:blank", "the old page is gone")
        chrome.page("Page.navigate", {"url": f"{origin}/index.html"})
        chrome.wait("window.ready", True, "the app starts")

    def allow(self, setting):
        for name in ("camera", "microphone"):
            self.chrome.send("Browser.setPermission", {
                "permission": {"name": name}, "setting": setting, "origin": self.origin})

    def press(self, *names):
        for name in names:
            check(self.chrome.evaluate(f"find({name!r}).click(), true"), f"there is a button {name}")

    def log(self, want, what):
        self.chrome.wait(LOG, want, what)

    def live(self, count, what):
        self.chrome.wait("live()", count, what)

    def open(self):
        self.press("show", "both")
        self.log(OPEN, "the devices open")
        self.live(2, "the picture and the sound run")


def check(ok, what):
    if not ok:
        raise SystemExit("FAIL " + what)


def allowed(chrome, origin):
    booth, ask = Booth(chrome, origin), chrome.evaluate
    booth.press("show")
    check(ask("asked") == 0, "nothing is asked before the devices are used")
    booth.press("both")
    booth.log(OPEN, "the devices open")
    chrome.wait("find('view').videoWidth > 0 && !find('view').paused", True, "the picture plays in the element")
    check(ask("find('view').muted"), "nobody hears themselves")

    booth.press("photo")
    chrome.wait("find('still').naturalWidth > 0 && find('still').naturalWidth === find('view').videoWidth", True, "the photo is as large as the picture")
    width, height = ask("[find('still').naturalWidth, find('still').naturalHeight]")
    log = f"{OPEN}|Photo {width} {height}"
    booth.log(log, "the app knows its size")
    colours = ask("""(() => {
        const canvas = document.createElement("canvas"), still = find("still");
        [canvas.width, canvas.height] = [still.naturalWidth, still.naturalHeight];
        const paper = canvas.getContext("2d");
        paper.drawImage(still, 0, 0);
        return new Set(new Uint32Array(paper.getImageData(0, 0, canvas.width, canvas.height).data.buffer)).size;
    })()""")
    check(colours > 10, f"the photo shows something: {colours} colours")

    booth.press("record", "record")
    log += "|NotNow"
    booth.log(log, "one recording at a time")
    time.sleep(1.5)
    booth.press("finish")
    log += "|Recording"
    booth.log(log, "the recording arrives")
    chrome.wait("find('played').readyState > 0", True, "an element can play it")
    loudest = ask("""(async () => {
        const bytes = await (await fetch(find("played").src)).arrayBuffer();
        const sound = await new OfflineAudioContext(1, 48000, 48000).decodeAudioData(bytes);
        window.seconds = sound.duration;
        return sound.getChannelData(0).reduce((most, s) => Math.max(most, Math.abs(s)), 0);
    })()""")
    check(loudest and loudest > 0.01, f"the recording has the sound: {loudest}")
    check(ask("seconds") > 0.8, "all of it")
    booth.press("short")
    log += "|Recording"
    booth.log(log, "a recording ends by itself")
    booth.live(2, "the devices still run after it")

    booth.press("record")
    booth.press("close")
    log += "|Recording|Closed"
    booth.log(log, "closing keeps what was recorded")
    booth.live(0, "and stops both devices")
    check(ask("find('view').srcObject === null"), "the element lets go of the picture")
    booth.press("photo")
    booth.press("both")
    booth.log(log + "|" + OPEN, "they open again")
    print("ok allowed: a picture, a photo and a sound")

    booth = Booth(chrome, origin)
    booth.press("sound")
    booth.log("Open { camera: false, microphone: true }", "the microphone alone, for any element")
    booth.live(1, "only the microphone runs")
    booth.press("photo")
    booth.log("Open { camera: false, microphone: true }|NotNow", "no photo without a camera")

    for button, log in [(None, "Photo "), ("close", "Closed")]:
        booth = Booth(chrome, origin)
        booth.open()
        ask("Object.defineProperty(find('view'), 'readyState', {value: 0}), true")
        booth.press("photo")
        time.sleep(0.3)
        booth.log(OPEN, "a photo waits for the first picture")
        if button:
            booth.press(button)
            booth.log(f"{OPEN}|{log}", "the devices close first")
        ask("find('view').dispatchEvent(new Event('loadeddata')), true")
        time.sleep(0.3)
        check(ask(LOG).startswith(f"{OPEN}|{log}") and ask(LOG).count("|") == 1, f"then there is one answer: {ask(LOG)}")


def gone(chrome, origin):
    """Every way in which the component goes away."""
    ask = chrome.evaluate
    for button, what in [("leave", "the component left"), ("swap", "its element belongs to another one")]:
        booth = Booth(chrome, origin)
        booth.open()
        booth.press(button)
        booth.live(0, what)
        booth.log(OPEN + "|Closed", what)

    booth = Booth(chrome, origin)
    booth.open()
    ask("unmount(), true")
    booth.live(0, "the app stopped")

    booth = Booth(chrome, origin)
    booth.open()
    ask("home.remove(), true")
    booth.live(0, "the page took the app out")

    booth = Booth(chrome, origin)
    ask("unmount(), home.remove(), start(document.body.appendChild(document.createElement('div')).attachShadow({mode: 'open'}))")
    booth.open()
    ask("home.getRootNode().host.remove(), true")
    booth.live(0, "the page took out the element that the app is in")

    booth = Booth(chrome, origin)
    booth.open()
    booth.press("record")
    time.sleep(0.5)
    booth.press("both")
    booth.log(f"{OPEN}|{OPEN}", "the channel is used again")
    booth.live(2, "the first devices stopped")
    time.sleep(0.5)
    booth.log(f"{OPEN}|{OPEN}", "and what they recorded does not come to the second")
    check(ask("streams[0].getTracks().every(t => t.readyState === 'ended')"), "and not the second")

    for button, log in [("leave", "Closed"), ("close", "Closed"), ("photo", "NotNow")]:
        booth = Booth(chrome, origin)
        ask("window.gate = new Promise(open => window.answer = open), true")
        booth.press("show", "both")
        chrome.wait("streams.length", 1, "the browser is asking")
        booth.press(button)
        booth.log(log, f"{button} while the browser asks")
        ask("answer(), true")
        if log == "Closed":
            booth.live(0, f"an answer after {button} stops at once")
            check(ask(LOG) == log, "and says nothing more")
        else:
            booth.log(f"{log}|{OPEN}", "it still opens")

    booth = Booth(chrome, origin)
    ask("window.gate = new Promise(open => window.answer = open), true")
    booth.press("show", "both")
    chrome.wait("streams.length", 1, "the browser is asking")
    ask("unmount(), answer(), true")
    booth.live(0, "an answer after the app stopped")
    print("ok gone: every track stops")


def refused(chrome, origin):
    booth, ask = Booth(chrome, origin, "denied"), chrome.evaluate
    booth.press("show", "both")
    booth.log("Denied", "the person said no")
    check(ask("[asked, streams.length].join()") == "1,0", "asked once, and nothing ran")
    booth.allow("granted")
    booth.press("both")
    booth.log("Denied|" + OPEN, "they can change their mind")
    print("ok refused")

    booth = Booth(chrome, origin)
    booth.open()
    booth.press("record")
    time.sleep(0.5)
    booth.allow("denied")
    booth.log(OPEN + "|Recording|TakenBack", "the person takes it back, and keeps the recording")
    booth.live(0, "both devices stopped")
    booth.press("both")
    booth.log(OPEN + "|Recording|TakenBack|Denied", "it stays taken back")
    print("ok taken back")

    booth = Booth(chrome, origin)
    booth.open()
    # Only one of the two ends, as when it is unplugged.
    ask("streams[0].getAudioTracks()[0].dispatchEvent(new Event('ended')), true")
    booth.log(OPEN + "|TakenBack", "one device ends")
    booth.live(0, "the other stops with it")


def other_ends(chrome, origin):
    booth, ask = Booth(chrome, origin), chrome.evaluate
    booth.press("show", "missing")
    booth.log('Failed("the app has no element with the id nowhere")', "an element that is not there")
    check(ask("asked") == 0, "and nothing is asked")
    # What Chrome's own devices never answer.
    for name, answer in [("NotReadableError", "Busy"), ("SecurityError", "Denied"), ("AbortError", 'Failed("the reason")')]:
        booth = Booth(chrome, origin)
        ask(f"navigator.mediaDevices.getUserMedia = async () => {{ throw new DOMException('the reason', {name!r}); }}, true")
        booth.press("show", "both")
        booth.log(answer, name)
    booth = Booth(chrome, origin)
    ask("Object.defineProperty(navigator, 'mediaDevices', {value: undefined}), true")
    booth.press("show", "both")
    booth.log("Unsupported", "a browser without devices")
    booth = Booth(chrome, origin)
    ask("window.MediaRecorder = undefined, true")
    booth.open()
    booth.press("record")
    booth.log(OPEN + "|NotNow", "a browser that cannot record")
    print("ok other ends")


def no_device(chrome, origin):
    booth = Booth(chrome, origin)
    booth.press("show", "both")
    booth.log("NoDevice", "there is no camera")
    print("ok no device")


def main():
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        work = Path(work)
        site = work / "site"
        site.mkdir()
        build(HERE / "examples/camera.rs", site / "camera.wasm")
        shutil.copyfile(HERE / "src/ui.js", site / "ui.js")
        (site / "index.html").write_text(PAGE, encoding="utf-8")
        with ThreadingHTTPServer(("127.0.0.1", 0), partial(Quiet, directory=str(site))) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            origin = f"http://127.0.0.1:{server.server_port}"
            for profile, flag, tests in [("one", FAKE, [allowed, gone, refused, other_ends]),
                                         ("none", FAKE + "=device-count=0", [no_device])]:
                chrome = Chrome(work / profile, flag)
                try:
                    for test in tests:
                        test(chrome, origin)
                finally:
                    chrome.close()
            server.shutdown()
    print("the camera and the microphone passed")


if __name__ == "__main__":
    main()
