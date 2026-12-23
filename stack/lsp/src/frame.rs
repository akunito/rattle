// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! One message: `Content-Length: N`, an empty line, then N bytes of JSON.

use std::io::{self, BufRead, Read, Write};

use json::Value;

/// The longest body that is read. A longer claim is an error, not an allocation.
pub const MAX_BODY: usize = 64 << 20;

/// The longest header line that is read.
const MAX_LINE: u64 = 4096;

/// The next body, or `None` at the end of the input.
pub fn read(input: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut length = None;
    loop {
        let mut line = Vec::new();
        input.by_ref().take(MAX_LINE).read_until(b'\n', &mut line)?;
        if line.is_empty() {
            return Ok(None);
        }
        if line.last() != Some(&b'\n') {
            return Err(invalid("a header line that does not end"));
        }
        let line = String::from_utf8_lossy(&line);
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(invalid("a header line without a colon"));
        };
        if name.trim().eq_ignore_ascii_case("content-length") {
            length = Some(value.trim().parse::<usize>().map_err(|_| invalid("a bad Content-Length"))?);
        }
    }
    let length = length.ok_or_else(|| invalid("a message without Content-Length"))?;
    if length > MAX_BODY {
        return Err(invalid("a message that is too long"));
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

pub fn write(output: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = json::encode(message);
    write!(output, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    output.flush()
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}
