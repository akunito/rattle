// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Sign-in from a desktop app, through the system's own browser (RFC 8252). See issue #1413.
//!
//! Owns: the port on this computer's loopback address that takes the person back, open for one sign-in only.
//! Never absorbs: opening the browser, which is the app's to do with the address it gets here, and a phone, where an
//! app link takes the place of the port.

use crate::{lock, state_of, App, Back, Error, Flow, Kept, Profile, SignIn, SignedIn, LIFETIME};
use auth::oauth::{State, Token};
use client::Roots;
use crypto::ct;
use http::response::Response;
use http::router::Router;
use server::{Call, Handler, Server, Stopper};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The only place that a person comes back to. RFC 8252 section 8.3 advises against `localhost`, which may mean
/// another network interface.
const LOOPBACK: &str = "http://127.0.0.1";
/// How long the browser may take to read the last page once the sign-in is over.
const CLOSING: Duration = Duration::from_secs(1);

/// Sign-in at one provider, for an app that runs on the person's own computer. Make one and keep it.
pub struct DesktopSignIn {
    sign_in: SignIn,
    /// The port that is registered, or 0 for any free one.
    port: u16,
    path: String,
}

/// A sign-in that was started and whose person is in the browser. Dropping it gives up and closes the port.
pub struct Started<'a> {
    sign_in: &'a SignIn,
    address: String,
    redirect_uri: String,
    state: State,
    /// Gone once the person came back.
    kept: Option<Kept>,
    /// The query that they came back with.
    came: Receiver<String>,
    stopper: Stopper,
    began: Instant,
    /// When the wait is over for good.
    pub(crate) until: Instant,
    now: u64,
}

impl DesktopSignIn {
    /// Reads the provider's document and its keys, as `SignIn::connect` does.
    ///
    /// `app.redirect_uri` is `http://127.0.0.1/back`, with any path: each sign-in then takes a free port and tells it
    /// to the provider, which has to allow every port (RFC 8252, section 7.3). For a provider that wants the exact
    /// address, name the port as well: `http://127.0.0.1:7777/back`.
    ///
    /// An app cannot keep a secret from the person who runs it, so `app.client_secret` is `Secret::None`. PKCE takes
    /// its place. Only where a provider insists on one for a desktop app, as Google does, put it here: it then
    /// protects nothing.
    pub fn connect(app: App, roots: Arc<Roots>, now: u64) -> Result<DesktopSignIn, Error> {
        let (port, path) = place(&app.redirect_uri).ok_or(Error::Settings("a desktop app comes back to http://127.0.0.1, with a path"))?;
        if app.comes_back_in_a_form() {
            return Err(Error::Settings("a desktop app cannot come back with a form"));
        }
        let path = path.to_string();
        Ok(DesktopSignIn { sign_in: SignIn::connect(app, roots, now)?, port, path })
    }

    /// Starts a sign-in and opens the port. Open `address()` of the answer in the system's browser, never in a web
    /// view of the app, where the app could read the password; then call `finish`.
    pub fn start(&self, now: u64) -> Result<Started<'_>, Error> {
        let listener = TcpListener::bind(("127.0.0.1", self.port)).map_err(no_port)?;
        let host = format!("127.0.0.1:{}", listener.local_addr().map_err(no_port)?.port());
        let redirect_uri = format!("http://{host}{}", self.path);
        let (address, state, kept) = self.sign_in.flow.begin(&redirect_uri)?;
        let server = Server::new(listener).map_err(no_port)?;
        let stopper = server.stopper();
        let (sender, came) = channel();
        let router = Router::new().route("GET", &self.path, taker(host, state.as_str().to_string(), sender));
        std::thread::Builder::new().spawn(move || server.serve(router)).map_err(no_port)?;
        let began = Instant::now();
        let until = began + Duration::from_secs(LIFETIME);
        Ok(Started { sign_in: &self.sign_in, address, redirect_uri, state, kept: Some(kept), came, stopper, began, until, now })
    }

    /// The person's name and email address, as `SignIn::profile` reads them.
    pub fn profile(&self, person: &SignedIn) -> Result<Profile, Error> {
        self.sign_in.profile(person)
    }

    /// A new access token, as `SignIn::renew` gets it.
    pub fn renew(&self, refresh_token: &str, now: u64) -> Result<Token, Error> {
        self.sign_in.renew(refresh_token, now)
    }

    /// Gives a token back, as `SignIn::revoke` does.
    pub fn revoke(&self, token: &str, now: u64) -> Result<(), Error> {
        self.sign_in.revoke(token, now)
    }
}

impl Started<'_> {
    /// Where to send the browser. If none opens, show it to the person, who can open it themselves.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Waits at most `wait` for the person to come back, and finishes the sign-in.
    ///
    /// `Error::NobodyCame` is the only error after which it can be called again, so an app that waits a little at a
    /// time can offer a button to give up. `LIFETIME` seconds after the start it is `Error::NotStarted` instead.
    pub fn finish(&mut self, wait: Duration) -> Result<SignedIn, Error> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.kept = None;
        }
        if self.kept.is_none() {
            return Err(Error::NotStarted);
        }
        let query = match self.came.recv_timeout(wait.min(left)) {
            Ok(query) => query,
            Err(RecvTimeoutError::Timeout) => return Err(Error::NobodyCame),
            Err(RecvTimeoutError::Disconnected) => return Err(Error::NotStarted),
        };
        self.stopper.stop(CLOSING);
        let kept = self.kept.take().ok_or(Error::NotStarted)?;
        let now = self.now.saturating_add(self.began.elapsed().as_secs());
        let flow: &Flow = &self.sign_in.flow;
        let back: Back = flow.back(&query, &self.state, kept, &self.redirect_uri, now)?;
        self.sign_in.who(back, now)
    }
}

impl Drop for Started<'_> {
    fn drop(&mut self) {
        self.stopper.stop(CLOSING);
    }
}

fn no_port(error: std::io::Error) -> Error {
    Error::NoPort(error.kind())
}

/// The port, 0 when none is named, and the path of a redirect address on loopback.
fn place(redirect_uri: &str) -> Option<(u16, &str)> {
    let rest = redirect_uri.strip_prefix(LOOPBACK)?;
    let (port, path) = rest.split_at(rest.find('/')?);
    let port = match port.strip_prefix(':') {
        // Written the one way that a number is, since the provider compares the text.
        Some(text) => text.parse().ok().filter(|port: &u16| *port != 0 && port.to_string() == text)?,
        None if port.is_empty() => 0,
        None => return None,
    };
    let plain = path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-._~".contains(&b));
    plain.then_some((port, path))
}

/// Takes the person back once: the first request that carries this sign-in's state. Any page in the browser can send
/// a request here, so one without the state changes nothing, and neither does one that came by another name than the
/// address (a site whose name was made to lead to this computer).
fn taker(host: String, state: String, sender: Sender<String>) -> Handler {
    let waiting = Mutex::new(Some(sender));
    Box::new(move |call: &Call| {
        let query = call.request.query.as_deref().unwrap_or("");
        let ours = call.request.header("Host") == Some(host.as_str())
            && state_of(query).is_some_and(|came| ct::eq(came.as_bytes(), state.as_bytes()));
        match lock(&waiting).take_if(|_| ours) {
            Some(sender) => {
                let _ = sender.send(query.to_string());
                page(200, "You can close this page and go back to the app.")
            }
            None => page(400, "This is not a sign-in that the app waits for. Go back to the app and try again.")
        }
    })
}

/// A page with one sentence. Its address holds the code, so nothing keeps it or passes it on.
fn page(status: u16, text: &str) -> Response {
    let mut answer = Response::new(status);
    answer.body = format!("<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>Sign-in</title><p>{text}</p></html>").into_bytes();
    let fields = [
        ("Content-Type", "text/html; charset=utf-8"),
        ("Cache-Control", "no-store"),
        ("Referrer-Policy", "no-referrer"),
        ("Content-Security-Policy", "default-src 'none'; frame-ancestors 'none'"),
    ];
    fields.into_iter().fold(answer, |answer, (name, value)| answer.header(name, value).expect("fixed text"))
}
