//! Let a person edit rich text in the page: tell the app what they type,
//! paste, erase and select, over `script`. Issue #1458.
//!
//! Owns: the snippet that turns the browser's editing events into changes,
//! and that puts the caret where the app says.
//! Never absorbs: the text itself, its rules and its undo, which are
//! `ui_primitives::rich_text`'s, or the elements, which the app's view makes.
//!
//! The browser changes nothing by itself: each change is stopped, sent to
//! the app, and comes back as a new view. An input method is the exception,
//! for it cannot be stopped. What it writes stays in the page until it is
//! done; then the snippet puts the page back as the app made it and sends
//! the difference as one change.

use crate::js::Answer;
use crate::script::{ScriptError, post, run};
use json::{Value, quote};

// A place is a line (the elements of LINES, in order) and the characters
// before it, counted as Rust counts them. A change is its name, the places
// where the selection starts and ends, for `delete` and `back` also how far
// the key reaches, and after a line break the text.
const SNIPPET: &str = r#"
const {signal} = channel;
if (signal.aborted) return;
const LINES = 'p,h1,h2,h3,li';
const mac = /Mac|iP/.test(navigator.platform);
const field = () => document.getElementById(id);
const count = text => { let n = 0; for (const _ of text) n++; return n; };
// The selection that the app knows of, and, while the browser edits by
// itself, the page as it was before.
let told = '', before = null;

const place = (root, node, offset) => {
    const lines = [...root.querySelectorAll(LINES)];
    const range = document.createRange();
    let line = lines.findIndex(line => line.contains(node));
    if (line < 0) {
        // Between two lines, or outside all of them.
        range.setStart(node, offset);
        line = lines.findIndex(line => range.comparePoint(line, 0) >= 0);
        if (line >= 0) return [line, 0];
        line = lines.length - 1;
        return [line, count(lines[line]?.textContent ?? '')];
    }
    range.selectNodeContents(lines[line]);
    range.setEnd(node, offset);
    return [line, count(range.toString())];
};
const selected = root => {
    const {anchorNode, anchorOffset, focusNode, focusOffset} = getSelection();
    if (!root.contains(anchorNode) || !root.contains(focusNode)) return null;
    return [...place(root, anchorNode, anchorOffset), ...place(root, focusNode, focusOffset)];
};
const point = (root, line, offset) => {
    const element = root.querySelectorAll(LINES)[line];
    if (!element) return [root, 0];
    const texts = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
    for (let text; text = texts.nextNode();) {
        let at = 0;
        for (const character of text.data) {
            if (!offset) break;
            at += character.length;
            offset--;
        }
        if (!offset) return [text, at];
    }
    return [element, 0];
};
const put = (root, places) => {
    told = places.join(' ');
    if (!root.contains(document.activeElement)) root.focus({preventScroll: true});
    getSelection().setBaseAndExtent(...point(root, places[0], places[1]), ...point(root, places[2], places[3]));
};
// A browser keeps the caret in sight only when it moved it itself.
const reveal = root => {
    const {focusNode, focusOffset} = getSelection();
    const range = document.createRange();
    range.setStart(focusNode, focusOffset);
    const line = focusNode.nodeType === 1 ? focusNode : focusNode.parentElement;
    for (let box = root; box; box = box.parentElement) {
        const page = box === document.scrollingElement;
        if (!page && (box.scrollHeight <= box.clientHeight || getComputedStyle(box).overflowY === 'visible')) continue;
        const caret = range.getClientRects()[0] ?? line.getBoundingClientRect();
        const {top, bottom} = page ? {top: 0, bottom: innerHeight} : box.getBoundingClientRect();
        box.scrollTop += Math.min(0, caret.top - top) || Math.max(0, caret.bottom - bottom);
    }
};
const send = (kind, places, text = '') => {
    told = places.slice(0, 4).join(' ');
    channel.send(kind + ' ' + places.join(' ') + '\n' + text);
};
channel.onmessage = places => {
    const root = field();
    if (!root || before) return;
    put(root, places.split(' ').map(Number));
    reveal(root);
};

const written = root => {
    const nodes = document.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
    let text = '', first = true;
    for (let node; node = nodes.nextNode();) {
        if (node.nodeType === 3) text += node.data;
        else if (node.matches(LINES)) {
            if (!first) text += '\n';
            first = false;
        }
    }
    return [...text];
};
const remember = root => {
    const nodes = [], all = document.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
    for (let node = root; node; node = all.nextNode()) nodes.push([node, [...node.childNodes], node.data]);
    before = {root, nodes, text: written(root)};
};
const settle = () => {
    const {root, nodes, text: was} = before;
    before = null;
    if (root !== field()) return;
    const now = written(root), caret = selected(root);
    for (const [node, children, data] of nodes) {
        if (data !== undefined) {
            if (node.data !== data) node.data = data;
        } else if (children.length !== node.childNodes.length || children.some((child, at) => child !== node.childNodes[at])) {
            node.replaceChildren(...children);
        }
    }
    const lines = now.join('').split('\n').map(count);
    const after = caret ? lines.slice(caret[2]).reduce((sum, length) => sum + length + 1, -1) - caret[3] : 0;
    // What is new ends at the caret, also when the same letters stand before.
    let end = 0, start = 0;
    while (end < after && end < was.length && now.at(-1 - end) === was.at(-1 - end)) end++;
    while (start < Math.min(now.length, was.length) - end && now[start] === was[start]) start++;
    const at = offset => {
        const lines = was.slice(0, offset).join('').split('\n');
        return [lines.length - 1, count(lines.at(-1))];
    };
    const text = now.slice(start, now.length - end).join('');
    if (text || start + end < was.length) send('insert', [...at(start), ...at(was.length - end)], text);
};

// How far a key that erases reaches: the browser knows words and lines, and
// letters made of several characters.
const reach = (root, kind, places, [range]) => {
    if (range && !range.collapsed && root.contains(range.startContainer) && root.contains(range.endContainer)) {
        return [...place(root, range.startContainer, range.startOffset), ...place(root, range.endContainer, range.endOffset)];
    }
    const selection = getSelection();
    if (selection.isCollapsed) {
        const unit = /Word/.test(kind) ? 'word' : /Line/.test(kind) ? 'lineboundary' : 'character';
        selection.modify('extend', kind.endsWith('Backward') ? 'backward' : 'forward', unit);
    }
    // What the app answers puts the selection back.
    return selected(root) ?? places;
};
const PLAIN = {
    insertParagraph: 'split', insertLineBreak: 'split', historyUndo: 'undo', historyRedo: 'redo',
    formatBold: 'bold', formatItalic: 'italic',
};
const inside = event => { const root = field(); return root?.contains(event.target) ? root : null; };
const listen = (name, heard) => document.addEventListener(name, event => {
    const root = inside(event);
    if (root) heard(event, root);
}, {signal});

listen('beforeinput', (event, root) => {
    if (before) return;
    if (!event.cancelable) return remember(root);
    event.preventDefault();
    const kind = event.inputType, ranges = event.getTargetRanges(), places = selected(root);
    if (!places) return;
    const data = type => event.dataTransfer?.getData(type) ?? '';
    if (PLAIN[kind]) send(PLAIN[kind], places);
    else if (kind.startsWith('delete')) {
        send(kind.endsWith('Backward') ? 'back' : 'delete', [...places, ...reach(root, kind, places, ranges)]);
    } else if (kind.startsWith('insert')) {
        const [range] = ranges;
        const over = range && root.contains(range.startContainer) && root.contains(range.endContainer)
            ? [...place(root, range.startContainer, range.startOffset), ...place(root, range.endContainer, range.endOffset)]
            : places;
        const html = /Paste|Drop/.test(kind) && data('text/html');
        if (html) send('paste', over, html);
        else send('insert', over, event.data ?? data('text/plain'));
    }
});
listen('input', () => { if (before && !before.composing) settle(); });
listen('compositionstart', (_, root) => {
    if (!before) remember(root);
    before.composing = true;
});
listen('compositionend', () => { if (before) settle(); });
// It undoes only what it did itself, so these keys do nothing by themselves.
listen('keydown', (event, root) => {
    if (before || event.isComposing || event.altKey || !(mac ? event.metaKey : event.ctrlKey)) return;
    const key = event.key.toLowerCase();
    const kind = key === 'z' ? (event.shiftKey ? 'redo' : 'undo') : key === 'y' && !mac && 'redo';
    const places = kind && selected(root);
    if (!places) return;
    event.preventDefault();
    send(kind, places);
});
// Text dragged inside the field would come and go as two changes.
listen('dragstart', event => event.preventDefault());
document.addEventListener('selectionchange', () => {
    const root = field(), places = !before && root && selected(root);
    if (places && places.join(' ') !== told) send('select', places);
}, {signal});
await new Promise(done => signal.addEventListener('abort', done));"#;

/// Listens to the field whose `id` this is, now and whenever it is shown.
/// Call it once, as the app starts. Each change comes on `channel`; give
/// what `read` makes of it to `ui_primitives::rich_text::RichText::apply`.
pub fn listen(channel: &str, id: &str) -> Result<(), ScriptError> {
    let mut code = String::from("const id = ");
    quote(id, &mut code);
    code.push(';');
    run(channel, &(code + SNIPPET))
}

/// Puts the caret, and the focus, where `selection` says, once the view has
/// changed: `RichText::selection_text`, after a change or a button.
pub fn select(channel: &str, selection: &str) -> Result<(), ScriptError> {
    post(channel, Value::String(selection.to_owned()))
}

/// Reads the detail of a custom event on the channel: a change that the
/// person made. `None` when it is not one that `listen` sends.
pub fn read(detail: &str) -> Option<String> {
    match Answer::read(detail)? {
        Answer::Message(change) => change.as_str().map(str::to_owned),
        Answer::Done(_) | Answer::Failed(_) => None,
    }
}
