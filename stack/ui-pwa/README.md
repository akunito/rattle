# ui-pwa

Makes a site an installable app that keeps working offline: a web app manifest and a service worker written from the list of the site's files, and `pwa.js`, which registers the worker and offers each new version. Tracking: [#352](https://github.com/openrattleorg/rattle/issues/352).

```sh
stack/test.sh ui-pwa                            # builds $STACK_OUT/ui_pwa too
cp stack/ui-pwa/pwa.js site/
$STACK_OUT/ui_pwa site "Notes" index.html index.html app.js pwa.js app.wasm
```

In the page:

```html
<link rel="manifest" href="manifest.webmanifest">
<script type="module">
  import { register } from "./pwa.js";
  register("./sw.js", (apply) => showUpdateButton(apply));
</script>
```

From code, set more than the defaults (standalone, opens `./`):

```rust
use ui_pwa::{write, Display, Icon, Manifest};
let mut app = Manifest::new("Notes");
app.theme_color = Some("#1f6feb".into());
app.icons.push(Icon { src: "icon-192.png".into(), sizes: "192x192".into(), kind: "image/png".into() });
write(Path::new("site"), &app, "index.html", &["index.html", "app.js", "pwa.js", "icon-192.png"])?;
```

Set `app.one_window = true` to have a link that opens the installed app go to its open window, which hears of it through [`ui_web::opened`](../ui-web/README.md#links-that-open-the-app). A browser that does not know the setting opens a window as it likes.

Set `app.schemes = vec!["web+notes".into()]`, or `--scheme web+notes` on the command line, to have links such as `web+notes://blog/42` open the installed app. A site's own scheme is `web+` and then lowercase letters, or browsers ignore it; another one is `BadScheme`, and nothing is written. Such a link opens `/open?link=...` with the link in it, and [`AppLinks`](../ui-state/README.md#links-that-open-the-app) goes to the page it names, so the manifest belongs at the root of the site and the server answers `/open` with the app's HTML.

| The worker | Why |
|---|---|
| Caches every listed file and the manifest when it installs, bypassing the HTTP cache | An install never keeps a stale copy |
| Answers same-origin `GET`s from its cache first, everything else from the network | Other origins and writes never come from a cache |
| Gives a navigation it cannot fetch the shell page | A link opened offline still shows the app |
| Is named by a digest of every file's name and bytes, each with its length | Any change, and only a change, makes a new version |
| Deletes only older `ui-pwa-` caches when it takes over | The app's own caches are left alone |
| Shows every push message as a notification, whatever is in it | A browser ends the subscription of a site that stays silent |
| Opens a page of the app's own origin at a click, or brings it to the front | A message cannot lead to another site |
| Waits until `apply()` is called, then the page reloads once | An update never interrupts what the user is doing |

`write` makes `manifest.webmanifest` itself, so it need not be among the files. If it is, the one that is written counts, not one that lies there already.

A path that is empty, absolute, climbs with `..`, or needs escaping in a URL is refused, and nothing is written. Each file is written beside its place and then moved there, so a host never serves half a worker.

The page subscribes with [`ui_web::push`](../ui-web/README.md#push-messages) and the server sends with [`web-push`](../web-push/README.md), whose `Notice` is what the worker reads.

## Run the tests

```sh
stack/test.sh ui-pwa
python3 stack/ui-pwa/test.py     # installs it in headless Chrome, goes offline, updates it
python3 stack/web-push/test.py   # push messages, from the server to the worker
stack/controls.py ui-pwa
```
