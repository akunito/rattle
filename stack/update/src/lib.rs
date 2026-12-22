//! `update`: a desktop app on macOS that replaces itself with a new version that its publisher
//! signed. Issue #1160.
//!
//! Owns: the manifest and its signature (`manifest`), the package (`package`), and changing the app
//! on the disk (`install`). `Updater` puts them in order: `check` reads the manifest from the
//! server, `download` the package, `install` puts it in the app's place, `Installed::restart`
//! starts it. `publish` makes the two files for the server.
//!
//! The properties it keeps, tested in `tests.rs`: nothing of a manifest is read before its signature
//! was checked with the key in the app, and nothing of a package before its length and hash were
//! those of the manifest; another app's manifest, an older version, a wrong hash and a package cut
//! short are refused, and the app is then as it was; the app is replaced in one step, and the old
//! version is kept until the new one says that it has started, and is put back if it ends first.
//!
//! It never absorbs: showing anything to the user, when to look for an update, or keeping the
//! private key.
//!
//! Like `ui`, these files are Rattle's Rust dialect (`.rs`), so rustc builds
//! them today; contracts come when a file is renamed to `.rt`.

pub mod install;
pub mod manifest;
pub mod package;

pub use install::{current_app, opener, Installed};
pub use manifest::{Manifest, Version, MAX_MANIFEST};

use client::request::Request;
use crypto::p256::{SigningKey, VerifyingKey};
use crypto::sha2::sha256;
use std::path::Path;
use std::time::Duration;
use std::{fmt, fs, io};

/// The largest package, unless `Updater::max_package` says another. It is held in memory.
pub const MAX_PACKAGE: u64 = 256 * 1024 * 1024;

/// Why there is no update.
#[derive(Debug)]
pub enum Error {
    /// The key in the app is not a public key on P-256.
    Key,
    /// The version in the app is not one to three numbers.
    Version,
    /// The key in the app did not sign this manifest.
    Signature,
    /// The manifest is signed and still can't be used: this key is missing or wrong.
    Manifest(&'static str),
    /// The manifest, or the app at that place, is another app's.
    WrongApp,
    /// The version is older than the one that is there, or the same.
    Older,
    /// The manifest names a package larger than `max_package`.
    TooLarge,
    /// The package has another length than the manifest says: it was cut short, say.
    Length,
    /// The package has another hash than the manifest says.
    Hash,
    /// The package is the one that was signed and still can't be used.
    Package(&'static str),
    /// The server answered with this status.
    Status(u16),
    /// The server gave no answer that can be read.
    Fetch(client::Error),
    /// Not the folder of a `.app`.
    NotAnApp,
    /// The app has no `Info.plist` as `app package` writes it.
    Plist,
    /// Another program was changing an app in the same folder for too long.
    Busy,
    /// An earlier update waits for the app to be started again.
    Waiting,
    /// The new version did not start. The old one is back.
    DidNotStart,
    /// The new version neither ended nor said that it started. Both are still there.
    NoAnswer,
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::Key => "the key in the app is not a public key",
            Error::Version => "the version in the app is not one to three numbers",
            Error::Signature => "the update is not signed by the app's publisher",
            Error::Manifest(what) => return write!(f, "the update's manifest can't be used: {what}"),
            Error::WrongApp => "the update is for another app",
            Error::Older => "the update is not newer than the app",
            Error::TooLarge => "the update is too large",
            Error::Length => "the update did not arrive whole",
            Error::Hash => "the update is not the file that was signed",
            Error::Package(what) => return write!(f, "the update can't be used: {what}"),
            Error::Status(status) => return write!(f, "the update server answered {status}"),
            Error::Fetch(e) => return write!(f, "the update server could not be read: {e:?}"),
            Error::NotAnApp => "this is not an app that can be updated",
            Error::Plist => "the app does not say which version it is",
            Error::Busy => "another app is being updated",
            Error::Waiting => "an update is already there: start the app again",
            Error::DidNotStart => "the new version did not start, so the old one is back",
            Error::NoAnswer => "the new version did not say that it started",
            Error::Io(e) => return write!(f, "the app could not be changed: {e}"),
        })
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        Error::Io(e)
    }
}

/// What an app knows about itself and its publisher.
#[derive(Clone, Debug)]
pub struct Updater {
    id: String,
    version: Version,
    key: VerifyingKey,
    url: String,
    /// For both requests. `tls` has the roots to trust for `https://`; `max_body` is not used.
    pub options: client::Options,
    /// For the package, in place of `options.timeout`: 10 minutes.
    pub package_timeout: Duration,
    pub max_package: u64,
}

/// A newer version, from a manifest whose signature was right. Only `Updater::check` makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    manifest: Manifest,
}

impl Offer {
    pub fn version(&self) -> Version {
        self.manifest.version
    }

    /// In bytes.
    pub fn size(&self) -> u64 {
        self.manifest.size
    }
}

/// A package with the length and the hash that were signed. Only `Updater::download` makes one.
pub struct Package {
    manifest: Manifest,
    bytes: Vec<u8>,
}

impl fmt::Debug for Package {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Package({} {})", self.manifest.id, self.manifest.version)
    }
}

impl Updater {
    /// For the app `id` at `version`, both as in `app.json`. `key` is the publisher's public key
    /// (`SigningKey::public_key`), built into the program, and `url` is where the manifest is.
    pub fn new(id: &str, version: &str, key: &[u8], url: &str) -> Result<Updater, Error> {
        Ok(Updater {
            id: id.into(),
            version: Version::parse(version).ok_or(Error::Version)?,
            key: VerifyingKey::from_bytes(key).map_err(|_| Error::Key)?,
            url: url.into(),
            options: client::Options::default(),
            package_timeout: Duration::from_secs(600),
            max_package: MAX_PACKAGE,
        })
    }

    /// The version that the server offers, or `None` if it is the one that runs.
    pub fn check(&self) -> Result<Option<Offer>, Error> {
        self.offer(&fetch(&self.url, client::Options { max_body: MAX_MANIFEST, ..self.options.clone() })?)
    }

    /// What `check` says of the manifest `file`.
    fn offer(&self, file: &[u8]) -> Result<Option<Offer>, Error> {
        let manifest = Manifest::open(file, &self.key)?;
        if manifest.id != self.id {
            return Err(Error::WrongApp);
        }
        if manifest.version < self.version {
            return Err(Error::Older);
        }
        if manifest.size > self.max_package {
            return Err(Error::TooLarge);
        }
        Ok((manifest.version > self.version).then_some(Offer { manifest }))
    }

    /// The package of `offer`, whole and as signed.
    pub fn download(&self, offer: &Offer) -> Result<Package, Error> {
        let max_body = usize::try_from(offer.manifest.size).map_err(|_| Error::TooLarge)?;
        let options = client::Options { max_body, timeout: self.package_timeout, ..self.options.clone() };
        let bytes = fetch(&offer.manifest.url, options)?;
        if bytes.len() != max_body {
            return Err(Error::Length);
        }
        if sha256(&bytes) != offer.manifest.sha256 {
            return Err(Error::Hash);
        }
        Ok(Package { manifest: offer.manifest.clone(), bytes })
    }
}

/// A redirect is not followed: it is an answer with another status.
fn fetch(url: &str, options: client::Options) -> Result<Vec<u8>, Error> {
    let answer = Request::new("GET", url).and_then(|request| client::send(&request, &options)).map_err(Error::Fetch)?;
    if answer.status == 200 { Ok(answer.body) } else { Err(Error::Status(answer.status)) }
}

/// The two files for the server.
pub struct Published {
    pub manifest: Vec<u8>,
    pub package: Vec<u8>,
}

/// Packs the finished and signed `app`, which will be at `url`, and signs its manifest with `key`.
/// For the machine that publishes. A link is refused, as `app package` does; an empty folder and
/// what macOS keeps beside a file (extended attributes) are left out.
pub fn publish(app: &Path, url: &str, key: &SigningKey) -> Result<Published, Error> {
    let (id, version) = install::about(app)?;
    let mut files = Vec::new();
    collect(app, "", &mut files)?;
    let package = package::write(files)?;
    let manifest = Manifest { id, version, url: url.into(), size: package.len() as u64, sha256: sha256(&package) };
    Ok(Published { manifest: manifest.seal(key), package })
}

fn collect(folder: &Path, prefix: &str, files: &mut Vec<package::File>) -> Result<(), Error> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|_| Error::Package("a file's name is not text"))?;
        let (path, kind) = (format!("{prefix}{name}"), entry.file_type()?);
        if kind.is_dir() {
            collect(&entry.path(), &format!("{path}/"), files)?;
        } else if !kind.is_file() {
            return Err(Error::Package("only files and folders can go into it"));
        } else if name != ".DS_Store" {
            #[cfg(unix)]
            let runs = std::os::unix::fs::PermissionsExt::mode(&entry.metadata()?.permissions()) & 0o111 != 0;
            #[cfg(not(unix))]
            let runs = false;
            files.push(package::File { path, runs, bytes: fs::read(entry.path())? });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
