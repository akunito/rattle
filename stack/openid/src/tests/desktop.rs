// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Sign-ins from a desktop app. The browser is a plain request to the app's port.

use super::*;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;

const ANY_PORT: &str = "http://127.0.0.1/sign-in/back";
const SOON: Duration = Duration::from_millis(100);
const LONG: Duration = Duration::from_secs(20);

/// An app that comes back to `redirect_uri` and has no secret.
fn app(provider: &Provider, redirect_uri: &str) -> App {
    provider.set(|b| b.secret = |_, shown| shown.is_empty());
    App { client_secret: Secret::None, redirect_uri: redirect_uri.to_string(), ..provider.app() }
}

fn connect(app: App) -> Result<DesktopSignIn, Error> {
    DesktopSignIn::connect(app, certificates::roots(1), NOW)
}

/// The address that the provider is told to send the person back to.
fn back_of(started: &Started) -> String {
    field(started.address(), "redirect_uri").unwrap()
}

/// What stands between `http://` and the path.
fn host_of(back: &str) -> &str {
    back.strip_prefix("http://").unwrap().split('/').next().unwrap()
}

/// A request to the app's port, to `target` and by the name `host`: the whole answer.
fn visit(back: &str, method: &str, target: &str, host: &str) -> String {
    let mut stream = TcpStream::connect(host_of(back)).unwrap();
    write!(stream, "{method} {target} HTTP/1.1\r\nHost: {host}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

/// The browser follows the provider back to the app with `query`: the status.
fn follow(back: &str, query: &str) -> String {
    let path = back.strip_prefix("http://").unwrap().split_once('/').unwrap().1;
    visit(back, "GET", &format!("/{path}?{query}"), host_of(back))[9..12].to_string()
}

#[test]
fn an_app_signs_in_through_the_browser_without_a_secret() {
    let provider = Provider::new();
    let sign_in = connect(app(&provider, ANY_PORT)).unwrap();
    let mut started = sign_in.start(NOW).unwrap();
    let back = back_of(&started);
    let port: u16 = back.strip_prefix("http://127.0.0.1:").unwrap().strip_suffix("/sign-in/back").unwrap().parse().unwrap();
    assert_ne!(port, 0);
    let query = provider.agree_to(started.address(), &back);
    let page = visit(&back, "GET", &format!("/sign-in/back?{query}"), host_of(&back));
    assert!(page.starts_with("HTTP/1.1 200 ") && page.contains("go back to the app"), "{page}");
    for field in ["Cache-Control: no-store", "Referrer-Policy: no-referrer", "Content-Security-Policy: default-src 'none'"] {
        assert!(page.contains(field), "{field} in {page}");
    }
    let person = started.finish(LONG).unwrap();
    assert_eq!((person.id.issuer(), person.id.subject()), (provider.inside.issuer.as_str(), "24400320"));
    let requests = lock(&provider.inside.token_requests);
    assert_eq!((requests.len(), requests[0].0.as_deref(), field(&requests[0].1, "client_secret")), (1, None, None));
    assert_eq!(field(&requests[0].1, "redirect_uri"), Some(back.clone()));
    // It is over: the port is closed, though the sign-in was not dropped, and nobody else comes in.
    assert_eq!(TcpStream::connect(host_of(&back)).err().map(|e| e.kind()), Some(ErrorKind::ConnectionRefused));
    assert_eq!(refused(started.finish(SOON)), Error::NotStarted);
}

#[test]
fn only_an_answer_with_the_state_ends_the_wait() {
    let provider = Provider::new();
    let sign_in = connect(app(&provider, ANY_PORT)).unwrap();
    let mut started = sign_in.start(NOW).unwrap();
    let back = back_of(&started);
    let query = provider.agree_to(started.address(), &back);
    let state = field(&query, "state").unwrap();
    // Somebody else's code, or an end to the sign-in, from any page that the browser shows.
    for wrong in ["", "code=theirs", "code=theirs&state=", "code=theirs&state=wrong", "error=access_denied&state=wrong"] {
        assert_eq!(follow(&back, wrong), "400", "{wrong}");
    }
    let target = format!("/sign-in/back?{query}");
    // A site whose name was made to lead here, and the port that another program would have.
    for host in ["evil.example", "localhost", "127.0.0.1", "127.0.0.1:1"] {
        assert_eq!(&visit(&back, "GET", &target, host)[9..12], "400", "{host}");
    }
    assert_eq!(&visit(&back, "POST", &target, host_of(&back))[9..12], "405");
    assert_eq!(&visit(&back, "GET", &format!("/?{query}"), host_of(&back))[9..12], "404");
    assert_eq!(refused(started.finish(SOON)), Error::NobodyCame);
    assert_eq!(provider.token_requests(), 0);
    // The person comes back, and once more with the browser's reload.
    assert_eq!((follow(&back, &query), follow(&back, &format!("code=theirs&state={state}"))), ("200".into(), "400".into()));
    assert_eq!(started.finish(LONG).unwrap().id.subject(), "24400320");
}

#[test]
fn a_person_who_says_no_ends_the_sign_in() {
    let provider = Provider::new();
    let sign_in = connect(app(&provider, ANY_PORT)).unwrap();
    let mut started = sign_in.start(NOW).unwrap();
    let state = field(started.address(), "state").unwrap();
    assert_eq!(follow(&back_of(&started), &format!("error=access_denied&state={state}")), "200");
    assert_eq!(refused(started.finish(LONG)), Error::Denied("access_denied".into()));
    assert_eq!(refused(started.finish(SOON)), Error::NotStarted);
    assert_eq!(provider.token_requests(), 0);
}

#[test]
fn a_sign_in_that_took_too_long_is_over() {
    let provider = Provider::new();
    let sign_in = connect(app(&provider, ANY_PORT)).unwrap();
    let mut started = sign_in.start(NOW).unwrap();
    let back = back_of(&started);
    follow(&back, &provider.agree_to(started.address(), &back));
    started.until = std::time::Instant::now();
    assert_eq!(refused(started.finish(LONG)), Error::NotStarted);
    assert_eq!(provider.token_requests(), 0);
}

#[test]
fn a_registered_port_is_the_one_used_and_giving_up_frees_it() {
    let provider = Provider::new();
    let taken = Error::NoPort(ErrorKind::AddrInUse);
    // Between two sign-ins another program may take the port: then the next round has another one.
    let round = || {
        let any = connect(app(&provider, ANY_PORT)).unwrap();
        let first = any.start(NOW).unwrap();
        let registered = back_of(&first);
        let sign_in = connect(app(&provider, &registered)).unwrap();
        assert_eq!(sign_in.start(NOW).err(), Some(taken.clone()));
        drop(first);
        let mut again = match sign_in.start(NOW) {
            Ok(started) => started,
            Err(error) => {
                assert_eq!(error, taken);
                return false;
            }
        };
        assert_eq!(back_of(&again), registered);
        assert_eq!(follow(&registered, &provider.agree_to(again.address(), &registered)), "200");
        assert_eq!(again.finish(LONG).unwrap().id.subject(), "24400320");
        true
    };
    assert!((0..5).any(|_| round()), "giving up frees the port");
}

#[test]
fn an_app_comes_back_to_its_own_computer_only() {
    let provider = Provider::new();
    for wrong in [
        BACK, "http://localhost/back", "http://127.0.0.1", "http://127.0.0.1:7777", "http://127.0.0.1.example/back",
        "http://127.0.0.1@evil.example/back", "http://127.0.0.1:0/back", "http://127.0.0.1:+80/back", "http://127.0.0.1:080/back",
        "http://127.0.0.1:65536/back", "http://127.0.0.1:/back", "http://127.0.0.1/:any", "http://127.0.0.1/back?a=b", "http://[::1]/back",
    ] {
        assert!(matches!(connect(app(&provider, wrong)), Err(Error::Settings(_))), "{wrong}");
    }
    let form = App { extra: &[("response_mode", "form_post")], ..app(&provider, ANY_PORT) };
    assert!(matches!(connect(form), Err(Error::Settings(_))));
    assert_eq!(provider.key_fetches(), 0);
}

#[test]
fn googles_settings_work_from_an_app() {
    let google = known::provider(known::GOOGLE, "openid email profile");
    let app = App::google(CLIENT, SECRET, ANY_PORT);
    let app = App { issuer: app.issuer.replace("https://accounts.google.com", &google.inside.issuer), ..app };
    let sign_in = connect(app).unwrap();
    let mut started = sign_in.start(NOW).unwrap();
    let back = back_of(&started);
    let issuer = google.inside.issuer.replace(':', "%3A").replace('/', "%2F");
    follow(&back, &format!("{}&iss={issuer}", google.agree_to(started.address(), &back)));
    let person = started.finish(LONG).unwrap();
    assert_eq!(person.id.subject(), "24400320");
    assert_eq!(sign_in.profile(&person).unwrap(), Profile { name: None, email: None, email_verified: None });
}
