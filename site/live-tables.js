// Copyright 2026 Open Rattle contributors. Apache-2.0.
// Keeps the page's support tables the same as the README's. The stats job
// (tools/site-stats) makes both from our main branch every few minutes and
// puts them in the public repo openrattleorg/stats: the README shows its
// drawings, and this script shows its tables as text. The page as built holds
// every table already, so a visitor without this script, or whose request
// fails, still reads them as they were at the last deploy.
(() => {
  const FILE = "https://raw.githubusercontent.com/openrattleorg/stats/main/tables/tables.json";
  const PLAIN = { credentials: "omit", referrerPolicy: "no-referrer" }; // nothing of the visitor's is sent
  const EVERY = 10 * 60 * 1000; // how often an open tab looks again
  const STAMP = /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/;
  const HASH = /^[0-9a-f]{16}$/;
  const MOST = 100000; // nodes: the tables have about 20000
  // The only tags and attributes a table is made of. Anything else in the
  // file, and none of it is shown.
  const TAGS = new Set(["p", "h3", "h4", "div", "table", "thead", "tbody", "tr", "th", "td", "a"]);
  const ATTRS = {
    class: /^[a-z0-9 -]{1,60}$/, id: /^[a-z0-9-]{1,60}$/, scope: /^(col|row)$/, "data-label": /^[^<>]{1,80}$/,
    href: /^(#[a-z0-9-]{1,60}|https:\/\/[a-z0-9.-]+\/[^\s"'<>\\]*)$/,
  };

  // True when every node is text, or [tag, {attribute: value}, [children]] of the kinds above.
  const sound = (nodes, depth = 0, count = { n: 0 }) => Array.isArray(nodes) && depth < 10 && nodes.every((node) => {
    count.n += 1;
    if (count.n > MOST) return false;
    if (typeof node === "string") return true;
    if (!Array.isArray(node) || node.length !== 3) return false;
    const [tag, attrs, children] = node;
    return typeof tag === "string" && TAGS.has(tag) && typeof attrs === "object" && attrs !== null && !Array.isArray(attrs) &&
      Object.entries(attrs).every(([k, v]) => Object.hasOwn(ATTRS, k) && typeof v === "string" && ATTRS[k].test(v) && (k !== "href" || tag === "a")) &&
      sound(children, depth + 1, count);
  });

  // The file's tables if the page may show them: whole, not the ones it has, and newer than its own.
  const read = (file, box) => {
    if (typeof file !== "object" || file === null || file.version !== 1) return null;
    if (!HASH.test(file.tables) || !STAMP.test(file.as_of)) return null;
    if (file.tables === box.getAttribute("data-tables") || !(file.as_of > box.getAttribute("data-as-of"))) return null;
    return Array.isArray(file.nodes) && file.nodes.length > 0 && sound(file.nodes) ? file : null;
  };

  // Text is only ever set as text and never read as HTML.
  const make = (doc, node) => {
    if (typeof node === "string") return doc.createTextNode(node);
    const [tag, attrs, children] = node;
    const made = doc.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) made.setAttribute(k, v);
    made.append(...children.map((child) => make(doc, child)));
    return made;
  };

  // What the visitor is reading stays where it is: the last heading above the
  // window's top, or whatever follows the tables if they are all above it.
  const place = (box) => {
    const top = (n) => n.getBoundingClientRect().top;
    const next = box.nextElementSibling;
    if (next && top(next) <= 0) return () => [top(next), next];
    const above = [...box.querySelectorAll("h3, h4")].filter((h) => top(h) <= 0).pop();
    if (!above) return () => null;
    const [tag, words] = [above.tagName, above.textContent];
    return () => {
      const same = [...box.querySelectorAll("h3, h4")].find((h) => h.tagName === tag && h.textContent === words);
      return same ? [top(same), same] : null;
    };
  };

  const show = (doc, file, win) => {
    const box = doc.querySelector("#tables");
    const got = box && read(file, box);
    if (!got) return false;
    const where = place(box);
    const was = where();
    box.replaceChildren(...got.nodes.map((node) => make(doc, node)));
    box.setAttribute("data-tables", got.tables);
    box.setAttribute("data-as-of", got.as_of);
    win.dispatchEvent(new win.Event("resize")); // fit.js fits the new tables to the window
    const now = where();
    if (was && now) win.scrollBy({ top: now[0] - was[0], behavior: "instant" });
    return true;
  };

  const load = async (doc, get, win) => {
    try {
      const answer = await get(FILE, PLAIN);
      return answer.ok ? show(doc, await answer.json(), win) : false;
    } catch {
      return false; // the page keeps the tables it has
    }
  };

  if (typeof module === "object" && module.exports) {
    module.exports = { FILE, PLAIN, sound, read, show, load }; // for the tests
  } else if (typeof fetch === "function" && document.querySelector("#tables")) {
    const go = () => load(document, (url, init) => fetch(url, init), window);
    go();
    setInterval(() => { if (document.visibilityState !== "hidden") go(); }, EVERY);
  }
})();
