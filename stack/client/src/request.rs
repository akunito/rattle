//! Writing a request: request line, fields and body, as bytes.
//!
//! Owns: `Request`, `write` and its parts and short forms (`write_head`,
//! `write_to`, `to_bytes`, `head_bytes`, `body_bytes`).
//! Never absorbs: writing to the socket, which is `lib.rs`.
//! The properties it keeps, tested in `tests.rs` and `tests/proxy.rs`:
//! nothing the caller gives can split or add a request: a method or field name that is not a token,
//! or a field value with a control byte (CR, LF, NUL, ...), is refused when
//! it is given, and `Host`, `Content-Length`, `Transfer-Encoding` and
//! `Connection` are written by this module and never taken from the caller,
//! while `Proxy-Authorization` comes only from a `Proxy`, whose constructor
//! refuses the same bytes, and is written only on the way to it;
//! `Content-Length` is the body's real length; `write` says
//! `Connection: close` unless the pool keeps the connection
//! open (HTTP/1.1 defaults to persistent, RFC 9112 section 9.3). Through a
//! proxy the target is in absolute-form (RFC 9112 section 3.2.2). A request
//! that opts into `Expect: 100-continue` (RFC 9110 section 10.1.1) writes the
//! field and can give its head and body separately, so `lib.rs` can send the
//! head first and wait for the interim answer before the body.

use crate::proxy::Proxy;
use crate::url::Url;
use crate::Error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    method: String,
    url: Url,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// `Expect: 100-continue` (RFC 9110 section 10.1.1): the head is sent
    /// first and the body only after a `100 Continue` or a short wait.
    expect_continue: bool,
}

impl Request {
    /// Any token is a method, except `CONNECT`, whose target is not a path.
    pub fn new(method: &str, url: &str) -> Result<Request, Error> {
        if !is_token(method) || method == "CONNECT" {
            return Err(Error::BadRequest("the method is not a token, or is CONNECT"));
        }
        Ok(Request { method: method.to_string(), url: Url::parse(url)?, headers: Vec::new(), body: Vec::new(), expect_continue: false })
    }

    /// Adds a field, refusing one that would break the request.
    pub fn header(mut self, name: &str, value: &str) -> Result<Request, Error> {
        let ours = ["host", "content-length", "transfer-encoding", "connection", "proxy-authorization"];
        if !is_token(name) || ours.iter().any(|n| name.eq_ignore_ascii_case(n)) {
            return Err(Error::BadRequest("a field name that is not a token, or one this client writes itself"));
        }
        if value.bytes().any(|b| (b < b' ' && b != b'\t') || b == 0x7f) {
            return Err(Error::BadRequest("a field value with a control byte other than TAB, or DEL"));
        }
        self.headers.push((name.to_string(), value.to_string()));
        Ok(self)
    }

    pub fn body(mut self, body: &[u8]) -> Request {
        self.body = body.to_vec();
        self
    }

    /// Opts into `Expect: 100-continue` (RFC 9110 section 10.1.1): `send`
    /// writes the head first, waits for a `100 Continue` with a short
    /// deadline, and sends the body only then. A final status instead of
    /// `100` is returned without the body being sent.
    pub fn expect_continue(mut self) -> Request {
        self.expect_continue = true;
        self
    }

    /// Whether this request opts into `Expect: 100-continue`.
    pub fn expects_continue(&self) -> bool {
        self.expect_continue
    }

    pub fn method(&self) -> &str {
        &self.method
    }

    /// Whether the request carries a body.
    pub fn has_body(&self) -> bool {
        !self.body.is_empty()
    }

    pub fn url(&self) -> &Url {
        &self.url
    }

    /// The body as given, for `lib.rs` to write after the head.
    pub fn body_bytes(&self) -> &[u8] {
        &self.body
    }

    /// The request line, fields and blank line, without the body. A request
    /// that opted into `Expect: 100-continue` says so here.
    pub fn head_bytes(&self) -> Vec<u8> {
        self.write_head(None, true)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.write_to(None)
    }

    /// Writes the request as bytes. Through `proxy`, the target is given in
    /// absolute-form (RFC 9112 section 3.2.2) and `Proxy-Authorization` is
    /// added when the proxy has one; without a proxy, the target is the path
    /// and no `Proxy-Authorization` is ever written.
    pub(crate) fn write_to(&self, proxy: Option<&Proxy>) -> Vec<u8> {
        self.write(proxy, true)
    }

    /// The head, for `proxy` when it goes to one. The absolute-form is always
    /// `http://`: `lib.rs` connects to no proxy for a secure URL.
    pub(crate) fn write_head(&self, proxy: Option<&Proxy>, close: bool) -> Vec<u8> {
        let target = match proxy {
            Some(_) => format!("http://{}{}", self.url.authority(), self.url.target),
            None => self.url.target.clone(),
        };
        let mut out = format!("{} {} HTTP/1.1\r\nHost: {}\r\n", self.method, target, self.url.authority());
        for (name, value) in &self.headers {
            out.push_str(&format!("{name}: {value}\r\n"));
        }
        if let Some(authorization) = proxy.and_then(Proxy::authorization) {
            out.push_str(&format!("Proxy-Authorization: {authorization}\r\n"));
        }
        // RFC 9110 section 10.1.1: never for a request without content.
        if self.expect_continue && !self.body.is_empty() {
            out.push_str("Expect: 100-continue\r\n");
        }
        // RFC 9110 section 8.6: POST and PUT say so even when the body is empty.
        if !self.body.is_empty() || self.method == "POST" || self.method == "PUT" {
            out.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        }
        if close {
            out.push_str("Connection: close\r\n");
        }
        out.push_str("\r\n");
        out.into_bytes()
    }

    /// The whole request. `close` says that the connection ends with the
    /// answer; without it, it stays open (HTTP/1.1 defaults to a persistent
    /// connection, RFC 9112 section 9.3).
    pub(crate) fn write(&self, proxy: Option<&Proxy>, close: bool) -> Vec<u8> {
        let mut bytes = self.write_head(proxy, close);
        bytes.extend_from_slice(&self.body);
        bytes
    }
}

/// RFC 9110 `token` characters, used by methods and field names.
fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}
