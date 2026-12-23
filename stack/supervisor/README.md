# supervisor

Keeps a server's port open while its process dies, and starts the next one. For a server built with Rattle, where a panic ends the process ([#1162](https://github.com/openrattleorg/rattle/issues/1162)).

```sh
STACK_OUT=/tmp/stack stack/test.sh supervisor     # builds /tmp/stack/supervisor
/tmp/stack/supervisor 127.0.0.1:8080 ./my-server
```

The supervisor listens on the address and gives the program that socket as its standard input. The program takes it from there:

```rust
server::serve(server::inherited()?, router)?;
```

## What can contain a panic that does not unwind

Under Rattle [a panic aborts](../../rattle/docs/REFERENCE.md#a-panic-aborts): no destructor runs, no lock is released, and `catch_unwind` catches nothing.

| Boundary | Contains it | Why |
|---|---|---|
| `catch_unwind` | No | It returns only when the closure does |
| A thread for each request | No | The abort ends the process with all its threads |
| A panic hook | No | It runs before the abort and cannot call it off. One that never returned would keep the process, but also every lock the handler held and whatever it had half changed. An abort for another reason does not promise to run it |
| Another process | Yes | The system closes what the dead one held, and nothing of its memory is used again |

So this crate uses a process. It holds the socket and nothing else of the server's: it reads no request.

## What it does

- While a worker is replaced, a new connection waits in the system's queue, and the next worker answers it. That holds until the queue is full (its length is the standard library's).
- With `--workers N` (1 to 64, default 1), N copies share the socket. The death of one costs the others nothing. Use it only for a program that keeps nothing of its own: they share no memory, so sessions, rate limits and jobs in memory are per worker, and `notes` keeps its data in a file for one process.
- A worker that ends with status 0 was meant to end, and is not replaced.
- A worker that was killed (as an abort does) is replaced, always: a request may be doing it, and must not be able to stop the server for good. The first time at once, then after 50 ms, 100 ms and so on up to 1 s, until a worker has lived for 5 s.
- A worker that ends by itself with another status within its first second, 5 times in a row, does not start: the supervisor ends with an error. So it does when the program is missing.

## What stays open

- **The request that panics gets no 500.** Its connection ends with no answer.
- **The other requests of that worker are lost too**, and their connections end. More workers make that fewer, not none.
- **Bad requests in a row are still an outage.** Whoever can send them again and again keeps each worker dead for up to 1 s at a time. So a handler must still return an error, not panic; `server::fallible` and [`no-panic`](../no-panic/README.md) help.
- **A program built with Rattle that panics at its start** is killed by a signal like any other, so it is tried again every second, for ever. End with a status instead (`std::process::exit(1)`).
- **Stop the supervisor together with its workers.** The standard library has no signal handling, so a supervisor that is killed alone leaves its workers running, with the port. Ctrl-C in a terminal, a systemd unit and a container's end reach all of them. In a container, do not run it as process 1: that one ignores a SIGTERM it has no handler for (`docker run --init`).
- **No clean stop or restart.** Workers are killed with what they have in hand. `Stopper::stop` in a worker that shares its socket may last until its deadline.
- **The supervisor itself is built with rustc**, on Unix. Rattle's `std` cannot start a program yet; a build with Rattle compiles, and its `main` says so.

```sh
stack/test.sh supervisor
```

The tests run real workers that call `std::process::abort()` in a handler. No test in CI runs a worker built with Rattle.
