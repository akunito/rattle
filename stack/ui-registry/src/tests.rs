// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! The rules of `lib.rs`, with the real `ui-primitives` and with a small crate
//! made here. A registry on a server is one on loopback that speaks real TLS.

use crate::catalog::{check_path, checksum, Catalog, FILE, MAX_BYTES};
use crate::command::run;
use crate::install::{install, Done, Existing, Installed};
use crate::publish::{publish, read};
use crate::registry::Registry;
use http::response::Response;
use http::router::Router;
use server::{Call, Handler, Stopper};
use std::collections::BTreeMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

mod certificates;

const LIB: &str = "pub mod card;\npub mod note;\nmod part;\npub mod spare;\npub mod words;\n\n#[cfg(test)]\nmod tests;\n";
const CARD: &str = "//! A card with a title, e.g. one. And a border.\n//!\n//! More on it.\n\nuse crate::part::part;\n\
use crate::words::hello;\nuse ui::element::{BuildError, Element};\n\npub fn card() -> Result<Element, BuildError> {\n    \
part(hello())\n}\n";
const NOTE: &str = "//! A note.\n\nmod line;\n\nuse ui::element::Element;\n\npub fn note() -> Element {\n    line::line()\n}\n\n\
pub const END: &str = \"!\";\n";
const LINE: &str = "use super::END;\nuse ui::element::Element;\n\npub(super) fn line() -> Element {\n    \
Element::text(format!(\"{}{END}\", crate::words::hello()))\n}\n";
const PART: &str = "use ui::element::{BuildError, Element, Node};\n\npub(crate) fn part(text: &str) -> Result<Element, BuildError> {\n    \
Ok(Node::new(\"p\")?.child(Element::text(text))?.into())\n}\n";
const WORDS: &str = "//! Words.\n\nuse datetime::calendar as _;\nuse std::string as _;\n\n\
pub fn hello() -> &'static str {\n    \"hello\"\n}\n";

/// A fresh empty folder that is gone after the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("ui-registry-crate-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Folder(fs::canonicalize(&dir).unwrap())
    }

    /// A folder with these files in it.
    fn with(name: &str, files: &[(&str, &str)]) -> Folder {
        let folder = Folder::new(name);
        for (path, text) in files {
            let to = folder.0.join(path);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, *text).unwrap();
        }
        folder
    }

    fn text(&self, path: &str) -> String {
        fs::read_to_string(self.0.join(path)).unwrap()
    }

    fn has(&self, path: &str) -> bool {
        self.0.join(path).exists()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The small crate: `card` and `note`, and what they are made of.
fn source(name: &str) -> Folder {
    let files = [("lib.rs", LIB), ("card.rs", CARD), ("note.rs", NOTE), ("note/line.rs", LINE), ("part.rs", PART)];
    let folder = Folder::with(name, &files);
    fs::write(folder.0.join("words.rs"), WORDS).unwrap();
    fs::write(folder.0.join("spare.rs"), "//! Used by no component.\n").unwrap();
    folder
}

/// The small crate's registry, in `out` of the folder.
fn published(name: &str) -> Folder {
    let folder = Folder::new(name);
    publish("small", &source(&format!("{name}-source")).0, &folder.0.join("out")).unwrap();
    folder
}

fn open(folder: &Path) -> Registry {
    Registry::open(folder.to_str().unwrap(), None).unwrap()
}

fn done(installed: &Installed) -> Vec<(String, Done)> {
    installed.files.iter().map(|(path, done)| (path.file_name().unwrap().to_str().unwrap().to_string(), *done)).collect()
}

/// A registry on a server: what it answers for each path, and the paths it was asked for.
struct Server {
    answers: Arc<Mutex<BTreeMap<String, (u16, String)>>>,
    asked: Arc<Mutex<Vec<String>>>,
    address: String,
    stopper: Stopper,
    served: Option<JoinHandle<()>>,
}

impl Server {
    /// Serves the files of a published folder under `/made/`.
    fn new(out: &Path) -> Server {
        let registry = open(out);
        let mut answers = BTreeMap::new();
        for path in registry.catalog.files.iter().map(|(path, _)| path.as_str()).chain([FILE]) {
            answers.insert(format!("/made/{path}"), (200, fs::read_to_string(out.join(path)).unwrap()));
        }
        let answers = Arc::new(Mutex::new(answers));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("https://{}/made/", listener.local_addr().unwrap());
        let (from, log) = (Arc::clone(&answers), Arc::clone(&asked));
        let router = Router::new().fallback(Box::new(move |call: &Call| {
            log.lock().unwrap().push(call.request.path.clone());
            match from.lock().unwrap().get(&call.request.path) {
                Some((status, text)) => Response::text(*status, text),
                None => Response::text(404, "nothing here"),
            }
        }) as Handler);
        let tls = https::Tls::new(vec![certificates::server()], certificates::key(9)).unwrap();
        let running = https::server(listener, tls).unwrap();
        let stopper = running.stopper();
        let served = std::thread::spawn(move || {
            let _ = running.serve(router);
        });
        Server { answers, asked, address, stopper, served: Some(served) }
    }

    fn answer(&self, path: &str, status: u16, text: &str) {
        self.answers.lock().unwrap().insert(format!("/made/{path}"), (status, text.to_string()));
    }

    fn open(&self) -> Registry {
        Registry::open(&self.address, Some(certificates::roots(1))).unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopper.stop(Duration::from_secs(5));
        let _ = self.served.take().map(JoinHandle::join);
    }
}

#[test]
fn every_public_module_of_ui_primitives_is_a_component_or_a_known_helper() {
    let source = Path::new("ui-primitives/src");
    let (catalog, files) = read("ui-primitives", source).unwrap();
    let lib = fs::read_to_string(source.join("lib.rs")).unwrap();
    for module in lib.lines().filter_map(|line| line.strip_prefix("pub mod ")?.strip_suffix(';')) {
        let helper = ["key", "roving", "week"].contains(&module);
        assert_eq!(catalog.component(module).is_some(), !helper, "{module}");
    }
    assert!(catalog.components.len() >= 35, "{}", catalog.components.len());
    for component in &catalog.components {
        assert!(component.about.len() > 10, "{component:?}");
        assert!(component.files.contains(&format!("{}.rs", component.name)), "{component:?}");
    }
    let picker = catalog.component("date_picker").unwrap();
    assert_eq!(picker.files, ["calendar.rs", "date_picker.rs", "key.rs", "part.rs", "reply.rs", "week.rs"]);
    assert_eq!(picker.crates, ["datetime", "ui"]);
    for (path, text) in &files {
        assert_eq!(catalog.checksum(path), Some(checksum(text.as_bytes()).as_str()));
    }
}

#[test]
#[cfg(panic = "unwind")]
fn every_component_of_ui_primitives_builds_alone_in_a_project() {
    let libraries = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let work = Folder::new("alone");
    let out = work.0.join("out");
    publish("ui-primitives", Path::new("ui-primitives/src"), &out).unwrap();
    let registry = open(&out);
    for component in &registry.catalog.components {
        let project = work.0.join(&component.name);
        fs::create_dir(&project).unwrap();
        let installed = install(&registry, &component.name, &project, Existing::Stop).unwrap();
        // Deep in the project, and with no other crate than those it says it needs.
        let main = project.join("main.rs");
        fs::write(&main, "mod app;\n\nfn main() {}\n").unwrap();
        fs::write(project.join("app.rs"), "#[path = \"components/mod.rs\"]\npub mod components;\n").unwrap();
        let mut rustc = std::process::Command::new("rustc");
        rustc.args(["--edition", "2024", "-D", "warnings", "--emit", "metadata", "-L"]).arg(&libraries).arg("-o").arg(project.join("made"));
        for name in &installed.crates {
            rustc.arg("--extern").arg(format!("{name}={}", libraries.join(format!("lib{name}.rlib")).display()));
        }
        let built = rustc.arg(&main).output().unwrap();
        assert!(built.status.success(), "{}: {}", component.name, String::from_utf8_lossy(&built.stderr));
    }
}

#[test]
fn a_component_brings_every_file_and_crate_it_uses() {
    let source = source("closure");
    let (catalog, files) = read("small", &source.0).unwrap();
    assert_eq!(catalog.components.iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["card", "note"]);
    let (card, note) = (&catalog.components[0], &catalog.components[1]);
    assert_eq!(card.files, ["card.rs", "part.rs", "words.rs"]);
    assert_eq!(note.files, ["note.rs", "note/line.rs", "words.rs"]);
    // `datetime` is what `words` uses.
    assert_eq!((&card.crates, &note.crates), (&vec!["datetime".to_string(), "ui".to_string()], &card.crates));
    assert_eq!((card.about.as_str(), note.about.as_str()), ("A card with a title, e.g. one.", "A note."));
    assert_eq!(files["card.rs"], CARD.replace("crate::", "super::"));
    assert_eq!(files["note/line.rs"], LINE.replace("crate::", "super::super::"));
    assert_eq!(files.len(), 5);
    assert_eq!(Catalog::decode(&catalog.encode()).unwrap(), catalog);
}

#[test]
fn comments_and_modules_of_tests_name_no_files() {
    let source = source("comments");
    let more = "\n// As in `crate::nothing::at_all`.\n#[cfg(test)]\nmod tests;\n";
    fs::write(source.0.join("card.rs"), format!("{CARD}{more}")).unwrap();
    let (catalog, _) = read("small", &source.0).unwrap();
    assert_eq!(catalog.component("card").unwrap().files, ["card.rs", "part.rs", "words.rs"]);
}

#[test]
fn line_ends_do_not_change_a_checksum() {
    let source = source("ends");
    let before = read("small", &source.0).unwrap();
    fs::write(source.0.join("card.rs"), CARD.replace('\n', "\r\n")).unwrap();
    assert_eq!(read("small", &source.0).unwrap(), before);
}

#[test]
fn a_name_of_the_crates_root_is_refused() {
    let source = source("root");
    for line in ["use crate::Part;", "use crate::{part, words};", "use crate::*;", "use super::Part;", "use super::super::part;"] {
        fs::write(source.0.join("card.rs"), format!("{CARD}{line}\n")).unwrap();
        let refused = read("small", &source.0).unwrap_err();
        assert!(refused.0.contains("of the crate's root"), "{line}: {refused}");
    }
}

#[test]
fn publish_writes_only_into_an_empty_folder() {
    let source = source("out");
    let out = Folder::with("out-full", &[("notes.txt", "mine")]);
    let refused = publish("small", &source.0, &out.0).unwrap_err();
    assert!(refused.0.contains("is not empty"), "{refused}");
    assert!(!out.has(FILE) && !out.has("card.rs"));
    let none = Folder::with("out-none", &[("lib.rs", "pub mod words;\n"), ("words.rs", WORDS)]);
    assert!(publish("none", &none.0, &out.0.join("new")).unwrap_err().0.contains("has no components"));
    assert!(!out.has("new"));
}

#[test]
fn a_component_installs_over_https_from_a_server_with_a_trusted_certificate() {
    let work = published("https");
    let server = Server::new(&work.0.join("out"));
    let project = Folder::new("https-project");
    let installed = install(&server.open(), "note", &project.0, Existing::Stop).unwrap();
    let written = |name: &str| (name.to_string(), Done::Written);
    assert_eq!(done(&installed), [written("note.rs"), written("line.rs"), written("words.rs"), written("mod.rs")]);
    assert_eq!(project.text("components/note/line.rs"), work.text("out/note/line.rs"));
    let mods = project.text("components/mod.rs");
    assert!(mods.ends_with("#![allow(dead_code, unused_imports)]\n\npub mod note;\npub mod words;\n"), "{mods}");
    assert_eq!(*server.asked.lock().unwrap(), ["/made/catalog.json", "/made/note.rs", "/made/note/line.rs", "/made/words.rs"]);
}

#[test]
fn a_server_that_is_not_trusted_or_not_https_is_refused() {
    let work = published("trust");
    let server = Server::new(&work.0.join("out"));
    let other = Registry::open(&server.address, Some(certificates::roots(2))).unwrap_err();
    assert!(other.0.starts_with(&server.address), "{other}");
    let none = Registry::open(&server.address, None).unwrap_err();
    assert!(none.0.contains("--roots"), "{none}");
    for scheme in ["http", "ftp", "file"] {
        let address = server.address.replacen("https", scheme, 1);
        let refused = Registry::open(&address, Some(certificates::roots(1))).unwrap_err();
        assert!(refused.0.contains("over https only"), "{refused}");
    }
    for end in ["?a=b", "#a"] {
        let refused = Registry::open(&format!("{}{end}", server.address), Some(certificates::roots(1))).unwrap_err();
        assert!(refused.0.contains("no `?`"), "{refused}");
    }
    assert!(server.asked.lock().unwrap().is_empty());
}

#[test]
fn an_answer_that_is_not_the_file_leaves_the_project_alone() {
    let work = published("answers");
    let server = Server::new(&work.0.join("out"));
    let project = Folder::new("answers-project");
    let registry = server.open();
    // The last file of the component, so the others were good.
    let words = work.text("out/words.rs");
    let large = "x".repeat(MAX_BYTES + 1);
    let cases = [
        (200, "changed", "the SHA-256 is"),
        (404, words.as_str(), "answered 404"),
        (301, &words, "answered 301"),
        (200, &large, "TooLarge"),
    ];
    for (status, text, says) in cases {
        server.answer("words.rs", status, text);
        let refused = install(&registry, "card", &project.0, Existing::Replace).unwrap_err();
        assert!(refused.0.contains(says), "{refused}");
        assert!(!project.has("components"), "{says}: something was written");
    }
    server.answer("words.rs", 200, &words);
    install(&registry, "card", &project.0, Existing::Stop).unwrap();
}

#[test]
fn a_folder_is_held_to_its_checksums_and_its_size() {
    let work = published("folder");
    let project = Folder::new("folder-project");
    let registry = open(&work.0.join("out"));
    fs::write(work.0.join("out/part.rs"), "changed").unwrap();
    assert!(install(&registry, "card", &project.0, Existing::Stop).unwrap_err().0.contains("part.rs: the SHA-256 is"));
    fs::write(work.0.join("out/part.rs"), "x".repeat(MAX_BYTES + 1)).unwrap();
    assert!(install(&registry, "card", &project.0, Existing::Stop).unwrap_err().0.contains("more than"));
    assert!(install(&registry, "card2", &project.0, Existing::Stop).unwrap_err().0.contains("no component"));
    assert!(install(&registry, "note", &project.0.join("none"), Existing::Stop).is_err());
    assert!(!project.has("components") && !project.has("none"));
}

#[test]
fn a_catalog_with_a_bad_path_or_name_is_refused() {
    for path in [
        "../card.rs", "/card.rs", "a/../card.rs", "a//card.rs", "./card.rs", "card.txt", "card", ".rs", "Card.rs",
        "a\\card.rs", "c:card.rs", "mod.rs", "a/mod.rs", "lib.rs", "main.rs", "nul.rs", "com1.rs", "aux/card.rs", "card.rs\n.rs", "1card.rs", "card.rs/a.rs",
    ] {
        assert!(check_path(path).is_err(), "{path:?}");
    }
    assert!(check_path(&format!("{}.rs", "a".repeat(198))).is_err());
    for path in ["card.rs", "a/b_2/card.rs", "com.rs", "console.rs"] {
        assert!(check_path(path).is_ok(), "{path:?}");
    }

    let sum = checksum(b"");
    let good = format!(
        r#"{{"format":1,"name":"n","components":[{{"name":"card","about":"A card.","files":["card.rs"],"crates":["ui"]}}],"files":{{"card.rs":"{sum}"}}}}"#
    );
    assert!(Catalog::decode(&good).is_ok());
    let one = r#"{"name":"card","about":"A card.","files":["card.rs"],"crates":["ui"]}"#;
    for (old, new, says) in [
        ("\"format\":1", "\"format\":2", "format"),
        ("\"card.rs\":", "\"../card.rs\":", "refused"),
        (&sum[..], &sum[1..], "SHA-256"),
        (&sum[..], &sum.to_uppercase()[..], "SHA-256"),
        ("[\"card.rs\"]", "[\"card.rs\",\"part.rs\"]", "does not have"),
        ("[\"card.rs\"]", "[\"card.rs\",\"card.rs\"]", "a file twice"),
        ("\"name\":\"card\"", "\"name\":\"../card\"", "not one"),
        ("[\"ui\"]", "[\"ui; rm\"]", "not one"),
        ("A card.", "A\\u001b[2Jcard.", "about"),
        (one, &format!("{one},{one}"), "card twice"),
        ("{\"format\"", "[\"format\"", "not JSON"),
    ] {
        let bad = good.replacen(old, new, 1);
        assert_ne!(bad, good, "{old}");
        let refused = Catalog::decode(&bad).unwrap_err();
        assert!(refused.0.contains(says), "{new}: {refused}");
    }
}

#[test]
fn a_changed_file_stops_the_install_unless_a_flag_says_otherwise() {
    let work = published("existing");
    let project = Folder::with("existing-project", &[("components/part.rs", "mine")]);
    let registry = open(&work.0.join("out"));

    let refused = install(&registry, "card", &project.0, Existing::Stop).unwrap_err();
    assert!(refused.0.contains("nothing was written") && refused.0.contains("part.rs") && !refused.0.contains("card.rs"), "{refused}");
    assert_eq!(project.text("components/part.rs"), "mine");
    assert!(!project.has("components/card.rs") && !project.has("components/mod.rs"));

    let kept = install(&registry, "card", &project.0, Existing::Keep).unwrap();
    let words = |all: &[(&str, Done)]| all.iter().map(|(name, done)| (name.to_string(), *done)).collect::<Vec<_>>();
    let expected = [("card.rs", Done::Written), ("part.rs", Done::Kept), ("words.rs", Done::Written), ("mod.rs", Done::Written)];
    assert_eq!(done(&kept), words(&expected));
    assert_eq!(project.text("components/part.rs"), "mine");

    let replaced = install(&registry, "card", &project.0, Existing::Replace).unwrap();
    assert_eq!(done(&replaced), words(&[("card.rs", Done::Same), ("part.rs", Done::Replaced), ("words.rs", Done::Same)]));
    assert_eq!(project.text("components/part.rs"), work.text("out/part.rs"));
    assert_eq!(fs::read_dir(project.0.join("components")).unwrap().count(), 4, "a file was left beside the others");

    // Now that all are the registry's, no flag is needed.
    let same = install(&registry, "card", &project.0, Existing::Stop).unwrap();
    assert_eq!(done(&same), words(&[("card.rs", Done::Same), ("part.rs", Done::Same), ("words.rs", Done::Same)]));
}

#[test]
fn the_projects_own_mod_rs_is_never_changed() {
    let work = published("mods");
    let mine = "// mod card;\nmod part;\npub(crate) mod words;\n";
    let project = Folder::with("mods-project", &[("components/mod.rs", mine)]);
    let registry = open(&work.0.join("out"));
    let installed = install(&registry, "card", &project.0, Existing::Replace).unwrap();
    assert_eq!(installed.declare, ["pub mod card;"]);
    assert_eq!(project.text("components/mod.rs"), mine);
}

/// Makes a folder link without requiring Windows' symbolic-link privilege.
#[cfg(panic = "unwind")]
fn link(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
        assert!(made.status.success(), "mklink /J failed: {}", String::from_utf8_lossy(&made.stderr));
    }
}

#[test]
#[cfg(panic = "unwind")]
fn nothing_is_written_or_read_through_a_link() {
    let work = published("links");
    let registry = open(&work.0.join("out"));
    let outside = Folder::new("links-outside");
    for (at, name) in [("components", "card"), ("components/note", "note"), ("components/card.rs", "card"), ("components/mod.rs", "card")] {
        let project = Folder::new("links-project");
        let from = project.0.join(at);
        fs::create_dir_all(from.parent().unwrap()).unwrap();
        link(&outside.0, &from);
        let refused = install(&registry, name, &project.0, Existing::Replace).unwrap_err();
        assert!(refused.0.contains("is a link"), "{at}: {refused}");
        assert_eq!(fs::read_dir(&outside.0).unwrap().count(), 0, "{at}");
        assert!(fs::symlink_metadata(&from).unwrap().file_type().is_symlink());
    }
    // A registry's folder whose file leads out of it.
    fs::write(outside.0.join("line.rs"), work.text("out/note/line.rs")).unwrap();
    fs::remove_dir_all(work.0.join("out/note")).unwrap();
    link(&outside.0, &work.0.join("out/note"));
    let project = Folder::new("links-project");
    let refused = install(&registry, "note", &project.0, Existing::Stop).unwrap_err();
    assert!(refused.0.contains("outside the registry"), "{refused}");
    assert!(!project.has("components"));
}

#[test]
fn something_else_in_the_place_of_a_file_or_a_folder_is_refused() {
    let work = published("places");
    let registry = open(&work.0.join("out"));
    let file = Folder::with("places-file", &[("components", "a file")]);
    assert!(install(&registry, "card", &file.0, Existing::Replace).unwrap_err().0.contains("is not a folder"));
    let folder = Folder::with("places-folder", &[("components/card.rs/a.txt", "a")]);
    assert!(install(&registry, "card", &folder.0, Existing::Replace).unwrap_err().0.contains("is not a file"));
    assert_eq!((file.text("components"), folder.text("components/card.rs/a.txt")), ("a file".into(), "a".into()));
}

#[test]
fn the_commands_do_what_their_flags_say() {
    let source = source("commands");
    let work = Folder::with("commands-work", &[("root.pem", &certificates::root_pem(1)), ("project/components/part.rs", "mine")]);
    let at = |name: &str| work.0.join(name).to_str().unwrap().to_string();
    let command = |words: &[&str]| run(&words.iter().map(|word| word.to_string()).collect::<Vec<_>>());
    let (out, pem, project) = (at("out"), at("root.pem"), at("project"));
    assert_eq!(command(&["publish", "small", source.0.to_str().unwrap(), &out]).unwrap().unwrap(), "2 components, 5 files\n");
    let server = Server::new(Path::new(&out));
    let list = command(&["list", &server.address, "--roots", &pem]).unwrap().unwrap();
    assert_eq!(list, format!("{:<20} A card with a title, e.g. one.\n{:<20} A note.\n", "card", "note"));
    assert_eq!(command(&["list", &out]).unwrap().unwrap(), list);

    let add = ["add", &server.address, "card", &project, "--roots", &pem];
    assert!(command(&add).unwrap_err().0.contains("--replace or --keep"));
    assert!(command(&[&add[..], &["--keep"]].concat()).unwrap().unwrap().contains("kept      "));
    assert_eq!(work.text("project/components/part.rs"), "mine");
    let replaced = command(&[&add[..], &["--replace"]].concat()).unwrap().unwrap();
    assert!(replaced.contains("replaced  ") && replaced.ends_with("needs the crates: datetime, ui\n"), "{replaced}");
    let note = command(&["add", &out, "note", &project]).unwrap().unwrap();
    assert!(note.contains("add to components/mod.rs:\npub mod note;\nneeds"), "{note}");

    for words in [
        &["add", &out, "card", &project, "--keep", "--replace"][..],
        &["add", &out, "card", &project, "--force"],
        &["add", &out, "card"],
        &["list", &out, "--replace"],
        &["list", &out, "--roots"],
        &["list"],
        &[],
    ] {
        assert_eq!(command(words).unwrap(), None, "{words:?}");
    }
}
