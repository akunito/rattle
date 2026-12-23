# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Write a note in Chrome: type, select, press the toolbar, undo, drop and
paste hostile HTML, and write with an input method. After every step the page
must show exactly the HTML that the app's own document gives."""

import base64
import json
from pathlib import Path
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE.parent / "ui-web")]

from build import build
from chrome import Chrome

MAC = sys.platform == "darwin"
# On a Mac the system, not the browser, knows what these keys do.
KEYS = {
    "Enter": (13, "\r", None), "Backspace": (8, "", "deleteBackward"), "Delete": (46, "", "deleteForward"),
    "ArrowLeft": (37, "", "moveLeft"), "ArrowRight": (39, "", "moveRight"),
}
# The page and the document, as text without what is the same in every line.
PLAIN = """
window.plain = html => html.replace(/ (data-part|style|rel)="[^"]*"/g, "");
window.shown = () => {
    const page = plain(document.getElementById("note").innerHTML), saved = plain(document.getElementById("saved").textContent);
    return page === saved ? page : "the page shows " + page + " and the document holds " + saved;
};
window.errors = [];
window.ran = 0;
document.addEventListener("edit", event => event.detail.error && errors.push(event.detail.error), true);
window.addEventListener("error", event => errors.push(event.message));
"""
CARET = "document.getElementById('at').textContent"


def check(ok, what):
    if not ok:
        raise SystemExit("FAIL " + what)


class Note:
    def __init__(self, chrome):
        self.chrome = chrome
        self.ask = chrome.evaluate

    def key(self, name, modifiers=0):
        code, text, command = KEYS.get(name) or (ord(name.upper()), name if modifiers == 0 else "", None)
        event = {"key": name, "windowsVirtualKeyCode": code, "nativeVirtualKeyCode": code, "modifiers": modifiers}
        down = dict(event, type="keyDown" if text else "rawKeyDown", text=text)
        if MAC and command:
            down["commands"] = [command]
        self.chrome.page("Input.dispatchKeyEvent", down)
        self.chrome.page("Input.dispatchKeyEvent", dict(event, type="keyUp"))

    def type(self, text):
        for character in text:
            self.key("Enter" if character == "\n" else character)

    def shortcut(self, key, shift=False):
        self.key(key, (4 if MAC else 2) | (8 if shift else 0))

    def press(self, button):
        self.ask(f"document.getElementById({button!r}).focus(); document.getElementById({button!r}).click()")

    def select(self, line, start, end):
        """Selects from character `start` to `end` of a line, as a mouse does."""
        self.ask("""((line, start, end) => {
            const point = at => {
                const texts = document.createTreeWalker(document.querySelectorAll("#note :is(p,h1,h2,h3,li)")[line], NodeFilter.SHOW_TEXT);
                let text = texts.nextNode();
                for (; at > text.length; text = texts.nextNode()) at -= text.length;
                return [text, at];
            };
            getSelection().setBaseAndExtent(...point(start), ...point(end));
        })(%d, %d, %d)""" % (line, start, end))
        self.at(f"{line} {start} {line} {end}")

    def compose(self, *steps, end=None):
        """An input method shows each step in turn, then puts in `end`."""
        for step in steps:
            self.chrome.page("Input.imeSetComposition", {"text": step, "selectionStart": len(step), "selectionEnd": len(step)})
        if end is not None:
            self.chrome.page("Input.insertText", {"text": end})

    def drop(self, html, x, y):
        data = {"items": [{"mimeType": "text/html", "data": html}, {"mimeType": "text/plain", "data": "plain"}], "dragOperationsMask": 1}
        for kind in ("dragEnter", "dragOver", "drop"):
            self.chrome.page("Input.dispatchDragEvent", {"type": kind, "x": x, "y": y, "data": data})

    def paste(self, html, text=""):
        """Hands over what a paste does. The real clipboard is the person's."""
        self.ask("""((html, text) => {
            const dataTransfer = new DataTransfer();
            if (html) dataTransfer.setData("text/html", html);
            dataTransfer.setData("text/plain", text);
            document.getElementById("note").dispatchEvent(new InputEvent("beforeinput",
                {inputType: "insertFromPaste", dataTransfer, bubbles: true, cancelable: true}));
        })(%s, %s)""" % (json.dumps(html), json.dumps(text)))

    def shows(self, want, what):
        self.chrome.wait("shown()", want, what)

    def at(self, want, what="the caret"):
        self.chrome.wait(CARET, want, what)

    def empty(self):
        self.ask("""(() => { document.getElementById("note").focus(); getSelection().selectAllChildren(document.getElementById("note")); })()""")
        self.key("Backspace")
        self.press("heading")
        if self.ask("document.getElementById('heading').ariaPressed") == "true":
            self.press("heading")
        self.shows("<p><br></p>", "the note is empty again")


def typing(note):
    note.type("Hello wold\nTwo")
    note.shows("<p>Hello wold</p><p>Two</p>", "typing")
    note.at("1 3 1 3")
    note.select(0, 8, 8)
    note.key("Backspace")
    note.type("or")
    note.shows("<p>Hello world</p><p>Two</p>", "typing in the middle")
    note.key("ArrowRight")
    note.key("Delete")
    note.shows("<p>Hello worl</p><p>Two</p>", "Delete takes the letter after the caret")
    note.select(1, 0, 0)
    note.key("Backspace")
    note.shows("<p>Hello worlTwo</p>", "Backspace at the start joins two lines")
    note.at("0 10 0 10")
    note.key("Enter")
    note.shows("<p>Hello worl</p><p>Two</p>", "and Enter parts them")
    # A letter of several characters goes as one.
    note.compose(end="👩‍👩‍👧")
    note.shows("<p>Hello worl</p><p>👩‍👩‍👧Two</p>", "a picture made of five characters")
    note.key("Backspace")
    note.shows("<p>Hello worl</p><p>Two</p>", "goes at one press")
    note.type("  x")
    note.shows("<p>Hello worl</p><p>  xTwo</p>", "two spaces are two")


def undo(note):
    note.type("one two")
    note.shortcut("z")
    note.shows("<p>one </p>", "undo takes back a word")
    note.shortcut("z")
    note.shows("<p><br></p>", "and the one before")
    note.shortcut("z", shift=True)
    note.shows("<p>one </p>", "redo brings a word back")
    note.press("redo")
    note.shows("<p>one two</p>", "so does the button")
    note.type("!")
    note.shows("<p>one two!</p>", "the caret is back in the text")
    note.press("undo")
    note.shows("<p>one two</p>", "undo by the button")


def marks(note):
    note.type("one two three")
    note.select(0, 4, 7)
    note.shortcut("b")
    note.shows("<p>one <strong>two</strong> three</p>", "a shortcut makes it bold")
    note.at("0 4 0 7", "what was selected still is")
    note.press("italic")
    note.shows("<p>one <strong><em>two</em></strong> three</p>", "a button makes it italic")
    note.shortcut("i")
    note.shows("<p>one <strong>two</strong> three</p>", "and a shortcut takes that back")
    # A selection made backwards, over the end of the bold text.
    note.select(0, 9, 5)
    note.press("link")
    note.shows('<p>one <strong>t</strong><a href="https://example.org/a?b&amp;c"><strong>wo</strong> t</a>hree</p>', "a link")
    note.press("unlink")
    note.shows("<p>one <strong>two</strong> three</p>", "and no link")
    note.select(0, 13, 13)
    note.press("bold")
    note.type("x")
    note.press("bold")
    note.type("y")
    note.shows("<p>one <strong>two</strong> three<strong>x</strong>y</p>", "a mark chosen for what comes next")


def lines(note):
    note.press("heading")
    note.type("Title\nitem")
    note.press("bullet")
    note.type("\nmore\n\nend")
    note.shows("<h1>Title</h1><ul><li>item</li><li>more</li></ul><p>end</p>", "a heading and a list")
    note.select(1, 0, 0)
    note.key("Backspace")
    note.shows("<h1>Title</h1><p>item</p><ul><li>more</li></ul><p>end</p>", "Backspace ends an item first")
    # The browser keeps the caret in sight in a field that scrolls.
    note.ask("document.getElementById('note').style.cssText = 'height: 80px; overflow: auto'")
    note.select(3, 3, 3)
    note.type("\n" * 9 + "last")
    note.chrome.wait("""(() => {
        const field = document.getElementById("note").getBoundingClientRect(), line = document.querySelector("#note > :last-child").getBoundingClientRect();
        return line.bottom <= field.bottom + 1 && line.top >= field.top;
    })()""", True, "the line being written is in sight")


def hostile(note):
    html = """<style>*{display:none}</style><h2 onclick="ran++">T</h2><p id=x style="position:fixed;color:red">a
        <img src=x onerror="ran++"><svg onload="ran++"><script>ran++</script></svg><b onmouseover="ran++">b</b>
        <a href="javascript:ran++">c</a> <a href="/ok" target=_top onclick="ran++">d</a></p><script>ran++</script>
        <iframe srcdoc="<script>parent.ran++</script>"></iframe><form action=/x><input autofocus onfocus="ran++"></form>"""
    want = '<h2>T</h2><p>a <strong>b</strong> c <a href="/ok">d</a></p>'
    note.paste(html)
    note.shows(want, "a paste keeps text, headings, bold and safe links")
    note.empty()
    x, y = note.ask("(({x, y}) => [x + 20, y + 10])(document.querySelector('#note > p').getBoundingClientRect())")
    note.drop(html, x, y)
    note.shows(want, "and so does a drop")
    links = note.ask("[...document.querySelectorAll('#note *')].flatMap(e => e.getAttributeNames()).sort().filter((a, i, all) => a !== all[i - 1]).join()")
    check(links == "data-part,href,rel,style", f"no other attribute is in the field: {links}")
    note.empty()
    note.paste("", "<b>1</b>\n2")
    note.shows("<p>&lt;b&gt;1&lt;/b&gt;</p><p>2</p>", "plain text stays plain")
    check(note.ask("ran") == 0, "nothing that was pasted ran")


def input_method(note):
    note.compose("に", "にほ", "日本", end="日本")
    note.shows("<p>日本</p>", "an input method writes in an empty line")
    note.at("0 2 0 2")
    note.compose("ご", "語", end="語")
    note.shows("<p>日本語</p>", "and after what is there")
    note.press("undo")
    note.shows("<p>日本</p>", "each time is a step to undo")
    note.press("redo")
    # In the middle, between letters that are the same.
    note.empty()
    note.type("aa bb")
    note.select(0, 1, 1)
    note.compose("a", "aa", end="aa")
    note.shows("<p>aaaa bb</p>", "the same letters")
    note.at("0 3 0 3", "the caret is after the new ones")
    note.select(0, 5, 7)
    note.press("bold")
    note.select(0, 6, 6)
    note.compose("é", end="é")
    note.shows("<p>aaaa <strong>béb</strong></p>", "inside bold text it is bold")
    # In place of what is selected, also over two lines.
    note.select(0, 2, 6)
    note.compose("ñ", end="ñ")
    note.shows("<p>aañ<strong>éb</strong></p>", "in place of a selection")
    note.type("\nx")
    note.ask("getSelection().selectAllChildren(document.getElementById('note'))")
    note.compose("好", end="好")
    note.shows("<p>好</p>", "in place of everything")
    # A mark chosen before it, and one chosen while it is at work.
    note.type("abc")
    note.select(0, 2, 2)
    note.press("bold")
    note.compose("i", "is", end="iß")
    note.shows("<p>好a<strong>iß</strong>bc</p>", "the mark chosen before holds")
    note.press("undo")
    note.compose("i")
    note.ask("document.getElementById('bold').click()")
    note.compose("is", end="ist")
    note.shows("<p>好a<strong>ist</strong>bc</p>", "a button does not end it")
    note.press("undo")
    note.select(0, 1, 4)
    note.key("Backspace")
    # Given up halfway, it leaves the text and the caret as they were.
    note.compose("w", "wo")
    note.compose("")
    note.shows("<p>好</p>", "an input method that gives up")
    note.type("!")
    note.shows("<p>好!</p>", "typing goes on")


def unstoppable(note):
    """Some keyboards change the page and only tell it: this does the same."""
    change = """((inputType, change) => {
        const field = document.getElementById("note"), tell = (name, cancelable) =>
            field.dispatchEvent(new InputEvent(name, {inputType, bubbles: true, cancelable}));
        if (!tell("beforeinput", false)) return;
        change(field);
        tell("input", false);
    })"""
    note.type("o🙂ne\ntwo")
    note.select(0, 1, 1)
    note.ask(change + "('insertText', field => { field.firstChild.firstChild.data = 'o🙂oh ne'; getSelection().collapse(field.firstChild.firstChild, 6); })")
    note.shows("<p>o🙂oh ne</p><p>two</p>", "a word that could not be stopped")
    note.at("0 5 0 5")
    note.ask(change + "('deleteContentBackward', field => field.lastChild.remove())")
    note.shows("<p>o🙂oh ne</p>", "nor could this line's end")
    note.press("undo")
    note.shows("<p>o🙂oh ne</p><p>two</p>", "both can be undone")
    # Or they do not say how far a key reaches.
    tell = """((inputType, line, at) => {
        getSelection().collapse(document.querySelectorAll("#note > p")[line].firstChild, at);
        document.getElementById("note").dispatchEvent(new InputEvent("beforeinput", {inputType, bubbles: true, cancelable: true}));
    })"""
    note.ask(tell + "('deleteWordBackward', 0, 8)")
    note.shows("<p>o🙂oh </p><p>two</p>", "a word back")
    note.ask(tell + "('deleteContentForward', 0, 0)")
    note.shows("<p>🙂oh </p><p>two</p>", "a letter on")
    note.ask(tell + "('deleteSoftLineForward', 1, 1)")
    note.shows("<p>🙂oh </p><p>t</p>", "to the end of the line")
    note.ask(tell + "('deleteContentBackward', 1, 0)")
    note.shows("<p>🙂oh t</p>", "and over its start")
    stopped = note.ask("!document.querySelector('#note > p').dispatchEvent(new DragEvent('dragstart', {bubbles: true, cancelable: true}))")
    check(stopped, "text is not dragged about inside the field")


def run(directory):
    wasm = directory / "rich_text.wasm"
    build(HERE / "examples/rich_text.rs", wasm, also=["datetime", "ui-primitives"])
    page = directory / "rich_text.html"
    page.write_text(f"""<!doctype html><meta charset="utf-8"><main></main><script>{PLAIN}</script><script type="module">
{(HERE.parent / 'ui-web/src/ui.js').read_text(encoding='utf-8')}
const wasm = Uint8Array.from(atob("{base64.b64encode(wasm.read_bytes()).decode()}"), c => c.charCodeAt(0));
mount(document.querySelector("main"), new WebAssembly.Instance(new WebAssembly.Module(wasm)).exports);
document.getElementById("start").click();
document.getElementById("note").focus();
</script>""", encoding="utf-8")
    chrome = Chrome(directory / "profile")
    try:
        for part in (typing, undo, marks, lines, hostile, input_method, unstoppable):
            chrome.page("Page.navigate", {"url": page.as_uri()})
            chrome.wait("document.activeElement?.id", "note", "the app starts")
            part(Note(chrome))
            errors = chrome.evaluate("errors.join('; ')")
            check(errors == "", f"{part.__name__}: {errors}")
    finally:
        chrome.close()
    print("typing, undo, marks, lists, hostile HTML and an input method passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        run(Path(work))
