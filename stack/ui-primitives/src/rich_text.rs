//! A rich text editor's document, caret and changes: bold, italic, links,
//! headings and lists, with undo.
//!
//! Each change is a method, whatever caused it: a key, a button, a paste or
//! an input method. The renderer says where the caret is with `select`, in
//! lines and characters, and a place that no longer exists is moved to the
//! nearest one that does.
//!
//! Pasted HTML never becomes elements. It is read into the document, which
//! has no room for a script, a handler or a style, and the view is built
//! from the document alone.

mod document;
mod paste;

pub use document::{Document, Kind, Line, Link, Marks, Place, Run};

use crate::part::Part;
use ui::element::{BuildError, Element};

/// How many changes `undo` can take back.
pub const UNDO_STEPS: usize = 200;

/// What the last change was, when the next one like it belongs to the same
/// undo step; for erasing only one that goes on at this place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Going {
    Typing,
    Erasing(Place),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    document: Document,
    anchor: Place,
    head: Place,
}

/// The state of an editor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RichText {
    document: Document,
    /// Where the selection was begun, and where the caret is.
    anchor: Place,
    head: Place,
    /// The marks chosen for what is typed next, with nothing selected.
    chosen: Option<Marks>,
    going: Option<Going>,
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl RichText {
    /// An editor for `document`, the caret at its start.
    pub fn new(document: Document) -> RichText {
        RichText { document, ..RichText::default() }
    }

    /// An editor for a document kept as HTML. Like a paste, it keeps only
    /// what the editor knows.
    pub fn from_html(html: &str) -> RichText {
        RichText::new(paste::read(html))
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Where the selection was begun, and where the caret is.
    pub fn selection(&self) -> (Place, Place) {
        (self.anchor, self.head)
    }

    fn span(&self) -> (Place, Place) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// The person moved the caret or selected something.
    pub fn select(&mut self, anchor: Place, head: Place) {
        let (anchor, head) = (self.document.clamp(anchor), self.document.clamp(head));
        if (anchor, head) != (self.anchor, self.head) {
            (self.anchor, self.head) = (anchor, head);
            self.chosen = None;
            self.going = None;
        }
    }

    /// Does what a person did in the page. `change` is its name and its
    /// places, a line and an offset each, and after a line break its text:
    /// `insert 0 5 0 5\nword`. It is what `ui_web::editable` sends. True when
    /// the caret has to be put at `selection_text` again; a change that is
    /// not one of these does nothing.
    pub fn apply(&mut self, change: &str) -> bool {
        let (head, text) = change.split_once('\n').unwrap_or((change, ""));
        let mut words = head.split(' ');
        let name = words.next().unwrap_or("");
        let Ok(numbers) = words.map(str::parse).collect::<Result<Vec<usize>, _>>() else { return false };
        let (pairs, []) = numbers.as_chunks::<2>() else { return false };
        let places: Vec<Place> = pairs.iter().map(|&[line, offset]| Place::new(line, offset)).collect();
        let [anchor, head, reach @ ..] = &places[..] else { return false };
        let act: &dyn Fn(&mut RichText) = match (name, reach) {
            ("select", []) => {
                self.select(*anchor, *head);
                return false;
            }
            ("insert", []) => &|editor| editor.insert(text),
            ("paste", []) => &|editor| editor.paste(text),
            ("split", []) => &RichText::split,
            ("bold", []) => &RichText::toggle_bold,
            ("italic", []) => &RichText::toggle_italic,
            ("undo", []) => &|editor| _ = editor.undo(),
            ("redo", []) => &|editor| _ = editor.redo(),
            ("back", &[a, b]) => &move |editor| editor.delete_back(a.min(b)),
            ("delete", &[a, b]) => &move |editor| editor.delete(a, b),
            _ => return false,
        };
        self.select(*anchor, *head);
        act(self);
        true
    }

    /// The selection as four numbers, `0 5 0 5`, for the page.
    pub fn selection_text(&self) -> String {
        format!("{} {} {} {}", self.anchor.line, self.anchor.offset, self.head.line, self.head.offset)
    }

    /// The marks of what is typed next, or those that all of the selected
    /// text has: whether to show a toolbar's button as pressed.
    pub fn marks(&self) -> Marks {
        if let Some(marks) = &self.chosen {
            return marks.clone();
        }
        let (from, to) = self.span();
        if from != to {
            let mut all = self.document.marks_between(from, to).into_iter();
            let Some(mut shared) = all.next() else { return Marks::default() };
            for marks in all {
                shared.bold &= marks.bold;
                shared.italic &= marks.italic;
                if shared.link != marks.link {
                    shared.link = None;
                }
            }
            return shared;
        }
        let line = self.document.line(from.line);
        let after = line.marks_at(from.offset);
        let before = from.offset.checked_sub(1).and_then(|at| line.marks_at(at));
        let mut marks = before.or(after).cloned().unwrap_or_default();
        // Typing before or after a link does not make it longer.
        if before.map(|marks| &marks.link) != after.map(|marks| &marks.link) {
            marks.link = None;
        }
        marks
    }

    /// The kind that all of the selected lines have.
    pub fn kind(&self) -> Option<Kind> {
        let (from, to) = self.span();
        let kind = self.document.line(from.line).kind();
        (from.line..=to.line).all(|at| self.document.line(at).kind() == kind).then_some(kind)
    }

    /// Makes a change that `undo` can take back, unless it changes nothing.
    fn change(&mut self, going: Option<Going>, joins: bool, edit: impl FnOnce(&mut RichText)) {
        let before = Step { document: self.document.clone(), anchor: self.anchor, head: self.head };
        edit(self);
        if self.document == before.document {
            return;
        }
        if !joins {
            if self.undo.len() == UNDO_STEPS {
                self.undo.remove(0);
            }
            self.undo.push(before);
        }
        self.redo.clear();
        self.going = going;
    }

    fn caret(&mut self, at: Place) {
        (self.anchor, self.head) = (at, at);
        self.chosen = None;
    }

    /// Text was typed, or came from an input method, in place of what is
    /// selected. A line break in it starts a new line.
    pub fn insert(&mut self, text: &str) {
        let (from, to) = self.span();
        let marks = self.marks();
        let kind = match self.document.line(from.line).kind() {
            list @ (Kind::Bullet | Kind::Numbered) => list,
            _ => Kind::Paragraph,
        };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<Line> = text
            .split('\n')
            .map(|part| {
                let mut line = Line::new(kind);
                line.push(part, &marks);
                line
            })
            .collect();
        // One character after another is typing. More at once is a word that an
        // input method or a correction put in, and a step of its own.
        let typed = lines.len() == 1 && text.chars().nth(1).is_none();
        // A word and the space after it are one step to undo.
        let new_word = !text.starts_with(char::is_whitespace)
            && from.offset.checked_sub(1).is_some_and(|at| {
                self.document.line(from.line).text().chars().nth(at).is_some_and(char::is_whitespace)
            });
        let joins = typed && from == to && !new_word && self.going == Some(Going::Typing);
        self.change(typed.then_some(Going::Typing), joins, |editor| {
            editor.document.remove(from, to);
            let end = editor.document.insert(from, &Document::from_lines(lines));
            editor.caret(end);
            // What was chosen holds until the caret moves.
            editor.chosen = Some(marks);
        });
    }

    /// HTML was pasted or dropped in place of what is selected.
    pub fn paste(&mut self, html: &str) {
        let pasted = paste::read(html);
        if pasted.is_empty() {
            return;
        }
        let (from, to) = self.span();
        self.change(None, false, |editor| {
            editor.document.remove(from, to);
            let end = editor.document.insert(from, &pasted);
            editor.caret(end);
        });
    }

    /// Enter: starts a new line. In an empty item it ends the list, and
    /// after a heading comes a paragraph.
    pub fn split(&mut self) {
        let (from, to) = self.span();
        let line = self.document.line(from.line);
        let kind = line.kind();
        if line.is_empty() && from == to && matches!(kind, Kind::Bullet | Kind::Numbered) {
            return self.change(None, false, |editor| editor.document.line_mut(from.line).kind = Kind::Paragraph);
        }
        self.change(None, false, |editor| {
            editor.document.remove(from, to);
            let at_end = editor.document.line(from.line).len() == from.offset;
            let is_item = matches!(kind, Kind::Bullet | Kind::Numbered);
            let next = if at_end && !is_item { Kind::Paragraph } else { kind };
            let lines = Document::from_lines(vec![Line::default(), Line::new(next)]);
            let end = editor.document.insert(from, &lines);
            editor.caret(end);
        });
    }

    /// Takes out what is between two places, or what is selected if they are
    /// the same. The renderer knows how far a key reaches: a character as
    /// the person sees it, a word or a line.
    pub fn delete(&mut self, from: Place, to: Place) {
        let (from, to) = (self.document.clamp(from), self.document.clamp(to));
        let (from, to) = if from == to { self.span() } else { (from.min(to), from.max(to)) };
        let one_line = from.line == to.line;
        let joins = one_line && matches!(self.going, Some(Going::Erasing(at)) if at == from || at == to);
        self.change(one_line.then_some(Going::Erasing(from)), joins, |editor| {
            editor.document.remove(from, to);
            editor.caret(from);
        });
    }

    /// Backspace, which reaches back to `from`. At the start of a heading or
    /// an item it first makes a paragraph of it.
    pub fn delete_back(&mut self, from: Place) {
        let (start, end) = self.span();
        if start == end && start.offset == 0 && self.document.line(start.line).kind() != Kind::Paragraph {
            return self.change(None, false, |editor| editor.document.line_mut(start.line).kind = Kind::Paragraph);
        }
        self.delete(if start == end { from } else { start }, end);
    }

    /// Makes the selected text bold, or no longer bold if all of it is. With
    /// nothing selected it holds for what is typed next.
    pub fn toggle_bold(&mut self) {
        let bold = !self.marks().bold;
        self.mark(|marks| marks.bold = bold);
    }

    /// As `toggle_bold`, for italic.
    pub fn toggle_italic(&mut self) {
        let italic = !self.marks().italic;
        self.mark(|marks| marks.italic = italic);
    }

    fn mark(&mut self, change: impl Fn(&mut Marks)) {
        let (from, to) = self.span();
        if from == to {
            let mut marks = self.marks();
            change(&mut marks);
            self.chosen = Some(marks);
        } else {
            self.change(None, false, |editor| editor.document.mark(from, to, change));
        }
    }

    /// Makes the selected text lead somewhere, or nowhere. With nothing
    /// selected it changes the whole link the caret is in, if it is in one.
    pub fn set_link(&mut self, link: Option<Link>) {
        let (mut from, mut to) = self.span();
        if from == to {
            let Some(old) = self.marks().link else { return };
            let line = self.document.line(from.line);
            let same = |at: usize| line.marks_at(at).is_some_and(|marks| marks.link.as_ref() == Some(&old));
            while from.offset > 0 && same(from.offset - 1) {
                from.offset -= 1;
            }
            while same(to.offset) {
                to.offset += 1;
            }
        }
        self.chosen = None;
        self.change(None, false, |editor| editor.document.mark(from, to, |marks| marks.link = link.clone()));
    }

    /// Makes the selected lines headings, items or paragraphs. Lines that
    /// all are that already become paragraphs, as with a button that is
    /// pressed twice.
    pub fn set_kind(&mut self, kind: Kind) {
        let kind = if self.kind() == Some(kind) { Kind::Paragraph } else { kind };
        let (from, to) = self.span();
        self.change(None, false, |editor| {
            for at in from.line..=to.line {
                editor.document.line_mut(at).kind = kind;
            }
        });
    }

    /// The field that a person edits, with the lines in it. `id` names it
    /// for the renderer and `label` for a screen reader. Its state is
    /// `empty` or `filled`, for a style that shows a hint.
    pub fn view(&self, id: &str, label: &str) -> Result<Element, BuildError> {
        Part::new("div", "rich-text")
            .attr("id", id)
            .attr("role", "textbox")
            .attr("aria-multiline", "true")
            .attr("aria-label", label)
            .attr("contenteditable", "true")
            .attr("data-state", if self.document.is_empty() { "empty" } else { "filled" })
            .children(self.document.view()?.into_iter().map(Ok))
            .build()
    }

    /// Takes the last change back. False when there is none.
    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else { return false };
        let now = self.go_to(step);
        self.redo.push(now);
        true
    }

    /// Makes the change again that `undo` took back. False when there is
    /// none, as after any other change.
    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else { return false };
        let now = self.go_to(step);
        self.undo.push(now);
        true
    }

    fn go_to(&mut self, step: Step) -> Step {
        let now = Step { document: std::mem::replace(&mut self.document, step.document), anchor: self.anchor, head: self.head };
        self.caret(step.head);
        self.anchor = step.anchor;
        self.going = None;
        now
    }
}
