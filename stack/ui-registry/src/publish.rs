// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Makes a registry from the source of a crate of components: a folder with
//! the files and their catalog, to be served as it is.
//!
//! A component is a public module of `lib.rs` that uses `ui::element`. What it
//! needs is read from its paths: `crate::part::Part` is the file `part.rs`,
//! `mod paste;` the file under the module's folder. In the copy, `crate::` is
//! `super::`, as often as the file is deep, so the files work in any module of
//! a project. A path to something that is not a module's file, such as a
//! re-export of `lib.rs`, is an error here: the copy would not build.

use crate::catalog::{check_path, checksum, is_module, Catalog, Component, FILE, MAX_BYTES};
use crate::{at, Refused};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// A module's path from the crate's root, such as `["rich_text", "paste"]`.
type Module = Vec<String>;

/// One file of the crate, ready to be copied.
struct Source {
    text: String,
    needs: BTreeSet<Module>,
    crates: BTreeSet<String>,
}

/// Writes the registry of the crate in `source` (the folder of its `lib.rs`)
/// into `out`, which is a new folder or an empty one.
pub fn publish(name: &str, source: &Path, out: &Path) -> Result<Catalog, Refused> {
    let (catalog, files) = read(name, source)?;
    // What a reader would refuse is found here and not in a project.
    Catalog::decode(&catalog.encode())?;
    fs::create_dir_all(out).map_err(|error| at(out, error))?;
    if fs::read_dir(out).map_err(|error| at(out, error))?.next().is_some() {
        return Err(Refused(format!("{} is not empty", out.display())));
    }
    for (path, text) in &files {
        let to = out.join(path);
        let folder = to.parent().unwrap_or(out);
        fs::create_dir_all(folder).map_err(|error| at(folder, error))?;
        fs::write(&to, text).map_err(|error| at(&to, error))?;
    }
    // Last, so a folder with a catalog has every file of it.
    let to = out.join(FILE);
    fs::write(&to, catalog.encode()).map_err(|error| at(&to, error))?;
    Ok(catalog)
}

/// The catalog of the crate in `source` and the text of each of its files.
pub fn read(name: &str, source: &Path) -> Result<(Catalog, BTreeMap<String, String>), Refused> {
    let root = source.join("lib.rs");
    let root = fs::read_to_string(&root).map_err(|error| at(&root, error))?;
    let mut known: BTreeMap<Module, Source> = BTreeMap::new();
    let mut components = Vec::new();
    for module in modules(&root, "pub mod ") {
        let start = vec![module.clone()];
        let mut files = BTreeSet::new();
        let mut crates = BTreeSet::new();
        let mut open = vec![start.clone()];
        while let Some(next) = open.pop() {
            if !known.contains_key(&next) {
                known.insert(next.clone(), Source::read(source, &next)?);
            }
            if files.insert(next.clone()) {
                open.extend(known[&next].needs.iter().cloned());
                crates.extend(known[&next].crates.iter().cloned());
            }
        }
        let text = &known[&start].text;
        if code(text).any(|line| line.contains("ui::element")) {
            components.push(Component {
                name: module,
                about: about(text),
                files: files.iter().map(|file| path(file)).collect(),
                crates: crates.into_iter().collect(),
            });
        }
    }
    if components.is_empty() {
        return Err(Refused(format!("{} has no components", source.display())));
    }
    let used: BTreeSet<&String> = components.iter().flat_map(|component| &component.files).collect();
    let files: BTreeMap<String, String> =
        known.into_iter().map(|(module, one)| (path(&module), one.text)).filter(|(path, _)| used.contains(path)).collect();
    let sums = files.iter().map(|(path, text)| (path.clone(), checksum(text.as_bytes()))).collect();
    Ok((Catalog { name: name.to_string(), components, files: sums }, files))
}

impl Source {
    fn read(source: &Path, module: &Module) -> Result<Source, Refused> {
        let from = source.join(path(module));
        check_path(&path(module))?;
        // One form of line end, so the same source has the same checksum on every system.
        let text = fs::read_to_string(&from).map_err(|error| at(&from, error))?.replace("\r\n", "\n");
        let text = relative(&text, module.len());
        if text.len() > MAX_BYTES {
            return Err(Refused(format!("{} has more than {MAX_BYTES} bytes", from.display())));
        }
        let mut needs = BTreeSet::new();
        for child in modules(&text, "mod ").chain(modules(&text, "pub mod ")) {
            needs.insert([module.as_slice(), &[child]].concat());
        }
        for (up, name) in code(&text).flat_map(supers) {
            // From here, `super` is the module's parent.
            let base = module.len().checked_sub(up).map(|depth| &module[..depth]);
            let target = base.map(|base| [base, &[name.clone()]].concat());
            match (base, target) {
                (_, Some(target)) if is_module(&name) && source.join(path(&target)).is_file() => {
                    needs.insert(target);
                }
                // Something in the file of a module above, which is one of the files already.
                (Some(base), _) if !base.is_empty() => {
                    needs.insert(base.to_vec());
                }
                _ => {
                    let from = from.display();
                    return Err(Refused(format!("{from} uses {name:?} of the crate's root, which is not a module's file")));
                }
            }
        }
        let crates = code(&text).filter_map(outside).map(str::to_string).collect();
        Ok(Source { text, needs, crates })
    }
}

fn path(module: &[String]) -> String {
    format!("{}.rs", module.join("/"))
}

/// The lines of `text` that are not comments.
fn code(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|line| !line.trim_start().starts_with("//"))
}

/// The modules that `text` declares with `word` at the start of a line, in files of their own.
fn modules<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = String> + 'a {
    let mut test = false;
    text.lines().filter_map(move |line| {
        let was_test = std::mem::replace(&mut test, line == "#[cfg(test)]");
        line.strip_prefix(word)?.strip_suffix(';').filter(|_| !was_test).map(str::to_string)
    })
}

/// `text` with `crate::` as the way up from a module this deep.
fn relative(text: &str, depth: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(found) = rest.find("crate::") {
        let (before, after) = rest.split_at(found);
        out.push_str(before);
        if before.ends_with(is_name) {
            out.push_str("crate::");
        } else {
            out.push_str(&"super::".repeat(depth));
        }
        rest = &after["crate::".len()..];
    }
    out + rest
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Every `super::…::name` of a line: how many times up, and the name (empty for
/// a brace or a star, which name no module).
fn supers(line: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("super::") {
        rest = &rest[start..];
        let mut up = 0;
        while let Some(after) = rest.strip_prefix("super::") {
            up += 1;
            rest = after;
        }
        found.push((up, rest.chars().take_while(|&c| is_name(c)).collect()));
    }
    found
}

/// The crate that a `use` line names, unless it is the language's own.
fn outside(line: &str) -> Option<&str> {
    let (first, _) = line.trim_start().strip_prefix("use ")?.split_once("::")?;
    let own = matches!(first, "std" | "core" | "alloc" | "super" | "self" | "crate");
    (!own && first.chars().all(is_name)).then_some(first)
}

/// The first sentence of a file's own text: up to a full stop that a capital follows.
fn about(text: &str) -> String {
    let own = text.lines().skip_while(|line| !line.starts_with("//!")).map_while(|line| line.strip_prefix("//!"));
    let first: Vec<&str> = own.map(str::trim).take_while(|line| !line.is_empty()).collect();
    let all = first.join(" ");
    let end = all.match_indices(". ").find(|(at, _)| all[at + 2..].starts_with(char::is_uppercase));
    all[..end.map_or(all.len(), |(at, _)| at + 1)].to_string()
}
