// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0
//
// The reconnect timer of live.js, with no browser and no server: a fake
// WebSocket and fake timers, so that "a retry is waiting" is a fact the test
// can see and run, not a second of real waiting.
//
// Run: node stack/ui-live/test_live.mjs
import assert from "node:assert/strict";
import {copyFileSync, mkdtempSync, rmSync, writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import test, {after} from "node:test";
import {fileURLToPath, pathToFileURL} from "node:url";

// live.js imports ui.js beside it, as the page serves it. Here the two are
// copied into a scratch folder, with a ui.js whose functions do nothing: the
// tests below never send an event or apply a frame.
const folder = mkdtempSync(join(tmpdir(), "ui-live-client-"));
const here = fileURLToPath(new URL(".", import.meta.url));
copyFileSync(join(here, "src/live.js"), join(folder, "live.js"));
writeFileSync(join(folder, "ui.js"),
    "export const apply = () => {};\n" +
    "export const build = () => {};\n" +
    "export const childSpace = () => {};\n" +
    "export const inputValue = () => \"\";\n" +
    "export const syncField = () => {};\n");
const realTimers = {set: globalThis.setTimeout, clear: globalThis.clearTimeout};
after(() => {
    globalThis.setTimeout = realTimers.set;
    globalThis.clearTimeout = realTimers.clear;
    rmSync(folder, {recursive: true, force: true});
});

class FakeSocket {
    static instances = [];
    static OPEN = 1;
    constructor(url) {
        this.url = url;
        this.readyState = FakeSocket.OPEN;
        this.sent = [];
        FakeSocket.instances.push(this);
    }
    send(data) { this.sent.push(data); }
    close() {
        this.readyState = 3;
        this.onclose?.();
    }
}
globalThis.WebSocket = FakeSocket;

let timers;
function reset() {
    FakeSocket.instances = [];
    timers = new Map();
    let next = 1;
    globalThis.setTimeout = (fn, ms) => { const id = next++; timers.set(id, {fn, ms}); return id; };
    globalThis.clearTimeout = (id) => { timers.delete(id); };
}
function runTimers() {
    const pending = [...timers.values()];
    timers.clear();
    for (const {fn} of pending) fn();
}
// connect() only listens on the host: no event is sent in these tests.
const host = {addEventListener() {}, removeEventListener() {}};

const {connect} = await import(pathToFileURL(join(folder, "live.js")).href);
const url = "ws://example.org/live";

test("a dropped connection opens another one", () => {
    reset();
    connect(host, url, {retry: 250});
    assert.equal(FakeSocket.instances.length, 1);
    FakeSocket.instances[0].onclose();
    assert.equal(timers.size, 1, "the retry is waiting");
    assert.equal([...timers.values()][0].ms, 250, "the retry waits the delay that was asked for");
    runTimers();
    assert.equal(FakeSocket.instances.length, 2, "the retry opened a connection");
});

test("stop() before the retry runs cancels it", () => {
    reset();
    const stop = connect(host, url, {retry: 1000});
    FakeSocket.instances[0].onclose();
    stop();
    assert.equal(timers.size, 0, "stop() left a retry waiting");
    runTimers();
    assert.equal(FakeSocket.instances.length, 1, "a stopped connection opened another one");
});

test("a retry whose timer already fired opens nothing after stop()", () => {
    reset();
    const stop = connect(host, url, {retry: 1000});
    FakeSocket.instances[0].onclose();
    const queued = [...timers.values()][0].fn;
    stop();
    queued();  // the timer fired just before stop() ran, and clearTimeout cannot take it back
    assert.equal(FakeSocket.instances.length, 1, "a stopped connection opened another one");
});

test("stop() twice is fine, and the closed socket schedules nothing", () => {
    reset();
    const stop = connect(host, url, {retry: 1000});
    stop();
    stop();
    assert.equal(timers.size, 0);
});

test("a connection made after stop() reconnects on its own", () => {
    reset();
    connect(host, url, {retry: 1000})();
    connect(host, url, {retry: 1000});
    assert.equal(FakeSocket.instances.length, 2);
    FakeSocket.instances[1].onclose();
    runTimers();
    assert.equal(FakeSocket.instances.length, 3, "the second connection stopped reconnecting");
});
