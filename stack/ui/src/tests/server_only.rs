use crate::{on_server, server_only, value_if};

server_only! {
    const WORD: &str = "server";

    fn word() -> &'static str {
        WORD
    }
}

#[test]
fn a_crates_own_tests_see_its_server_code() {
    assert_eq!(on_server!(word().len()), Some(6));
    assert_eq!(word(), "server");
}

// The rest needs no second build, so Rattle runs it as rustc does. That a real client program holds no byte of the
// marked code is what stack/ui-web/test.py looks at.

mod shared {
    pub fn place() -> &'static str {
        "shared"
    }
}

mod server {
    crate::items_if! {
        all();
        pub fn place() -> &'static str {
            "server"
        }
    }
}

/// An item of its own would hide the one that comes with the `*`.
mod client {
    #[allow(unused_imports)] // so that a marked item is a failed test and not a refused build
    pub use super::shared::*;
    crate::items_if! {
        any();
        pub fn place() -> &'static str {
            "server"
        }
    }
}

#[test]
fn marked_items_are_there_on_the_server_and_not_on_a_client() {
    assert_eq!((shared::place(), server::place()), ("shared", "server"));
    assert_eq!(client::place(), "shared", "the client build holds a marked item");
}

#[test]
fn shared_code_gets_the_value_on_the_server_and_none_on_a_client() {
    let mut ran = Vec::new();
    let server: Option<u32> = value_if! { all(); ran.push("server"); 250 };
    let client: Option<u32> = value_if! { any(); ran.push("client"); a_name_that_nothing_has() };
    assert_eq!((server, client, ran), (Some(250), None, vec!["server"]));
}
