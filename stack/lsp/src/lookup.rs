// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! What a name in a file means, and which names can be written at a place.
//!
//! By names alone: `x.len` finds every field and method `len` of the crate,
//! as the type of `x` is not known here. A path to something that the
//! workspace does not declare finds nothing, rather than its namesakes.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::lexer::{Kind, Token};
use crate::source::{Decl, Source, What, KEYWORDS};
use crate::workspace::Workspace;

/// The most names that one completion offers.
pub const MAX_OFFERED: usize = 500;

/// The most places that one name is found in.
pub const MAX_FOUND: usize = 20;

/// Something to show or to go to.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    pub at: Range<usize>,
    pub code: String,
    pub docs: String,
}

#[derive(Debug, PartialEq)]
pub struct Offer {
    pub name: String,
    /// `None` for a variable; a keyword is not offered as either.
    pub what: Option<What>,
    pub keyword: bool,
    pub code: String,
}

/// How a name is reached.
#[derive(Debug, PartialEq)]
enum Reach {
    /// `.name`; the type if the value is `self`.
    Dot(Option<String>),
    /// `Owner::name`. The owner is empty if it is no plain name.
    Path(String),
    /// `crate::name` and the like.
    Item,
    Plain,
}

/// How the name whose first token is `token`, or would be, is reached.
fn reach(source: &Source, token: usize) -> Reach {
    let is = |back: usize, marks: &str| token >= back && source.is(token - back, marks);
    let word = |back: usize| token.checked_sub(back).and_then(|at| source.word(at));
    let owner = |back: usize| source.owner_at(source.tokens[token - back].start).unwrap_or("").to_owned();
    if is(1, ".") && !is(2, "..") {
        let on_self = word(2) == Some("self") && !is(3, ".");
        return Reach::Dot(on_self.then(|| owner(2)).filter(|o| !o.is_empty()));
    }
    if is(2, "::") {
        return match word(3) {
            Some("Self") => Reach::Path(owner(3)),
            Some("crate" | "self" | "super") => Reach::Item,
            // Of `::name`, a crate, nothing is known; nor of `Vec::<T>::name`.
            of => Reach::Path(of.unwrap_or("").to_owned()),
        };
    }
    Reach::Plain
}

/// The declarations of the name at a place, the likeliest kind only.
pub fn definitions(workspace: &mut Workspace, path: &Path, offset: usize) -> Vec<Found> {
    let Some(source) = workspace.source(path) else {
        return Vec::new();
    };
    let touches = |t: &Token| t.start <= offset && offset <= t.end;
    // Of two that touch the place, as in `a.b`, the one that is a word.
    let first = source.tokens.partition_point(|t| t.end < offset);
    let Some(token) = (first..source.tokens.len().min(first + 2)).find(|&i| touches(&source.tokens[i]) && source.word(i).is_some())
    else {
        return Vec::new();
    };
    let name = source.word(token).unwrap_or("");
    let at = source.tokens[token].start;
    if let Some(own) = source.decls.iter().find(|d| d.at.start == at) {
        return vec![workspace.module_file(path, own).unwrap_or_else(|| found(path, &source, own))];
    }

    // The first name of `Point { x: across }` is a field's, unless it is a parameter.
    let is_label = token > 0
        && source.is(token + 1, ":")
        && !source.is(token + 1, "::")
        && (source.is(token - 1, "{") || source.is(token - 1, ","))
        && !source.binds.iter().any(|b| b.at.start == at);
    let reach = if is_label { Reach::Dot(None) } else { reach(&source, token) };
    let is_macro = source.is(token + 1, "!") && !source.is(token + 1, "!=");
    let is_path = source.is(token + 1, "::");
    if reach == Reach::Plain && !is_macro && !is_path {
        let live = source.binds.iter().filter(|b| b.name == name && (b.at.start == at || b.live.contains(&at)));
        // The variable itself, if this is where it starts, or else the last one before.
        if let Some(bind) = live.max_by_key(|b| (b.at.start == at, b.at.start)) {
            let line = source.lines.line(&source.text, source.lines.place(&source.text, bind.at.start).0);
            let code = line.trim().to_owned();
            return vec![Found { path: path.to_owned(), at: bind.at.clone(), code, docs: String::new() }];
        }
    }
    let name = if name == "Self" { source.owner_at(at).unwrap_or(name) } else { name };

    for is_near in [true, false] {
        let files = if is_near { workspace.crate_of(path) } else { workspace.files() };
        let mut here = Vec::new();
        let mut all = Vec::new();
        for file in files {
            let Some(source) = workspace.source(&file) else {
                continue;
            };
            for decl in source.decls.iter().filter(|d| d.name == name && (d.what == What::Macro) == is_macro) {
                if !is_reached(decl, &file, &reach) {
                    continue;
                }
                let found = workspace.module_file(&file, decl).unwrap_or_else(|| found(&file, &source, decl));
                if file == path {
                    here.push(found.clone());
                }
                all.push(found);
            }
        }
        // A plain name in the same file hides the ones in others.
        if reach == Reach::Plain && !here.is_empty() {
            return here;
        }
        if !all.is_empty() {
            all.truncate(MAX_FOUND);
            return all;
        }
    }
    Vec::new()
}

fn is_reached(decl: &Decl, file: &Path, reach: &Reach) -> bool {
    match reach {
        Reach::Dot(of) => {
            decl.member && matches!(decl.what, What::Fn | What::Field) && (of.is_none() || *of == decl.owner)
        }
        Reach::Path(of) => match &decl.owner {
            Some(owner) => owner == of && decl.what != What::Field,
            None => decl.what != What::Macro && !of.is_empty() && module_name(file) == Some(of.as_str()),
        },
        // A variant can be in scope through a `use`.
        Reach::Item | Reach::Plain => !decl.member || decl.what == What::Variant,
    }
}

/// The module that a file is: `a` for `a.rt` and `a/mod.rt`.
fn module_name(file: &Path) -> Option<&str> {
    match file.file_stem()?.to_str()? {
        "mod" => file.parent()?.file_name()?.to_str(),
        name => Some(name),
    }
}

fn found(path: &Path, source: &Source, decl: &Decl) -> Found {
    Found { path: path.to_owned(), at: decl.at.clone(), code: code(source, decl), docs: decl.docs.clone() }
}

/// A declaration's text, moved left as far as its first line is.
fn code(source: &Source, decl: &Decl) -> String {
    let text = source.text[decl.shown.clone()].trim_end().trim_end_matches(',');
    let line = source.lines.line(&source.text, source.lines.place(&source.text, decl.shown.start).0);
    let indent = line.len() - line.trim_start().len();
    let mut out = String::new();
    for (i, line) in text.lines().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let blank = line.len() - line.trim_start().len();
        out.push_str(if i == 0 { line } else { &line[blank.min(indent)..] });
    }
    out
}

/// The names that can be written at a place, and whether there were too many.
pub fn completions(workspace: &mut Workspace, path: &Path, offset: usize) -> (Vec<Offer>, bool) {
    let Some(source) = workspace.source(path) else {
        return (Vec::new(), false);
    };
    // The token that is being typed, or that would be.
    let token = source.tokens.partition_point(|t| t.end < offset);
    let token = match source.tokens.get(token) {
        Some(t) if t.end == offset && matches!(t.kind, Kind::Mark(_)) => token + 1,
        _ => token,
    };
    let in_literal = source.tokens.get(token).is_some_and(|t| t.start < offset && source.word(token).is_none());
    if in_literal || source.comments.iter().any(|c| c.start < offset && offset <= c.end) {
        return (Vec::new(), false);
    }
    let reach = reach(&source, token);
    let mut offers = Offers::default();
    if reach == Reach::Plain {
        let mut live: Vec<_> = source.binds.iter().filter(|b| b.live.start <= offset && offset <= b.live.end).collect();
        live.sort_by_key(|b| std::cmp::Reverse(b.at.start));
        for bind in live {
            offers.add(&bind.name, None, false, String::new);
        }
    }
    let inside = source.owner_at(offset).map(str::to_owned);
    for file in workspace.crate_of(path) {
        let Some(source) = workspace.source(&file) else {
            continue;
        };
        for decl in &source.decls {
            let is_offered = match &reach {
                Reach::Plain => {
                    decl.what == What::Macro
                        || (!decl.member && (decl.owner.is_none() || (file == path && decl.owner == inside)))
                }
                _ => decl.what != What::Macro && is_reached(decl, &file, &reach),
            };
            if is_offered {
                offers.add(&decl.name, Some(decl.what), false, || code(&source, decl));
            }
        }
    }
    if reach == Reach::Plain {
        for word in KEYWORDS {
            offers.add(word, None, true, String::new);
        }
    }
    (offers.list, offers.cut)
}

#[derive(Default)]
struct Offers {
    list: Vec<Offer>,
    names: HashSet<String>,
    cut: bool,
}

impl Offers {
    /// Each name once: the first is the closest.
    fn add(&mut self, name: &str, what: Option<What>, keyword: bool, code: impl FnOnce() -> String) {
        if self.names.contains(name) {
            return;
        }
        if self.list.len() == MAX_OFFERED {
            self.cut = true;
            return;
        }
        self.names.insert(name.to_owned());
        self.list.push(Offer { name: name.to_owned(), what, keyword, code: code() });
    }
}
