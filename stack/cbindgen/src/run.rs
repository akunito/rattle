// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! The command line, and the files.

use std::fs;
use std::path::{Path, PathBuf};

use crate::{names, write};

/// The largest source file that is read.
const MAX_FILE: u64 = 8 << 20;

#[derive(Debug, PartialEq)]
pub struct Options {
    /// The crate's folder, or its root file.
    pub place: String,
    pub output: Option<String>,
    /// Whether the output is only compared with what would be written.
    pub verify: bool,
}

/// The command line after the program's name.
pub fn arguments(words: &[String]) -> Result<Options, String> {
    let mut options = Options { place: String::new(), output: None, verify: false };
    let mut at = 0;
    while at < words.len() {
        let word = words[at].as_str();
        at += 1;
        match word {
            "-o" | "--output" => {
                let Some(value) = words.get(at) else { return Err(format!("{word} needs a file")) };
                at += 1;
                options.output = Some(value.clone());
            }
            "--verify" => options.verify = true,
            _ if word.starts_with('-') => return Err(format!("unknown option {word}")),
            _ if !options.place.is_empty() => return Err("more than one crate".to_string()),
            _ => options.place = word.to_string(),
        }
    }
    if options.place.is_empty() {
        return Err("no crate".to_string());
    }
    if options.verify && options.output.is_none() {
        return Err("--verify needs the header, as --output".to_string());
    }
    Ok(options)
}

fn read(file: &Path) -> Result<Option<String>, String> {
    if !file.is_file() {
        return Ok(None);
    }
    let size = fs::metadata(file).map_err(|error| format!("{}: {error}", file.display()))?.len();
    if size > MAX_FILE {
        return Err(format!("{}: larger than {MAX_FILE} bytes", file.display()));
    }
    fs::read_to_string(file).map(Some).map_err(|error| format!("{}: {error}", file.display()))
}

/// The crate's root file and its name, which is its folder's.
fn root(place: &Path) -> Result<(PathBuf, String), String> {
    let full = place.canonicalize().map_err(|error| format!("{}: {error}", place.display()))?;
    let (file, folder) = if full.is_file() {
        let source = full.parent().unwrap_or(Path::new("")).to_path_buf();
        let folder = if source.ends_with("src") { source.parent().map(|folder| folder.to_path_buf()).unwrap_or(source) } else { source };
        (full, folder)
    } else {
        let roots = ["src/lib.rt", "src/lib.rs", "src/main.rt", "src/main.rs"];
        let file = roots.iter().map(|root| full.join(root)).find(|file| file.is_file());
        (file.ok_or_else(|| format!("{}: no src/lib.rt or src/lib.rs", place.display()))?, full)
    };
    let name = folder.file_name().map(|name| name.to_string_lossy().replace('-', "_")).unwrap_or_default();
    Ok((file, name))
}

pub fn generate(place: &Path) -> Result<write::Written, String> {
    let (file, name) = root(place)?;
    let written = write::header(&names::read_crate(&file, &read)?, &name);
    if written.functions == 0 && written.left_out.is_empty() {
        return Err(format!("{}: it exports no function, which `#[unsafe(no_mangle)]` on an `extern \"C\" fn` does", place.display()));
    }
    Ok(written)
}

/// Whether `path` already has `header`. Git may have changed the ends of its lines.
pub fn verify(path: &str, header: &str) -> Result<(), String> {
    let there = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    if there.replace("\r\n", "\n") == header { Ok(()) } else { Err(format!("{path} isn't what the crate exports now, so write it again")) }
}
