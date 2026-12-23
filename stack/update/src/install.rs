//! Puts a new version in the place of the app, and takes it back if it does not start.
//!
//! The new app is made whole in a hidden folder beside the old one, `.NAME.app.update`. Then the
//! two change places in one step of the file system (`foreign::exchange`): at every moment there is
//! a whole app at its place, also if the power fails. The old version is in the hidden folder from
//! then on, and goes when the new one calls `Updater::started`.
//!
//! Who changes any of this holds a lock on the folder that the app is in. The system lets go of it
//! when the program ends, and it leaves no file behind.

use crate::{package, Error, Package, Updater, Version};
use std::ffi::OsString;
use std::fs::{self, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// How long to wait for another program that is changing an app in the same folder.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// How often to look whether the lock is free, or the new version has started.
const LOOK: Duration = Duration::from_millis(20);

/// A new version in the app's place, with the old one kept.
#[derive(Debug)]
pub struct Installed {
    places: Places,
    version: Version,
}

#[derive(Debug)]
struct Places {
    /// The folder that the app is in.
    parent: PathBuf,
    app: PathBuf,
    /// The hidden folder, and in it the app that is not in its place.
    aside: PathBuf,
    kept: PathBuf,
    /// What `aside` is called while it is being removed.
    leaving: PathBuf,
}

impl Places {
    fn of(app: &Path) -> Result<Places, Error> {
        let app = fs::canonicalize(app)?;
        let (Some(parent), Some(name)) = (app.parent(), app.file_name()) else { return Err(Error::NotAnApp) };
        if app.extension().is_none_or(|e| e != "app") || !app.is_dir() {
            return Err(Error::NotAnApp);
        }
        let hidden = |end: &str| {
            let mut hidden = OsString::from(".");
            hidden.push(name);
            hidden.push(end);
            parent.join(hidden)
        };
        let aside = hidden(".update");
        Ok(Places { parent: parent.into(), kept: aside.join(name), aside, leaving: hidden(".old"), app: app.clone() })
    }

    fn lock(&self) -> Result<fs::File, Error> {
        let folder = fs::File::open(&self.parent)?;
        let since = Instant::now();
        loop {
            match folder.try_lock() {
                Ok(()) => return Ok(folder),
                Err(TryLockError::WouldBlock) if since.elapsed() < LOCK_WAIT => std::thread::sleep(LOOK),
                Err(TryLockError::WouldBlock) => return Err(Error::Busy),
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
    }

    /// Whether an app is kept aside. False only if there is none, not if that can't be told.
    fn is_kept(&self) -> Result<bool, Error> {
        Ok(self.aside.try_exists()?)
    }

    /// Removes what is aside. It is renamed first, so that it is gone at once for who waits for that.
    fn clear(&self) -> Result<(), Error> {
        remove(&self.leaving)?;
        match fs::rename(&self.aside, &self.leaving) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            renamed => {
                renamed?;
                remove(&self.leaving)
            }
        }
    }
}

fn remove(folder: &Path) -> Result<(), Error> {
    match fs::remove_dir_all(folder) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// The `id` and the version in an app's `Info.plist`, as `app package` writes it.
pub(crate) fn about(app: &Path) -> Result<(String, Version), Error> {
    let plist = fs::read_to_string(app.join("Contents/Info.plist"))?;
    let get = |key: &str| {
        let (_, rest) = plist.split_once(&format!("<key>{key}</key>"))?;
        Some(rest.trim_start().strip_prefix("<string>")?.split_once("</string>")?.0)
    };
    let version = get("CFBundleShortVersionString").and_then(Version::parse);
    Ok((get("CFBundleIdentifier").ok_or(Error::Plist)?.into(), version.ok_or(Error::Plist)?))
}

/// Refused where no single step does this: two would leave a moment without an app.
fn exchange(a: &Path, b: &Path) -> Result<(), Error> {
    #[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
    foreign::exchange::exchange(a, b)?;
    #[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
    return Err(io::Error::new(io::ErrorKind::Unsupported, format!("{} and {} can't change places here", a.display(), b.display())).into());
    #[allow(unreachable_code)]
    Ok(())
}

fn unpack(bytes: &[u8], app: &Path) -> Result<(), Error> {
    for file in package::read(bytes)? {
        let path = app.join(file.path);
        fs::create_dir_all(path.parent().unwrap_or(app))?;
        // New, so that two paths that this file system takes for one are an error.
        let mut out = fs::File::create_new(&path)?;
        out.write_all(&bytes[file.at])?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            out.set_permissions(fs::Permissions::from_mode(if file.runs { 0o755 } else { 0o644 }))?;
        }
        // On the disk before the app takes its place.
        out.sync_all()?;
    }
    Ok(())
}

/// The app that this program is in: `NAME.app` for `NAME.app/Contents/MacOS/PROGRAM`. `None` for a
/// program that is in no app, as in development.
pub fn current_app() -> Option<PathBuf> {
    app_of(&std::env::current_exe().ok()?)
}

pub(crate) fn app_of(program: &Path) -> Option<PathBuf> {
    let folder = program.parent().filter(|f| f.ends_with("Contents/MacOS"))?;
    folder.ancestors().nth(2).filter(|app| app.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
}

/// What starts `app` as a double click does, and ends when the app ends.
pub fn opener(app: &Path) -> Command {
    let mut open = Command::new("/usr/bin/open");
    open.args(["-n", "-W"]).arg(app);
    open
}

impl Updater {
    /// Puts `package` in the place of `app` and keeps the version that was there. If it fails, the
    /// app is as it was.
    pub fn install(&self, package: &Package, app: &Path) -> Result<Installed, Error> {
        let places = Places::of(app)?;
        let _lock = places.lock()?;
        // The app on the disk, which another copy of this program may have updated.
        let (id, version) = about(&places.app)?;
        if id != self.id || package.manifest.id != self.id {
            return Err(Error::WrongApp);
        }
        if package.manifest.version <= version {
            return Err(Error::Older);
        }
        if places.is_kept()? {
            return Err(Error::Waiting);
        }
        fs::create_dir(&places.aside)?;
        let done = unpack(&package.bytes, &places.kept).and_then(|()| {
            if about(&places.kept)? != (package.manifest.id.clone(), package.manifest.version) {
                return Err(Error::Package("the app in it is not the one that its manifest names"));
            }
            exchange(&places.app, &places.kept)
        });
        if let Err(e) = done {
            let _ = places.clear();
            return Err(e);
        }
        Ok(Installed { places, version: package.manifest.version })
    }

    /// For the app to call when it has started and works, a window on the screen say. Removes the
    /// version that was kept, or what an update that was cut off left behind. A program of another
    /// version than the app on the disk changes nothing.
    pub fn started(&self, app: &Path) -> Result<(), Error> {
        let places = Places::of(app)?;
        let _lock = places.lock()?;
        if about(&places.app)? == (self.id.clone(), self.version) { places.clear() } else { Ok(()) }
    }
}

impl Installed {
    /// Starts the new version with `command` (`opener`, on macOS) and waits until it has called
    /// `Updater::started`. This program should then end. If the new version ends before that, or
    /// can't be started, the old one is put back and this is `Error::DidNotStart`. If it has done
    /// neither after `wait`, this is `Error::NoAnswer` and both versions are still there: it may be
    /// running, so only `undo` takes it away.
    pub fn restart(&self, mut command: Command, wait: Duration) -> Result<(), Error> {
        let since = Instant::now();
        let Ok(mut child) = command.spawn() else {
            self.undo()?;
            return Err(Error::DidNotStart);
        };
        loop {
            let ended = child.try_wait()?.is_some();
            // Looked at after the child: it may have started well and ended since.
            if !self.places.is_kept()? {
                return Ok(());
            }
            if ended {
                self.undo()?;
                return Err(Error::DidNotStart);
            }
            if since.elapsed() >= wait {
                return Err(Error::NoAnswer);
            }
            std::thread::sleep(LOOK);
        }
    }

    /// Puts the old version back, in one step too, and removes the new one. `Error::Older` if the
    /// old version is no longer there.
    pub fn undo(&self) -> Result<(), Error> {
        let _lock = self.places.lock()?;
        if !self.places.is_kept()? || about(&self.places.app)?.1 != self.version {
            return Err(Error::Older);
        }
        exchange(&self.places.app, &self.places.kept)?;
        self.places.clear()
    }
}
