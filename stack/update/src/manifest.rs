//! What a manifest says, and the signature that comes before it. Pure.
//!
//! The file is one line with the signature, 128 lowercase hexadecimal digits, then the text it
//! signs, a JSON object. The signature is ECDSA on P-256 with SHA-256 over `CONTEXT` and that
//! text, so a signature the same key made for something else is not one for a manifest.

use crate::Error;
use crypto::p256::{Signature, SigningKey, VerifyingKey};
use json::Value;
use std::fmt;

/// The longest manifest that is read.
pub const MAX_MANIFEST: usize = 16 * 1024;

const CONTEXT: &[u8] = b"rattle app update 1\n";

/// One to three numbers, as `app.json` has them. `1.4` and `1.4.0` are the same version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u16; 3]);

impl Version {
    pub fn parse(text: &str) -> Option<Version> {
        let mut numbers = [0; 3];
        for (at, part) in text.split('.').enumerate() {
            let plain = (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()) && (part == "0" || !part.starts_with('0'));
            *numbers.get_mut(at)? = if plain { part.parse().ok()? } else { return None };
        }
        Some(Version(numbers))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0[0], self.0[1], self.0[2])
    }
}

/// What the publisher signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// The app's identifier: "com.example.shop".
    pub id: String,
    pub version: Version,
    /// Where the package is.
    pub url: String,
    /// The package's length in bytes.
    pub size: u64,
    /// The package's SHA-256.
    pub sha256: [u8; 32],
}

impl Manifest {
    /// The manifest in `file`. The signature is checked first: nothing of a file that `key` did not
    /// sign is read, and all that is said about it is `Error::Signature`.
    pub fn open(file: &[u8], key: &VerifyingKey) -> Result<Manifest, Error> {
        let (signature, text) = file.split_first_chunk::<128>().ok_or(Error::Signature)?;
        let text = text.strip_prefix(b"\n").ok_or(Error::Signature)?;
        let signature = unhex::<64>(signature).and_then(|bytes| Signature::from_bytes(&bytes).ok()).ok_or(Error::Signature)?;
        key.verify(&[CONTEXT, text].concat(), &signature).map_err(|_| Error::Signature)?;
        Manifest::read(text)
    }

    /// The file for this manifest, signed with `key`. For the machine that publishes, never the app.
    pub fn seal(&self, key: &SigningKey) -> Vec<u8> {
        let text = json::encode(&Value::Object(vec![
            ("id".into(), Value::String(self.id.clone())),
            ("version".into(), Value::String(self.version.to_string())),
            ("url".into(), Value::String(self.url.clone())),
            // In text: a JSON number is not exact for every length.
            ("size".into(), Value::String(self.size.to_string())),
            ("sha256".into(), Value::String(hex(&self.sha256))),
        ]));
        let signature = key.sign(&[CONTEXT, text.as_bytes()].concat());
        format!("{}\n{text}", hex(&signature.to_bytes())).into_bytes()
    }

    /// A key it does not know is passed over, so that a later manifest can say more.
    fn read(text: &[u8]) -> Result<Manifest, Error> {
        let text = std::str::from_utf8(text).map_err(|_| Error::Manifest("it is not text"))?;
        let value: Value = json::from_str(text).map_err(|_| Error::Manifest("it is not JSON"))?;
        let get = |key: &'static str| value.get(key).and_then(Value::as_str).ok_or(Error::Manifest(key));
        Ok(Manifest {
            id: get("id")?.into(),
            version: Version::parse(get("version")?).ok_or(Error::Manifest("version"))?,
            url: get("url")?.into(),
            size: get("size")?.parse().map_err(|_| Error::Manifest("size"))?,
            sha256: unhex(get("sha256")?.as_bytes()).ok_or(Error::Manifest("sha256"))?,
        })
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `N` bytes from exactly `2 * N` lowercase digits.
fn unhex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut out = [0; N];
    if text.len() != 2 * N {
        return None;
    }
    for (byte, pair) in out.iter_mut().zip(text.chunks_exact(2)) {
        *byte = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(out)
}
