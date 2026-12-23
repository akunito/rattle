// Start the islands of a page (ui_web::islands): each tag with data-ui-island
// becomes an app of its own, from the HTML that is already there. The rest of
// the page stays plain HTML, and no code for it is loaded.
//
//     import {startIslands} from "./islands.js";
//     startIslands(document);
//
// Islands with the same file share one download, and each gets its own
// instance. Call it again for HTML that came later: what already runs is
// left alone. An event that an island emits (`ui_web::emit::emit`) bubbles
// from its tag as a CustomEvent. When one cannot start, its HTML stays, the
// others go on, and `onError(host, error)` is told. The function it returns
// stops the islands that this call started and empties their tags, as the one
// from `mount` does.
import {mount} from "./ui.js";
import {hydrate} from "./hydrate.js";
import {chunk} from "./lazy.js";

const started = new WeakSet();

export function startIslands(root, {onReady, onError = (_, error) => console.error(error), report} = {}) {
    // Each host this call has taken, with what stops it once it runs.
    const mine = new Map();

    function leave(host) {
        mine.delete(host);
        started.delete(host);
    }

    async function start(host) {
        try {
            // Its handlers would answer to the app around it, and that app
            // would rewrite its HTML.
            if (host.parentElement?.closest("[data-ui-state]")) throw new Error("ui-web: an island inside another app");
            const url = new URL(host.getAttribute("data-ui-island"), host.ownerDocument.baseURI).href;
            const module = await chunk(url);
            if (!mine.has(host)) return; // Stopped while it loaded.
            if (!host.isConnected) return leave(host);
            mine.set(host, mount(host, new WebAssembly.Instance(module).exports, {
                hydrate, report,
                emit: (name, detail) => host.dispatchEvent(new CustomEvent(name, {detail, bubbles: true})),
            }));
        } catch (error) {
            if (!mine.has(host)) return;
            leave(host);
            return onError(host, error);
        }
        onReady?.(host);
    }

    for (const host of root.querySelectorAll("[data-ui-island]")) {
        if (started.has(host)) continue;
        started.add(host);
        mine.set(host, null);
        start(host);
    }
    return () => {
        for (const [host, stop] of mine) {
            leave(host);
            stop?.();
        }
    };
}
