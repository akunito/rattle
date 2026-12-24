// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! A command owns the descriptors that it is given for the child's streams, and closes them when it is dropped. No
//! program here starts: on some systems there is none of that name, and on the others `std` refuses every start. So
//! the output is the same everywhere.

use std::fs::File;
use std::io::{self, PipeReader, Read};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::process::{Command, Stdio};

/// A new descriptor takes the lowest free number, so this is the same again once all that was opened is closed.
fn lowest_free() -> io::Result<RawFd> {
    Ok(File::open("/dev/null")?.as_raw_fd())
}

fn missing() -> Command {
    Command::new("/no/such/program")
}

/// This would wait forever if a copy of the writer were still open.
fn is_at_end(mut reader: PipeReader) -> io::Result<bool> {
    Ok(reader.read_to_end(&mut Vec::new())? == 0)
}

fn main() -> io::Result<()> {
    let free = lowest_free()?;

    let mut command = missing();
    let file = File::open("/dev/null")?;
    command.stdin(file.try_clone()?).stdout(file.try_clone()?).stderr(file);
    let open = lowest_free()?;
    println!("the command keeps them: {}", open == free + 3);
    println!("no start: {} {} {}", command.spawn().is_err(), command.status().is_err(), command.output().is_err());
    println!("a start that fails leaves nothing open: {}", lowest_free()? == open);
    drop(command);
    println!("the command closed them: {}", lowest_free()? == free);

    let mut command = missing();
    command.stdout(File::open("/dev/null")?).stdout(Stdio::null());
    println!("a stream that is set again closes the first: {}", lowest_free()? == free);

    drop(Stdio::from(File::open("/dev/null")?));
    println!("an unused one is closed: {}", lowest_free()? == free);

    let (reader, writer) = io::pipe()?;
    let mut command = missing();
    command.stdout(OwnedFd::from(writer.try_clone()?)).stderr(writer);
    println!("no start: {}", command.spawn().is_err());
    drop(command);
    println!("the pipe is at its end: {}", is_at_end(reader)?);
    println!("nothing is left open: {}", lowest_free()? == free);
    Ok(())
}
