// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! What `app doctor` asks of a machine, and what it makes of the answers.
//!
//! An app of plain pages needs no tools: `new`, `serve` and `bundle` do
//! all of it. An app written with `ui` is compiled to WebAssembly, and that
//! needs rustc, a linker, rustc's WebAssembly library and Python (for
//! `ui-web/build.py`). Chrome is only for the tests that open a browser.
//!
//! The linker and the WebAssembly library are found by compiling a small
//! program, not by looking for files: a build that works is the only sign
//! that holds on every system.
//!
//! Pure: `examine` gets the answers from the function it is given.
//! `run::doctor` is the one that starts programs.
//!
//! `verdict` then says, for each platform, whether an app for it can be built
//! on this machine. Three things can be in the way, and they are kept apart,
//! since only the first is put right by installing something: a tool is
//! missing, the app has to be built on another system, or the stack can't
//! make an app for that platform yet.

/// The first rustc that knows edition 2024, which the stack is written in.
pub const RUSTC: (u32, u32) = (1, 85);

/// The oldest Python that the repository's scripts are kept working on.
pub const PYTHON: (u32, u32) = (3, 9);

/// The target of a browser app.
pub const WASM: &str = "wasm32-unknown-unknown";

const NATIVE_PROGRAM: &str = "fn main() {}\n";
const WASM_LIBRARY: &str = "#[unsafe(no_mangle)]\npub extern \"C\" fn answer() -> usize {\n    String::from(\"ready\").len()\n}\n";

/// The system, as far as the questions and the advice depend on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Mac,
    Linux,
    Windows,
    Other,
}

/// What an app can be made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Browser,
    Mac,
    Linux,
    Windows,
    Ios,
    Android,
}

/// Each platform by the name that `app doctor` takes.
pub const PLATFORMS: &[(&str, Platform)] = &[
    ("browser", Platform::Browser),
    ("macos", Platform::Mac),
    ("linux", Platform::Linux),
    ("windows", Platform::Windows),
    ("ios", Platform::Ios),
    ("android", Platform::Android),
];

/// Whether this machine can build an app for a platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Ready,
    /// The tools that are missing, or that could not be checked.
    Missing(Vec<&'static str>),
    /// Every tool may be here, but it is built on that system itself.
    NotHere,
    /// The stack can't make an app for it, and no tool changes that.
    NotYet,
}

/// One program to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask<'a> {
    pub program: &'a str,
    pub args: &'a [&'a str],
    /// What it reads on standard input. When there is any, the program is a
    /// compiler, and its result has to go to a file that is then deleted.
    pub source: &'a str,
}

/// What came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// It ended well, and printed this.
    Said(String),
    /// It ended badly, and printed this.
    Failed(String),
    /// There is no such program.
    Absent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    /// Not there, too old, or not working; `fix` says how to get it.
    Missing { fix: String },
    /// Not looked at, since something it needs is missing.
    Skipped,
}

/// One line of the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub name: &'static str,
    pub detail: String,
    pub state: State,
    /// Whether an app can be built without it.
    pub optional: bool,
}

/// Looks for each tool in turn. `chrome` is the value of `CHROME`, which
/// the browser tests take before any other.
pub fn examine(system: System, chrome: Option<&str>, ask: &mut dyn FnMut(&Ask) -> Answer) -> Vec<Finding> {
    let rustc = rustc(ask);
    let compiles = rustc.state == State::Ready;
    let mut findings = vec![rustc];
    for (name, args, source, fix) in [
        ("native programs", &["--edition=2024", "-"][..], NATIVE_PROGRAM, linker_fix(system)),
        (
            "WebAssembly",
            &["--edition=2024", "--target", WASM, "--crate-type=cdylib", "-Cpanic=abort", "-"][..],
            WASM_LIBRARY,
            "run: rustup target add wasm32-unknown-unknown (or, without rustup, install your system's package of it)",
        ),
    ] {
        findings.push(if compiles {
            match ask(&Ask { program: "rustc", args, source }) {
                Answer::Said(_) => ready(name, "a small program compiles".into()),
                Answer::Failed(said) => missing(name, error_line(&said), fix),
                Answer::Absent => missing(name, "rustc is gone".into(), RUSTC_FIX),
            }
        } else {
            Finding { name, detail: "not checked: it needs rustc".into(), state: State::Skipped, optional: false }
        });
    }
    findings.push(python(system, ask));
    // The browser tests don't run on Windows, and Chrome there answers
    // `--version` by opening a window.
    if system != System::Windows {
        findings.push(browser(system, chrome, ask));
    }
    findings
}

/// Whether an app can be built: nothing that is needed is missing.
pub fn healthy(findings: &[Finding]) -> bool {
    findings.iter().all(|f| f.optional || f.state == State::Ready)
}

/// The names of the findings that an app for `platform` needs.
fn needs(platform: Platform) -> &'static [&'static str] {
    match platform {
        // rustc brings the linker for WebAssembly itself.
        Platform::Browser => &["rustc", "WebAssembly", "Python"],
        // What signs a macOS app and makes its disk image is part of macOS, and
        // `app package` writes a Linux package with no other tool.
        Platform::Mac | Platform::Linux => &["rustc", "native programs"],
        Platform::Windows | Platform::Ios | Platform::Android => &[],
    }
}

/// Whether `system`, where `examine` found `findings`, can build an app for `platform`.
pub fn verdict(platform: Platform, system: System, findings: &[Finding]) -> Verdict {
    let here = match platform {
        Platform::Browser => true,
        Platform::Mac => system == System::Mac,
        Platform::Linux => system == System::Linux,
        Platform::Windows | Platform::Ios | Platform::Android => return Verdict::NotYet,
    };
    if !here {
        return Verdict::NotHere;
    }
    let ready = |name: &str| findings.iter().any(|f| f.name == name && f.state == State::Ready);
    let missing: Vec<_> = needs(platform).iter().copied().filter(|name| !ready(name)).collect();
    if missing.is_empty() { Verdict::Ready } else { Verdict::Missing(missing) }
}

/// What `app doctor` prints, and whether it is good news: for one platform
/// that an app for it can be built here, and without one that no tool is missing.
pub fn answer(only: Option<Platform>, system: System, findings: &[Finding]) -> (String, bool) {
    let Some(platform) = only else {
        let mut text = report(findings);
        text.push('\n');
        for &(_, platform) in PLATFORMS {
            text.push_str(&line(platform, &verdict(platform, system, findings)));
        }
        return (text, healthy(findings));
    };
    let verdict = verdict(platform, system, findings);
    let mut text = String::new();
    // Its tools say nothing about a platform that they can't help with.
    if !matches!(verdict, Verdict::NotHere | Verdict::NotYet) {
        let used = |f: &&Finding| needs(platform).contains(&f.name) || (platform == Platform::Browser && f.optional);
        text = table(&findings.iter().filter(used).cloned().collect::<Vec<_>>());
    }
    text.push_str(&line(platform, &verdict));
    (text, verdict == Verdict::Ready)
}

/// One platform's line of the report.
fn line(platform: Platform, verdict: &Verdict) -> String {
    let name = PLATFORMS.iter().find(|(_, known)| *known == platform).map_or("", |(name, _)| name);
    let (word, said) = match verdict {
        Verdict::Ready => ("ready", made(platform).to_string()),
        Verdict::Missing(tools) => ("missing", format!("first get what is missing above: {}", tools.join(", "))),
        Verdict::NotHere => ("not here", format!("build it on {}", if platform == Platform::Mac { "a Mac" } else { "Linux" })),
        Verdict::NotYet => ("not yet", "the stack can't make an app for it yet, and no tool changes that".to_string()),
    };
    format!("{word:<8}  {name:<7}  {said}\n")
}

/// What can be made for a platform that is ready.
fn made(platform: Platform) -> &'static str {
    match platform {
        Platform::Browser => "an app written with ui-web",
        Platform::Mac => "an app with a window (ui-desktop) or in a terminal (ui-terminal); app package makes a .app or .dmg of it",
        Platform::Linux => "an app in a terminal (ui-terminal), not yet one with a window; app package makes a .deb or .rpm of it",
        Platform::Windows | Platform::Ios | Platform::Android => "",
    }
}

/// The findings and what they mean for an app written with `ui`.
pub fn report(findings: &[Finding]) -> String {
    let mut text = table(findings);
    text.push_str(if healthy(findings) {
        "This machine can build an app.\n"
    } else {
        "An app of plain pages needs none of these. One written with ui needs all that are not optional.\n"
    });
    text
}

/// The findings, one per line, each missing tool followed by its fix.
fn table(findings: &[Finding]) -> String {
    let width = findings.iter().map(|f| f.name.len()).max().unwrap_or(0);
    let mut text = String::new();
    for finding in findings {
        let word = match (&finding.state, finding.optional) {
            (State::Ready, _) => "ok",
            (State::Missing { .. }, false) => "missing",
            (State::Missing { .. }, true) => "optional",
            (State::Skipped, _) => "skipped",
        };
        text.push_str(&format!("{word:<8}  {:<width$}  {}\n", finding.name, finding.detail));
        if let State::Missing { fix } = &finding.state {
            text.push_str(&format!("{:<8}  {:<width$}  {fix}\n", "", ""));
        }
    }
    text
}

const RUSTC_FIX: &str = "install it from https://rustup.rs, or run: rustup update stable";

fn linker_fix(system: System) -> &'static str {
    match system {
        System::Mac => "run: xcode-select --install",
        System::Windows => "install the Visual Studio Build Tools, with \"Desktop development with C++\"",
        System::Linux | System::Other => "install a C compiler, which brings the linker: gcc or clang, from your system's packages",
    }
}

fn rustc(ask: &mut dyn FnMut(&Ask) -> Answer) -> Finding {
    versioned("rustc", &["rustc"], RUSTC, RUSTC_FIX, ask)
}

fn python(system: System, ask: &mut dyn FnMut(&Ask) -> Answer) -> Finding {
    let names: &[&str] = if system == System::Windows { &["python3", "python", "py"] } else { &["python3"] };
    versioned("Python", names, PYTHON, "install it from https://www.python.org/downloads/ or your system's packages", ask)
}

/// The first of `programs` whose `--version` is `least` or later. When none
/// is, what is wrong with the first one that is there at all.
fn versioned(name: &'static str, programs: &[&str], least: (u32, u32), fix: &str, ask: &mut dyn FnMut(&Ask) -> Answer) -> Finding {
    let mut wrong = None;
    for program in programs {
        let detail = match ask(&Ask { program, args: &["--version"], source: "" }) {
            Answer::Said(said) => match version(&said) {
                Some(found) if found >= least => return ready(name, first_line(&said)),
                Some(_) => format!("{} is too old: {}.{} or later is needed", first_line(&said), least.0, least.1),
                None => format!("{program} --version said {:?}, which names no version", first_line(&said)),
            },
            Answer::Failed(said) => format!("{program} does not run: {}", error_line(&said)),
            Answer::Absent => continue,
        };
        wrong.get_or_insert(detail);
    }
    missing(name, wrong.unwrap_or_else(|| "not found".into()), fix)
}

/// Looks where `stack/chrome.py` looks: `CHROME` alone when it is set.
fn browser(system: System, chrome: Option<&str>, ask: &mut dyn FnMut(&Ask) -> Answer) -> Finding {
    let mut programs = Vec::new();
    match chrome {
        Some(path) if !path.is_empty() => programs.push(path),
        _ => {
            if system == System::Mac {
                programs.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
            }
            programs.extend(["google-chrome", "chromium", "chromium-browser", "chrome"]);
        }
    }
    let found = programs.iter().find_map(|program| match ask(&Ask { program, args: &["--version"], source: "" }) {
        Answer::Said(said) => Some(first_line(&said)),
        _ => None,
    });
    let finding = match found {
        Some(said) => ready("Chrome", said),
        None => missing("Chrome", "not found; only the browser tests use it".into(), "install Chrome or Chromium, or set CHROME to its path"),
    };
    Finding { optional: true, ..finding }
}

fn ready(name: &'static str, detail: String) -> Finding {
    Finding { name, detail, state: State::Ready, optional: false }
}

fn missing(name: &'static str, detail: String, fix: &str) -> Finding {
    Finding { name, detail, state: State::Missing { fix: fix.into() }, optional: false }
}

/// The first two numbers of the first word that starts with a digit:
/// `rustc 1.98.0 (88d9e12ae 2026-08-18)` is (1, 98).
fn version(said: &str) -> Option<(u32, u32)> {
    let word = said.split_whitespace().find(|word| word.starts_with(|c: char| c.is_ascii_digit()))?;
    let mut numbers = word.split(|c: char| !c.is_ascii_digit());
    Some((numbers.next()?.parse().ok()?, numbers.next()?.parse().ok()?))
}

fn first_line(said: &str) -> String {
    shown(said.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or(""))
}

/// The line of a failed program that says why: a compiler's `error` line,
/// else the first.
fn error_line(said: &str) -> String {
    match said.lines().map(str::trim).find(|line| line.starts_with("error")) {
        Some(line) => shown(line),
        None => first_line(said),
    }
}

/// At most 200 characters, and none that a terminal would obey.
fn shown(line: &str) -> String {
    line.chars().filter(|c| !c.is_control()).take(200).collect()
}
