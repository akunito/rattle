# worker

Runs a stack app as a Cloudflare Worker, as the whole site or in front of one. You keep the `Router<Handler>` you pass to `server::serve` and hand it to `worker::start`. Tracking: [#1419](https://github.com/openrattleorg/rattle/issues/1419), and [#1420](https://github.com/openrattleorg/rattle/issues/1420) for state that lasts.

```rust
#[unsafe(no_mangle)]
pub extern "C" fn worker_start() {
    worker::start(build_router()); // your app's Router<Handler>
}
```

```sh
rustup target add wasm32-unknown-unknown
python3 stack/worker/build.py app.rs out
```

`out` is then a whole Worker of three files: `app.wasm`, `worker.js` (the JavaScript side, [`src/worker.js`](src/worker.js)) and `index.js`, its entry. `build.py` links the crates that this one uses; an app with more crates links them the same way.

Each request is written as HTTP/1.1, answered by `server::respond` in memory, and handed back. Routing, 404 and 405, the body limit and `HEAD` work as they do behind a socket.

| What it keeps | Why |
|---|---|
| A method, target or header that could end its line is refused, and the app never sees it | A crafted request cannot add a header such as `X-Admin` |
| The client's `Content-Length`, `Transfer-Encoding` and `Connection` are dropped | The body's real length is the only one |
| Each `Set-Cookie` stays on its own | A comma in `Expires` would split joined cookies wrongly |
| A streamed answer is made piece by piece, as the client reads it | It is never whole in memory |
| A streamed body that fails, or breaks its promised length, is cut | The client never takes a part for the whole |
| A panic gives 500, and the next request gets a new instance | A panic ends a Wasm instance |

## In front of a site

`worker::start_in_front(router)` is for a Worker on a site's own address, where requests reach it before the cache. A path that no route has goes on to the cache and the site, with a body of any length. A handler lets a request go on with `worker::pass()`, and headers added to that are set on the answer that comes back:

```rust
worker::start_in_front(Router::<Handler>::new().route("GET", "/members/:page", Box::new(|call| match call.request.header("Cookie") {
    Some(_) => worker::pass(),
    None => Response::text(401, "sign in first"),
})));
```

**A route guards only the paths it matches.** Every other path goes on to the site, which may read it as the same page. With the route above:

| The client asks for | What happens |
|---|---|
| `/members/a`, `/members/a/` | The route runs |
| `/%6dembers/a`, `/members%2Fa`, `//members/a`, `/members//a`, `/x/..%2Fmembers/a`, `/members/%ff` | 404 from the Worker: the route's path in another spelling never goes on |
| `/Members/a` | Goes on, unchecked: the same page on a site that ignores case |
| `/members`, `/members/a/b`, `/members;x/a` | Goes on, unchecked: other paths, which need routes of their own |

A site may know more spellings than these. Let it check for itself what must stay private, and use the Worker's check as a first one. A `fallback` on the router gets every path that no route has, so nothing goes on that a handler did not pass; the app's body limit then holds for all of them.

## State that lasts

A handler returns at once, and a database takes time. So a handler that needs one returns a question, with a function that makes the answer from the rows. That function may ask again.

```rust
Box::new(|call| {
    let find = Statement::new("SELECT text FROM notes WHERE id = ?").bind(call.param("id").unwrap_or_default());
    worker::d1("DB", &[find], |rows| match rows {
        Ok(rows) => match rows[0].first().and_then(|row| row.get("text")?.as_str()) {
            Some(text) => Response::text(200, text),
            None => Response::text(404, "no such note"),
        },
        Err(_) => Response::text(500, "internal server error"),
    })
})
```

| Call | What it does |
|---|---|
| `worker::d1(binding, statements, then)` | Runs the statements in a D1 database |
| `worker::object(binding, name)` | Sends the request to the Durable Object with this name, whose answer is the client's |
| `worker::storage(statements, then)` | Inside a Durable Object: runs the statements in the object's own database |

The statements of one question all happen, or none of them when one fails. The SQL is text of the program itself (`&'static str`), so what a client sent can only go beside it, as a value. For a list of values, bind one JSON text and read it with `json_each(?)`.

A class of Durable Objects has a router of its own, given in `worker_start`. Name the class for `build.py` too, which exports it from `index.js`: `build.py app.rs out Counter`.

```rust
worker::start(build_router());
worker::start_object("Counter", build_counter()); // another Router<Handler>
```

The Worker's settings name the database and the class. This is `wrangler.json`, written from the service's documentation and not yet deployed by us:

```json
{
  "name": "notes",
  "main": "out/index.js",
  "compatibility_date": "2026-12-01",
  "d1_databases": [{ "binding": "DB", "database_name": "notes", "database_id": "YOUR-DATABASE-ID" }],
  "durable_objects": { "bindings": [{ "name": "COUNTERS", "class_name": "Counter" }] },
  "migrations": [{ "tag": "v1", "new_sqlite_classes": ["Counter"] }]
}
```

[`examples/state.rs`](examples/state.rs) is a whole Worker with both. What to know:

- An object gets the client's request unchanged. Check who may ask before `worker::object`: the object does not know what the Worker checked.
- Between a `storage` question and its answer no other request runs in the object, so reading a number and writing the next is safe. Each question is still a transaction of its own: when the second fails, the first has happened. A `d1` question in between lets other requests run.
- Two requests to D1 can run at the same time. Read and write in one question, or let the SQL do both.
- A whole number past 2^53 is refused when you bind it, and comes back rounded, as `Value::Real`. Keep such numbers as text.
- A bound whole number reaches SQL as `real`. A column declared `INTEGER` stores it as an integer; elsewhere write `CAST(? AS INTEGER)` where the type matters.
- All rows are in memory at once, so use `LIMIT`. Of two columns with one name only the last is there, so name them with `AS`.
- `Failed` has the service's own words, which can name tables and columns. They are for the log.
- A middleware that looks at the answer sees a stand-in with status 500 while a question is open. The headers it adds are set on the real answer.

## What is different from a server

- A panic loses what the app kept in memory, and cuts the answers it was still streaming. Return an error instead (`server::fallible`). The service may also end or start an instance at any time, so keep nothing there that must last.
- The module has no clock, no files, no sockets, no threads and no random bytes. `Instant::now`, `SystemTime::now` and `thread::sleep` panic, and crates that need any of these do not work here: `session`, `auth`, `client` and the crates for database servers among them. For a database see [State that lasts](#state-that-lasts).
- Apart from those questions, a handler cannot make a request of its own or read the Worker's settings and secrets.
- `Call::peer` is `None`, and a `101` (WebSocket) is answered with 501.

## Tests

```sh
stack/test.sh worker
WORKERD=/path/to/workerd MINIFLARE=/path/to/node_modules/miniflare python3 stack/worker/test.py
```

The first compares the answers with those of a socket, without a Worker runtime. The second runs the module in `workerd`, the runtime that Cloudflare publishes, on this machine alone: no account, and the Worker can reach only the test's own server. `workerd` has no CDN cache, so what is tested is that a request goes on to the site or does not. D1 and Durable Objects run in Miniflare, the service's own local simulator around `workerd`, which needs `node`. No pull request check runs the second one yet, since the runners have neither.
