// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! The files of the workspace: the editor's text of each open one, and the
//! disk's of any other.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use crate::lookup::Found;
use crate::source::{Decl, Source};

/// The most source files that are looked for, and the longest that is read.
const MAX_FILES: usize = 20_000;
const MAX_FILE: u64 = 8 << 20;

/// The files that a crate starts from.
const ROOTS: [&str; 4] = ["lib.rt", "lib.rs", "main.rt", "main.rs"];

/// An open file.
pub struct Open {
    /// As the editor wrote it, which can differ from ours.
    pub uri: String,
    pub source: Rc<Source>,
}

/// When a file was last changed, and its length then.
type Stamp = (Option<SystemTime>, u64);

#[derive(Default)]
pub struct Workspace {
    pub root: PathBuf,
    pub open: HashMap<PathBuf, Open>,
    read: HashMap<PathBuf, (Stamp, Rc<Source>)>,
}

impl Workspace {
    pub fn source(&mut self, path: &Path) -> Option<Rc<Source>> {
        if let Some(open) = self.open.get(path) {
            return Some(Rc::clone(&open.source));
        }
        let about = fs::metadata(path).ok().filter(|m| m.is_file() && m.len() <= MAX_FILE)?;
        let stamp = (about.modified().ok(), about.len());
        if let Some((read, source)) = self.read.get(path)
            && *read == stamp
        {
            return Some(Rc::clone(source));
        }
        let source = Rc::new(Source::new(fs::read_to_string(path).ok()?));
        self.read.insert(path.to_owned(), (stamp, Rc::clone(&source)));
        Some(source)
    }

    /// Every source file of the workspace.
    pub fn files(&self) -> Vec<PathBuf> {
        self.under(&self.root)
    }

    /// The source files of the crate that a file is in: those below the closest
    /// folder with a `lib` or `main`, or else beside the file.
    pub fn crate_of(&self, path: &Path) -> Vec<PathBuf> {
        let mut above = path.ancestors().skip(1).take_while(|dir| dir.starts_with(&self.root));
        let root = above.find(|dir| ROOTS.iter().any(|name| self.has(&dir.join(name))));
        root.or(path.parent()).map_or(Vec::new(), |dir| self.under(dir))
    }

    fn has(&self, path: &Path) -> bool {
        self.open.contains_key(path) || path.is_file()
    }

    /// The source files below a folder, in order. Hidden folders, build output
    /// and links are left out.
    fn under(&self, folder: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = self.open.keys().filter(|p| p.starts_with(folder) && is_source(p)).cloned().collect();
        let mut folders = vec![folder.to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                if files.len() >= MAX_FILES {
                    break;
                }
                let (name, path) = (entry.file_name(), entry.path());
                let is_hidden = name.to_string_lossy().starts_with('.');
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() && !is_hidden && name != "target" && name != "node_modules" => folders.push(path),
                    Ok(kind) if kind.is_file() && is_source(&path) => files.push(path),
                    _ => {}
                }
            }
        }
        files.sort();
        files.dedup();
        files
    }

    /// The file of a `mod NAME;` in the file `path`.
    pub fn module_file(&self, path: &Path, decl: &Decl) -> Option<Found> {
        if !decl.elsewhere {
            return None;
        }
        let (folder, stem) = (path.parent()?, path.file_stem()?.to_str()?);
        let inside = if matches!(stem, "lib" | "main" | "mod") { folder.to_owned() } else { folder.join(stem) };
        let name = &decl.name;
        let names = [format!("{name}.rt"), format!("{name}.rs"), format!("{name}/mod.rt"), format!("{name}/mod.rs")];
        let file = names.iter().map(|n| inside.join(n)).find(|p| self.has(p))?;
        Some(Found { path: file, at: 0..0, code: format!("mod {name}"), docs: decl.docs.clone() })
    }
}

fn is_source(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "rt" || e == "rs")
}
