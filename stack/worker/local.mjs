// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0
//
// Runs a built Worker on this machine with a D1 database and Durable Objects, for `test.py`:
//
//   node local.mjs MINIFLARE_DIRECTORY WORKER_DIRECTORY STATE_DIRECTORY
//
// Miniflare is the local simulator that Cloudflare publishes: it starts `workerd` and keeps D1 in SQLite files. Prints
// the port, and ends when its input does. No account; the Worker can reach no other server.
import { createRequire } from "node:module";
import path from "node:path";

const [miniflare, worker, state] = process.argv.slice(2).map((directory) => path.resolve(directory));
const { Miniflare, Response, convertV4MiniflareOptions } = createRequire(import.meta.url)(miniflare);
const file = (type, name) => ({ type, path: path.join(worker, name) });

const options = convertV4MiniflareOptions({
  host: "127.0.0.1",
  port: 0,
  cf: false, // it would ask a server for example data
  compatibilityDate: "2026-12-01",
  modulesRoot: worker,
  modules: [file("ESModule", "index.js"), file("ESModule", "worker.js"), file("CompiledWasm", "app.wasm")],
  outboundService: () => new Response("no way out", { status: 502 }),
  d1Databases: { DB: "notes" },
  durableObjects: { COUNTERS: { className: "Counter", useSQLite: true } },
  resourcePersistencePath: state,
  logRequests: false,
});
// The registry is a folder of the user's that other projects share.
const local = new Miniflare({ ...options, enableDevRegistry: false });
console.log((await local.ready).port);
process.stdin.on("end", () => local.dispose()).resume();
