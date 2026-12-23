//! Reads HTML into a document, keeping only what an editor knows.
//!
//! Owns: a forgiving HTML reader that looks at tags one after the other,
//! without calling itself, so no depth of tags can use up the stack.
//! Never absorbs: what is allowed as a link (`document`).
//!
//! What it keeps: text, lines, headings, lists, bold, italic and safe links,
//! from tags or from the styles other editors write. Everything else is
//! dropped by never being asked about: there is no list of what is harmful.

use super::document::{Document, Kind, Line, Link, Marks};

/// Tags that have no content.
const VOID: [&str; 14] =
    ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

/// Tags whose content is not HTML: it ends at their own closing tag only.
const RAW: [&str; 8] = ["script", "style", "title", "textarea", "iframe", "noembed", "noframes", "xmp"];

/// Tags whose content is not text of the page.
const HIDDEN: [&str; 11] =
    ["head", "template", "noscript", "object", "svg", "math", "select", "datalist", "audio", "video", "canvas"];

/// Tags that start and end a line.
const BLOCKS: [&str; 38] = [
    "address", "article", "aside", "blockquote", "body", "caption", "center", "dd", "details", "dialog", "div", "dl", "dt",
    "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "li", "main",
    "nav", "ol", "p", "pre", "section", "table", "td", "th", "tr", "ul",
];

/// Open tags beyond this many are read as if they were not there.
const DEEPEST: usize = 512;

/// What holds for the text inside a tag.
#[derive(Clone, Default)]
struct Inside {
    marks: Marks,
    kind: Kind,
    /// The nearest list's items.
    list: Option<Kind>,
    /// Spaces and line breaks count, as in `pre`.
    spaces: bool,
    hidden: bool,
}

struct Reader<'a> {
    rest: &'a str,
    open: Vec<(String, Inside)>,
    lines: Vec<Line>,
    /// The line being read, once it has begun.
    line: Option<Line>,
    /// Its last character is a space that goes if the line ends here.
    loose_space: bool,
}

pub(super) fn read(html: &str) -> Document {
    let mut reader = Reader { rest: html, open: Vec::new(), lines: Vec::new(), line: None, loose_space: false };
    while !reader.rest.is_empty() {
        reader.step();
    }
    reader.end_line();
    Document::from_lines(reader.lines)
}

impl Reader<'_> {
    fn inside(&self) -> Inside {
        self.open.last().map(|(_, inside)| inside.clone()).unwrap_or_default()
    }

    fn step(&mut self) {
        let Some(tag) = self.rest.strip_prefix('<') else {
            let text = self.take_until("<");
            let text = decode(text);
            return self.text(&text);
        };
        let after = tag.trim_start_matches('/');
        if tag.starts_with("!--") {
            self.rest = &tag["!".len()..];
            self.take_until("-->");
            self.skip("-->".len());
        } else if tag.starts_with(['!', '?']) || (tag.starts_with('/') && !starts_with_letter(after)) {
            self.take_until(">");
            self.skip(1);
        } else if let Some(name) = tag.strip_prefix('/') {
            self.rest = name;
            let name = self.name();
            self.take_until(">");
            self.skip(1);
            self.close(&name);
        } else if starts_with_letter(tag) {
            self.rest = tag;
            let name = self.name();
            self.open(name);
        } else {
            self.rest = tag;
            self.text("<");
        }
    }

    /// The text before `end`, or all of it, and moves on to there.
    fn take_until(&mut self, end: &str) -> &str {
        let (taken, rest) = self.rest.split_at(self.rest.find(end).unwrap_or(self.rest.len()));
        self.rest = rest;
        taken
    }

    fn skip(&mut self, bytes: usize) {
        self.rest = self.rest.get(bytes..).unwrap_or("");
    }

    fn name(&mut self) -> String {
        let end = self.rest.find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>')).unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(end);
        self.rest = rest;
        name.to_ascii_lowercase()
    }

    /// The next attribute of the tag being read, or `None` after its end.
    fn attribute(&mut self) -> Option<(String, String)> {
        self.rest = self.rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if self.rest.is_empty() || self.rest.starts_with('>') {
            self.skip(1);
            return None;
        }
        // A name may start with `=`, so that every turn takes something.
        let end = |c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>' | '=');
        let first = self.rest.chars().next().map_or(0, char::len_utf8);
        let (name, rest) = self.rest.split_at(self.rest[first..].find(end).map_or(self.rest.len(), |at| at + first));
        let name = name.to_ascii_lowercase();
        self.rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let Some(value) = self.rest.strip_prefix('=') else { return Some((name, String::new())) };
        self.rest = value.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let value = match self.rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                self.skip(1);
                let value = decode(self.take_until(if quote == '"' { "\"" } else { "'" }));
                self.skip(1);
                value
            }
            _ => {
                let end = self.rest.find(|c: char| c.is_ascii_whitespace() || c == '>').unwrap_or(self.rest.len());
                let (value, rest) = self.rest.split_at(end);
                self.rest = rest;
                decode(value)
            }
        };
        Some((name, value))
    }

    fn open(&mut self, name: String) {
        // An item ends the one before it, up to the list they are in.
        if name == "li" {
            let from = self.open.iter().rposition(|(open, _)| open == "ul" || open == "ol").map_or(0, |at| at + 1);
            if let Some(at) = self.open[from..].iter().position(|(open, _)| open == "li") {
                self.open.truncate(from + at);
            }
        }
        let mut inside = self.inside();
        match name.as_str() {
            "b" | "strong" => inside.marks.bold = true,
            "i" | "em" => inside.marks.italic = true,
            "h1" => inside.kind = Kind::Heading1,
            "h2" => inside.kind = Kind::Heading2,
            "h3" | "h4" | "h5" | "h6" => inside.kind = Kind::Heading3,
            "ul" => inside.list = Some(Kind::Bullet),
            "ol" => inside.list = Some(Kind::Numbered),
            "li" => inside.kind = inside.list.unwrap_or(Kind::Bullet),
            "pre" => inside.spaces = true,
            _ => {}
        }
        let (mut linked, mut styled) = (false, false);
        while let Some((attribute, value)) = self.attribute() {
            match attribute.as_str() {
                // As in a browser, the first of two alike counts.
                "href" if name == "a" && !linked => {
                    linked = true;
                    inside.marks.link = Link::new(&value);
                }
                "style" if !styled => {
                    styled = true;
                    style(&value, &mut inside);
                }
                "hidden" => inside.hidden = true,
                _ => {}
            }
        }
        if BLOCKS.contains(&name.as_str()) {
            self.end_line();
        }
        if name == "br" && !inside.hidden {
            self.begin_line(&inside);
            self.end_line();
        }
        if RAW.contains(&name.as_str()) {
            self.skip_raw(&name);
        } else if !VOID.contains(&name.as_str()) && self.open.len() < DEEPEST {
            inside.hidden |= HIDDEN.contains(&name.as_str());
            self.open.push((name, inside));
        }
    }

    fn close(&mut self, name: &str) {
        if BLOCKS.contains(&name) {
            self.end_line();
        }
        if let Some(at) = self.open.iter().rposition(|(open, _)| open == name) {
            self.open.truncate(at);
        }
    }

    /// Moves past `</name` and the rest of that tag.
    fn skip_raw(&mut self, name: &str) {
        loop {
            self.take_until("</");
            if self.rest.is_empty() {
                return;
            }
            self.skip(2);
            let after = self.rest.get(..name.len()).filter(|found| found.eq_ignore_ascii_case(name));
            let ends = |c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>');
            if after.is_some() && self.rest[name.len()..].starts_with(ends) {
                self.take_until(">");
                return self.skip(1);
            }
        }
    }

    fn begin_line(&mut self, inside: &Inside) -> &mut Line {
        self.line.get_or_insert_with(|| Line::new(inside.kind))
    }

    fn end_line(&mut self) {
        if let Some(mut line) = self.line.take() {
            if self.loose_space {
                line.pop_space();
            }
            self.lines.push(line);
        }
        self.loose_space = false;
    }

    fn text(&mut self, text: &str) {
        let inside = self.inside();
        if inside.hidden {
            return;
        }
        if inside.spaces {
            for (at, part) in text.split('\n').enumerate() {
                if at > 0 {
                    self.begin_line(&inside);
                    self.end_line();
                }
                if !part.is_empty() {
                    self.begin_line(&inside).push(part, &inside.marks);
                    self.loose_space = false;
                }
            }
            return;
        }
        for (at, word) in text.split(|c: char| c.is_ascii_whitespace()).enumerate() {
            // One space for any number of them, and none where a line begins.
            if at > 0 && self.line.is_some() && !self.loose_space {
                self.begin_line(&inside).push(" ", &inside.marks);
                self.loose_space = true;
            }
            if !word.is_empty() {
                self.begin_line(&inside).push(word, &inside.marks);
                self.loose_space = false;
            }
        }
    }
}

fn starts_with_letter(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
}

/// The few styles that say what a mark does.
fn style(style: &str, inside: &mut Inside) {
    for rule in style.split(';') {
        let Some((name, value)) = rule.split_once(':') else { continue };
        let value = value.trim().to_ascii_lowercase();
        match (name.trim().to_ascii_lowercase().as_str(), value.as_str()) {
            ("font-weight", "bold" | "bolder") => inside.marks.bold = true,
            ("font-weight", "normal" | "lighter") => inside.marks.bold = false,
            ("font-weight", weight) => {
                if let Ok(weight) = weight.parse::<u16>() {
                    inside.marks.bold = weight >= 600;
                }
            }
            ("font-style", "italic" | "oblique") => inside.marks.italic = true,
            ("font-style", "normal") => inside.marks.italic = false,
            ("white-space", "pre" | "pre-wrap" | "break-spaces") => inside.spaces = true,
            ("white-space", "normal" | "nowrap") => inside.spaces = false,
            ("display", "none") => inside.hidden = true,
            _ => {}
        }
    }
}

/// `text` with its character references replaced: the numeric ones, and the
/// named ones that a browser writes when it copies. Others stay as they are.
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        match end.and_then(|end| Some((reference(&rest[1..end])?, end))) {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn reference(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => number.parse(),
            };
            char::from_u32(code.ok()?)?
        }
    })
}
