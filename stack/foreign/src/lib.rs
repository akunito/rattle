//! `foreign`: the calls into other languages that the stack needs and plain Rust cannot make, each in
//! its own module, so that the crates that use them stay free of `unsafe` (issue 850).
//!
//! Owns: `prng` (on Windows, `ProcessPrng` of `bcryptprimitives.dll`, the system's random bytes),
//! `webview` (on macOS and Windows, windows with the system's web view), `platform` (on macOS, the permission
//! for the camera and the microphone, and the Dock icon's label), `panel` (on macOS, the panels for
//! choosing files), `entitlement` (on macOS, what the program's signature opens to it), `icloud` (on macOS,
//! the files that a program keeps in iCloud) and `gamekit` (on macOS, Game Center: who plays, scores,
//! achievements and the proof of who plays for a server).
//! Never absorbs: any logic. A module here is one declaration, one `unsafe` block with its `SAFETY`
//! comment, and a safe function that says what it does and does not promise; what to do with the
//! answer belongs to the caller (`crypto::random` decides what a failure means). No crates.
//!
//! `webview` needs more than one call, since AppKit calls back into it; it still asks its caller
//! what to answer.
//!
//! On any other system the crate is empty: it compiles and has nothing to call.

#[cfg(target_os = "macos")]
pub mod entitlement;
#[cfg(target_os = "macos")]
pub mod gamekit;
#[cfg(target_os = "macos")]
pub mod icloud;
#[cfg(windows)]
pub mod prng;
#[cfg(target_os = "macos")]
pub mod panel;
#[cfg(target_os = "macos")]
pub mod platform;
#[cfg(target_os = "macos")]
pub mod webview;
#[cfg(windows)]
#[path = "webview/windows.rs"]
pub mod webview;

#[cfg(test)]
mod tests;
