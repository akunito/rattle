//! `permessage-deflate` (RFC 7692): the negotiation of the extension and
//! its parameters on both sides, and the compression and decompression of
//! messages with `compress`.
//!
//! Owns: the extension's name and parameters, the server's answer to an
//! offer, the client's offer and the check of the server's answer, and the
//! compression of a message's payload.
//!
//! The `compress` crate has no streaming state, so context takeover (the
//! compression context carrying over from one message to the next) is not
//! possible. Every negotiation therefore asks for no context takeover in
//! both directions — `server_no_context_takeover` and
//! `client_no_context_takeover` (RFC 7692 section 7.1). A server may add
//! both to its answer when the offer did not carry them (sections 7.1.1.1
//! and 7.1.1.2), so the plain offers of the browsers are accepted.
//!
//! The window sizes are not negotiated. `inflate` reads any window up to
//! 32 KiB, so a `client_max_window_bits` hint is accepted and ignored
//! (section 7.1.2.2), and a client that answers with `server_max_window_bits`
//! is accepted for 8 to 15 (section 7.1.2.1). `deflate` finds repeats over
//! the whole 32 KiB, so the server cannot honor a `server_max_window_bits`
//! below 15: it declines that offer, and takes another offer of the list.
//!
//! RFC 7692 section 7.2 gives a compressed payload as a raw DEFLATE stream
//! flushed with a sync flush, its trailing `00 00 ff ff` removed by the
//! sender and appended back by the receiver. `compress` writes only complete
//! streams, so the encoder uses the other form the RFC allows (section
//! 7.2.3.4): a stream with its final block set, followed by one zero octet,
//! which is the start of the empty block that the receiver's `00 00 ff ff`
//! completes. `decompress` reads both forms. The size limit of a connection
//! applies after decompression: a small compressed payload may expand to a
//! message over the limit.
//!
//! Never absorbs: the socket, the handshake itself (`handshake`), or the
//! frames (`decode`, `encode`). Those call into this module for the
//! extension's part.

use compress::{deflate, inflate};

/// The extension token (RFC 7692 section 7.1).
pub const NAME: &str = "permessage-deflate";

/// The value this crate writes in `Sec-WebSocket-Extensions`: the extension
/// with no context takeover in both directions (RFC 7692 sections 7.1.1.1
/// and 7.1.1.2), since `compress` has no streaming state. The client offers
/// it in its request, and the server answers every offer it accepts with
/// it, whether the offer carried the two flags or not. It never carries a
/// window size: a response must not name `client_max_window_bits` unless it
/// was offered (section 7.1.2.2).
pub const VALUE: &str = "permessage-deflate; server_no_context_takeover; client_no_context_takeover";

/// One extension from a `Sec-WebSocket-Extensions` list: its name and its
/// parameters as `(name, value)` pairs, where `value` is `None` for a flag.
struct Extension<'a> {
    name: &'a str,
    params: Vec<(&'a str, Option<&'a str>)>,
}

impl<'a> Extension<'a> {
    /// Whether this extension carries the flag parameter `name` (no value).
    fn has_flag(&self, name: &str) -> bool {
        self.params.iter().any(|(n, v)| n.eq_ignore_ascii_case(name) && v.is_none())
    }
}

/// Splits `s` at each `delimiter` that is not inside a quoted string.
/// Returns `None` if a quote is left open.
fn split_outside_quotes(s: &str, delimiter: u8) -> Option<Vec<&str>> {
    let (mut parts, mut start, mut quoted, mut escaped) = (Vec::new(), 0, false, false);
    for (i, b) in s.bytes().enumerate() {
        match (quoted, escaped, b) {
            (true, true, _) => escaped = false,
            (true, false, b'\\') => escaped = true,
            (true, false, b'"') => quoted = false,
            (false, _, b'"') => quoted = true,
            (false, _, b) if b == delimiter => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if quoted {
        return None;
    }
    parts.push(&s[start..]);
    Some(parts)
}

fn trim(s: &str) -> &str {
    s.trim_matches(|c| c == ' ' || c == '\t')
}

/// Strips the surrounding double quotes of a quoted-string. The `\` escapes
/// inside are left as they are: no parameter this crate reads needs them.
fn unquote(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

/// Splits a `Sec-WebSocket-Extensions` header value into extensions.
/// Returns `None` if a quote is left open or an extension has no name.
fn parse_list(value: &str) -> Option<Vec<Extension<'_>>> {
    let parts = split_outside_quotes(value, b',')?;
    let mut extensions = Vec::new();
    for part in parts {
        let part = trim(part);
        if part.is_empty() {
            continue;
        }
        let mut sub = split_outside_quotes(part, b';')?.into_iter();
        let name = trim(sub.next()?);
        if name.is_empty() {
            return None;
        }
        let mut params = Vec::new();
        for param in sub {
            let param = trim(param);
            if param.is_empty() {
                continue;
            }
            match param.split_once('=') {
                None => params.push((param, None)),
                Some((n, v)) => params.push((trim(n), Some(unquote(trim(v))))),
            }
        }
        extensions.push(Extension { name, params });
    }
    Some(extensions)
}

/// The extensions of every `Sec-WebSocket-Extensions` header line, as one
/// list (RFC 9110 section 5.3: several lines are one list).
fn parse_lines<'a>(lines: impl Iterator<Item = &'a str>) -> Option<Vec<Extension<'a>>> {
    let mut all = Vec::new();
    for line in lines {
        all.extend(parse_list(line)?);
    }
    Some(all)
}

/// The most bits of a window `inflate` and `deflate` use: 15, 32 KiB.
const WINDOW_BITS: u8 = 15;

/// A window size as RFC 7692 writes it (sections 7.1.2.1 and 7.1.2.2): digits
/// without a leading zero, from 8 to 15.
fn window_bits(value: &str) -> Option<u8> {
    if value.is_empty() || value.starts_with('0') || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<u8>().ok().filter(|bits| (8..=WINDOW_BITS).contains(bits))
}

/// Whether the server can accept this one offer of the extension (section
/// 7: a server must decline an offer with a parameter that is not defined
/// for an offer, with an invalid value, with a name twice, or with a
/// configuration it does not support).
///
/// The no-context-takeover flags carry no value. `client_max_window_bits`
/// has no value or a window size, and is a hint that is ignored.
/// `server_max_window_bits` needs a window size, and only 15 is supported:
/// `deflate` has no smaller window.
fn acceptable(extension: &Extension<'_>) -> bool {
    let mut seen: Vec<String> = Vec::new();
    for (name, value) in &extension.params {
        let name = name.to_ascii_lowercase();
        if seen.contains(&name) {
            return false;
        }
        let good = match (name.as_str(), *value) {
            ("server_no_context_takeover" | "client_no_context_takeover", None) => true,
            ("client_max_window_bits", None) => true,
            ("client_max_window_bits", Some(bits)) => window_bits(bits).is_some(),
            ("server_max_window_bits", Some(bits)) => window_bits(bits) == Some(WINDOW_BITS),
            _ => false,
        };
        if !good {
            return false;
        }
        seen.push(name);
    }
    true
}

/// The server's answer to a client's offer: `Some(VALUE)` for the first
/// offer of `permessage-deflate` in the list that `acceptable` takes, and
/// `None` when there is none, or the list is not well formed.
///
/// Several offers of the same extension are alternatives, and the server
/// picks one it supports (RFC 7692 section 7.1.3): an offer that carries a
/// parameter this crate does not negotiate, a bad value or a window below
/// 15 for the server is passed over, not a reason to decline the rest.
/// The answer is always `VALUE`: both no-context-takeover flags, which a
/// server may add when the offer did not carry them (sections 7.1.1.1 and
/// 7.1.1.2), and no window parameter, since the offer's
/// `client_max_window_bits` is only a hint.
pub fn accept_server(offered: &[&str]) -> Option<&'static str> {
    let extensions = parse_lines(offered.iter().copied())?;
    extensions
        .iter()
        .filter(|extension| extension.name.eq_ignore_ascii_case(NAME))
        .any(acceptable)
        .then_some(VALUE)
}

/// The client's check of the server's answer: `Ok(())` when the answer
/// names `permessage-deflate` with both `server_no_context_takeover` and
/// `client_no_context_takeover` and no parameter the client did not offer
/// (RFC 7692 section 7.1), and `Err` with the reason otherwise. Both flags
/// are required, not optional: this crate cannot take over a context in
/// either direction, so an answer without one of them would leave the
/// connection expecting one. The one parameter that may come unasked is
/// `server_max_window_bits` with a window size from 8 to 15 (section
/// 7.1.2.1): `inflate` reads any such window. If the offer named it, the
/// answer may not be larger. An unasked `client_max_window_bits` is
/// refused, as the client would have to compress with a smaller window.
pub fn check_client(offered: &[&str], answer: &[&str]) -> Result<(), &'static str> {
    let mine = parse_lines(offered.iter().copied()).ok_or("the offer is not a list of extensions")?;
    let theirs = parse_lines(answer.iter().copied()).ok_or("the answer is not a list of extensions")?;
    let ours: Vec<_> = mine.iter().filter(|e| e.name.eq_ignore_ascii_case(NAME)).collect();
    let mut found = false;
    for extension in &theirs {
        if !extension.name.eq_ignore_ascii_case(NAME) || ours.is_empty() {
            return Err("the server chose an extension we did not offer");
        }
        found = true;
        // RFC 7692 section 7.1: the answer names only parameters the offer
        // carried, with the same name and value.
        for (name, value) in &extension.params {
            if name.eq_ignore_ascii_case("server_max_window_bits") {
                let Some(bits) = value.and_then(window_bits) else {
                    return Err("the server chose a bad server_max_window_bits");
                };
                let asked = ours
                    .iter()
                    .flat_map(|e| e.params.iter())
                    .filter(|(n, _)| n.eq_ignore_ascii_case(name))
                    .filter_map(|(_, v)| v.and_then(window_bits))
                    .min();
                if asked.is_some_and(|asked| bits > asked) {
                    return Err("the server chose a larger window than we offered");
                }
                continue;
            }
            let ok = ours.iter().any(|e| {
                e.params.iter().any(|(n, v)| {
                    n.eq_ignore_ascii_case(name) && match (v, value) {
                        (None, None) => true,
                        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                        _ => false,
                    }
                })
            });
            if !ok {
                return Err("the server chose a parameter we did not offer");
            }
        }
        // The answer must agree to no context takeover in both directions.
        if !extension.has_flag("server_no_context_takeover") {
            return Err("the server did not agree to server_no_context_takeover");
        }
        if !extension.has_flag("client_no_context_takeover") {
            return Err("the server did not agree to client_no_context_takeover");
        }
    }
    if found {
        Ok(())
    } else {
        Err("the server did not choose the extension we offered")
    }
}

/// Compresses a whole message payload. Each call is independent: the
/// result is a complete DEFLATE stream with its final block set, then one
/// zero octet (RFC 7692 section 7.2.3.4).
pub fn compress(data: &[u8]) -> Vec<u8> {
    let mut out = deflate(data);
    out.push(0x00);
    out
}

/// Decompresses a whole message payload, refusing an output longer than
/// `max` bytes. The size limit applies to the decompressed message.
///
/// RFC 7692 section 7.2 gives the payload as a raw DEFLATE stream flushed
/// with a sync flush, its trailing `00 00 ff ff` removed by the sender and
/// appended by the receiver; the payload ends where that marker's length
/// field begins, on a byte boundary. `compress::inflate` wants a stream
/// that ends with a final block, so the marker is appended together with a
/// final empty stored block. A payload that ends with a final block of its
/// own (section 7.2.3.4), with or without the zero octet after it, is read
/// as that stream.
pub fn decompress(data: &[u8], max: usize) -> Result<Vec<u8>, compress::Error> {
    // The empty stored block of the sync flush (`00 00 ff ff`), then a
    // final empty stored block so that the stream ends.
    let marker: [u8; 9] = [0x00, 0x00, 0xff, 0xff, 0x01, 0x00, 0x00, 0xff, 0xff];
    let mut extended = Vec::with_capacity(data.len().saturating_add(marker.len()));
    extended.extend_from_slice(data);
    extended.extend_from_slice(&marker);
    match inflate(&extended, max) {
        Ok(out) => Ok(out),
        // The output limit is hit while the payload itself is decoded, so it
        // is the answer for either format.
        Err(compress::Error::TooLarge) => Err(compress::Error::TooLarge),
        // Not the sync-flush format: try the payload as a complete stream,
        // and then without the zero octet that follows one.
        Err(_) => match (inflate(data, max), data.split_last()) {
            (Err(compress::Error::Trailing), Some((0x00, stream))) => inflate(stream, max),
            (answer, _) => answer,
        },
    }
}
