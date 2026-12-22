# update

A desktop app on macOS that replaces itself with a new version, signed by its publisher. The app asks a server that it
names, checks, downloads, and changes places with the new version in one step. Tracking:
[#1160](https://github.com/openrattleorg/rattle/issues/1160).

## Read this first

This is plain Rust, **tested and not proved**, and it has had **no outside review**. Who has the publisher's private key
can run any program on every user's Mac: keep it off the server that the updates are on, and out of the repository. A key
that is lost or stolen can't be changed in the apps that are out: they know the one they were built with.

## In the app

```rust
use update::{current_app, opener, Updater};

let updater = Updater::new("com.example.shop", "1.4.2", PUBLISHER, "https://example.com/shop.update")?;
if let Some(app) = current_app() {
    // Once the app works, when its window is there: the version before it can go.
    updater.started(&app)?;

    // Later, on a thread of its own: these wait for the server and the disk.
    if let Some(offer) = updater.check()? {
        // Ask the user here. offer.version() and offer.size() say what it is.
        let package = updater.download(&offer)?;
        let installed = updater.install(&package, &app)?;
        installed.restart(opener(&app), std::time::Duration::from_secs(60))?;
        std::process::exit(0);
    }
}
```

`PUBLISHER` is the 65 bytes of `SigningKey::public_key()`. For `https://`, `updater.options.tls` needs the roots to trust,
as in [`client`](../client/README.md). A redirect is not followed.

## On the machine that publishes

```rust
let made = update::publish(Path::new("dist/Shop.app"), "https://example.com/shop-1.5.package", &key)?;
// made.package goes to that address, and then made.manifest to the one the app asks.
```

Pack the app that [`app package`](../app/README.md) made, signed and notarised first if it will be: the package holds its
files as they are. There is no command for this yet, and nothing here uploads anything.

## What is refused

| What arrives | What happens |
|---|---|
| A manifest that the key in the app did not sign | `Signature`. Nothing else in it is read, so there is no other error |
| Another app's manifest | `WrongApp` |
| An older version | `Older`. The version that runs already is `None`, no error |
| A package larger than `max_package` (256 MiB, as it is held in memory) | `TooLarge`, before it is asked for |
| A package cut short, or with another hash | `Length`, `Hash`, or `Fetch` if the connection says it was cut |
| A signed package with a path outside the app, or with another app or version in it than the manifest says | `Package` |

After each of these the app is as it was.

## How the app is replaced

The new version is written whole into a hidden folder beside the app, `.NAME.app.update`. Then the two folders change
places with one call of the system (`renamex_np` with `RENAME_SWAP`), so there is a whole app at its place at every moment.
The old version stays in the hidden folder until the new one calls `started`.

| After `restart` | What is there |
|---|---|
| The new version called `started` | The new version. End this program |
| It ended before that, or could not be started | The old version, put back in one step: `DidNotStart` |
| Neither, in the time given | Both: `NoAnswer`. It may be running, so only `undo` takes it away |

## What it does not do

- It works on macOS. The tests also run on Linux with glibc, but `opener` is for macOS alone. Elsewhere `install` is
  an error.
- A server that keeps showing an old manifest, or someone between it and the user, can hide that there is a newer
  version. It can't make the app older.
- If the user starts a new version that does not work, and not `restart`, nobody puts the old one back.
- The user has to be allowed to change the folder that the app is in. It asks for no password.
- An app that macOS runs from a hidden read-only place, because it was opened where it was downloaded, can't be replaced
  until the user moves it.
- The package is not compressed, and is the whole app each time. Links in an app, as some frameworks have, are refused.

```sh
stack/test.sh update
```
