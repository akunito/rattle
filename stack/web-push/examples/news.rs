// A page that subscribes to push messages, and the server that sends them, in
// one file. The browser test (stack/web-push/test.py) builds it twice, once
// for each side, and uses it in Chrome. Run it with the page's WebAssembly
// file, an empty folder for the site's files, and the push services that it
// may call:
//
//     server page.wasm site https://push.example.net
//
// The browser has to use one of these services, and this server trusts no
// certificate until you give the Options some.

#[cfg(target_arch = "wasm32")]
mod page {
    use ui::element::{Element, Node};
    use ui_state::events::{Control, Event};
    use ui_state::runtime::{App, Outbox};
    use ui_web::js::{self, Answer, Response};
    use ui_web::push::{self, Update};

    pub struct News;

    fn button(name: &str) -> Element {
        let button = Node::new("button").unwrap().attr("data-on-click", name).unwrap().attr("id", name).unwrap();
        Element::node(button.child(Element::text(name)).unwrap())
    }

    impl App for News {
        type State = String;
        type Msg = ();

        fn update(_: &mut String, _: (), _: &mut Outbox<()>) {}

        fn on_event(answer: &mut String, name: &str, event: Event<'_>, _: &mut Control, _: &mut Outbox<()>) {
            let queued = match (name, event) {
                ("subscribe", _) => js::fetch("key", "/key", "GET", None).is_ok(),
                ("unsubscribe", _) => push::unsubscribe("push").is_ok(),
                ("current", _) => push::current("push").is_ok(),
                ("key", Event::Custom { detail, .. }) => match Answer::read(detail) {
                    Some(Answer::Done(value)) => Response::read(&value).is_some_and(|key| push::subscribe("push", &key.body).is_ok()),
                    _ => false,
                },
                ("push", Event::Custom { detail, .. }) => {
                    let update = Update::read(detail);
                    // The server has to know what holds.
                    match &update {
                        Some(Update::Subscribed(text)) => _ = js::fetch("told", "/subscribe", "POST", Some(text)),
                        Some(Update::Unsubscribed(Some(address))) => _ = js::fetch("told", "/unsubscribe", "POST", Some(address)),
                        _ => {}
                    }
                    *answer = match update {
                        Some(Update::Subscribed(_)) => "Subscribed".to_owned(),
                        Some(Update::Unsubscribed(address)) => format!("Unsubscribed {}", address.is_some()),
                        other => format!("{other:?}"),
                    };
                    return;
                }
                ("told", Event::Custom { detail, .. }) => {
                    if let Some(Answer::Done(value)) = Answer::read(detail) {
                        *answer += &Response::read(&value).map_or(String::new(), |told| format!(", server {}", told.status));
                    }
                    return;
                }
                _ => return,
            };
            *answer = if queued { "asked" } else { "not asked" }.to_owned();
        }

        fn view(answer: &String) -> Element {
            let output = Node::new("output").unwrap().attr("id", "answer").unwrap().child(Element::text(answer)).unwrap();
            let root = ["push", "key", "told"].iter().fold(Node::new("div").unwrap(), |root, channel| root.attr(&format!("data-on-{channel}"), channel).unwrap());
            let children = ["subscribe", "unsubscribe", "current"].map(button).into_iter().chain([Element::node(output)]);
            Element::node(root.with_children(children).unwrap())
        }

        fn message(_: &str) -> Option<()> {
            None
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn ui_start() -> usize {
    ui_web::start::<page::News>("none".to_owned())
}

#[cfg(not(target_arch = "wasm32"))]
mod site {
    use client::Options;
    use http::response::Response;
    use http::router::Router;
    use server::Handler;
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};
    use web_push::{Error, Key, Message, Notice, Outcome, Sender, Subscription};

    /// The most browsers that are kept.
    const MAX: usize = 100;

    struct App {
        key: Key,
        sender: Sender,
        /// A real app keeps these in its database, each with the account that is signed in.
        browsers: Mutex<Vec<Subscription>>,
    }

    impl App {
        fn subscribe(&self, body: &[u8]) -> Result<Response, Error> {
            let subscription = Subscription::read(&String::from_utf8_lossy(body))?;
            self.sender.allows(&subscription)?;
            let mut browsers = self.browsers.lock().unwrap();
            browsers.retain(|b| b.endpoint() != subscription.endpoint());
            if browsers.len() == MAX {
                return Ok(Response::text(503, "full"));
            }
            browsers.push(subscription);
            Ok(Response::text(200, "kept"))
        }

        fn unsubscribe(&self, body: &[u8]) -> Response {
            self.browsers.lock().unwrap().retain(|b| b.endpoint().as_bytes() != body);
            Response::text(200, "forgotten")
        }

        /// Sends the text to every browser. A real app lets only its own people do this.
        fn send(&self, body: &[u8]) -> Response {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
            let body = String::from_utf8_lossy(body);
            let text = Notice { title: "News", body: Some(&body), tag: Some("news"), icon: None, url: Some("/?news") }.to_json();
            let message = Message { text: &text, keep: 3600, topic: Some("news"), ..Message::default() };
            // A copy, so that nobody waits for a push service to subscribe.
            let browsers = self.browsers.lock().unwrap().clone();
            let mut lines = Vec::new();
            for browser in browsers {
                let sent = self.sender.send(&browser, &message, now);
                if sent == Ok(Outcome::Gone) {
                    self.unsubscribe(browser.endpoint().as_bytes());
                }
                lines.push(format!("{sent:?}"));
            }
            Response::text(200, &lines.join("\n"))
        }
    }

    pub fn run() {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        let [wasm, folder, services @ ..] = arguments.as_slice() else {
            panic!("usage: server PAGE.wasm FOLDER PUSH-SERVICE...");
        };
        let folder = PathBuf::from(folder);
        let boot = "import {mount} from '/ui.js';
await navigator.serviceWorker?.register('/sw.js');
const {instance} = await WebAssembly.instantiateStreaming(fetch('/page.wasm'));
mount(document.querySelector('main'), instance.exports);";
        let index = "<!doctype html><title>News</title><main></main><script type=module src=/boot.js></script>";
        let files = [("index.html", index.into()), ("boot.js", boot.into()), ("ui.js", ui_web::UI.into()), ("page.wasm", std::fs::read(wasm).unwrap())];
        for (name, bytes) in &files {
            std::fs::write(folder.join(name), bytes).unwrap();
        }
        ui_pwa::write(&folder, &ui_pwa::Manifest::new("News"), "index.html", &files.each_ref().map(|(name, _)| *name)).unwrap();

        // A real app makes the key once and keeps its secret.
        let key = Key::generate().unwrap();
        let services: Vec<&str> = services.iter().map(String::as_str).collect();
        let sender = Sender::new(key.clone(), "mailto:news@example.com", &services, Options::default()).unwrap();
        let app = Arc::new(App { key, sender, browsers: Mutex::default() });
        let mut router = Router::<Handler>::new();
        for (path, name, kind) in [
            ("/", "index.html", "text/html; charset=utf-8"),
            ("/index.html", "index.html", "text/html; charset=utf-8"),
            ("/boot.js", "boot.js", "text/javascript"),
            ("/ui.js", "ui.js", "text/javascript"),
            ("/page.wasm", "page.wasm", "application/wasm"),
            ("/sw.js", ui_pwa::WORKER, "text/javascript"),
            ("/manifest.webmanifest", ui_pwa::MANIFEST, "application/manifest+json"),
        ] {
            let mut asset = Response::new(200).header("Content-Type", kind).unwrap();
            asset.body = std::fs::read(folder.join(name)).unwrap();
            router = router.route("GET", path, Box::new(move |_| asset.clone()));
        }
        type Route = fn(&App, &[u8]) -> Response;
        let routes: [(&str, &str, Route); 4] = [
            ("GET", "/key", |app, _| Response::text(200, &app.key.public())),
            ("POST", "/subscribe", |app, body| app.subscribe(body).unwrap_or_else(|why| {
                eprintln!("refused: {why:?}");
                Response::text(400, "Not a subscription.")
            })),
            ("POST", "/unsubscribe", |app, body| app.unsubscribe(body)),
            ("POST", "/send", |app, body| app.send(body)),
        ];
        for (method, path, answer) in routes {
            let app = app.clone();
            router = router.route(method, path, Box::new(move |call| answer(&app, call.body)));
        }
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        println!("http://localhost:{}/", socket.local_addr().unwrap().port());
        server::serve(socket, router).unwrap();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    site::run();
}
