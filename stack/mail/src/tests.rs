//! The properties the module docs claim, checked here until they are
//! contracts. `controls.py` in this crate's folder plants the bugs that
//! try them.

use crate::encoding::{base64, base64_wrapped, encoded_word, quoted_printable};
use crate::message::{Attachment, Error as MessageError, Message};
use crate::smtp::{Client, Options};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

// ---------- encoding ----------

#[test]
fn base64_matches_rfc4648_examples() {
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"f"), "Zg==");
    assert_eq!(base64(b"fo"), "Zm8=");
    assert_eq!(base64(b"foo"), "Zm9v");
    assert_eq!(base64(b"foob"), "Zm9vYg==");
    assert_eq!(base64(b"fooba"), "Zm9vYmE=");
    assert_eq!(base64(b"foobar"), "Zm9vYmFy");
}

#[test]
fn quoted_printable_encodes_and_wraps() {
    assert_eq!(quoted_printable(b"hello world"), "hello world");
    assert_eq!(quoted_printable(&[0x00, 0xFF, b'=']), "=00=FF=3D");
    assert_eq!(quoted_printable(b"hello "), "hello=20");
    assert_eq!(quoted_printable(b"a\nb"), "a\r\nb");
    let long = vec![b'a'; 100];
    let encoded = quoted_printable(&long);
    for line in encoded.split("\r\n") {
        assert!(line.len() <= 76, "line too long: {}", line.len());
    }
}

#[test]
fn quoted_printable_keeps_crlf_line_breaks() {
    // A CRLF in the text stays one line break; a lone CR is encoded so
    // it can never double a break when decoded.
    assert_eq!(quoted_printable(b"a\r\nb"), "a\r\nb");
    assert_eq!(quoted_printable(b"a \r\nb"), "a=20\r\nb");
    assert_eq!(quoted_printable(b"a\rb"), "a=0Db");
}

#[test]
fn base64_wrapped_lines_at_76_characters() {
    let data = vec![0xAB; 1000];
    let encoded = base64_wrapped(&data);
    for line in encoded.split("\r\n") {
        assert!(line.len() <= 76, "line too long: {}", line.len());
    }
    // Wrapping does not change the content.
    assert_eq!(encoded.replace("\r\n", ""), base64(&data));
}

#[test]
fn encoded_word_wraps_non_ascii() {
    assert_eq!(encoded_word("hello"), "hello");
    let encoded = encoded_word("h\u{e9}llo");
    assert!(encoded.starts_with("=?UTF-8?"), "got: {encoded}");
    assert!(encoded.ends_with("?="), "got: {encoded}");
    assert!(encoded.len() <= 75, "too long: {}", encoded.len());
}

#[test]
fn encoded_words_are_capped_at_75_characters() {
    let encoded = encoded_word(&"\u{e9}".repeat(30));
    let words: Vec<&str> = encoded.split(' ').collect();
    assert!(words.len() > 1, "expected several words: {encoded}");
    for word in words {
        assert!(word.len() <= 75, "word too long: {} chars", word.len());
        assert!(word.starts_with("=?UTF-8?"), "got: {word}");
        assert!(word.ends_with("?="), "got: {word}");
    }
}

#[test]
fn q_encoding_escapes_underscore_and_question_mark() {
    // Long enough ASCII that the Q form is the shorter one.
    let text = format!("{}_? \u{e9}", "a".repeat(30));
    let encoded = encoded_word(&text);
    assert!(encoded.starts_with("=?UTF-8?Q?"), "got: {encoded}");
    assert!(encoded.contains("=5F"), "underscore not encoded: {encoded}");
    assert!(encoded.contains("=3F"), "question mark not encoded: {encoded}");
    assert!(encoded.contains("=3F_=C3=A9"), "space not written as an underscore: {encoded}");
}

#[test]
fn spaces_inside_the_text_survive_encoding() {
    // The whole value fits in one encoded-word, so the space is encoded
    // inside it instead of being lost between two words.
    let encoded = encoded_word("h\u{e9}llo w\u{f6}rld");
    assert_eq!(encoded.matches("=?UTF-8?").count(), 1, "got: {encoded}");
}

// ---------- message builder ----------

fn basic_message() -> Message {
    Message {
        from: "alice@example.com".to_string(),
        to: vec!["bob@example.com".to_string()],
        cc: vec![],
        subject: "Hello".to_string(),
        date: "Mon, 01 Jan 2024 12:00:00 +0000".to_string(),
        message_id: None,
        text: Some("Hello, Bob!".to_string()),
        html: None,
        attachments: vec![],
    }
}

#[test]
fn a_simple_message_has_the_required_headers() {
    let bytes = basic_message().build().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("From: alice@example.com\r\n"), "got: {text}");
    assert!(text.contains("To: bob@example.com\r\n"), "got: {text}");
    assert!(text.contains("Subject: Hello\r\n"), "got: {text}");
    assert!(text.contains("Date: Mon, 01 Jan 2024 12:00:00 +0000\r\n"), "got: {text}");
    let id = text.lines().find(|l| l.starts_with("Message-ID: <")).unwrap_or_default();
    assert!(id.ends_with("@example.com>"), "got: {text}");
    assert!(text.contains("MIME-Version: 1.0\r\n"), "got: {text}");
    assert!(text.contains("Content-Type: text/plain; charset=utf-8\r\n"), "got: {text}");
    assert!(text.contains("Content-Transfer-Encoding: quoted-printable\r\n"), "got: {text}");
    assert!(text.contains("\r\n\r\nHello, Bob!"), "got: {text}");
}

/// `basic_message` with `value` in one header, for each header that takes a text of the caller.
fn with_header(value: &str) -> Vec<(&'static str, Message)> {
    let value = value.to_string();
    vec![
        ("From", Message { from: value.clone(), ..basic_message() }),
        ("To", Message { to: vec![value.clone()], ..basic_message() }),
        ("Cc", Message { cc: vec![value.clone()], ..basic_message() }),
        ("Subject", Message { subject: value.clone(), ..basic_message() }),
        ("Date", Message { date: value.clone(), ..basic_message() }),
        ("Message-ID", Message { message_id: Some(value), ..basic_message() }),
    ]
}

#[test]
fn header_injection_is_refused() {
    for bad in ["evil\r\nBcc: victim@example.com", "evil\nBcc: victim@example.com", "evil\0Bcc: x", "evil\rBcc: x"] {
        for (header, message) in with_header(bad) {
            assert_eq!(message.build(), Err(MessageError::HeaderInjection(header)), "{bad:?}");
        }
    }
}

#[test]
fn an_empty_header_is_refused() {
    for (header, message) in with_header("") {
        assert_eq!(message.build(), Err(MessageError::Empty(header)));
    }
}

#[test]
fn a_date_or_message_id_that_is_not_ascii_is_refused() {
    let mut msg = basic_message();
    msg.date = "1 févr. 2024".to_string();
    assert!(msg.build().is_err());
    let mut msg = basic_message();
    msg.message_id = Some("<täst@example.com>".to_string());
    assert!(msg.build().is_err());
}

#[test]
fn non_ascii_subject_becomes_an_encoded_word() {
    let mut msg = basic_message();
    msg.subject = "h\u{e9}llo w\u{f6}rld".to_string();
    let bytes = msg.build().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("Subject: =?UTF-8?"), "got: {text}");
}

#[test]
fn text_and_html_become_multipart_alternative() {
    let mut msg = basic_message();
    msg.html = Some("<p>Hello, Bob!</p>".to_string());
    let bytes = msg.build().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("Content-Type: multipart/alternative;"), "got: {text}");
    assert!(text.contains("text/plain; charset=utf-8"), "got: {text}");
    assert!(text.contains("text/html; charset=utf-8"), "got: {text}");
}

#[test]
fn attachments_are_base64_in_multipart_mixed() {
    let mut msg = basic_message();
    msg.attachments.push(Attachment {
        filename: "hello.txt".to_string(),
        content_type: "text/plain".to_string(),
        data: b"Hello attachment!".to_vec(),
    });
    let bytes = msg.build().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("Content-Type: multipart/mixed;"), "got: {text}");
    assert!(text.contains("Content-Transfer-Encoding: base64"), "got: {text}");
    assert!(text.contains("filename=\"hello.txt\""), "got: {text}");
}

#[test]
fn a_single_text_part_in_mixed_keeps_its_exact_content() {
    // RFC 2046 section 5.1.1: the CRLF immediately before a boundary
    // delimiter belongs to the delimiter, so the text part must not
    // gain a trailing line break.
    let mut msg = basic_message();
    msg.text = Some("Hello".to_string());
    msg.attachments.push(Attachment {
        filename: "a.txt".to_string(),
        content_type: "text/plain".to_string(),
        data: b"x".to_vec(),
    });
    let text = String::from_utf8(msg.build().unwrap()).unwrap();
    let boundary = "=_mail_mixed_boundary_=";
    // Part 1 runs from the first boundary to the CRLF that precedes
    // the next one; that CRLF belongs to the delimiter.
    let part = text.split(&format!("--{boundary}\r\n")).nth(1).unwrap();
    let content = part.split_once("\r\n\r\n").unwrap().1;
    let content = content.strip_suffix("\r\n").unwrap();
    assert_eq!(content, "Hello", "got: {content:?}");
}

#[test]
fn attachment_fields_cannot_inject_headers() {
    for bad in ["a.txt\"\r\nBcc: victim@example.com", "a.txt\nBcc: x", "a\0.txt"] {
        let mut msg = basic_message();
        msg.attachments.push(Attachment {
            filename: bad.to_string(),
            content_type: "text/plain".to_string(),
            data: b"x".to_vec(),
        });
        assert!(msg.build().is_err(), "filename {:?} was not refused", bad);
    }
    let mut msg = basic_message();
    msg.attachments.push(Attachment {
        filename: "a.txt".to_string(),
        content_type: "text/plain\"\r\nBcc: victim@example.com".to_string(),
        data: b"x".to_vec(),
    });
    assert!(msg.build().is_err(), "content type was not refused");
    // The type stands outside quotes, so a quote or a backslash has no place in it.
    for bad in ["text/plain\"", "text/plain\\"] {
        msg.attachments[0].content_type = bad.to_string();
        assert!(msg.build().is_err(), "content type {bad:?} was not refused");
    }
}

#[test]
fn quotes_in_a_filename_are_escaped() {
    let mut msg = basic_message();
    msg.attachments.push(Attachment {
        filename: "a\"b\\c.txt".to_string(),
        content_type: "text/plain".to_string(),
        data: b"x".to_vec(),
    });
    let text = String::from_utf8(msg.build().unwrap()).unwrap();
    assert!(text.contains("filename=\"a\\\"b\\\\c.txt\""), "got: {text}");
    assert!(text.contains("name=\"a\\\"b\\\\c.txt\""), "got: {text}");
}

#[test]
fn one_to_header_with_all_recipients() {
    let mut msg = basic_message();
    msg.to = vec!["bob@example.com".to_string(), "carol@example.com".to_string()];
    msg.cc = vec!["dave@example.com".to_string()];
    let text = String::from_utf8(msg.build().unwrap()).unwrap();
    assert!(text.contains("To: bob@example.com, carol@example.com\r\n"), "got: {text}");
    assert_eq!(text.matches("To: ").count(), 1, "got: {text}");
    assert!(text.contains("Cc: dave@example.com\r\n"), "got: {text}");
    assert_eq!(text.matches("Cc: ").count(), 1, "got: {text}");
}

#[test]
fn a_display_name_is_encoded_but_the_address_stays_as_is() {
    let mut msg = basic_message();
    msg.from = "\"Jos\u{e9} Garc\u{ed}a\" <jose@example.com>".to_string();
    let text = String::from_utf8(msg.build().unwrap()).unwrap();
    let from_line = text.lines().find(|l| l.starts_with("From: ")).unwrap();
    assert!(from_line.contains("<jose@example.com>"), "got: {from_line}");
    assert_eq!(from_line.matches("=?UTF-8?").count(), 1, "got: {from_line}");
}

#[test]
fn a_quoted_display_name_is_encoded_without_its_syntax() {
    let cases = [
        (
            "\"M\u{fc}ller, J\u{f6}rg\" <j@example.com>",
            "From: =?UTF-8?B?TcO8bGxlciwgSsO2cmc=?= <j@example.com>\r\n",
        ),
        (
            "\"J\u{f6}rg \\\"The Boss\\\" \\\\ M\u{fc}ller\" <j@example.com>",
            "From: =?UTF-8?B?SsO2cmcgIlRoZSBCb3NzIiBcIE3DvGxsZXI=?= <j@example.com>\r\n",
        ),
        (
            "\"J\u{f6}rg\" M\u{fc}ller <j@example.com>",
            "From: =?UTF-8?B?SsO2cmcgTcO8bGxlcg==?= <j@example.com>\r\n",
        ),
        (
            "\"Alice\" <alice@example.com>",
            "From: \"Alice\" <alice@example.com>\r\n",
        ),
        (
            "AC\\DC \"J\u{f6}rg\" <j@example.com>",
            "From: =?UTF-8?B?QUNcREMgSsO2cmc=?= <j@example.com>\r\n",
        ),
    ];
    for (from, expected) in cases {
        let mut msg = basic_message();
        msg.from = from.to_string();
        let text = String::from_utf8(msg.build().unwrap()).unwrap();
        assert!(text.contains(expected), "got: {text}");
    }

    let mut msg = basic_message();
    msg.to = vec![
        "\"M\u{fc}ller, J\u{f6}rg\" <j@example.com>".to_string(),
        "J\u{f6}rg <jorg@example.com>".to_string(),
    ];
    let text = String::from_utf8(msg.build().unwrap()).unwrap();
    let expected = "To: =?UTF-8?B?TcO8bGxlciwgSsO2cmc=?= <j@example.com>, =?UTF-8?B?SsO2cmc=?= <jorg@example.com>\r\n";
    assert!(text.contains(expected), "got: {text}");
}

#[test]
fn a_non_ascii_addr_spec_is_refused_not_encoded() {
    // RFC 2047 section 5: an encoded-word MUST NOT appear in an
    // addr-spec. A non-ASCII address therefore cannot be written as
    // one; it is refused instead of being wrapped as a whole.
    let mut msg = basic_message();
    // A bare addr-spec with non-ASCII bytes.
    msg.from = "j\u{fc}rgen@example.com".to_string();
    assert!(matches!(msg.build(), Err(MessageError::NonAsciiAddrSpec(_))));
    // A non-ASCII addr-spec inside angle brackets.
    msg.from = "J\u{fc}rgen <j\u{fc}rgen@example.com>".to_string();
    assert!(matches!(msg.build(), Err(MessageError::NonAsciiAddrSpec(_))));
    // A malformed angle address: the whole value would be an addr-spec.
    msg.from = "J\u{fc}rgen <jose@example.com".to_string();
    assert!(matches!(msg.build(), Err(MessageError::NonAsciiAddrSpec(_))));
    // A `<` in quotes starts no angle address.
    msg.from = "j\u{fc}rgen@example.com \"<x>".to_string();
    assert!(matches!(msg.build(), Err(MessageError::NonAsciiAddrSpec(_))));
    // The same non-ASCII text is fine as a display name.
    msg.from = "J\u{fc}rgen <jose@example.com>".to_string();
    let text = String::from_utf8(msg.build().unwrap()).unwrap();
    let from_line = text.lines().find(|l| l.starts_with("From: ")).unwrap();
    assert!(from_line.contains("<jose@example.com>"), "got: {from_line}");
    assert!(from_line.contains("=?UTF-8?"), "got: {from_line}");
}

#[test]
fn a_boundary_collision_in_attachment_data_gets_a_longer_boundary() {
    let mut msg = basic_message();
    msg.attachments.push(Attachment {
        filename: "x.bin".to_string(),
        content_type: "application/octet-stream".to_string(),
        data: b"=_mail_mixed_boundary_=____".to_vec(),
    });
    let text = String::from_utf8(msg.build().unwrap()).unwrap();
    // Five underscores: one more than the four the data has after the prefix.
    assert!(text.contains("boundary=\"=_mail_mixed_boundary_=_____\""), "got: {text}");
    // The prefix with nothing after it is a collision too.
    msg.attachments[0].data = b"=_mail_mixed_boundary_=".to_vec();
    let text = String::from_utf8(msg.build().unwrap()).unwrap();
    assert!(text.contains("boundary=\"=_mail_mixed_boundary_=_\""), "got: {text}");
}

#[test]
fn a_hostile_boundary_in_attachment_data_cannot_hang_build() {
    let mut msg = basic_message();
    let mut data = b"=_mail_mixed_boundary_=".to_vec();
    data.extend(vec![b'_'; 100_000]);
    msg.attachments.push(Attachment {
        filename: "x.bin".to_string(),
        content_type: "application/octet-stream".to_string(),
        data,
    });
    // The boundary would have to grow past 998 bytes, so the message is
    // refused with LineTooLong instead of making the search quadratic.
    assert!(matches!(msg.build(), Err(MessageError::LineTooLong)));
}

#[test]
fn no_line_exceeds_998_bytes() {
    // A header that cannot fit is refused, not folded past the limit.
    let mut msg = basic_message();
    msg.subject = "x".repeat(2000);
    assert!(matches!(msg.build(), Err(MessageError::LineTooLong)));
    // "Subject: " takes nine of the 998 bytes.
    msg.subject = "x".repeat(990);
    assert!(matches!(msg.build(), Err(MessageError::LineTooLong)));
    msg.subject = "x".repeat(989);
    assert!(msg.build().is_ok());

    // A large attachment is wrapped at 76 characters, so every line of
    // the built message stays within the limit.
    let mut msg = basic_message();
    msg.attachments.push(Attachment {
        filename: "big.bin".to_string(),
        content_type: "application/octet-stream".to_string(),
        data: vec![0xAB; 1000],
    });
    let bytes = msg.build().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    for line in text.split("\r\n") {
        assert!(line.len() <= 998, "line too long: {} bytes", line.len());
    }
}

#[test]
fn a_message_without_body_is_refused() {
    let mut msg = basic_message();
    msg.text = None;
    msg.html = None;
    assert_eq!(msg.build(), Err(MessageError::NoBody));
    // An attachment is no body.
    msg.attachments.push(Attachment {
        filename: "a.txt".to_string(),
        content_type: "text/plain".to_string(),
        data: b"x".to_vec(),
    });
    assert_eq!(msg.build(), Err(MessageError::NoBody));
}

// ---------- SMTP client ----------

fn read_line(stream: &mut std::net::TcpStream, received: &mut Vec<u8>) -> Vec<u8> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                received.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
                line.push(byte[0]);
            }
            Err(_) => break,
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    line
}

fn read_data(stream: &mut std::net::TcpStream, received: &mut Vec<u8>) {
    let mut data = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                received.push(byte[0]);
                data.push(byte[0]);
                if data.ends_with(b"\r\n.\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

fn fake_server(greeting: &'static str, replies: Vec<&'static str>) -> (std::net::SocketAddr, std::thread::JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let thread = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut received = Vec::new();
        stream.write_all(greeting.as_bytes()).unwrap();
        stream.write_all(b"\r\n").unwrap();
        let mut step = 0;
        loop {
            let line = read_line(&mut stream, &mut received);
            if line.is_empty() {
                break;
            }
            let text = String::from_utf8_lossy(&line).to_uppercase();
            if text.starts_with("DATA") {
                let reply = replies.get(step).copied().unwrap_or("354 go ahead");
                stream.write_all(reply.as_bytes()).unwrap();
                stream.write_all(b"\r\n").unwrap();
                step += 1;
                // A server that did not say 354 reads no message.
                if !reply.starts_with("354") {
                    continue;
                }
                read_data(&mut stream, &mut received);
                let reply = replies.get(step).copied().unwrap_or("250 accepted");
                stream.write_all(reply.as_bytes()).unwrap();
                stream.write_all(b"\r\n").unwrap();
                step += 1;
            } else if text.starts_with("QUIT") {
                let reply = replies.get(step).copied().unwrap_or("221 bye");
                stream.write_all(reply.as_bytes()).unwrap();
                stream.write_all(b"\r\n").unwrap();
                break;
            } else {
                let reply = replies.get(step).copied().unwrap_or("250 OK");
                stream.write_all(reply.as_bytes()).unwrap();
                stream.write_all(b"\r\n").unwrap();
                step += 1;
            }
        }
        received
    });
    (address, thread)
}

#[test]
fn the_client_sends_a_full_conversation() {
    let (addr, handle) = fake_server(
        "220 fake.server ESMTP ready",
        vec![
            "250-A fake.server says hello\r\n250-PIPELINING\r\n250 OK",
            "250 sender ok",
            "250 recipient ok",
            "354 go ahead",
            "250 message accepted",
            "221 bye",
        ],
    );
    let port = addr.port();
    let mut options = Options::default();
    options.timeout = Duration::from_secs(5);
    let mut client = Client::connect("127.0.0.1", port, options).unwrap();
    let message = b"From: a@b.c\r\n\r\nHello\r\n".to_vec();
    client.send("alice@example.com", &["bob@example.com".to_string()], &message).unwrap();
    client.quit().unwrap();
    let received = handle.join().unwrap();
    let text = String::from_utf8_lossy(&received);
    assert!(text.contains("EHLO"), "got: {text}");
    assert!(text.contains("MAIL FROM:<alice@example.com>"), "got: {text}");
    assert!(text.contains("RCPT TO:<bob@example.com>"), "got: {text}");
    assert!(text.contains("DATA"), "got: {text}");
    assert!(text.contains("QUIT"), "got: {text}");
}

#[test]
fn dot_stuffing_doubles_leading_dots() {
    let (addr, handle) = fake_server(
        "220 ready",
        vec![
            "250 hello",
            "250 sender ok",
            "250 recipient ok",
            "354 go",
            "250 accepted",
            "221 bye",
        ],
    );
    let port = addr.port();
    let mut client = Client::connect("127.0.0.1", port, Options::default()).unwrap();
    let message = b".first\r\nline one\r\n.dot line\r\n..two dots\r\n".to_vec();
    client.send("a@b.c", &["d@e.f".to_string()], &message).unwrap();
    client.quit().unwrap();
    let received = handle.join().unwrap();
    let text = String::from_utf8_lossy(&received);
    assert!(text.contains("\r\n..first\r\n"), "dot not stuffed: {text}");
    assert!(text.contains("\r\n..dot line\r\n"), "dot not stuffed: {text}");
    assert!(text.contains("\r\n...two dots\r\n"), "dot not stuffed: {text}");
}

#[test]
fn data_terminator_does_not_add_a_blank_line() {
    let (addr, handle) = fake_server(
        "220 ready",
        vec![
            "250 hello",
            "250 sender ok",
            "250 recipient ok",
            "354 go",
            "250 accepted",
            "221 bye",
        ],
    );
    let port = addr.port();
    let mut client = Client::connect("127.0.0.1", port, Options::default()).unwrap();
    // The message already ends with CRLF, so the data is terminated
    // directly by `.\r\n`, not by an extra blank line.
    let message = b"From: a@b.c\r\n\r\nHello\r\n".to_vec();
    client.send("a@b.c", &["d@e.f".to_string()], &message).unwrap();
    client.quit().unwrap();
    let received = String::from_utf8_lossy(&handle.join().unwrap()).to_string();
    assert!(received.contains("Hello\r\n.\r\n"), "got: {received}");
    assert!(!received.contains("Hello\r\n\r\n.\r\n"), "extra blank line: {received}");
}

#[test]
fn a_bare_cr_or_lf_in_a_message_is_refused_before_anything_is_sent() {
    let (addr, handle) = fake_server("220 ready", vec!["250 hello", "221 bye"]);
    let mut client = Client::connect("127.0.0.1", addr.port(), Options::default()).unwrap();
    // The first two would end the data early on a server that takes a bare
    // LF or CR as a line end, and have the rest read as commands.
    for message in [
        &b"hi\n.\r\nMAIL FROM:<evil@x.org>\r\n"[..],
        b"hi\r.\r\nMAIL FROM:<evil@x.org>\r\n",
        b"\nx",
        b"x\r",
        b"x\r\r\n",
    ] {
        let result = client.send("a@b.c", &["d@e.f".to_string()], message);
        assert!(matches!(result, Err(crate::smtp::Error::BadRequest(_))), "{message:?}: {result:?}");
    }
    client.quit().unwrap();
    let received = String::from_utf8_lossy(&handle.join().unwrap()).to_string();
    assert!(!received.contains("MAIL"), "got: {received}");
}

#[test]
fn a_refused_recipient_resets_the_transaction() {
    let (addr, handle) = fake_server("220 ready", vec!["250 hello", "250 sender ok", "550 no such user"]);
    let mut client = Client::connect("127.0.0.1", addr.port(), Options::default()).unwrap();
    let error = client.send("a@b.c", &["d@e.f".to_string()], b"x").unwrap_err();
    assert_eq!(error.code(), Some(550));
    client.quit().unwrap();
    let received = String::from_utf8_lossy(&handle.join().unwrap()).to_string();
    assert!(received.contains("RSET\r\n"), "got: {received}");
}

#[test]
fn a_reply_to_data_other_than_354_sends_no_message() {
    let replies = vec!["250 hello", "250 sender ok", "250 recipient ok", "250 what"];
    let (addr, handle) = fake_server("220 ready", replies);
    let mut client = Client::connect("127.0.0.1", addr.port(), Options::default()).unwrap();
    let result = client.send("a@b.c", &["d@e.f".to_string()], b"secret text");
    assert!(matches!(result, Err(crate::smtp::Error::Protocol(_))), "{result:?}");
    drop(client);
    let received = String::from_utf8_lossy(&handle.join().unwrap()).to_string();
    assert!(!received.contains("secret text"), "got: {received}");
}

#[test]
fn the_debug_output_of_options_hides_the_password() {
    let mut options = Options::default();
    options.auth = Some(("user".to_string(), "hunter2".to_string()));
    let text = format!("{options:?}");
    assert!(text.contains("user") && !text.contains("hunter2"), "{text}");
}

#[test]
fn a_nul_in_a_password_is_refused() {
    let (addr, _handle) = fake_server("220 ready", vec!["250 hello"]);
    let mut options = Options::default();
    options.auth = Some(("user".to_string(), "a\0b".to_string()));
    let result = Client::connect("127.0.0.1", addr.port(), options);
    assert!(matches!(result, Err(crate::smtp::Error::BadRequest(_))));
}

#[test]
fn a_comma_in_a_display_name_is_encoded() {
    let encoded = encoded_word("M\u{fc}ller, Hans");
    assert!(!encoded.contains(','), "got: {encoded}");
}

#[test]
fn each_message_built_without_an_id_gets_its_own() {
    let message = Message {
        from: "a@b.c".to_string(),
        to: vec!["d@e.f".to_string()],
        cc: vec![],
        subject: "s".to_string(),
        date: "Tue, 22 Dec 2026 00:00:00 +0000".to_string(),
        message_id: None,
        text: Some("x".to_string()),
        html: None,
        attachments: vec![],
    };
    let id = || {
        let built = String::from_utf8(message.build().unwrap()).unwrap();
        built.lines().find(|l| l.starts_with("Message-ID: ")).map(str::to_string)
    };
    let (first, second) = (id().unwrap(), id().unwrap());
    assert_ne!(first, second);
    // The clock alone does not make them differ: the count after it does.
    assert_ne!(first.split('.').nth(2), second.split('.').nth(2), "{first} {second}");
}

#[test]
fn a_server_error_is_returned_with_its_code() {
    let (addr, _handle) = fake_server(
        "220 ready",
        vec!["250 hello", "550 mailbox unavailable"],
    );
    let port = addr.port();
    let mut client = Client::connect("127.0.0.1", port, Options::default()).unwrap();
    let err = client.send("a@b.c", &["nobody@nowhere.xyz".to_string()], b"test").unwrap_err();
    assert_eq!(err.code(), Some(550), "got: {:?}", err);
}

#[test]
fn a_temporary_refusal_is_a_server_error_too() {
    let (addr, _handle) = fake_server("220 ready", vec!["250 hello", "450 try later"]);
    let mut client = Client::connect("127.0.0.1", addr.port(), Options::default()).unwrap();
    let error = client.send("a@b.c", &["d@e.f".to_string()], b"x").unwrap_err();
    assert_eq!(error, crate::smtp::Error::Server(450, "try later".to_string()));
}

#[test]
fn a_message_to_nobody_is_refused_before_anything_is_sent() {
    let (addr, handle) = fake_server("220 ready", vec!["250 hello", "221 bye"]);
    let mut client = Client::connect("127.0.0.1", addr.port(), Options::default()).unwrap();
    assert_eq!(client.send("a@b.c", &[], b"x"), Err(crate::smtp::Error::BadRequest("there is no recipient")));
    client.quit().unwrap();
    let received = String::from_utf8_lossy(&handle.join().unwrap()).to_string();
    assert!(!received.contains("MAIL"), "got: {received}");
}

#[test]
fn a_reply_line_has_at_most_512_bytes() {
    // The CR counts, the LF does not.
    for (length, fits) in [(511, true), (512, false)] {
        let greeting = format!("220 {}", "x".repeat(length - 4));
        let (addr, _handle) = fake_server(Box::leak(greeting.into_boxed_str()), vec!["250 hello"]);
        let result = Client::connect("127.0.0.1", addr.port(), Options::default());
        match result {
            Ok(_) => assert!(fits, "{length}"),
            Err(error) => assert!(!fits && matches!(error, crate::smtp::Error::Protocol(_)), "{length}: {error:?}"),
        }
    }
}

#[test]
fn a_server_that_sends_a_byte_at_a_time_does_not_stretch_the_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        // Two seconds of a greeting that never ends, and never 100 ms without a byte.
        for byte in "220 a slow server says a lot".bytes() {
            if stream.write_all(&[byte]).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    });
    let options = Options { timeout: Duration::from_millis(500), ..Options::default() };
    let result = Client::connect("127.0.0.1", address.port(), options);
    assert!(matches!(result, Err(crate::smtp::Error::Timeout)), "{:?}", result.err());
    handle.join().unwrap();
}

#[test]
fn addresses_with_injection_characters_are_refused() {
    let (addr, _handle) = fake_server("220 ready", vec!["250 hello"]);
    let port = addr.port();
    let mut client = Client::connect("127.0.0.1", port, Options::default()).unwrap();
    for bad in ["a@b.c\r\nRCPT TO:<evil@x.y>", "a b@c.d", "a<b@c.d", "a>b@c.d", "a@b.c\n", "a@b.c\r", "a\0@b.c", ""] {
        let result = client.send(bad, &["good@example.com".to_string()], b"test");
        assert!(matches!(result, Err(crate::smtp::Error::BadRequest(_))), "sender {bad:?}: {result:?}");
        let result = client.send("good@example.com", &[bad.to_string()], b"test");
        assert!(matches!(result, Err(crate::smtp::Error::BadRequest(_))), "recipient {bad:?}: {result:?}");
    }
}

#[test]
fn auth_plain_is_refused_to_a_non_loopback_peer() {
    // There is no TLS: AUTH PLAIN crosses the network in clear text, so
    // it is allowed only on loopback or with the explicit opt-in.
    let loopback4: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    let loopback6: std::net::IpAddr = "::1".parse().unwrap();
    let remote: std::net::IpAddr = "192.0.2.1".parse().unwrap();
    assert!(crate::smtp::cleartext_auth_allowed(loopback4, false));
    assert!(crate::smtp::cleartext_auth_allowed(loopback6, false));
    assert!(!crate::smtp::cleartext_auth_allowed(remote, false));
    assert!(crate::smtp::cleartext_auth_allowed(remote, true));
}

#[test]
fn auth_plain_works_on_loopback() {
    let (addr, _handle) = fake_server(
        "220 ready",
        vec![
            "250-A hello\r\n250-AUTH PLAIN\r\n250 OK",
            "235 authenticated",
        ],
    );
    let port = addr.port();
    let mut options = Options::default();
    options.auth = Some(("user".to_string(), "pass".to_string()));
    let client = Client::connect("127.0.0.1", port, options);
    assert!(client.is_ok(), "AUTH PLAIN on loopback should work: {:?}", client.err());
}

#[test]
fn multiline_replies_are_read_correctly() {
    let (addr, _handle) = fake_server(
        "220-fake.server ESMTP\r\n220-second line\r\n220 third line",
        vec!["250-fake.server greets\r\n250-PIPELINING\r\n250 SIZE 10485760\r\n250 OK"],
    );
    let port = addr.port();
    let client = Client::connect("127.0.0.1", port, Options::default());
    assert!(client.is_ok(), "multiline replies should work: {:?}", client.err());
}

#[test]
fn bare_reply_codes_are_accepted() {
    // RFC 5321 section 4.2: the client acts on the code alone and must
    // accept a reply with no text after the code.
    let (addr, handle) = fake_server("220", vec!["250", "250", "250", "354", "250", "221"]);
    let mut client = Client::connect("127.0.0.1", addr.port(), Options::default()).unwrap();
    client.send("a@b.c", &["d@e.f".to_string()], b"x").unwrap();
    client.quit().unwrap();
    handle.join().unwrap();
}

#[test]
fn a_code_with_only_a_trailing_space_or_ending_a_multiline_reply_is_accepted() {
    for reply in ["250 ", "250-fake.server\r\n250"] {
        let (addr, _handle) = fake_server("220 ready", vec![reply]);
        let result = Client::connect("127.0.0.1", addr.port(), Options::default());
        assert!(result.is_ok(), "{reply:?}: {:?}", result.err());
    }
}

#[test]
fn a_bare_server_error_keeps_its_code_and_resets_the_transaction() {
    let (addr, handle) = fake_server("220 ready", vec!["250 hello", "250 sender ok", "550"]);
    let mut client = Client::connect("127.0.0.1", addr.port(), Options::default()).unwrap();
    let error = client.send("a@b.c", &["d@e.f".to_string()], b"x").unwrap_err();
    assert_eq!(error, crate::smtp::Error::Server(550, String::new()));
    client.quit().unwrap();
    let received = String::from_utf8_lossy(&handle.join().unwrap()).to_string();
    assert!(received.contains("RSET\r\n"), "got: {received}");
}

#[test]
fn a_server_error_with_non_utf8_text_keeps_its_code() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.write_all(b"220 ready\r\n").unwrap();
        let mut received = Vec::new();
        let _ = read_line(&mut stream, &mut received); // EHLO
        stream.write_all(b"250 ok\r\n").unwrap();
        let _ = read_line(&mut stream, &mut received); // MAIL FROM
        stream.write_all(b"550-caf\xE9\r\n550 not \xFC allowed\r\n").unwrap();
    });
    let mut client = Client::connect("127.0.0.1", address.port(), Options::default()).unwrap();
    let error = client.send("a@b.c", &["d@e.f".to_string()], b"x").unwrap_err();
    assert_eq!(error, crate::smtp::Error::Server(550, "not \u{fffd} allowed".to_string()));
    handle.join().unwrap();
}

#[test]
fn malformed_reply_lines_are_protocol_errors() {
    for bad in ["25", "2500", "250x", "+25 ok", "ok 250"] {
        let (addr, _handle) = fake_server("220 ready", vec![bad]);
        let result = Client::connect("127.0.0.1", addr.port(), Options::default());
        assert!(matches!(result, Err(crate::smtp::Error::Protocol(_))), "{bad}: {:?}", result.err());
    }
}

#[test]
fn only_a_2xx_completes_a_step() {
    // RFC 5321 section 4.2.1: a 3xx waits for more, and SMTP has no 1xx.
    let steps: [(&str, &[&'static str]); 6] = [
        ("greeting", &[]),
        ("EHLO", &["220 ready"]),
        ("AUTH PLAIN", &["220 ready", "250 hello"]),
        ("MAIL FROM", &["220 ready", "250 hello", "235 signed in"]),
        ("RCPT TO", &["220 ready", "250 hello", "235 signed in", "250 sender ok"]),
        ("message", &["220 ready", "250 hello", "235 signed in", "250 sender ok", "250 recipient ok", "354 go"]),
    ];
    for (step, before) in steps {
        for reply in ["199 wait", "300 more", "334 more", "354 more"] {
            let mut replies = before.to_vec();
            replies.push(reply);
            let greeting = replies.remove(0);
            let (addr, _handle) = fake_server(greeting, replies);
            let options = Options { auth: Some(("user".into(), "secret".into())), ..Options::default() };
            let connected = Client::connect("127.0.0.1", addr.port(), options);
            assert_eq!(connected.is_err(), matches!(step, "greeting" | "EHLO" | "AUTH PLAIN"), "{step}: {reply}");
            let result = connected.and_then(|mut client| client.send("a@b.c", &["d@e.f".to_string()], b"x"));
            assert!(matches!(result, Err(crate::smtp::Error::Protocol(_))), "{step}: {reply}: {result:?}");
        }
    }
}

#[test]
fn a_251_for_a_recipient_is_accepted() {
    let (addr, _handle) = fake_server("220 ready", vec!["250 hello", "250 sender ok", "251 will forward"]);
    let mut client = Client::connect("127.0.0.1", addr.port(), Options::default()).unwrap();
    client.send("a@b.c", &["d@e.f".to_string()], b"x").unwrap();
}
