# cloud-save

Saves of a game or an app on your own server, which follow a person from one device to the next. Two devices that saved without knowing of each other both keep their save, and the person chooses. Tracking: [#1434](https://github.com/openrattleorg/rattle/issues/1434).

| Module | What | Notes |
|---|---|---|
| (root) | `Saves`, `Save`, `Version`, `Slot`, `Id`, `Error` | The interface: `list`, `load`, `save`, `delete`. A service that keeps saves elsewhere can stand behind it too |
| `store` | `Store`, `Person`, `Limits` | The server's folder. `store.of(person, device)` is one person's `Saves`; `forget` deletes a closed account |
| `routes` | `routes`, `by_session` | The same over HTTP, for whoever is signed in |
| `remote` | `Remote` | The device's `Saves`, over the routes |

On the server, beside your own routes:

```rust
let store = Arc::new(Store::open(Path::new("/var/lib/game/saves"), Limits::default())?);
let who = by_session(keys, "__Host-session", Policy::new(MONTH), live_sessions, system_time);
let router = routes(router, "/saves", store, who, Arc::new(|error| eprintln!("saves: {error}")));
```

On the device:

```rust
let saves = Remote::new("https://game.example/saves", "Ann's laptop", options)?.header("Cookie", &cookie);
let found = saves.load("slot-1")?; // none: a new game; one: go on; more: ask the person
let now = saves.save("slot-1", &data, &seen)?; // seen: the IDs of what this device loaded or last saved
if now.len() > 1 { /* another device saved in the meantime: ask the person */ }
```

The cookie or token goes out with every request, so `Remote::new` takes an `https` address, or plain `http` to this machine only.

## Conflicts

A device may have been offline, and no clock can say which of two saves the person wants. So a slot holds versions, and each save and delete names the versions that the device has seen. Those are replaced. What it has not seen stays beside the new one, and every device then sees both, each with its time and the name of its device. Saving the choice, or a merge of both, with all the IDs from `load` settles it.

Keep the IDs of what a device last loaded or saved next to its local copy, and send them with the next save. A device that names none loses nothing: its save lands beside the others.

A version's ID is the SHA-256 of its data. So the same data saved on two devices is no conflict, a save whose answer was lost can be sent again, and a changed or shortened upload or download is noticed. The time of a version is the server's, when the data first arrived.

## Limits

A person has 16 slots of 8 versions of 1 MiB each, unless you say otherwise in `Limits`. A full slot or a full account refuses the next save with an error of its own (`TooManyVersions`, `TooManySlots`) and drops nothing. `server` takes no body over 1 MiB, so larger saves can only be made on the server itself. Nothing here limits how often somebody saves: put the rate limit of [`middleware`](../middleware/README.md) in front if that matters.

## Who sees what

No request names a person. `who` says whose session a request belongs to, and all paths start from there, so there is no address of somebody else's save: asking for its ID gives the same answer as asking for one that never was. `by_session` takes the signed cookie and the list of live sessions of [`session`](../session/README.md); for another way to sign in, pass your own function. Give it a name for the account that never goes to somebody else, so not an e-mail address.

A save is bytes that a client sent. It goes out as a download that a browser does not show and no cache keeps. A game must still read a save as carefully as any other input, since a person can send whatever they like into their own slots.

## On the disk

Each person has a folder and each slot a file: a line of JSON, then the data. The folder's name is a hash of the person's, and the file's name is the slot's in hexadecimal digits, so a slot `A` and a slot `a` stay apart on every system. A change writes a new file, flushes it and renames it over the old one. This is not a [`db`](../db/README.md) database, because that one holds all its data in memory and writes all of it at each commit.

A file that was damaged, in one byte or in its length, gives `Damaged` and is left as it is for you to restore; the client learns only that the server failed. Until then that person's `list` still gives their other slots, and this one by its name with `damaged` set and no versions, rather than leave it out as if it had never been; `load`, `save` and `delete` refuse it, and your log says each time which file it is. `list` reads the first line and the length of each file and not the data, so a slot whose data alone is damaged looks whole in it until it is loaded. The data is not encrypted, and whoever can read the folder can read the saves.

One process at a time has the folder open; the system's lock goes away with the process.

## What it does not do

- **The browser**: `Remote` uses the sockets of [`client`](../client/README.md), which Wasm does not have. A page can call the routes itself.
- **Saving while offline**: the app keeps its local copy and sends it when there is a connection.
- **Merging**: only the app knows what two saves mean together.
- **Several servers** on one folder.

## Tests

`stack/test.sh cloud-save`. One test of the whole interface, with two devices of one person in conflict, runs against the store and against a real server over HTTP. Others cut an upload (in the connection, in its length, in its content) and a download, ask for, change and delete another person's save, sign out, fill every limit, damage a file in each of its parts, leave a half-written one behind, and save from eight devices at once. Bugs are planted by `stack/controls.py cloud-save`.
