//! Islands: a page of plain HTML in which only some parts are apps, so the
//! browser loads and runs the code of those parts and none of the page's.
//!
//! ```ignore
//! impl Island for Counter {
//!     const NAME: &'static str = "counter";
//!     const FILE: &'static str = "page.wasm";
//! }
//! ui_web::islands!(Counter);
//!
//! markup!(main {
//!     h1 { "Plain HTML" }
//!     aside { island: islands::island::<Counter>(&3) }
//! })
//! ```
//!
//! The server renders the whole tree. The Wasm file starts at the islands
//! that `islands!` lists, so the linker leaves out whatever only the page
//! uses. `islands.js` finds the hosts in the page and starts one app for
//! each. Islands with different files are loaded apart, and only by a page
//! that shows them.
//!
//! Owns: what an island's host carries, and finding the app for a host.
//! Never absorbs: loading the file (`islands.js`), or the snapshot's
//! contents, which each app chooses (`hydration.rs`).

use crate::hydration::{Hydrate, SEED};
use crate::{lazy, start};
use json::{Value, decode, encode};
use ui::element::BuildError;

/// An app that is a part of a page.
pub trait Island: Hydrate {
    /// Tells it from the other islands of the same file.
    const NAME: &'static str;
    /// The Wasm file it is built into: a relative path that ends in
    /// `.wasm`, as for `lazy::chunk`.
    const FILE: &'static str;
}

/// The value of `markup!`'s `island` attribute. The state goes into the page
/// as `Hydrate::save` gives it, where any visitor can read it.
pub fn island<A: Island>(state: &A::State) -> Result<ui::island::Island, BuildError> {
    if !lazy::is_source(A::FILE) {
        return Err(BuildError::BadIsland(A::FILE.to_owned()));
    }
    let state_and_name = Value::Array(vec![Value::String(A::NAME.to_owned()), A::save(state)]);
    Ok(ui::island::Island { source: A::FILE.to_owned(), state: encode(&state_and_name), view: A::view(state) })
}

/// A name and what starts the app of that name. `islands!` makes these.
pub type Entry = (&'static str, fn(&Value) -> usize);

/// The entry of one island.
pub fn entry<A: Island + 'static>() -> Entry {
    (A::NAME, |data| A::restore(data).map_or(0, start::<A>))
}

/// Starts the island that the page asks for. Zero, and no app, when the
/// snapshot is malformed, or names no island of this file or more than one.
pub fn resume(entries: &[Entry]) -> usize {
    let bytes = SEED.take();
    let Some(Value::Array(parts)) = std::str::from_utf8(&bytes).ok().and_then(|text| decode(text).ok()) else {
        return 0;
    };
    let [Value::String(wanted), data] = parts.as_slice() else { return 0 };
    let mut found = entries.iter().filter(|(name, _)| name == wanted);
    match (found.next(), found.next()) {
        (Some((_, open)), None) => open(data),
        _ => 0,
    }
}

/// Makes a Wasm file of the islands it is given. It exports `ui_hydrate`,
/// so a file has one `islands!` and no other app that hydrates.
#[macro_export]
macro_rules! islands {
    ($($app:ty),+ $(,)?) => {
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn ui_hydrate() -> usize {
            $crate::islands::resume(&[$($crate::islands::entry::<$app>()),+])
        }
    };
}
