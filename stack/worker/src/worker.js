// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0
//
// The JavaScript side of `worker`: gives each request to the app in the Wasm
// module, and its answer to the client. An app's own entry is three lines:
//
//   import app from "./app.wasm";
//   import { host } from "./worker.js";
//   export default host(app);

const encoder = new TextEncoder();
const decoder = new TextDecoder();

export function host(module) {
  // One instance answers every request until it traps (a panic). Its memory
  // can't be trusted after that, so the next request gets a new one.
  let live = null;

  function start() {
    if (live === null) {
      const { exports } = new WebAssembly.Instance(module, {});
      live = { exports, trapped: false };
      run(live, () => exports.worker_start());
    }
    return live;
  }

  function run(app, call) {
    if (app.trapped) throw new Error("the app has ended");
    try {
      return call();
    } catch (error) {
      app.trapped = true;
      if (live === app) live = null;
      throw error;
    }
  }

  function put(app, head, body) {
    const at = run(app, () => app.exports.worker_bytes(head.length + body.length)) >>> 0;
    const memory = new Uint8Array(app.exports.memory.buffer);
    memory.set(head, at);
    memory.set(body, at + head.length);
  }

  // A copy: the memory changes with the next call.
  function output(app) {
    const at = app.exports.worker_output() >>> 0;
    return new Uint8Array(app.exports.memory.buffer).slice(at, at + app.exports.worker_length());
  }

  // The next piece of a body, or null at its end.
  function next(app, number) {
    const kind = run(app, () => app.exports.worker_next(number));
    if (kind === 2) throw new Error("the app cut the body");
    return kind === 1 ? output(app) : null;
  }

  function body(app, number, length) {
    const pieces = new ReadableStream({
      pull(controller) {
        const piece = next(app, number);
        if (piece === null) controller.close();
        else controller.enqueue(piece);
      },
      cancel() {
        if (!app.trapped) run(app, () => app.exports.worker_cancel(number));
      },
    }, { highWaterMark: 0 });
    // Only this stream tells the runtime the length of a body beforehand.
    return length === null || typeof FixedLengthStream === "undefined" ? pieces : pieces.pipeThrough(new FixedLengthStream(length));
  }

  async function answer(request) {
    const url = new URL(request.url);
    const head = encoder.encode(JSON.stringify({ method: request.method, target: url.pathname + url.search, headers: [...request.headers] }));
    const first = start();
    put(first, head, new Uint8Array(0));
    if (run(first, () => first.exports.worker_passes()) === 1) return fetch(request);

    let sent;
    try {
      sent = await read(request.body, first.exports.worker_body_limit());
    } catch {
      return new Response("the body ended early", { status: 400, headers: { "Content-Type": "text/plain; charset=utf-8" } });
    }
    // Another request may have ended the first instance in the meantime.
    const app = start();
    put(app, head, sent);
    const number = run(app, () => app.exports.worker_fetch(head.length));
    const said = JSON.parse(decoder.decode(output(app)));
    if (said.pass) {
      run(app, () => app.exports.worker_cancel(number));
      return pass(request, sent, said.headers);
    }
    const headers = new Headers();
    for (const [name, value] of said.headers) headers.append(name, value);
    if (!said.body) {
      run(app, () => app.exports.worker_cancel(number));
      if (said.length !== null) headers.set("Content-Length", String(said.length));
      return new Response(null, { status: said.status, statusText: said.reason, headers });
    }
    return new Response(body(app, number, said.length), { status: said.status, statusText: said.reason, headers });
  }

  return {
    async fetch(request) {
      try {
        return await answer(request);
      } catch (error) {
        console.error(error);
        return new Response("internal server error", { status: 500, headers: { "Content-Type": "text/plain; charset=utf-8" } });
      }
    },
  };
}

// The body, or one byte more than `limit` of it: the app refuses that with a 413.
async function read(stream, limit) {
  const pieces = [];
  let length = 0;
  if (stream !== null) {
    const reader = stream.getReader();
    while (length <= limit) {
      const { done, value } = await reader.read();
      if (done) break;
      pieces.push(value);
      length += value.length;
    }
    if (length > limit) await reader.cancel();
  }
  const whole = new Uint8Array(Math.min(length, limit + 1));
  let at = 0;
  for (const piece of pieces) {
    const part = piece.subarray(0, whole.length - at);
    whole.set(part, at);
    at += part.length;
  }
  return whole;
}

// Sends the request on to what is behind the Worker, and sets `headers` on the answer. A cookie is added, never put
// in the place of another.
async function pass(request, sent, headers) {
  // The body was read, so it goes on from the copy.
  const behind = await fetch(request.body === null ? request : new Request(request.url, { method: request.method, headers: request.headers, redirect: "manual", body: sent }));
  if (headers.length === 0) return behind;
  const answer = new Response(behind.body, behind);
  for (const [name, value] of headers) {
    if (name.toLowerCase() === "set-cookie") answer.headers.append(name, value);
    else answer.headers.set(name, value);
  }
  return answer;
}
