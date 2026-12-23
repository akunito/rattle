// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

// cargo-rattle.exe: starts the Python program `cargo-rattle` that is beside it, so that `cargo rattle ...`
// works on Windows. Cargo looks on PATH for a file named cargo-rattle.exe and for nothing else (a .cmd, a
// .bat or a .py is not found), so something with that name has to be a program. This is the smallest one:
//
//     rustc --edition 2021 -O -C panic=abort windows\launcher.rs -o cargo-rattle.exe
//
// It looks for Python in `python\python.exe` beside it (a Python that is unpacked there), then the `py`
// launcher, then `python` in the absolute folders of PATH (never the current folder), and passes every
// argument on. Python's own Ctrl+C handling does the work, so this program ignores Ctrl+C and waits.
use std::env;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};

#[cfg(windows)]
mod console {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }

    /// A null handler with `add` set makes this process ignore Ctrl+C (CTRL_C_EVENT); the child gets it.
    pub fn ignore_ctrl_c() {
        // (address: none is taken; a null function pointer is the documented way to ignore Ctrl+C)
        unsafe {
            SetConsoleCtrlHandler(None, 1);
        }
    }
}

#[cfg(not(windows))]
mod console {
    pub fn ignore_ctrl_c() {}
}

fn on_path(name: &str) -> Option<PathBuf> {
    let paths = env::var_os("PATH")?;
    for folder in env::split_paths(&paths) {
        // An empty or relative entry means the current folder, where a cloned project could put
        // its own program: only an absolute entry counts.
        if !folder.is_absolute() {
            continue;
        }
        let file = folder.join(name);
        // The Microsoft Store's stand-in for python.exe only opens the Store: it is no Python.
        if file.is_file()
            && !file
                .to_string_lossy()
                .to_lowercase()
                .contains("windowsapps")
        {
            return Some(file);
        }
    }
    None
}

fn python(here: &Path) -> Option<(PathBuf, Vec<&'static str>)> {
    let own = here.join("python").join("python.exe");
    if own.is_file() {
        return Some((own, vec![]));
    }
    if let Some(py) = on_path("py.exe") {
        return Some((py, vec!["-3"]));
    }
    on_path("python.exe").map(|p| (p, vec![]))
}

fn main() {
    let exe = env::current_exe().unwrap_or_else(|e| {
        eprintln!("cargo-rattle: cannot tell where it is: {e}");
        exit(1)
    });
    let here = exe.parent().unwrap_or(Path::new("."));
    let script = here.join("cargo-rattle");
    if !script.is_file() {
        eprintln!(
            "cargo-rattle: {} is missing: keep cargo-rattle.exe and the file cargo-rattle together",
            script.display()
        );
        exit(1);
    }
    let Some((python, first)) = python(here) else {
        eprintln!("cargo-rattle: this needs Python 3.11 or later, and there is none on PATH. Install it from https://www.python.org/downloads/ (tick \"Add python.exe to PATH\"), or unpack Python into the folder `python` beside cargo-rattle.exe.");
        exit(1)
    };
    console::ignore_ctrl_c();
    let status = Command::new(&python)
        .args(first)
        .arg(&script)
        .args(env::args_os().skip(1))
        .status();
    match status {
        Ok(status) => exit(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("cargo-rattle: could not start {}: {e}", python.display());
            exit(1)
        }
    }
}
