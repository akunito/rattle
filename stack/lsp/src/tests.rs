// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, io, process};

use json::Value;

use crate::check::PAUSE;
use crate::lexer::{lex, Kind};
use crate::lookup::{completions, definitions, Found};
use crate::place::{path_of, uri_of, Lines};
use crate::report::{problems, Place};
use crate::shadow::Shadow;
use crate::workspace::Workspace;
use crate::{frame, run, Server};

/// Where the cursor is in a test's text.
const CURSOR: &str = "<|>";

/// A folder that is deleted at the end of its test.
struct Folder(PathBuf);

impl Folder {
    fn new(files: &[(&str, &str)]) -> Folder {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!("lsp tests {} {}", process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        fs::create_dir(env::temp_dir().join(&name)).unwrap();
        let folder = Folder(env::temp_dir().join(&name).canonicalize().unwrap());
        for (path, text) in files {
            let path = folder.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        folder
    }

    fn uri(&self, path: &str) -> String {
        uri_of(&self.0.join(path)).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Looks up the cursor of the first file.
fn at_cursor<T>(files: &[(&str, &str)], ask: impl FnOnce(&mut Workspace, &Path, usize) -> T) -> T {
    let (path, text) = files[0];
    let cursor = text.find(CURSOR).expect("a cursor");
    let mut files = files.to_vec();
    let text = text.replace(CURSOR, "");
    files[0].1 = &text;
    let folder = Folder::new(&files);
    let mut workspace = Workspace::default();
    workspace.root = folder.0.clone();
    ask(&mut workspace, &folder.0.join(path), cursor)
}

fn found(files: &[(&str, &str)]) -> Vec<Found> {
    at_cursor(files, definitions)
}

/// The line, from 1, of the only thing that the cursor's name means.
fn line_of(text: &str) -> usize {
    let found = found(&[("src/lib.rt", text)]);
    let [one] = found.as_slice() else {
        panic!("one place in {text}: {found:?}");
    };
    text.replace(CURSOR, "")[..one.at.start].matches('\n').count() + 1
}

fn offered(files: &[(&str, &str)]) -> Vec<String> {
    let (offers, cut) = at_cursor(files, completions);
    assert!(!cut);
    offers.into_iter().filter(|o| !o.keyword).map(|o| o.name).collect()
}

#[test]
fn a_message_is_read_back_and_a_bad_header_is_refused() {
    let message = json::decode(r#"{"id":1,"text":"\u00e9"}"#).unwrap();
    let mut bytes = Vec::new();
    frame::write(&mut bytes, &message).unwrap();
    // The length is in bytes, not characters.
    assert_eq!(String::from_utf8_lossy(&bytes), "Content-Length: 20\r\n\r\n{\"id\":1,\"text\":\"é\"}");
    let mut input = io::Cursor::new(bytes);
    let body = frame::read(&mut input).unwrap().unwrap();
    assert_eq!(json::decode(std::str::from_utf8(&body).unwrap()).unwrap(), message);
    assert!(frame::read(&mut input).unwrap().is_none());

    let long = format!("Content-Length: {}\r\n\r\n", frame::MAX_BODY + 1);
    let endless = "a".repeat(10_000);
    for bad in ["\r\n", "Content-Length: x\r\n\r\n", "no colon\r\n\r\n", "Content-Length: 5\r\n\r\nabc", &long, &endless] {
        assert!(frame::read(&mut io::Cursor::new(bad.as_bytes())).is_err(), "{bad:.40}");
    }
}

#[test]
fn columns_count_utf_16_units() {
    let text = "a\r\né𝄞z\n";
    let lines = Lines::new(text);
    let z = text.find('z').unwrap();
    assert_eq!(lines.place(text, z), (1, 3));
    assert_eq!(lines.offset(text, 1, 3), z);
    assert_eq!(lines.line(text, 0), "a");
    // Past the end of a line, and of the file.
    assert_eq!(lines.offset(text, 0, 99), 1);
    assert_eq!(lines.offset(text, 99, 0), text.len());
}

#[test]
fn a_uri_and_its_path_give_each_other() {
    let path = Path::new("/a b/ü%.rt");
    assert_eq!(uri_of(path).unwrap(), "file:///a%20b/%C3%BC%25.rt");
    assert_eq!(path_of("file:///a%20b/%C3%BC%25.rt").unwrap(), path);
    assert_eq!(path_of("file://localhost/a/./b/../c").unwrap(), Path::new("/a/c"));
    for bad in ["http://a/b", "file://host/a", "file:///%2", "file:///%+1", "file:///%FF", "untitled:1"] {
        assert_eq!(path_of(bad), None, "{bad}");
    }
}

#[test]
fn no_name_is_read_in_a_string_or_a_comment() {
    let text = r##"a /* b /* c */ d */ "e \" f" r#"g " h"# '\'' 'i' 'j r#k 1.5 b"l" // m
        /// n
        1..o"##;
    let lexed = lex(text);
    let words: Vec<&str> = lexed.tokens.iter().filter(|t| t.kind == Kind::Word).map(|t| &text[t.start..t.end]).collect();
    assert_eq!(words, ["a", "k", "o"]);
    assert_eq!(lexed.docs.iter().map(|(_, line)| line.as_str()).collect::<Vec<_>>(), ["n"]);
    // What does not end reaches the end.
    for open in ["\"a", "/* a", "r#\"a\"", "'\\", "b'", "r#", "é\u{301}"] {
        assert!(lex(open).tokens.iter().all(|t| t.end <= open.len()), "{open}");
    }
}

#[test]
fn a_variable_is_the_closest_one_that_is_live() {
    for (text, line) in [
        ("fn f(x: u8) {\nlet x = <|>x;\n}", 1),
        ("fn f(x: u8) {\nlet x = 1;\n<|>x;\n}", 2),
        ("fn f(x: u8) {\n{ let x = 1; }\nx<|>;\n}", 1),
        ("fn f(x: u8) {\nif let Some(x) = x {\n}\n<|>x;\n}", 1),
        ("fn f(x: u8) {\nif let Some(x) = x {\n<|>x;\n}\n}", 2),
        ("fn f(x: u8) {\nif let Some(x) = x\n&& <|>x > 1 {}\n}", 2),
        ("fn f(x: u8) {\nfor x in <|>x {}\n}", 1),
        ("fn f(x: u8) {\nfor x in y {\n<|>x;\n}\n}", 2),
        ("fn f(x: u8) {\nmatch y {\nA { x } => {}\nB => <|>x,\n}\n}", 1),
        ("fn f(x: u8) {\nmatch y {\nA => { x }\nB => <|>x,\n}\n}", 1),
        ("fn f(x: u8) {\nmatch y {\nB => {}\nA { a: x } if x > 1 => <|>x,\n}\n}", 4),
        ("fn f(x: u8) {\nmatch y {\nA(x)\nif <|>x > 1 => 1,\n}\n}", 3),
        ("fn f(x: u8) {\ng(|x| 1,\n<|>x);\n}", 1),
        ("fn f(x: u8) {\ng(\n|x: B<C, D>| <|>x);\n}", 3),
        ("fn f(x: u8) {}\nfn g(\nx: u8) { <|>x }", 3),
        ("fn f() {\nlet (a, Point { x: b, .. }): C =\nd;\n<|>b }", 2),
        // The name itself.
        ("fn f(x: u8) {\nlet <|>x = 1;\n}", 2),
    ] {
        assert_eq!(line_of(text), line, "{text}");
    }
}

#[test]
fn an_item_is_found_by_how_it_is_named() {
    let text = "struct Point {\nx: Map<u8, u8>,\npub(crate) y: u8,\n}\n\
                impl Point {\nfn new() -> Self { Self::zero() }\nfn zero() {}\n}\n\
                impl<T> Shape<T> for Circle<T> {\nfn new() {}\nfn area(&self) { self.x; }\n}\n\
                enum Side {\n#[a] Left(u8),\nRight { far: u8 },\n}\n\
                macro_rules! point {\n() => {} }\nmod inner {\npub const unsafe fn deep() {}\n}\n";
    for (code, line) in [
        ("Point::<|>new()", 6),
        ("Circle::<|>new()", 10),
        ("<|>Point::new()", 1),
        ("a.<|>y", 3),
        ("a.b().<|>x", 2),
        ("a.<|>area()", 11),
        ("Side::<|>Right", 15),
        ("<|>Left(1)", 14),
        ("Point { <|>x: 1 }", 2),
        ("Side::Right { <|>far: 1 }", 15),
        ("<|>point!()", 17),
        ("inner::<|>deep()", 20),
        ("inner<|>::deep()", 19),
    ] {
        assert_eq!(line_of(&format!("{text}fn main() {{ {code}; }}")), line, "{code}");
    }
    // Nothing here says what these are.
    for code in ["Vec::<|>new()", "Vec::<Point>::<|>new()", "<|>area()", "a.<|>Right", "<|>1", "Point::<|>y", "\"<|>Point\""] {
        let text = format!("{text}fn main() {{ {code}; }}");
        assert_eq!(found(&[("src/lib.rt", &text)]), [], "{code}");
    }
    assert_eq!(line_of(&text.replace("Self::zero", "Self::<|>zero")), 7);
    assert_eq!(line_of(&text.replace("-> Self", "-> <|>Self")), 1);
}

#[test]
fn a_crate_comes_before_the_rest_of_the_workspace() {
    let files = [
        ("a/src/lib.rt", "mod part;\nfn f() { part::<|>go(); }"),
        ("a/src/part.rt", "pub fn go() {}"),
        ("a/src/other.rt", "pub fn go() {}"),
        ("b/src/lib.rt", "pub fn go() {}\npub fn far() {}"),
        ("a/target/x.rs", "pub fn far() {}"),
    ];
    let paths = |text: &'static str| -> Vec<String> {
        let mut files = files;
        files[0].1 = text;
        let found = found(&files);
        found.iter().map(|f| f.path.components().rev().take(3).map(|c| c.as_os_str().to_str().unwrap()).collect::<Vec<_>>().join("<")).collect()
    };
    assert_eq!(paths("fn f() { part::<|>go(); }"), ["part.rt<src<a"]);
    assert_eq!(paths("fn f() { <|>go(); }"), ["other.rt<src<a", "part.rt<src<a"]);
    assert_eq!(paths("fn f() { <|>far(); }"), ["lib.rt<src<b"]);
    // A module is its file.
    assert_eq!(paths("mod <|>part;"), ["part.rt<src<a"]);
    assert_eq!(paths("mod part; fn f() { <|>part::go(); }"), ["part.rt<src<a"]);
    assert_eq!(paths("mod part; fn go() {} fn f() { <|>go(); }"), ["lib.rt<src<a"]);
}

#[test]
fn hover_has_the_declaration_and_its_docs() {
    let text = "/// Not this.\nfn a() {}\n\n/// Adds.\n#[inline]\n/// Twice.\npub fn add(\n    x: u8,\n) -> u8 { <|>add(x) }";
    let found = found(&[("src/lib.rt", text)]);
    assert_eq!(found[0].code, "pub fn add(\n    x: u8,\n) -> u8");
    assert_eq!(found[0].docs, "Adds.\nTwice.");
    // The comma in `<>` does not end the field.
    let field = "struct P {\n    /// Both.\n    x: Map<u8, u8>,\n    y: u8,\n}\nfn f() { p.<|>x; }";
    let found = self::found(&[("src/lib.rt", field)]);
    assert_eq!((found[0].code.as_str(), found[0].docs.as_str()), ("x: Map<u8, u8>", "Both."));
    let nested = "mod m {\n    struct P {\n        x: u8,\n    }\n    fn f() { <|>P; }\n}";
    assert_eq!(self::found(&[("src/lib.rt", nested)])[0].code, "struct P {\n    x: u8,\n}");
}

#[test]
fn completion_offers_what_can_be_named_there() {
    let types = "struct Point { x: u8 }\nimpl Point { fn len(&self) {} }\nstruct Line { y: u8 }\nenum Side { Left }\n";
    let ask = |code: &str| offered(&[("src/lib.rt", &format!("{types}{code}"))]);
    assert_eq!(ask("fn f(p: Point) { let old = 1; <|> }"), ["old", "p", "Point", "Line", "Side", "f"]);
    assert_eq!(ask("fn f(p: Point) { p.<|> }"), ["x", "len", "y"]);
    assert_eq!(ask("fn f(p: Point) { p.l<|> }"), ["x", "len", "y"]);
    assert_eq!(ask("fn f() { Side::<|> }"), ["Left"]);
    assert_eq!(ask("impl Point { fn f(&self) { self.<|> } }"), ["x", "len", "f"]);
    assert_eq!(ask("impl Line { fn f() { Self::<|> } }"), ["f"]);
    assert_eq!(ask("fn f() { Vec::<|> }"), [""; 0]);
    for code in ["// a.<|>", "fn f() { \"a.<|>\" }", "/* <|> */"] {
        assert_eq!(ask(code), [""; 0], "{code}");
    }
}

#[test]
fn any_text_can_be_read() {
    let text = include_str!("source.rs");
    let odd = "fn f( { let x = ; match { => } } impl for { struct A { x: , } enum B { , | |a| } ) ] } let é = 'a mod";
    // Every start of a text, as when it is typed, and every end.
    for text in [&text[..4000], odd] {
        for (at, _) in text.char_indices() {
            for part in [&text[..at], &text[at..]] {
                let source = crate::source::Source::new(part.to_owned());
                assert!(source.binds.iter().all(|b| b.live.start <= b.live.end && b.live.end <= part.len()));
                assert!(source.decls.iter().all(|d| part[d.shown.clone()].contains(&d.name)), "{part}");
            }
        }
    }
    let deep = "mod a {".repeat(50_000);
    crate::source::Source::new(deep);
}

const REPORT: &str = "\
error[E0382]: `x` is used after it was moved
  --> src/lib.rt:12:5
   |
12 |     xy
   |     ^^
note: the move is at src/lib.rt:9:1
  |
9 | f(x);
  | ^
note: you may mean `a::x`

warning: unused variable: `y` [unused_variables]
 --> src/a:b.rt:1:2
  |
1 | y
  | ^

error: this needs `--unproved`
found 2 errors";

#[test]
fn a_report_gives_each_problem_with_its_place() {
    let found = problems(REPORT);
    let place = |path: &str, line, column, width| Place { path: path.to_owned(), line, column, width };
    assert_eq!(found.len(), 2);
    assert!(found[0].is_error);
    assert_eq!(found[0].code.as_deref(), Some("E0382"));
    assert_eq!(found[0].message, "`x` is used after it was moved\nyou may mean `a::x`");
    assert_eq!(found[0].place, place("src/lib.rt", 12, 5, 2));
    assert_eq!(found[0].notes, [("the move is".to_owned(), place("src/lib.rt", 9, 1, 1))]);
    assert!(!found[1].is_error);
    assert_eq!(found[1].message, "unused variable: `y` [unused_variables]");
    assert_eq!(found[1].place, place("src/a:b.rt", 1, 2, 1));
    assert_eq!(problems("error: a\n --> src/lib.rt:0:1\n --> x\n"), []);
}

#[cfg(unix)]
#[test]
fn the_copy_has_the_open_text_and_leaves_the_workspace_alone() {
    let folder = Folder::new(&[("src/lib.rt", "old"), ("src/a.rt", "a"), ("specs/Lib.antt", "spec")]);
    let texts = [("src/lib.rt", "new"), ("src/b.rt", "b"), ("gone/c.rt", "c")];
    let texts: HashMap<PathBuf, String> = texts.iter().map(|(p, t)| (folder.0.join(p), (*t).to_owned())).collect();
    let shadow = Shadow::new(&folder.0, &texts).unwrap();
    let root = shadow.root();
    for (path, text) in [("src/lib.rt", "new"), ("src/a.rt", "a"), ("src/b.rt", "b"), ("specs/Lib.antt", "spec")] {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text, "{path}");
    }
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(fs::metadata(root.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);

    let original = |path: &Path| shadow.original(&folder.0, path);
    assert_eq!(original(Path::new("./src/lib.rt")), folder.0.join("src/lib.rt"));
    assert_eq!(original(&root.join("src/lib.rt")), folder.0.join("src/lib.rt"));
    assert_eq!(original(Path::new("/lib/core.rt")), Path::new("/lib/core.rt"));

    drop(shadow);
    assert!(!root.parent().unwrap().exists());
    assert_eq!(fs::read_to_string(folder.0.join("src/lib.rt")).unwrap(), "old");
    assert_eq!(fs::read_to_string(folder.0.join("specs/Lib.antt")).unwrap(), "spec");
    assert!(!folder.0.join("src/b.rt").exists());
}

/// An editor that speaks to a server.
struct Editor {
    server: Server,
    folder: Folder,
    now: Instant,
}

impl Editor {
    fn new(check: &[&str], files: &[(&str, &str)]) -> Editor {
        let check = check.iter().map(|w| (*w).to_owned()).collect();
        let mut editor = Editor { server: Server::new(check), folder: Folder::new(files), now: Instant::now() };
        let root = uri_of(&editor.folder.0).unwrap();
        let answer = editor.ask("initialize", &format!(r#"{{"rootUri":"{root}"}}"#));
        assert!(answer.contains(r#""change":1"#), "{answer}");
        editor
    }

    /// The answer to a request, as text.
    fn ask(&mut self, method: &str, params: &str) -> String {
        let message = format!(r#"{{"jsonrpc":"2.0","id":"a","method":"{method}","params":{params}}}"#);
        let answers = self.server.read(message.as_bytes());
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].get("id"), Some(&Value::String("a".to_owned())));
        json::encode(&answers[0])
    }

    fn tell(&mut self, method: &str, path: &str, rest: &str) {
        let uri = self.folder.uri(path);
        let message = format!(r#"{{"jsonrpc":"2.0","method":"{method}","params":{{"textDocument":{{"uri":"{uri}"{rest}}}}}"#);
        assert_eq!(self.server.read(message.as_bytes()), []);
        self.now = Instant::now();
    }

    fn open(&mut self, path: &str, text: &str) {
        let text = json::encode(&Value::String(text.to_owned()));
        self.tell("textDocument/didOpen", path, &format!(r#","text":{text}}}"#));
    }

    fn change(&mut self, path: &str, text: &str) {
        let text = json::encode(&Value::String(text.to_owned()));
        self.tell("textDocument/didChange", path, &format!(r#"}},"contentChanges":[{{"text":"no"}},{{"text":{text}}}]"#));
    }

    /// Starts the check that is due.
    fn start(&mut self) {
        assert_eq!(self.server.tick(self.now), [], "nothing starts before the pause");
        self.now += PAUSE + Duration::from_secs(1);
        self.server.tick(self.now);
    }

    /// What the check that is due led to, as text.
    fn check(&mut self) -> Vec<String> {
        self.now += PAUSE + Duration::from_secs(1);
        let end = Instant::now() + Duration::from_secs(30);
        while Instant::now() < end {
            let messages = self.server.tick(self.now);
            if !messages.is_empty() {
                return messages.iter().map(json::encode).collect();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the check did not end");
    }
}

/// A stand-in for the compiler: each line with `bad` is an error, and it fails then.
#[cfg(unix)]
const COMPILER: [&str; 3] = [
    "sh",
    "-c",
    "awk '/bad/ { print \"error[E0382]: \" $0 \"\\n --> src/lib.rt:\" NR \":2\\n\" }' src/lib.rt > '{out}'
     cat '{out}'
     ! grep -q error '{out}'",
];

#[cfg(unix)]
#[test]
fn errors_come_from_the_text_in_the_editor_and_go_with_it() {
    let mut editor = Editor::new(&COMPILER, &[("src/lib.rt", "fine")]);
    let uri = editor.folder.uri("src/lib.rt");
    editor.open("src/lib.rt", "fine\n𝄞bad");
    let messages = editor.check();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains(&format!(r#""uri":"{uri}""#)), "{}", messages[0]);
    assert!(messages[0].contains(r#""message":"𝄞bad","code":"E0382""#), "{}", messages[0]);
    // Column 2 of characters is after a character of two units.
    let range = r#""range":{"start":{"line":1,"character":2},"end":{"line":1,"character":3}}"#;
    assert!(messages[0].contains(range), "{}", messages[0]);

    editor.change("src/lib.rt", "fine");
    let messages = editor.check();
    assert!(messages[0].contains(r#""diagnostics":[]"#), "{messages:?}");
    assert_eq!(fs::read_to_string(editor.folder.0.join("src/lib.rt")).unwrap(), "fine");
}

#[cfg(unix)]
#[test]
fn a_change_stops_the_check_of_the_old_text() {
    let check = ["sh", "-c", "grep -q slow src/lib.rt && sleep 30; echo \"error: $(cat src/lib.rt)\"; echo ' --> src/lib.rt:1:1'; exit 1"];
    let mut editor = Editor::new(&check, &[("src/lib.rt", "")]);
    editor.open("src/lib.rt", "slow");
    editor.start();
    let begin = Instant::now();
    editor.change("src/lib.rt", "quick");
    let messages = editor.check();
    assert!(messages[0].contains(r#""message":"quick""#), "{messages:?}");
    assert!(begin.elapsed() < Duration::from_secs(20));
}

#[cfg(unix)]
#[test]
fn a_check_that_can_not_run_says_so() {
    let mut editor = Editor::new(&["/no/such/program"], &[("src/lib.rt", "")]);
    editor.open("src/lib.rt", "");
    let messages = editor.check();
    assert!(messages[0].contains("window/showMessage") && messages[0].contains("could not run"), "{messages:?}");

    // A failure with no place is passed on, and is not taken for a crate without errors.
    let mut editor = Editor::new(&["sh", "-c", "echo 'error: no such crate: core'; exit 1"], &[("src/lib.rt", "")]);
    editor.open("src/lib.rt", "");
    let messages = editor.check();
    assert!(messages[0].contains("window/logMessage") && messages[0].contains("no such crate: core"), "{messages:?}");
}

#[test]
fn a_session_answers_each_request() {
    let mut editor = Editor::new(&[], &[("src/lib.rt", "")]);
    let uri = editor.folder.uri("src/lib.rt");
    let text = "/// Doc.\nfn go() {}\nfn f() { go(); }";
    editor.open("src/lib.rt", text);
    // With no check command, nothing is run.
    assert!(editor.server.tick(editor.now + PAUSE * 2).is_empty());
    let place = format!(r#"{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":2,"character":10}}}}"#);
    let range = r#""range":{"start":{"line":1,"character":3},"end":{"line":1,"character":5}}"#;
    let answer = editor.ask("textDocument/definition", &place);
    assert!(answer.contains(&format!(r#""result":[{{"uri":"{uri}",{range}}}]"#)), "{answer}");
    let answer = editor.ask("textDocument/hover", &place);
    assert!(answer.contains("```rust\\nfn go()\\n```\\n\\nDoc."), "{answer}");
    let answer = editor.ask("textDocument/completion", &place);
    assert!(answer.contains(r#"{"label":"go","kind":3,"sortText":"1go","detail":"fn go()"}"#), "{answer}");

    assert!(editor.ask("textDocument/hover", "{}").contains(r#""result":null"#));
    assert!(editor.ask("textDocument/rename", "{}").contains("-32601"));
    let answer = json::encode(&editor.server.read(b"{")[0]);
    assert!(answer.contains("-32700") && answer.contains(r#""id":null"#), "{answer}");
    assert!(editor.ask("shutdown", "null").contains(r#""result":null"#));
    assert!(editor.ask("textDocument/hover", &place).contains("-32600"));
}

#[test]
fn the_server_ends_as_the_editor_asks() {
    let message = |text: &str| format!("Content-Length: {}\r\n\r\n{text}", text.len());
    let early = message(r#"{"id":1,"method":"textDocument/hover"}"#);
    let start = message(r#"{"id":2,"method":"initialize","params":{}}"#);
    let shutdown = message(r#"{"id":3,"method":"shutdown"}"#);
    let exit = message(r#"{"method":"exit"}"#);
    for (input, was_shut_down, answers) in [
        (format!("{early}{start}{shutdown}{exit}{start}"), true, 3),
        (format!("{start}{exit}"), false, 1),
        (start.clone(), false, 1),
    ] {
        let mut output = Vec::new();
        let ended = run(io::Cursor::new(input.into_bytes()), &mut output, Server::new(Vec::new())).unwrap();
        assert_eq!(ended, was_shut_down);
        let output = String::from_utf8(output).unwrap();
        assert_eq!(output.matches("Content-Length").count(), answers, "{output}");
        assert_eq!(output.contains("-32002"), answers == 3);
    }
}
