//! The properties the module docs claim. The keys are made here and used for nothing else. The server
//! is a socket on this machine, and the apps are folders in the system's temporary folder. The
//! version that is started is this test program, which calls `started` as an app does.

use crate::package::{File, MAGIC};
use crate::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;

const ID: &str = "com.example.shop";

fn key(number: u8) -> SigningKey {
    SigningKey::from_bytes(&[number; 32]).unwrap() // not-a-secret
}

fn updater(version: &str, url: &str) -> Updater {
    Updater::new(ID, version, &key(1).public_key(), url).unwrap()
}

fn manifest(id: &str, version: &str) -> Manifest {
    Manifest { id: id.into(), version: Version::parse(version).unwrap(), url: "http://127.0.0.1:9/shop.package".into(), size: 3, sha256: sha256(b"abc") }
}

/// A server that gives each of `answers` to one connection, in order, and then its address is dead.
fn serve(answers: Vec<Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/shop", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for answer in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut seen = Vec::new();
            while !seen.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                seen.push(byte[0]);
            }
            let _ = stream.write_all(&answer);
        }
    });
    url
}

fn ok(body: &[u8]) -> Vec<u8> {
    [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes(), body].concat()
}

#[test]
fn versions_are_compared_by_number() {
    let v = |text| Version::parse(text);
    assert!(v("1.10") > v("1.9.9") && v("2") > v("1.10") && v("1.4") == v("1.4.0"));
    for bad in ["", "1.", "01", "1.2.3.4", "1.-2", "1.2b", "10000", " 1", "+1"] {
        assert_eq!(v(bad), None, "{bad:?}");
    }
    assert!(matches!(Updater::new(ID, "one", &key(1).public_key(), ""), Err(Error::Version)));
    assert!(matches!(Updater::new(ID, "1", &[4; 65], ""), Err(Error::Key)));
}

#[test]
fn a_manifest_opens_only_as_its_publisher_signed_it() {
    let (made, public) = (manifest(ID, "1.5"), key(1).verifying_key());
    let file = made.seal(&key(1));
    assert_eq!(Manifest::open(&file, &public).unwrap(), made);
    assert!(matches!(Manifest::open(&made.seal(&key(2)), &public), Err(Error::Signature)), "another key");
    for at in (0..file.len()).step_by(7).chain([128]) {
        let mut changed = file.clone();
        changed[at] ^= 1;
        assert!(matches!(Manifest::open(&changed, &public), Err(Error::Signature)), "byte {at}");
        assert!(matches!(Manifest::open(&file[..at], &public), Err(Error::Signature)), "cut at {at}");
    }
    // The key's signature on the same text, made for another purpose.
    let plain = key(1).sign(&file[129..]).to_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>();
    let other = [plain.as_bytes(), &file[128..]].concat();
    assert!(matches!(Manifest::open(&other, &public), Err(Error::Signature)), "another purpose");
}

/// Each of these would be another error if its text were looked at.
#[test]
fn nothing_of_a_manifest_is_read_before_its_signature_is_right() {
    let app = updater("1.4", "");
    for text in ["not JSON", "{}"] {
        let file = format!("{}\n{text}", "1".repeat(128));
        assert!(matches!(app.offer(file.as_bytes()), Err(Error::Signature)), "{text}");
    }
    for made in [manifest("com.example.other", "1.5"), manifest(ID, "1.3"), Manifest { size: u64::MAX, ..manifest(ID, "1.5") }] {
        assert!(matches!(app.offer(&made.seal(&key(2))), Err(Error::Signature)), "{made:?}");
    }
}

#[test]
fn only_a_newer_version_of_this_app_is_offered() {
    let app = updater("1.4.2", "");
    let offer = |made: Manifest| app.offer(&made.seal(&key(1)));
    assert_eq!(offer(manifest(ID, "1.5")).unwrap().unwrap().version().to_string(), "1.5.0");
    assert_eq!(offer(manifest(ID, "1.4.2")).unwrap(), None);
    assert!(matches!(offer(manifest(ID, "1.4.1")), Err(Error::Older)));
    assert!(matches!(offer(manifest("com.example.other", "1.5")), Err(Error::WrongApp)));
    assert!(matches!(offer(Manifest { size: MAX_PACKAGE + 1, ..manifest(ID, "1.5") }), Err(Error::TooLarge)));
    assert!(offer(Manifest { size: MAX_PACKAGE, ..manifest(ID, "1.5") }).unwrap().is_some());
}

#[test]
fn the_server_is_asked_and_its_refusals_are_told() {
    let good = manifest(ID, "1.5").seal(&key(1));
    assert!(updater("1.4", &serve(vec![ok(&good)])).check().unwrap().is_some());
    let answer = |bytes: &[u8]| updater("1.4", &serve(vec![bytes.to_vec()])).check();
    assert!(matches!(answer(b"HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n"), Err(Error::Status(404))));
    assert!(matches!(answer(b"HTTP/1.1 302 Go\r\nLocation: http://127.0.0.1/\r\nContent-Length: 0\r\n\r\n"), Err(Error::Status(302))));
    assert!(matches!(answer(&ok(&vec![b'1'; MAX_MANIFEST + 1])), Err(Error::Fetch(client::Error::TooLarge(_)))));
    // With no roots to trust there is no `https`, and it does not become `http`.
    assert!(matches!(updater("1.4", "https://127.0.0.1/").check(), Err(Error::Fetch(client::Error::BadUrl(_)))));
}

#[test]
fn a_package_is_taken_only_whole_and_as_signed() {
    let get = |answer: Vec<u8>| {
        let made = Manifest { url: serve(vec![answer]), ..manifest(ID, "1.5") };
        updater("1.4", "").download(&Offer { manifest: made })
    };
    assert_eq!(get(ok(b"abc")).unwrap().bytes, b"abc");
    assert!(matches!(get(ok(b"abd")), Err(Error::Hash)));
    // Cut short: the server says so, or the connection ends and only the manifest tells.
    assert!(matches!(get(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nab".to_vec()), Err(Error::Fetch(_))));
    assert!(matches!(get(b"HTTP/1.1 200 OK\r\n\r\nab".to_vec()), Err(Error::Length)));
    assert!(matches!(get(ok(b"abcd")), Err(Error::Fetch(client::Error::TooLarge(_)))));
}

fn file(path: &str) -> File {
    File { path: path.into(), runs: false, bytes: path.as_bytes().to_vec() }
}

#[test]
fn a_package_gives_back_its_files_and_no_path_leaves_the_app() {
    let made = package::write(vec![file("Contents/b"), File { runs: true, ..file("Contents/MacOS/a b") }]).unwrap();
    let files = package::read(&made).unwrap();
    let seen: Vec<_> = files.iter().map(|f| (f.path, f.runs, &made[f.at.clone()])).collect();
    assert_eq!(seen, [("Contents/MacOS/a b", true, &b"Contents/MacOS/a b"[..]), ("Contents/b", false, b"Contents/b")]);
    let between = files[0].at.end;
    for cut in (0..made.len()).filter(|cut| ![MAGIC.len(), between].contains(cut)) {
        assert!(package::read(&made[..cut]).is_err(), "cut at {cut}");
    }
    for path in ["Contents/../../x", "/etc/x", "Contents//x", "Contents/.", "Contents/", "x", "../Contents/x", "Contents/a\\b", "Contents/a\n"] {
        assert!(matches!(package::write(vec![file(path)]), Err(Error::Package("a path is outside the app"))), "{path:?}");
    }
    assert!(package::write(vec![file("Contents/a"), file("Contents/a")]).is_err(), "the same path twice");
}

#[test]
fn the_app_is_found_from_its_program() {
    let app = |path: &str| install::app_of(Path::new(path));
    assert_eq!(app("/A/Shop.app/Contents/MacOS/shop"), Some(PathBuf::from("/A/Shop.app")));
    for path in ["/A/target/debug/shop", "/A/Shop/Contents/MacOS/shop", "/A/Shop.app/Contents/Resources/shop", "shop"] {
        assert_eq!(app(path), None, "{path}");
    }
}

#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
mod on_the_disk {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

    /// A folder of the test's own.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Folder {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!("rattle-update-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let path = std::env::temp_dir().join(name);
            fs::create_dir(&path).unwrap();
            Folder(path)
        }

        /// `Shop.app` at `version` in the folder `inside`.
        fn app(&self, inside: &str, id: &str, version: &str) -> PathBuf {
            let app = self.0.join(inside).join("Shop.app");
            fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
            let plist = format!("<dict>\n  <key>CFBundleIdentifier</key>\n  <string>{id}</string>\n  <key>CFBundleShortVersionString</key>\n  <string>{version}</string>\n</dict>\n");
            fs::write(app.join("Contents/Info.plist"), plist).unwrap();
            fs::write(app.join("Contents/MacOS/shop"), version).unwrap();
            app
        }

        fn names(&self, inside: &str) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(self.0.join(inside)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// `Shop.app` at 1.4 in the folder `here`, and a package of 1.5.
    fn ready(folder: &Folder) -> (PathBuf, Package) {
        let new = folder.app("new", ID, "1.5");
        fs::set_permissions(new.join("Contents/MacOS/shop"), fs::Permissions::from_mode(0o755)).unwrap();
        (folder.app("here", ID, "1.4"), packed(&new))
    }

    /// What `download` gives for what `publish` made.
    fn packed(app: &Path) -> Package {
        let made = publish(app, "http://127.0.0.1:9/", &key(1)).unwrap();
        Package { manifest: Manifest::open(&made.manifest, &key(1).verifying_key()).unwrap(), bytes: made.package }
    }

    fn version(app: &Path) -> String {
        install::about(app).unwrap().1.to_string()
    }

    #[test]
    fn an_update_goes_from_the_publisher_to_the_apps_place() {
        let folder = Folder::new();
        let (app, new) = (folder.app("here", ID, "1.4"), folder.app("new", ID, "1.5"));
        let made = publish(&new, "http://127.0.0.1:9/", &key(1)).unwrap();
        // The package has its own server here, so its address is known only after it is packed.
        let made = publish(&new, &serve(vec![ok(&made.package)]), &key(1)).unwrap();
        let old = updater("1.4", &serve(vec![ok(&made.manifest)]));
        let offer = old.check().unwrap().unwrap();
        assert_eq!(offer.size(), made.package.len() as u64);
        old.install(&old.download(&offer).unwrap(), &app).unwrap();
        assert_eq!(fs::read(app.join("Contents/MacOS/shop")).unwrap(), b"1.5");
    }

    #[test]
    fn the_old_version_is_kept_until_the_new_one_has_started() {
        let folder = Folder::new();
        let (app, package) = ready(&folder);
        let old = updater("1.4", "");
        old.install(&package, &app).unwrap();
        assert_eq!(version(&app), "1.5.0");
        let mode = |path: &str| fs::metadata(app.join(path)).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode("Contents/MacOS/shop"), mode("Contents/Info.plist")), (0o755, 0o644));
        assert_eq!(version(&folder.0.join("here/.Shop.app.update/Shop.app")), "1.4.0");
        // The old version, which still runs, does not count as the new one.
        old.started(&app).unwrap();
        assert_eq!(folder.names("here"), [".Shop.app.update", "Shop.app"]);
        assert!(matches!(old.install(&package, &app), Err(Error::Older)));
        updater("1.5", "").started(&app).unwrap();
        assert_eq!(folder.names("here"), ["Shop.app"]);
    }

    #[test]
    fn an_update_that_can_not_be_installed_leaves_the_app_as_it_was() {
        let folder = Folder::new();
        let (app, package) = ready(&folder);
        let refused = |package: &Package, app: &Path| updater("1.4", "").install(package, app).unwrap_err();
        // Signed, and yet not what its manifest says.
        let lying = |manifest: Manifest| Package { manifest, bytes: package.bytes.clone() };
        assert!(matches!(refused(&lying(manifest(ID, "1.6")), &app), Error::Package(_)));
        assert!(matches!(refused(&lying(manifest("com.example.other", "1.5")), &app), Error::WrongApp));
        let cut = Package { manifest: package.manifest.clone(), bytes: package.bytes[..package.bytes.len() - 1].to_vec() };
        assert!(matches!(refused(&cut, &app), Error::Package(_)));
        assert!(matches!(refused(&package, &folder.app("other", "com.example.other", "1.4")), Error::WrongApp));
        assert!(matches!(refused(&package, &folder.app("newer", ID, "1.5")), Error::Older));
        assert!(matches!(refused(&package, &folder.0), Error::NotAnApp));
        assert_eq!((version(&app), folder.names("here")), ("1.4.0".into(), vec!["Shop.app".into()]));
        // An update cut off by a power failure, say. The next start clears it away.
        fs::create_dir(folder.0.join("here/.Shop.app.update")).unwrap();
        assert!(matches!(refused(&package, &app), Error::Waiting));
        updater("1.4", "").started(&app).unwrap();
        updater("1.4", "").install(&package, &app).unwrap();
        assert_eq!(version(&app), "1.5.0");
    }

    #[test]
    fn two_updates_in_one_folder_wait_for_each_other() {
        let folder = Folder::new();
        let (app, package) = ready(&folder);
        let held = fs::File::open(folder.0.join("here")).unwrap();
        held.lock().unwrap();
        std::thread::scope(|scope| {
            let update = scope.spawn(|| updater("1.4", "").install(&package, &app));
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(version(&app), "1.4.0");
            held.unlock().unwrap();
            update.join().unwrap().unwrap();
        });
        assert_eq!(version(&app), "1.5.0");
    }

    /// The program of the new version: this test, started again by `restart` below. Run with the
    /// others it has nothing to do.
    #[test]
    fn the_new_version() {
        if let Some(app) = std::env::var_os("UPDATE_TEST_APP") {
            updater("1.5", "").started(Path::new(&app)).unwrap();
        }
    }

    fn quiet(mut command: Command) -> Command {
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command
    }

    #[test]
    fn a_new_version_that_starts_stays() {
        let folder = Folder::new();
        let (app, package) = ready(&folder);
        let installed = updater("1.4", "").install(&package, &app).unwrap();
        let mut new = quiet(Command::new(std::env::current_exe().unwrap()));
        new.args(["--exact", "tests::on_the_disk::the_new_version"]).env("UPDATE_TEST_APP", &app);
        installed.restart(new, Duration::from_secs(60)).unwrap();
        assert_eq!(version(&app), "1.5.0");
        assert!(matches!(installed.undo(), Err(Error::Older)), "the old version is gone");
    }

    #[test]
    fn a_new_version_that_ends_first_is_taken_back() {
        let folder = Folder::new();
        let (app, package) = ready(&folder);
        for program in ["/usr/bin/false", "/nowhere/at/all"] {
            let installed = updater("1.4", "").install(&package, &app).unwrap();
            let result = installed.restart(quiet(Command::new(program)), Duration::from_secs(60));
            assert!(matches!(result, Err(Error::DidNotStart)), "{program}: {result:?}");
            assert_eq!((version(&app), folder.names("here")), ("1.4.0".into(), vec!["Shop.app".into()]), "{program}");
        }
    }

    #[test]
    fn a_new_version_that_says_nothing_is_taken_back_only_when_asked() {
        let folder = Folder::new();
        let (app, package) = ready(&folder);
        let installed = updater("1.4", "").install(&package, &app).unwrap();
        // It waits for the end of its input, which is when this test lets go of it.
        let mut silent = quiet(Command::new("/bin/cat"));
        let (input, _held) = std::io::pipe().unwrap();
        silent.stdin(input);
        assert!(matches!(installed.restart(silent, Duration::from_millis(100)), Err(Error::NoAnswer)));
        assert_eq!((version(&app), folder.names("here").len()), ("1.5.0".into(), 2));
        installed.undo().unwrap();
        assert_eq!((version(&app), folder.names("here").len()), ("1.4.0".into(), 1));
    }

    #[test]
    fn there_is_a_whole_app_at_every_moment() {
        let folder = Folder::new();
        let (app, package) = ready(&folder);
        // Odd while `install` runs. A look counts only if it began and ended in one `install`, which
        // removes nothing: `undo` may remove the folder that a slow look has already found.
        let (turn, done) = (AtomicUsize::new(0), AtomicBool::new(false));
        std::thread::scope(|scope| {
            let looking = scope.spawn(|| {
                let (mut looks, mut missing) = (0, 0);
                while !done.load(Ordering::SeqCst) {
                    let before = turn.load(Ordering::SeqCst);
                    let there = app.is_dir();
                    if before % 2 == 1 && turn.load(Ordering::SeqCst) == before {
                        looks += 1;
                        missing += usize::from(!there);
                    }
                }
                (looks, missing)
            });
            for _ in 0..50 {
                turn.fetch_add(1, Ordering::SeqCst);
                let installed = updater("1.4", "").install(&package, &app);
                turn.fetch_add(1, Ordering::SeqCst);
                installed.unwrap().undo().unwrap();
            }
            done.store(true, Ordering::SeqCst);
            let (looks, missing) = looking.join().unwrap();
            assert!(looks > 0 && missing == 0, "missing in {missing} of {looks} looks");
        });
    }

    #[test]
    fn a_link_can_not_be_published() {
        let folder = Folder::new();
        let app = folder.app("new", ID, "1.5");
        std::os::unix::fs::symlink("/etc/hosts", app.join("Contents/link")).unwrap();
        assert!(matches!(publish(&app, "", &key(1)), Err(Error::Package("only files and folders can go into it"))));
    }
}
