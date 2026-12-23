//! What a rich text editor holds: lines of text with a kind, and runs of
//! text with marks.
//!
//! Owns: `Document`, its rules, cutting and joining it at a `Place`, and the
//! elements that show it.
//! Never absorbs: the caret, undo (`rich_text`) or reading HTML (`paste`).
//!
//! The rules every document keeps: there is at least one line; no run is
//! empty; two runs side by side differ in their marks; and no text holds a
//! control character other than a tab.

use crate::part::Part;
use std::rc::Rc;
use ui::element::{BuildError, Element};

/// What a line is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Paragraph,
    Heading1,
    Heading2,
    Heading3,
    /// An item of a list with bullets.
    Bullet,
    /// An item of a numbered list.
    Numbered,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Kind::Paragraph => "p",
            Kind::Heading1 => "h1",
            Kind::Heading2 => "h2",
            Kind::Heading3 => "h3",
            Kind::Bullet | Kind::Numbered => "li",
        }
    }

    /// The element around a run of such lines.
    fn list(self) -> Option<&'static str> {
        match self {
            Kind::Bullet => Some("ul"),
            Kind::Numbered => Some("ol"),
            _ => None,
        }
    }
}

/// An address that is safe to follow: `http`, `https`, `mailto`, `tel`, or a
/// path on the app's own site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link(Rc<str>);

impl Link {
    /// `None` for any other address, such as one that runs a script, and for
    /// one with a space or a control character inside it, which a browser
    /// would read past.
    pub fn new(address: &str) -> Option<Link> {
        let address = address.trim_matches(|c: char| c.is_ascii_whitespace());
        if address.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return None;
        }
        let safe = match address.split_once(':') {
            _ if address.starts_with('/') => !address[1..].starts_with(['/', '\\']),
            Some((scheme, rest)) => {
                !rest.is_empty() && ["http", "https", "mailto", "tel"].iter().any(|s| s.eq_ignore_ascii_case(scheme))
            }
            None => false,
        };
        safe.then(|| Link(address.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How a run of text looks and where it leads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub link: Option<Link>,
}

/// Text whose characters all have the same marks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub(super) text: String,
    pub(super) marks: Marks,
}

impl Run {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn marks(&self) -> &Marks {
        &self.marks
    }
}

/// A paragraph, a heading or an item of a list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub(super) kind: Kind,
    runs: Vec<Run>,
}

impl Line {
    pub(super) fn new(kind: Kind) -> Line {
        Line { kind, runs: Vec::new() }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    pub fn text(&self) -> String {
        self.runs.iter().map(Run::text).collect()
    }

    /// Its length in characters.
    pub fn len(&self) -> usize {
        self.runs.iter().map(|run| run.text.chars().count()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// Adds `text` at the end, without the control characters in it.
    pub(super) fn push(&mut self, text: &str, marks: &Marks) {
        let kept = text.chars().filter(|c| *c == '\t' || !c.is_control());
        match self.runs.last_mut() {
            Some(last) if last.marks == *marks => last.text.extend(kept),
            _ => {
                let text: String = kept.collect();
                if !text.is_empty() {
                    self.runs.push(Run { text, marks: marks.clone() });
                }
            }
        }
    }

    fn append(&mut self, other: &Line) {
        for run in &other.runs {
            self.push(&run.text, &run.marks);
        }
    }

    /// The line up to `offset` and the rest of it.
    pub(super) fn cut(&self, offset: usize) -> (Line, Line) {
        let (mut before, mut after) = (Line::new(self.kind), Line::new(self.kind));
        let mut left = offset;
        for run in &self.runs {
            let at = run.text.char_indices().nth(left).map_or(run.text.len(), |(at, _)| at);
            before.push(&run.text[..at], &run.marks);
            after.push(&run.text[at..], &run.marks);
            left = left.saturating_sub(run.text.chars().count());
        }
        (before, after)
    }

    /// The marks of the character at `offset`.
    pub(super) fn marks_at(&self, offset: usize) -> Option<&Marks> {
        let mut left = offset;
        for run in &self.runs {
            let count = run.text.chars().count();
            if left < count {
                return Some(&run.marks);
            }
            left -= count;
        }
        None
    }

    pub(super) fn pop_space(&mut self) {
        if let Some(run) = self.runs.last_mut() {
            run.text.pop();
            if run.text.is_empty() {
                self.runs.pop();
            }
        }
    }

    fn view(&self) -> Result<Element, BuildError> {
        // Spaces count as typed, also two in a row and one at the end.
        let mut line = Part::new(self.kind.tag(), "line").attr("style", "white-space:pre-wrap");
        let mut rest = self.runs.as_slice();
        while let Some(first) = rest.first() {
            let link = &first.marks.link;
            let (same, others) = rest.split_at(rest.iter().take_while(|run| run.marks.link == *link).count());
            rest = others;
            line = match link {
                Some(link) => line.child(
                    Part::new("a", "link")
                        .attr("href", link.as_str())
                        .attr("rel", "noopener noreferrer")
                        .children(same.iter().map(text_view))
                        .build(),
                ),
                None => line.children(same.iter().map(text_view)),
            };
        }
        // An empty line has no height, and no place for a caret.
        if self.runs.is_empty() {
            line = line.child(ui::element::Node::new("br").map(Element::node));
        }
        line.build()
    }
}

fn text_view(run: &Run) -> Result<Element, BuildError> {
    let mut text = Ok(Element::text(&run.text));
    for (tag, marked) in [("em", run.marks.italic), ("strong", run.marks.bold)] {
        if marked {
            text = Part::new(tag, tag).child(text).build();
        }
    }
    text
}

/// A place between two characters: the line, and how many characters of it
/// come before. The order of places is the order of reading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub line: usize,
    pub offset: usize,
}

impl Place {
    pub fn new(line: usize, offset: usize) -> Place {
        Place { line, offset }
    }
}

/// The text of an editor. Lines are shared between copies, so keeping one
/// for undo costs little.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    lines: Vec<Rc<Line>>,
}

impl Default for Document {
    /// One empty paragraph.
    fn default() -> Document {
        Document { lines: vec![Rc::default()] }
    }
}

impl Document {
    pub(super) fn from_lines(lines: Vec<Line>) -> Document {
        if lines.is_empty() { Document::default() } else { Document { lines: lines.into_iter().map(Rc::new).collect() } }
    }

    /// Plain text, a paragraph for each line of it.
    pub fn from_text(text: &str) -> Document {
        let paragraph = |text| {
            let mut line = Line::default();
            line.push(text, &Marks::default());
            line
        };
        Document::from_lines(text.lines().map(paragraph).collect())
    }

    /// Its lines, never none.
    pub fn lines(&self) -> impl ExactSizeIterator<Item = &Line> {
        self.lines.iter().map(|line| &**line)
    }

    /// Whether it has no text: one empty line, of any kind.
    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    /// Its text without marks, a line break between two lines.
    pub fn text(&self) -> String {
        self.lines.iter().map(|line| line.text()).collect::<Vec<_>>().join("\n")
    }

    pub(super) fn line(&self, at: usize) -> &Line {
        &self.lines[at]
    }

    pub(super) fn line_mut(&mut self, at: usize) -> &mut Line {
        Rc::make_mut(&mut self.lines[at])
    }

    /// The nearest place there is.
    pub(super) fn clamp(&self, place: Place) -> Place {
        match self.lines.get(place.line) {
            Some(line) => Place { offset: place.offset.min(line.len()), ..place },
            None => self.end(),
        }
    }

    pub(super) fn end(&self) -> Place {
        let last = self.lines.len() - 1;
        Place { line: last, offset: self.lines[last].len() }
    }

    /// Takes out what is between two places and joins what is left.
    pub(super) fn remove(&mut self, from: Place, to: Place) {
        let (mut joined, _) = self.lines[from.line].cut(from.offset);
        let (_, rest) = self.lines[to.line].cut(to.offset);
        // Removing an empty line above a heading leaves the heading one.
        if self.lines[from.line].is_empty() {
            joined.kind = rest.kind;
        }
        joined.append(&rest);
        self.lines.splice(from.line..=to.line, [Rc::new(joined)]);
    }

    /// Puts `other` in at a place, and gives the place after it.
    pub(super) fn insert(&mut self, at: Place, other: &Document) -> Place {
        let (mut first, rest) = self.lines[at.line].cut(at.offset);
        let mut lines = other.lines.iter().map(|line| (**line).clone()).collect::<Vec<_>>();
        if first.is_empty() && rest.is_empty() && lines[0].kind != Kind::Paragraph {
            first.kind = lines[0].kind;
        }
        first.append(&lines[0]);
        lines[0] = first;
        let last = lines.len() - 1;
        let end = Place { line: at.line + last, offset: lines[last].len() };
        lines[last].append(&rest);
        self.lines.splice(at.line..=at.line, lines.into_iter().map(Rc::new));
        end
    }

    /// Changes the marks of the text between two places.
    pub(super) fn mark(&mut self, from: Place, to: Place, change: impl Fn(&mut Marks)) {
        for at in from.line..=to.line {
            let end = if at == to.line { to.offset } else { self.lines[at].len() };
            let start = if at == from.line { from.offset } else { 0 };
            let (head, tail) = self.lines[at].cut(end);
            let (mut line, middle) = head.cut(start);
            for run in &middle.runs {
                let mut marks = run.marks.clone();
                change(&mut marks);
                line.push(&run.text, &marks);
            }
            line.append(&tail);
            self.lines[at] = Rc::new(line);
        }
    }

    /// The marks of each run between two places, in order.
    pub(super) fn marks_between(&self, from: Place, to: Place) -> Vec<Marks> {
        let mut marks = Vec::new();
        for at in from.line..=to.line {
            let end = if at == to.line { to.offset } else { self.lines[at].len() };
            let start = if at == from.line { from.offset } else { 0 };
            let (_, middle) = self.lines[at].cut(end).0.cut(start);
            marks.extend(middle.runs.into_iter().map(|run| run.marks));
        }
        marks
    }

    /// The elements that show it: paragraphs, headings and lists. Text and
    /// addresses are the only things in them that came from outside.
    pub fn view(&self) -> Result<Vec<Element>, BuildError> {
        let mut out = Vec::new();
        for lines in self.lines.chunk_by(|a, b| a.kind == b.kind && a.kind.list().is_some()) {
            let views = lines.iter().map(|line| line.view());
            match lines[0].kind.list() {
                Some(list) => out.push(Part::new(list, "list").children(views).build()?),
                None => out.extend(views.collect::<Result<Vec<_>, _>>()?),
            }
        }
        Ok(out)
    }
}
