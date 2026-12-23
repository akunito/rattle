//! Tests of `foreign`. Each module is for one system, so its tests run only there: `prng` and the second `webview` on
//! Windows (`stack\test.ps1 foreign`), the first `webview`, `platform` and `icloud` on macOS. On any other system the crate is
//! empty.

#[cfg(target_os = "macos")]
mod webview {
    use crate::webview::offscreen::Offscreen;
    use crate::webview::{
        Act, App, Error, Follow, Happened, MAX_SIDE, Program, Request, Response, hotkey, picture, quit, run,
        wake, within,
    };

    struct Owner(#[allow(dead_code)] std::sync::Arc<()>);

    impl Program for Owner {
        fn serve(&mut self, _: u64, _: &Request<'_>) -> Response {
            Response { status: 200, content_type: String::new(), body: Vec::new() }
        }
        fn happened(&mut self, _: u64, _: Happened) {}
        fn chosen(&mut self, _: u64) {}
        fn pressed(&mut self, _: u64) {}
        fn refused(&mut self, _: u64, _: hotkey::Refusal) {}
        fn next(&mut self) -> Option<(u64, Act)> {
            None
        }
    }

    fn app() -> App<'static> {
        App { title: "t", visible: false, scheme: "app", url: "app://localhost/", follow: |_, _| Follow::Refuse }
    }

    /// The window itself needs the main thread, which the test runner keeps: `stack/ui-desktop/test.py`
    /// opens a real one.
    #[test]
    fn a_window_off_the_main_thread_is_refused_and_its_answers_are_dropped() {
        let owned = std::sync::Arc::new(());
        let kept = owned.clone();
        let result = std::thread::spawn(move || {
            quit(); // with no window, nothing
            wake(); // the same
            run(&app(), Box::new(Owner(kept)))
        });
        assert_eq!(result.join().unwrap(), Err(Error::NotMainThread));
        assert_eq!(std::sync::Arc::strong_count(&owned), 1);
    }

    /// The size is looked at first, so this needs no main thread; a size that is fine gets as far as the thread.
    #[test]
    fn a_picture_with_no_pixels_or_too_many_is_refused() {
        let take = |width, height| {
            std::thread::spawn(move || {
                let taken = picture(&app(), (width, height), Box::new(Owner(Default::default()))).map(|_| ());
                let opened = Offscreen::open(&app(), (width, height), Box::new(Owner(Default::default())));
                assert_eq!(opened.map(|_| ()), taken);
                taken
            }).join().unwrap()
        };
        let most = MAX_SIDE as f64;
        for (width, height) in [(0.0, 9.0), (9.0, -1.0), (f64::NAN, 9.0), (most + 0.5, 9.0), (9.0, f64::INFINITY)] {
            assert_eq!(take(width, height), Err(Error::NoPicture), "{width} by {height}");
        }
        assert_eq!(take(most, 0.5), Err(Error::NotMainThread));
    }

    #[test]
    fn a_window_has_a_finite_size_and_place() {
        let far = MAX_SIDE as f64;
        for (asked, given) in [
            ((3000.5, -40.0), (3000.5, -40.0)), ((far, -far), (far, -far)), ((far + 1.0, -far - 1.0), (far, -far)),
            ((f64::INFINITY, f64::NEG_INFINITY), (far, -far)), ((-1e300, 1e300), (-far, far)),
        ] {
            let at = within(asked);
            assert_eq!((at.x, at.y), given, "{asked:?}");
        }
        let at = within((f64::NAN, f64::NAN));
        assert!(at.x.is_finite() && at.y.is_finite());
    }

    /// Nothing checks the thread again after `open`, so the type has to stay there. This does not compile when
    /// `Offscreen` is `Send`: `_` could then be either.
    #[test]
    fn an_offscreen_page_cannot_leave_its_thread() {
        trait Sent<T> {
            fn one() {}
        }
        impl<T> Sent<()> for T {}
        impl<T: Send> Sent<u8> for T {}
        <Offscreen as Sent<_>>::one();
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use crate::platform::{Media, ask_media, badge, declared, media_status};

    /// This test program is not in an app, so it has no `Info.plist`; `stack/ui-desktop/native.py` has one.
    #[test]
    fn without_a_reason_in_info_plist_nothing_is_asked() {
        for media in [Media::Camera, Media::Microphone] {
            assert!(!declared(media.key()));
            assert!(!ask_media(media));
            assert!(media_status(media).is_some_and(|status| (0..4).contains(&status)), "{media:?}");
        }
    }

    #[test]
    fn the_dock_icon_is_left_alone_without_a_window() {
        assert_eq!(badge("3"), None);
    }
}

/// The system's own calls on this program and on files in the temporary folder. The program names no developer, so
/// iCloud itself is closed to it.
#[cfg(target_os = "macos")]
mod icloud {
    use crate::entitlement::has;
    use crate::icloud::{Access, container, coordinated, signed_in, uploaded};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc::channel;
    use std::time::Duration;
    use std::{env, fs, thread};

    /// A folder for one test, by its whole name, without a link on the way.
    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Place {
            let path = env::temp_dir().canonicalize().unwrap().join(format!("foreign-{}-{name}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Place(path)
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    // Keys that any program may have. macOS ends one whose signature has another key and no developer's leave for it.
    const YES: &str = "com.apple.security.cs.allow-jit";
    const NO: &str = "com.apple.security.cs.disable-library-validation";
    const LIST: &str = "com.apple.security.cs.allow-unsigned-executable-memory";

    #[test]
    fn a_program_has_the_entitlements_of_its_signature() {
        const AGAIN: &str = "FOREIGN_TESTS_SIGNED";
        if env::var_os(AGAIN).is_some() {
            assert_eq!([YES, NO, LIST, "com.apple.security.cs.other"].map(has), [true, false, true, false]);
            return;
        }
        assert_eq!([YES, "com.apple.developer.icloud-services"].map(has), [false, false]);

        // The same test in a copy of this program with a signature that has them.
        let place = Place::new("signed");
        let (copy, list) = (place.0.join("copy"), place.0.join("list.plist"));
        fs::copy(env::current_exe().unwrap(), &copy).unwrap();
        let text = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>{YES}</key><true/>\
             <key>{NO}</key><false/><key>{LIST}</key><array><string>x</string></array></dict></plist>"
        );
        fs::write(&list, text).unwrap();
        let signed = Command::new("/usr/bin/codesign").args(["--force", "--sign", "-", "--entitlements"]).arg(&list).arg(&copy).output();
        let signed = signed.unwrap();
        assert!(signed.status.success(), "{signed:?}");
        let test = "tests::icloud::a_program_has_the_entitlements_of_its_signature";
        let ran = Command::new(&copy).args(["--exact", test]).env(AGAIN, "1").output().unwrap();
        assert!(ran.status.success() && String::from_utf8_lossy(&ran.stdout).contains("1 passed"), "{ran:?}");
    }

    #[test]
    fn without_an_entitlement_there_is_no_container_whoever_is_signed_in() {
        assert_eq!(signed_in(), signed_in()); // either: it is about this Mac
        assert_eq!([None, Some("iCloud.org.openrattle.none"), Some("")].map(container), [None, None, None]);
    }

    #[test]
    fn a_file_is_read_written_and_removed_at_the_place_that_the_system_gives() {
        let place = Place::new("files");
        let file = place.0.join("a b\u{e9}.save");
        let mut calls = 0;
        coordinated(&file, Access::Write, &mut |path| {
            calls += 1;
            fs::write(path, b"one").unwrap();
        }).unwrap();
        assert_eq!((calls, fs::read(&file).unwrap()), (1, b"one".to_vec()));
        let mut found = Vec::new();
        coordinated(&file, Access::Read, &mut |path| found = fs::read(path).unwrap()).unwrap();
        assert_eq!(found, b"one");
        let mut names = 0;
        coordinated(&place.0, Access::Look, &mut |path| names = fs::read_dir(path).unwrap().count()).unwrap();
        assert_eq!(names, 1);
        assert_eq!(uploaded(&file), Ok(false)); // it isn't kept in iCloud
        coordinated(&file, Access::Delete, &mut |path| fs::remove_file(path).unwrap()).unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn a_path_that_is_not_whole_is_refused() {
        for path in ["a.save", "", "/a\0b"] {
            let mut called = false;
            let refused = coordinated(Path::new(path), Access::Read, &mut |_| called = true).unwrap_err();
            assert_eq!((refused.domain.as_str(), refused.code, called), ("", 0, false), "{path:?}");
            assert_eq!(refused.text, "not a whole path in UTF-8", "{path:?}");
            assert!(uploaded(Path::new(path)).is_err());
        }
    }

    #[test]
    fn a_call_inside_another_is_refused_and_the_next_one_is_not() {
        let place = Place::new("inside");
        let (file, other) = (place.0.join("a.save"), place.0.join("b.save"));
        let (mut inner, mut called) = (None, false);
        coordinated(&file, Access::Write, &mut |_| {
            inner = Some(coordinated(&other, Access::Read, &mut |_| called = true));
        }).unwrap();
        assert!(!called);
        assert_eq!(inner.unwrap().unwrap_err().text, "one file at a time");
        coordinated(&file, Access::Write, &mut |_| ()).unwrap();
    }

    #[test]
    fn a_reader_waits_until_the_writer_is_done() {
        let place = Place::new("turn");
        let file = place.0.join("a.save");
        let (began, writing) = channel();
        let writer = thread::spawn({
            let file = file.clone();
            move || {
                coordinated(&file, Access::Write, &mut |path| {
                    fs::write(path, b"half").unwrap();
                    began.send(()).unwrap();
                    thread::sleep(Duration::from_millis(300));
                    fs::write(path, b"whole").unwrap();
                })
            }
        });
        writing.recv().unwrap();
        let mut found = Vec::new();
        coordinated(&file, Access::Read, &mut |path| found = fs::read(path).unwrap()).unwrap();
        assert_eq!(found, b"whole");
        writer.join().unwrap().unwrap();
    }
}

/// These need WebView2, but no screen.
#[cfg(windows)]
mod webview {
    use crate::webview::{Act, App, Error, Follow, Happened, Program, Request, Response, Window, hotkey, quit, run};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use std::thread;

    /// The tests share a process, in which one program runs at a time.
    fn turn() -> MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock().unwrap_or_else(PoisonError::into_inner)
    }

    const APP: App<'static> =
        App { title: "none", visible: false, scheme: "app", url: "app://localhost/", follow: |_, _| Follow::Refuse };

    /// Does what the closure says when it is asked what to do next, and sends the windows that it hears are closed.
    struct Asked<F>(F, Option<Sender<u64>>);

    impl<F: FnMut() -> Option<(u64, Act)>> Program for Asked<F> {
        fn serve(&mut self, _: u64, _: &Request<'_>) -> Response {
            Response { status: 200, content_type: String::new(), body: Vec::new() }
        }

        fn happened(&mut self, window: u64, what: Happened) {
            if let (Happened::Closed, Some(closed)) = (what, &self.1) {
                closed.send(window).expect("the test waits");
            }
        }

        fn chosen(&mut self, _: u64) {}

        fn pressed(&mut self, _: u64) {}

        fn refused(&mut self, _: u64, _: hotkey::Refusal) {}

        fn next(&mut self) -> Option<(u64, Act)> {
            (self.0)()
        }
    }

    /// Without a window, `run` ends by itself.
    fn run_without_a_window() -> Result<(), Error> {
        run(&APP, Box::new(Asked(|| None, None)))
    }

    fn unseen(parent: Option<u64>) -> Act {
        let (title, size, min_size) = (String::new(), (200.0, 100.0), (1.0, 1.0));
        Act::Open(Window { title, size, min_size, resizable: true, title_bar: true, visible: false, parent })
    }

    #[test]
    fn one_program_runs_at_a_time_whatever_the_thread() {
        let _turn = turn();
        for _ in 0..2 {
            let (answer, second) = channel();
            let ask = move || {
                let result = thread::spawn(run_without_a_window).join().expect("the second run panicked");
                answer.send(result).expect("the test waits");
                None
            };
            assert_eq!(run(&APP, Box::new(Asked(ask, None))), Ok(()));
            assert_eq!(second.recv(), Ok(Err(Error::AlreadyRunning)));
        }
    }

    /// Without `keep_classes`, WebView2 ends the process here.
    #[test]
    fn a_program_runs_after_the_thread_of_the_last_one_has_ended() {
        let _turn = turn();
        for _ in 0..3 {
            assert_eq!(thread::spawn(run_without_a_window).join().expect("no panic"), Ok(()));
        }
    }

    #[test]
    fn a_program_that_panics_does_not_keep_the_next_one_from_running() {
        let _turn = turn();
        let mut to_do = vec![(1, unseen(None))];
        let ask = move || Some(to_do.pop().expect("the test's own panic"));
        assert!(catch_unwind(AssertUnwindSafe(|| run(&APP, Box::new(Asked(ask, None))))).is_err());
        assert_eq!(run_without_a_window(), Ok(()));
        assert_eq!(thread::spawn(run_without_a_window).join().expect("no panic is left"), Ok(()));
    }

    /// As on macOS. Windows itself closes a child with its parent.
    #[test]
    fn quit_closes_a_window_and_its_child_without_telling_the_program() {
        let _turn = turn();
        let (closed, heard) = channel();
        let mut to_do = vec![(2, unseen(Some(1))), (1, unseen(None))];
        let ask = move || to_do.pop().or_else(|| {
            quit();
            None
        });
        assert_eq!(run(&APP, Box::new(Asked(ask, Some(closed)))), Ok(()));
        assert_eq!(heard.iter().collect::<Vec<_>>(), []);
    }
}

#[cfg(windows)]
mod prng {
    use crate::prng::process_prng;

    #[test]
    fn an_empty_buffer_is_success_at_once() {
        assert!(process_prng(&mut []));
    }

    #[test]
    fn the_system_fills_every_byte_of_every_size_and_two_fills_differ() {
        for len in [1usize, 2, 31, 32, 33, 255, 256, 4097, 70_000] {
            let mut buf = vec![0u8; len];
            assert!(process_prng(&mut buf), "ProcessPrng said no for {len} bytes");
            for piece in buf.chunks(4096).filter(|p| p.len() >= 16) {
                assert!(piece.iter().any(|&b| b != 0), "a piece of a {len}-byte fill was left empty");
            }
            // The very end, so that a call that fills too little is seen at once.
            let tail = &buf[len.saturating_sub(16)..];
            assert!(len < 16 || tail.iter().any(|&b| b != 0), "the end of {len} bytes was not written");
        }
        let mut a = [0u8; 32];
        let mut b = [0u8; 32];
        assert!(process_prng(&mut a) && process_prng(&mut b));
        assert_ne!(a, b, "two 32-byte fills were equal (chance 2^-256)");
        assert_ne!(a, [0u8; 32]);
    }

    #[test]
    fn a_large_buffer_is_filled_by_one_call_and_about_half_of_its_bits_are_ones() {
        let len = 33 << 20;
        let mut buf = vec![0u8; len];
        assert!(process_prng(&mut buf));
        let tail = &buf[len - (1 << 20)..];
        assert!(tail.chunks(4096).all(|p| p.iter().any(|&b| b != 0)), "the end was not written");
        // 4,194,304 of 8,388,608 bits, a standard deviation of 1,448, six deviations allowed (as in
        // `crypto::random`): finds a source that is broken in an obvious way, nothing finer.
        let ones: u64 = tail.iter().map(|b| u64::from(b.count_ones())).sum();
        assert!(ones.abs_diff(4_194_304) < 8_700, "{ones} one bits in a MiB");
    }
}