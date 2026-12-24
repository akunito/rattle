// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! What a program is told about the system that it is built for: by `cfg`, by which file is read, and by
//! `std::env::consts`.

mod files;

use std::env::consts;

macro_rules! names {
    ($($name:ident: $($value:literal)*;)*) => {
        $($(
            #[cfg($name = $value)]
            println!("{} {}", stringify!($name), $value);
        )*)*
    };
}

fn main() {
    names! {
        target_arch: "x86_64" "aarch64";
        target_os: "linux" "windows" "macos";
        target_family: "unix" "windows";
        target_vendor: "unknown" "pc" "apple";
    }
    println!("unix {}, windows {}", cfg!(unix), cfg!(windows));
    println!("the file {}", files::NAME);
    println!("{} {} {}", consts::ARCH, consts::OS, consts::FAMILY);
    println!("{:?} {:?} {:?}", consts::DLL_PREFIX, consts::DLL_SUFFIX, consts::DLL_EXTENSION);
    println!("{:?} {:?}", consts::EXE_SUFFIX, consts::EXE_EXTENSION);
}
