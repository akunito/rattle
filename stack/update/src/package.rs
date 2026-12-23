//! The package: the files of a `.app` one after another, in one file. Pure.
//!
//! It starts with `MAGIC`. Each file is then the length of its path (4 bytes, big-endian), the
//! path, one byte that is 1 for a program and 0 for another file, the length of its content (8
//! bytes, big-endian) and the content. The paths are in order, so none comes twice.
//!
//! A package is read only after its hash was right. The paths are checked all the same: a mistake
//! of the publisher must not write outside the app.

use crate::Error;
use std::ops::Range;

pub const MAGIC: &[u8] = b"rattle app package 1\n";

const MAX_PATH: usize = 1024;

/// A file to pack: its path from the `.app` folder, whether it is a program, and its content.
pub struct File {
    pub path: String,
    pub runs: bool,
    pub bytes: Vec<u8>,
}

/// Where a file is in the package it was read from.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub path: &'a str,
    pub runs: bool,
    pub at: Range<usize>,
}

/// The package of `files`, in any order.
pub fn write(mut files: Vec<File>) -> Result<Vec<u8>, Error> {
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut out = MAGIC.to_vec();
    for file in &files {
        out.extend_from_slice(&(file.path.len() as u32).to_be_bytes());
        out.extend_from_slice(file.path.as_bytes());
        out.push(file.runs.into());
        out.extend_from_slice(&(file.bytes.len() as u64).to_be_bytes());
        out.extend_from_slice(&file.bytes);
    }
    // What would be refused at the user's is refused here.
    read(&out)?;
    Ok(out)
}

/// The files of a package.
pub fn read(package: &[u8]) -> Result<Vec<Entry<'_>>, Error> {
    let mut rest = package.strip_prefix(MAGIC).ok_or(Error::Package("it does not start as one"))?;
    let mut files: Vec<Entry> = Vec::new();
    while !rest.is_empty() {
        let length = u32::from_be_bytes(*chunk(&mut rest)?) as usize;
        if length > MAX_PATH {
            return Err(Error::Package("a path is too long"));
        }
        let path = std::str::from_utf8(take(&mut rest, length)?).map_err(|_| Error::Package("a path is not text"))?;
        if !valid_path(path) {
            return Err(Error::Package("a path is outside the app"));
        }
        if files.last().is_some_and(|before| before.path >= path) {
            return Err(Error::Package("its paths are not in order"));
        }
        let runs = match chunk::<1>(&mut rest)? {
            [0] => false,
            [1] => true,
            _ => return Err(Error::Package("a file is of no known kind")),
        };
        let length = usize::try_from(u64::from_be_bytes(*chunk(&mut rest)?)).map_err(|_| Error::Package("it ends too early"))?;
        let start = package.len() - rest.len();
        take(&mut rest, length)?;
        files.push(Entry { path, runs, at: start..start + length });
    }
    Ok(files)
}

fn take<'a>(rest: &mut &'a [u8], length: usize) -> Result<&'a [u8], Error> {
    let (taken, after) = rest.split_at_checked(length).ok_or(Error::Package("it ends too early"))?;
    *rest = after;
    Ok(taken)
}

fn chunk<'a, const N: usize>(rest: &mut &'a [u8]) -> Result<&'a [u8; N], Error> {
    let (taken, after) = rest.split_first_chunk().ok_or(Error::Package("it ends too early"))?;
    *rest = after;
    Ok(taken)
}

/// A file in `Contents`, where macOS has every file of an app.
fn valid_path(path: &str) -> bool {
    path.strip_prefix("Contents/").is_some_and(|inside| {
        inside.split('/').all(|part| !matches!(part, "" | "." | "..") && !part.chars().any(|c| c.is_control() || matches!(c, '\\' | ':')))
    })
}
