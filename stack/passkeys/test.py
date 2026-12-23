# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Add a passkey and sign in with it in Chrome, through ui-web and a server.

The device is Chrome's virtual authenticator (the WebAuthn domain of the
DevTools protocol): Chrome's own passkey code runs, and no person is asked."""

from contextlib import contextmanager
import json
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "ui-web"), str(HERE.parent)]

from build import build
from chrome import Chrome

ANSWER = "document.getElementById('answer')?.textContent"
# In the order of CRATES in stack/test.sh.
CRATES = ["foreign", "no-panic", "crypto", "http", "http2", "runtime", "server", "session", "db", "auth", "passkeys"]
# Keeps what the page sends, to send it again.
RECORD = """(() => {
    const own = window.fetch;
    window.sent = {};
    window.fetch = (url, options) => {
        if (options?.body) sent[url] = options.body;
        return own(url, options);
    };
    return true;
})()"""


def check(ok, what):
    if not ok:
        raise SystemExit("FAIL " + what)


@contextmanager
def serving(directory, database):
    """The address of a server on this database, and its log."""
    log = directory / "log"
    with open(log, "w", encoding="utf-8") as errors, subprocess.Popen(
            [directory / "server", directory / "page.wasm", directory / database],
            stdout=subprocess.PIPE, stderr=errors, text=True) as server:
        try:
            url = server.stdout.readline().strip()
            check(url.startswith("http://localhost:"), "the server starts")
            yield url, lambda: log.read_text(encoding="utf-8").splitlines()
        finally:
            server.terminate()


def run(chrome, directory):
    app = HERE / "examples/accounts.rs"
    build(app, directory / "page.wasm")
    build(app, directory / "server", native=True, also=CRATES)
    ask, wait = chrome.evaluate, chrome.wait

    def visit(url):
        chrome.page("Page.navigate", {"url": url})
        wait(f"location.href === {json.dumps(url)} && {ANSWER}", "none", "the page starts")
        check(ask(RECORD), "the page's requests are kept")

    def click(name, answer, what):
        """A click with the mouse, which the browser takes for a person's."""
        x, y = ask(f"(() => {{ const r = document.getElementById({name!r}).getBoundingClientRect();"
                   " return [r.x + r.width / 2, r.y + r.height / 2]; })()")
        for kind in ("mousePressed", "mouseReleased"):
            chrome.page("Input.dispatchMouseEvent", {"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1})
        wait(ANSWER, answer, what)

    def me():
        return ask("fetch('/me').then(async r => [r.status, await r.text()])")

    def again(path):
        """The answer to the last request to `path`, sent once more."""
        return ask(f"fetch({path!r}, {{method: 'POST', headers: {{'Content-Type': 'application/json'}},"
                   f" body: sent[{path!r}]}}).then(async r => [r.status, await r.text()])")

    chrome.page("WebAuthn.enable")
    device = chrome.page("WebAuthn.addVirtualAuthenticator", {"options": {
        "protocol": "ctap2", "transport": "internal", "hasResidentKey": True, "hasUserVerification": True,
        "isUserVerified": True, "defaultBackupEligibility": True, "defaultBackupState": False}})["authenticatorId"]

    def held():
        return chrome.page("WebAuthn.getCredentials", {"authenticatorId": device})["credentials"]

    with serving(directory, "accounts.db") as (url, log):
        visit(url)
        click("add", "Some(Refused(401))", "nobody is signed in")
        click("join", "fetched", "an account")
        check(me() == [200, "visitor 1"], "the account has no passkey yet")
        click("add", 'Some(Done("added"))', "the passkey is added")
        [key] = held()
        check(key["isResidentCredential"] and key["rpId"] == "localhost", "Chrome keeps it for a sign-in without a name")
        first = me()[1].splitlines()
        check(len(first) == 2 and first[1].endswith(f" count {key['signCount']} may be backed up True is backed up False".lower()),
              f"its key, sign count and backup state are stored: {first}")
        # A P-256 key in COSE form has 77 bytes.
        check(len(first[1].split(" key ")[1].split()[0]) == 103, "the public key is stored whole")

        status, refusal = again("/passkey/finish")
        check(status == 403 and log()[-1] == "refused: NotStarted", f"adding it with the same answer again: {status} {log()}")
        click("add", "Some(Exists)", "the device knows that it has one")
        check(len(held()) == 1, "and makes no second one")

        click("leave", "fetched", "signed out")
        check(me()[0] == 401, "nobody is signed in any more")
        chrome.page("WebAuthn.setCredentialProperties", {
            "authenticatorId": device, "credentialId": key["credentialId"], "backupState": True})
        click("sign-in", 'Some(Done("visitor 1"))', "signed in with the passkey, and no name typed")
        after = me()[1].splitlines()
        count = held()[0]["signCount"]
        check(count > key["signCount"] and after[1].endswith(f" count {count} may be backed up true is backed up true"),
              f"the new sign count and backup state are stored: {after}")

        click("leave", "fetched", "signed out again")
        check(again("/sign-in/finish") == [403, refusal] and log()[-1] == "refused: NotStarted", f"the same answer twice: {log()}")
        check(me()[0] == 401, "and it signed nobody in")

        chrome.page("WebAuthn.setUserVerified", {"authenticatorId": device, "isUserVerified": False})
        click("sign-in", "Some(Dismissed)", "the device could not verify the person")
        chrome.page("WebAuthn.setUserVerified", {"authenticatorId": device, "isUserVerified": True})

    with serving(directory, "accounts.db") as (url, log):
        visit(url)
        click("sign-in", 'Some(Done("visitor 1"))', "the passkey outlives the server")

    with serving(directory, "empty.db") as (url, log):
        visit(url)
        click("sign-in", "Some(Refused(403))", "a passkey that the server does not know")
        check(log()[-1] == "refused: Unknown", f"for that reason: {log()}")
        check(again("/sign-in/finish") == [403, refusal], "it gets the same answer as any other refusal")
        ask("window.PublicKeyCredential = undefined; true")
        click("sign-in", "Some(Unsupported)", "a browser without passkeys says so")
    print("adding a passkey, signing in with it and refusing an answer sent twice passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        chrome = Chrome(Path(work) / "profile")
        try:
            run(chrome, Path(work))
        finally:
            chrome.close()
