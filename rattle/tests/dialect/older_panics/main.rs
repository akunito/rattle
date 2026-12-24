// Copyright 2026 The Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Before 2021, a `panic!` with one argument gives that value itself to the hook, even a string with
//! braces. Each case runs in a process of its own, since a panic may end it.

use std::env;
use std::panic;
use std::panic as stop;
use std::process::{self, Command};

const CASES: u32 = 20;

macro_rules! fail {
    ($message:expr) => {
        panic!($message)
    };
    () => {
        panic!("{from} a macro")
    };
}

const fn half(number: u32) -> u32 {
    assert!(number % 2 == 0, "{number} is odd");
    number / 2
}

#[derive(Debug)]
struct Code(#[allow(dead_code)] u8);

fn run(case: u32) {
    let (name, no) = ("Ada", case == CASES);
    match case {
        0 => panic!(),
        1 => panic!("{}"),
        2 => panic!("{name} {{}}",),
        3 => panic!(name),
        4 => panic!(format!("{} made this", name)),
        5 => panic!(7),
        6 => panic!(Code(3)),
        7 => panic!("{} and {{}}", name),
        8 => panic!("{name} and {}", 1, name = name),
        9 => assert!(no, "{}"),
        10 => assert!(no, name),
        11 => assert!(no, "{:>5}", name),
        12 => assert!(no),
        13 => debug_assert!(no, "{name}"),
        14 => unreachable!("{}"),
        15 => unreachable!(case),
        16 => unreachable!("{:?}", name),
        17 => fail!(),
        18 => fail!("{passed}"),
        19 => stop!("{renamed}"),
        _ => std::panic!("{}", half(case + 1)),
    }
}

fn main() {
    if let Some(case) = env::args().nth(1) {
        panic::set_hook(Box::new(|info| {
            let payload = info.payload();
            if let Some(text) = payload.downcast_ref::<&'static str>() {
                println!("{}", text);
            } else if let Some(text) = payload.downcast_ref::<String>() {
                println!("{}", text);
            } else if let Some(number) = payload.downcast_ref::<i32>() {
                println!("the number {}", number);
            } else {
                println!("the code {:?}", payload.downcast_ref::<Code>());
            }
            process::exit(0);
        }));
        run(case.parse().unwrap());
        return;
    }

    println!("{}", half(8));
    let program = env::current_exe().unwrap();
    for case in 0..CASES + 1 {
        let output = Command::new(&program).arg(case.to_string()).output();
        let output = output.unwrap();
        print!("{}: {}", case, String::from_utf8_lossy(&output.stdout));
    }
}
