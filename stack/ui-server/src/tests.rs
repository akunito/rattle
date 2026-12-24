//! Pages served with their status: found, not found and failed.

use super::pages;
use client::request::Request;
use client::Options;
use http::response::Response;
use http::router::Router;
use server::{Call, Handler};
use std::net::TcpListener;
use std::time::Duration;
use ui::element::{Element, Node};
use ui::head;
use ui_state::router::{PageError, ParamError, Params, Route};

#[derive(Debug, PartialEq, Eq)]
enum Page {
    Home,
    Post(u32),
    Admin,
    Odd,
    Old,
    Spin,
}

fn main(heading: &str, text: &str) -> Element {
    let h1 = Node::new("h1").unwrap().child(Element::text(heading)).unwrap();
    let p = Node::new("p").unwrap().child(Element::text(text)).unwrap();
    Element::node(Node::new("main").unwrap().child(Element::node(h1)).unwrap().child(Element::node(p)).unwrap())
}

impl Route for Page {
    fn from_segments(segments: &[&str]) -> Option<Self> {
        match segments {
            [] => Some(Page::Home),
            ["post", id] => id.parse().ok().map(Page::Post),
            ["admin"] => Some(Page::Admin),
            ["odd"] => Some(Page::Odd),
            ["old"] => Some(Page::Old),
            ["spin"] => Some(Page::Spin),
            _ => None,
        }
    }
    fn segments(&self) -> Vec<String> {
        match self {
            Page::Home => vec![],
            Page::Post(id) => vec!["post".into(), id.to_string()],
            Page::Admin => vec!["admin".into()],
            Page::Odd => vec!["odd".into()],
            Page::Old => vec!["old".into()],
            Page::Spin => vec!["spin".into()],
        }
    }
    fn view(&self) -> Element {
        // The layout sets the site's title and description; a post sets
        // its own, drawn inside the layout, so they come later and win.
        let mut body = vec![head::title("Site"), head::meta("description", "A site"), head::stylesheet("/site.css")];
        if let Page::Post(id) = self {
            body.push(head::title(&format!("Post {id}")));
            body.push(head::meta("description", &format!("All about post {id}")));
        }
        body.push(main("Page", &format!("{self:?}")));
        Element::node(Node::new("div").unwrap().with_children(body).unwrap())
    }
    fn not_found(path: &str) -> Element {
        main("Not found", path)
    }
    fn render(&self) -> Result<Element, PageError> {
        match self {
            Page::Post(0) => Err(PageError::new(410, "this post was deleted")),
            Page::Admin => Err(PageError::new(403, "sign in first")),
            // A mistaken success status is still an error page.
            Page::Odd => Err(PageError::new(200, "odd")),
            _ => Ok(self.view()),
        }
    }
    fn redirect(&self) -> Option<Self> {
        match self {
            Page::Old => Some(Page::Post(5)),
            Page::Spin => Some(Page::Spin),
            _ => None,
        }
    }
    fn error_view(&self, error: &PageError) -> Element {
        match self {
            Page::Post(_) => main("Post gone", error.message()),
            _ => main(&error.status().to_string(), error.message()),
        }
    }
}

fn serving(run: impl FnOnce(&str)) {
    serving_app::<Page>(run);
}

fn serving_app<R: Route + 'static>(run: impl FnOnce(&str)) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = server::Server::new(listener).unwrap();
    let stopper = server.stopper();
    let api: Handler = Box::new(|_: &Call| Response::text(200, "api"));
    let router = Router::new().route("GET", "/api/status", api).fallback(pages::<R>());
    let serving = std::thread::spawn(move || server.serve(router));
    run(&format!("http://{address}"));
    stopper.stop(Duration::from_secs(5));
    serving.join().unwrap().unwrap();
}

const HEAD: &str = "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">";

/// The whole document for a page with no head entries of its own.
fn plain(body: &str) -> String {
    format!("{HEAD}</head><body>{body}</body></html>")
}

/// The head of a served document, from its start to `</head>`.
fn head_of(document: &str) -> &str {
    &document[..document.find("</head>").unwrap()]
}

fn get(base: &str, method: &str, path: &str) -> (u16, String) {
    let request = Request::new(method, &format!("{base}{path}")).unwrap();
    let response = client::send(&request, &Options::default()).unwrap();
    if response.status != 405 {
        assert_eq!(response.header("content-type"), Some("text/html; charset=utf-8"), "{path}");
    }
    (response.status, String::from_utf8(response.body).unwrap())
}

#[test]
fn an_unknown_path_is_404_with_the_not_found_page() {
    serving(|base| {
        assert_eq!(
            get(base, "GET", "/no/such/page?x=1"),
            (404, plain("<main><h1>Not found</h1><p>/no/such/page</p></main>"))
        );
        // A known route with a parameter it cannot read is not found too.
        assert_eq!(get(base, "GET", "/post/abc").0, 404);
        assert_eq!(get(base, "GET", "/").0, 200);
        let (status, post) = get(base, "GET", "/post/7");
        assert_eq!(status, 200);
        assert!(post.ends_with("<body><div><main><h1>Page</h1><p>Post(7)</p></main></div></body></html>"), "{post}");
    });
}

#[test]
fn a_failed_page_answers_its_routes_error_page_with_its_status() {
    serving(|base| {
        assert_eq!(get(base, "GET", "/post/0"), (410, plain("<main><h1>Post gone</h1><p>this post was deleted</p></main>")));
        assert_eq!(get(base, "GET", "/admin"), (403, plain("<main><h1>403</h1><p>sign in first</p></main>")));
        assert_eq!(get(base, "GET", "/odd").0, 500);
    });
}

#[test]
fn the_programs_own_routes_come_first_and_pages_are_only_read() {
    serving(|base| {
        let request = Request::new("GET", &format!("{base}/api/status")).unwrap();
        let response = client::send(&request, &Options::default()).unwrap();
        assert_eq!((response.status, response.body), (200, b"api".to_vec()));
        let (status, _) = get(base, "POST", "/");
        assert_eq!(status, 405);
        assert_eq!(get(base, "HEAD", "/"), (200, String::new()));
    });
}

#[test]
fn each_page_sets_its_own_title_and_description_in_the_served_head() {
    serving(|base| {
        let (_, home) = get(base, "GET", "/");
        assert_eq!(
            head_of(&home),
            format!("{HEAD}<title>Site</title><meta name=\"description\" content=\"A site\"><link rel=\"stylesheet\" href=\"/site.css\">")
        );
        let (_, post) = get(base, "GET", "/post/7");
        assert_eq!(
            head_of(&post),
            format!("{HEAD}<title>Post 7</title><meta name=\"description\" content=\"All about post 7\"><link rel=\"stylesheet\" href=\"/site.css\">")
        );
        // The entries are in the head only: the body keeps the page alone.
        let body = &post[post.find("</head>").unwrap()..];
        assert!(!body.contains("<title>") && !body.contains("<head>") && !body.contains("<meta"), "{post}");
    });
}

#[test]
fn a_route_that_moved_is_answered_with_a_redirect_to_its_new_home() {
    serving(|base| {
        let response = client::send(&Request::new("GET", &format!("{base}/old")).unwrap(), &Options::default()).unwrap();
        assert_eq!((response.status, response.header("location")), (302, Some("/post/5")));
        let response = client::send(&Request::new("GET", &format!("{base}/spin")).unwrap(), &Options::default()).unwrap();
        assert_eq!(response.status, 500);
    });
}

/// The news page's edition: the one thing that changes between builds.
static EDITION: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

#[derive(Debug, PartialEq, Eq)]
enum Blog {
    Home,
    About,
    News,
    Draft,
    Moved,
    Slash,
}

impl Route for Blog {
    fn from_segments(segments: &[&str]) -> Option<Self> {
        match segments {
            [] => Some(Blog::Home),
            ["about"] => Some(Blog::About),
            ["news", "today"] => Some(Blog::News),
            ["draft"] => Some(Blog::Draft),
            ["moved"] => Some(Blog::Moved),
            ["a/b"] => Some(Blog::Slash),
            _ => None,
        }
    }
    fn segments(&self) -> Vec<String> {
        match self {
            Blog::Home => vec![],
            Blog::About => vec!["about".into()],
            Blog::News => vec!["news".into(), "today".into()],
            Blog::Draft => vec!["draft".into()],
            Blog::Moved => vec!["moved".into()],
            Blog::Slash => vec!["a/b".into()],
        }
    }
    fn view(&self) -> Element {
        match self {
            Blog::News => main("News", &format!("edition {}", EDITION.load(std::sync::atomic::Ordering::SeqCst))),
            _ => main("Blog", &format!("{self:?}")),
        }
    }
    fn not_found(path: &str) -> Element {
        main("Not found", path)
    }
    fn layouts(&self) -> Vec<ui_state::layouts::Layout> {
        // A layout with no outlet: the draft's page is a 500.
        match self {
            Blog::Draft => vec![ui_state::layouts::Layout::new("bare", main("Bare", "no outlet"))],
            _ => Vec::new(),
        }
    }
    fn redirect(&self) -> Option<Self> {
        (*self == Blog::Moved).then_some(Blog::About)
    }
}

#[test]
fn a_three_page_site_builds_to_files_and_one_page_regenerates_alone() {
    use super::site::{file_for, Site, SiteError};
    use std::fs;
    use std::path::Path;

    let dir = std::env::temp_dir().join(format!("ui-server-site-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let mut site = Site::new(&dir);
    let home = dir.join("index.html");
    let about = dir.join("about/index.html");
    let news = dir.join("news/today/index.html");
    assert_eq!(site.build(&[Blog::Home, Blog::About, Blog::News], 100), Ok(vec![home.clone(), about.clone(), news.clone()]));
    let read = |path: &Path| fs::read_to_string(path).unwrap();
    assert_eq!(read(&home), plain("<main><h1>Blog</h1><p>Home</p></main>"));
    assert_eq!(read(&about), plain("<main><h1>Blog</h1><p>About</p></main>"));
    assert_eq!(read(&news), plain("<main><h1>News</h1><p>edition 1</p></main>"));
    let time = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
    let before = [time(&home), time(&about), time(&news)];

    // On a schedule: nothing is due until a page is older than the period.
    assert_eq!(site.due(160, 60), Vec::<String>::new());
    assert_eq!(site.due(161, 60), vec!["/", "/about", "/news/today"]);

    // The same bytes are not written again: the file and its time stay.
    assert_eq!(site.regenerate(&Blog::News, 161), Ok(false));
    assert_eq!(time(&news), before[2]);
    // On demand: the news changed, so only its file is written.
    EDITION.store(2, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(site.regenerate(&Blog::News, 170), Ok(true));
    assert_eq!(read(&news), plain("<main><h1>News</h1><p>edition 2</p></main>"));
    assert_eq!([time(&home), time(&about)], [before[0], before[1]]);
    assert_eq!(read(&home), plain("<main><h1>Blog</h1><p>Home</p></main>"));
    assert_eq!(site.due(200, 35), vec!["/", "/about"]);
    // Building again writes only what changed, and leaves no partial file.
    assert_eq!(site.build(&[Blog::Home, Blog::About, Blog::News], 300), Ok(vec![]));
    assert!(!dir.join("news/today/index.html.partial").exists());

    // A page a static host could not answer from a file is not written.
    assert_eq!(site.regenerate(&Blog::Draft, 300), Err(SiteError::Status { link: "/draft".into(), status: 500 }));
    assert_eq!(site.regenerate(&Blog::Moved, 300), Err(SiteError::Redirect { link: "/moved".into() }));
    let slash = SiteError::BadSegment { link: "/a%2Fb".into(), segment: "a/b".into() };
    assert_eq!(site.regenerate(&Blog::Slash, 300), Err(slash));
    assert!(!dir.join("draft").exists() && !dir.join("moved").exists() && !dir.join("a").exists());
    let up = file_for(&dir, "/x", &["..".into(), "x".into()]);
    assert_eq!(up, Err(SiteError::BadSegment { link: "/x".into(), segment: "..".into() }));
    assert_eq!(file_for(&dir, "/", &[]), Ok(home));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_refused_header_is_a_500_and_not_a_panic() {
    let refused = super::with_field(Response::new(302), "location", "/a\r\nSet-Cookie: x=y");
    assert_eq!(refused.status, 500);
    assert_eq!(refused.body, b"internal server error");
    assert!(refused.headers().iter().all(|(name, _)| !name.eq_ignore_ascii_case("location")));
    let kept = super::with_field(Response::new(302), "location", "/ok");
    assert_eq!((kept.status, kept.headers().len()), (302, 1));
}

#[test]
fn no_page_answer_can_panic_by_construction() {
    // A program built with Rattle aborts on a panic, so the code that answers a page must not have a way to one.
    for (file, source) in [("lib.rs", include_str!("lib.rs")), ("site.rs", include_str!("site.rs"))] {
        let found = no_panic::sites(source);
        assert!(found.is_empty(), "{file} can panic here: {found:?}");
    }
}

/// A page that is found by its query, and one that has no link.
#[derive(Debug, PartialEq, Eq)]
enum Search {
    Find(String),
    Unlinked,
}

impl Route for Search {
    fn from_segments(segments: &[&str]) -> Option<Self> {
        (segments == ["find"]).then(|| Search::Find(String::new()))
    }
    fn segments(&self) -> Vec<String> {
        match self {
            Search::Find(_) => vec!["find".into()],
            Search::Unlinked => vec![String::new()],
        }
    }
    fn with_params(self, params: Params<'_>) -> Result<Self, ParamError> {
        Ok(Search::Find(params.query("q")?.unwrap_or_default()))
    }
    fn query(&self) -> Vec<(&str, String)> {
        match self {
            Search::Find(q) if !q.is_empty() => vec![("q", q.clone())],
            _ => Vec::new(),
        }
    }
    fn view(&self) -> Element {
        main("Search", &format!("{self:?}"))
    }
    fn not_found(path: &str) -> Element {
        main("Not found", path)
    }
}

#[test]
fn a_page_reads_the_query_of_its_request() {
    serving_app::<Search>(|base| {
        let page = |query: &str| get(base, "GET", &format!("/find{query}"));
        assert_eq!(page(""), (200, plain("<main><h1>Search</h1><p>Find(\"\")</p></main>")));
        assert_eq!(page("?q=tea"), (200, plain("<main><h1>Search</h1><p>Find(\"tea\")</p></main>")));
        // A field given twice has no page.
        assert_eq!(page("?q=a&q=b"), (404, plain("<main><h1>Not found</h1><p>/find</p></main>")));
    });
}

#[test]
fn a_refused_method_is_told_the_two_that_read_a_page() {
    serving(|base| {
        for method in ["POST", "PUT", "DELETE"] {
            let response = client::send(&Request::new(method, &format!("{base}/post/7")).unwrap(), &Options::default()).unwrap();
            assert_eq!((response.status, response.header("allow")), (405, Some("GET, HEAD")), "{method}");
            assert_eq!(response.body, b"a page is read with GET", "{method}");
        }
    });
}

#[test]
fn a_loop_of_redirects_says_so_and_names_no_new_home() {
    serving(|base| {
        let response = client::send(&Request::new("GET", &format!("{base}/spin")).unwrap(), &Options::default()).unwrap();
        assert_eq!((response.status, response.header("location")), (500, None));
        assert_eq!(response.body, b"this page's redirects never end");
    });
}

/// A new, empty folder for one test.
fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ui-server-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn a_file_has_no_place_outside_the_folder_of_its_site() {
    use super::site::{file_for, SiteError};
    let dir = std::path::Path::new("site");
    for segment in ["", ".", "..", "a/b", "/", "a\\b", "a\0b"] {
        let refused = SiteError::BadSegment { link: "/x".into(), segment: segment.into() };
        assert_eq!(file_for(dir, "/x", &["x".into(), segment.into()]), Err(refused));
    }
    assert_eq!(file_for(dir, "/x", &["...".into(), "a b".into()]), Ok(dir.join("...").join("a b").join("index.html")));
}

#[test]
fn a_page_with_a_query_or_without_a_link_has_no_file() {
    use super::site::{Site, SiteError};
    let dir = folder("query");
    let mut site = Site::new(&dir);
    assert_eq!(site.regenerate(&Search::Find("tea".into()), 1), Err(SiteError::Query { link: "/find?q=tea".into() }));
    assert_eq!(site.regenerate(&Search::Unlinked, 1), Err(SiteError::BadLink));
    assert!(!dir.exists());
    assert_eq!(site.due(100, 1), Vec::<String>::new());
}

#[test]
fn a_build_stops_at_the_first_page_it_cannot_write_and_keeps_the_ones_before() {
    use super::site::{Site, SiteError};
    let dir = folder("stop");
    let mut site = Site::new(&dir);
    let stopped = site.build(&[Blog::Home, Blog::Draft, Blog::About], 5);
    assert_eq!(stopped, Err(SiteError::Status { link: "/draft".into(), status: 500 }));
    assert!(dir.join("index.html").exists() && !dir.join("about").exists());
    // Only what was written is written again, and once.
    assert_eq!(site.regenerate(&Blog::Home, 7), Ok(false));
    assert_eq!(site.due(100, 1), vec!["/"]);
    // A clock that went back makes nothing due.
    assert_eq!(site.due(0, 1), Vec::<String>::new());
    let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(names, ["index.html"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_page_that_cannot_be_written_names_its_file_and_is_not_taken_for_written() {
    use super::site::{Site, SiteError};
    let dir = folder("blocked");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("about"), "a file where a folder belongs").unwrap();
    let why = std::fs::create_dir_all(dir.join("about")).unwrap_err().to_string();
    let mut site = Site::new(&dir);
    let refused = site.regenerate(&Blog::About, 5);
    assert_eq!(refused, Err(SiteError::Write { path: dir.join("about/index.html"), error: why }));
    assert_eq!(site.due(100, 1), Vec::<String>::new());
    std::fs::remove_dir_all(&dir).unwrap();
}
