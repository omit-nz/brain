// session.js under Node's own test runner, with fetch, the page and sessionStorage replaced.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const SOURCE = readFileSync(new URL("../crates/brain/web/session.js", import.meta.url), "utf8");
const CODE = "a".repeat(64);

// A tab at `hash`, whose fetch answers with `answers(path, options)`; every request is kept.
function tab(hash, answers) {
  const stored = new Map();
  const asked = [];
  const fields = [{ value: "typed" }];
  const page = {
    asked,
    fields,
    stored,
    said: null,
    sessionStorage: {
      getItem: (k) => (stored.has(k) ? stored.get(k) : null),
      setItem: (k, v) => stored.set(k, String(v)),
      removeItem: (k) => stored.delete(k),
    },
    location: { hash, pathname: "/status", search: "" },
    history: { replaceState: (_, __, to) => { page.location.hash = ""; page.replaced = to; } },
    document: {
      querySelectorAll: () => fields,
      getElementById: () => null,
      createElement: () => ({}),
      body: { prepend: (el) => { page.said = el; } },
    },
    fetch: async (path, options = {}) => {
      asked.push({ path, options });
      return answers(path, options);
    },
  };
  vm.createContext(page);
  vm.runInContext(SOURCE + "\nthis.brainSession = brainSession;", page);
  return page;
}

const json = (status, body) => ({ ok: status === 200, status, json: async () => body });

function daemon(proof) {
  return (path) => {
    if (path === "/session") return json(200, { token: "t".repeat(64), proof: "p".repeat(64) });
    if (path === "/alive") return json(200, proof === undefined ? {} : { proof });
    return json(200, {});
  };
}

const bearer = (r) => r.options.headers && r.options.headers.Authorization;

test("session_js_drops_its_token_on_a_failed_request", async () => {
  let down = false;
  const page = tab("#c=" + CODE, (path, options) => {
    if (down) throw new TypeError("failed to fetch");
    return daemon("p".repeat(64))(path, options);
  });
  assert.equal(await page.brainSession.start(), true);
  assert.equal(page.location.hash, "");
  assert.ok(page.stored.has("brain-session"));
  down = true;
  assert.equal(await page.brainSession.request("/api/status"), null);
  assert.equal(page.stored.size, 0);
  assert.equal(page.fields[0].value, "");
  assert.match(page.said.textContent, /brain stopped or restarted/);
  down = false;
  const before = page.asked.length;
  assert.equal(await page.brainSession.request("/api/status"), null);
  assert.equal(page.asked.length, before, "a request after the failure");
});

test("a 401 ends the session as a failed request does", async () => {
  const page = tab("#c=" + CODE, (path) =>
    path === "/session" ? daemon("p".repeat(64))(path) : json(401, null));
  await page.brainSession.start();
  assert.equal(await page.brainSession.request("/api/status"), null);
  assert.equal(page.stored.size, 0);
});

test("session_js_sends_no_secret_without_a_fresh_answer", async () => {
  let alive = true;
  const page = tab("#c=" + CODE, (path, options) => {
    if (path === "/alive" && !alive) throw new TypeError("failed to fetch");
    return daemon("p".repeat(64))(path, options);
  });
  await page.brainSession.start();
  const sent = await page.brainSession.send("/api/key", { method: "POST", body: "secret" });
  assert.notEqual(sent, null);
  assert.deepEqual(page.asked.slice(-2).map((r) => r.path), ["/alive", "/api/key"]);
  alive = false;
  const before = page.asked.length;
  assert.equal(await page.brainSession.send("/api/key", { method: "POST", body: "secret" }), null);
  assert.deepEqual(page.asked.slice(before).map((r) => r.path), ["/alive"]);
  assert.equal(page.stored.size, 0);
});

test("session_js_sends_no_secret_when_the_answer_lacks_the_proof", async () => {
  for (const proof of [undefined, "q".repeat(64), ""]) {
    const page = tab("#c=" + CODE, daemon(proof));
    await page.brainSession.start();
    assert.equal(await page.brainSession.send("/api/key", { method: "POST", body: "secret" }), null);
    assert.ok(!page.asked.some((r) => r.path === "/api/key"), String(proof));
    assert.equal(page.stored.size, 0);
  }
});

test("the code goes to /session alone, and every other request carries the token", async () => {
  const page = tab("#c=" + CODE, daemon("p".repeat(64)));
  await page.brainSession.start();
  await page.brainSession.request("/api/status");
  const [session, status] = page.asked;
  assert.equal(session.path, "/session");
  assert.equal(session.options.body, CODE);
  assert.equal(session.options.mode, undefined, "fetch in its default mode sends the true Origin");
  assert.equal(bearer(status), "Bearer " + "t".repeat(64));
  assert.ok(!JSON.stringify(status).includes(CODE));
});

test("session_js_keeps_nothing_that_outlives_the_tab", () => {
  for (const kept of ["localStorage", "indexedDB", "document.cookie", "caches"]) {
    assert.ok(!SOURCE.includes(kept), kept);
  }
});
