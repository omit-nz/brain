// session.js under Node's own test runner, with fetch, the page and sessionStorage replaced.
import { test as nodeTest } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

// Every test has a deadline: one waiting on an answer that is not coming fails, never hangs.
const test = (name, fn) => nodeTest(name, { timeout: 5000 }, fn);

const SOURCE = readFileSync(new URL("../crates/brain/web/session.js", import.meta.url), "utf8");
const CODE = "a".repeat(64);
const TOKEN = "t".repeat(64);
const PROOF = "p".repeat(64);
const OPEN = "Open this page from brain.";
const STOPPED = "brain stopped or restarted. Open it again from brain.";

// A tab at `hash`, whose fetch answers with `answers(path, options)`, loaded with `kept` already in
// its sessionStorage. Every request is kept, and every line the page says.
function tab(hash, answers, kept = null, throws = []) {
  const stored = new Map();
  if (kept) stored.set("brain-session", JSON.stringify(kept));
  const asked = [];
  const fields = [{ value: "typed" }, { value: "typed" }];
  const page = {
    asked,
    fields,
    stored,
    lines: [],
    heard: {},
    addEventListener: (type, then) => { page.heard[type] = then; },
    sessionStorage: {
      getItem: (k) => (stored.has(k) ? stored.get(k) : null),
      setItem: (k, v) => {
        if (throws.includes("setItem")) throw new Error("storage is off");
        stored.set(k, String(v));
      },
      removeItem: (k) => {
        if (throws.includes("removeItem")) throw new Error("storage is off");
        stored.delete(k);
      },
    },
    location: { hash, pathname: "/status", search: "" },
    history: { replaceState: (_, __, to) => { page.location.hash = ""; page.replaced = to; } },
    document: {
      querySelectorAll: (selector) => (selector === "input, textarea" ? fields : []),
      getElementById: (id) => page.lines.find((el) => el.id === id) || null,
      createElement: () => {
        const el = { remove: () => { page.lines = page.lines.filter((e) => e !== el); } };
        return el;
      },
      body: { prepend: (el) => { page.lines.unshift(el); } },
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

const said = (page) => page.lines.map((el) => el.textContent);
const json = (status, body) => ({ ok: status === 200, status, json: async () => body });

function daemon(proof) {
  return (path) => {
    if (path === "/session") return json(200, { token: TOKEN, proof: PROOF });
    if (path === "/alive") return json(200, proof === undefined ? {} : { proof });
    return json(200, {});
  };
}

const bearer = (r) => r.options.headers && r.options.headers.Authorization;

test("session_js_spends_the_code_when_the_page_loads", async () => {
  const page = tab("#c=" + CODE, daemon(PROOF));
  await new Promise((done) => setImmediate(done));
  assert.deepEqual(page.asked.map((r) => r.path), ["/session"]);
  assert.equal(page.location.hash, "");
  assert.ok(page.stored.has("brain-session"));
  assert.equal(await page.brainSession.ready, true);
  assert.deepEqual(said(page), []);
});

test("session_js_a_request_made_while_the_code_is_spent_waits", async () => {
  let answer;
  const spent = new Promise((done) => { answer = done; });
  const page = tab("#c=" + CODE, async (path) => {
    if (path === "/session") {
      await spent;
    }
    return daemon(PROOF)(path);
  });
  const asked = page.brainSession.request("/api/status");
  answer();
  const got = await asked;
  assert.notEqual(got, null);
  assert.equal(bearer(page.asked[1]), "Bearer " + TOKEN);
  assert.deepEqual(said(page), []);
  assert.ok(page.stored.has("brain-session"));
});

test("session_js_drops_its_token_on_a_failed_request", async () => {
  let down = false;
  const page = tab("#c=" + CODE, (path, options) => {
    if (down) throw new TypeError("failed to fetch");
    return daemon(PROOF)(path, options);
  });
  assert.equal(await page.brainSession.ready, true);
  down = true;
  assert.equal(await page.brainSession.request("/api/status"), null);
  assert.equal(page.stored.size, 0);
  assert.deepEqual(page.fields.map((f) => f.value), ["", ""]);
  assert.deepEqual(said(page), [STOPPED]);
  down = false;
  const before = page.asked.length;
  assert.equal(await page.brainSession.request("/api/status"), null);
  assert.equal(page.asked.length, before, "a request after the failure");
  assert.deepEqual(said(page), [STOPPED], "a second stop said a second line");
});

test("a 401 to a token ends the session as a failed request does", async () => {
  const page = tab("#c=" + CODE, (path) => (path === "/session" ? daemon(PROOF)(path) : json(401, null)));
  await page.brainSession.ready;
  assert.equal(await page.brainSession.request("/api/status"), null);
  assert.equal(page.stored.size, 0);
  assert.deepEqual(said(page), [STOPPED]);
});

test("session_js_drops_an_old_session_when_the_code_is_refused", async () => {
  const old = { token: "o".repeat(64), proof: "q".repeat(64) };
  const cases = [
    [() => json(401, null), OPEN],
    [() => { throw new TypeError("failed to fetch"); }, STOPPED],
  ];
  for (const [answer, line] of cases) {
    const page = tab("#c=" + CODE, answer, old);
    assert.equal(await page.brainSession.ready, false);
    assert.equal(page.stored.size, 0);
    assert.deepEqual(page.fields.map((f) => f.value), ["", ""]);
    assert.deepEqual(said(page), [line]);
  }
});

test("session_js_keeps_the_session_across_a_reload", async () => {
  const kept = tab("", daemon(PROOF), { token: TOKEN, proof: PROOF });
  assert.equal(await kept.brainSession.ready, true);
  assert.deepEqual(kept.asked, []);
  assert.deepEqual(said(kept), []);
  assert.ok(kept.stored.has("brain-session"));
  const none = tab("", daemon(PROOF));
  assert.equal(await none.brainSession.ready, false);
  assert.deepEqual(none.asked, []);
  assert.deepEqual(said(none), [OPEN]);
  assert.equal(await none.brainSession.request("/api/status"), null);
  assert.deepEqual(none.asked, []);
  assert.deepEqual(said(none), [OPEN]);
});

test("session_js_sends_no_secret_without_a_fresh_answer", async () => {
  let alive = true;
  const page = tab("#c=" + CODE, (path, options) => {
    if (path === "/alive" && !alive) throw new TypeError("failed to fetch");
    return daemon(PROOF)(path, options);
  });
  await page.brainSession.ready;
  const options = { method: "POST", body: "secret", headers: { "Content-Type": "text/plain" } };
  const sent = await page.brainSession.send("/api/key", options);
  assert.notEqual(sent, null);
  assert.deepEqual(page.asked.slice(-2).map((r) => r.path), ["/alive", "/api/key"]);
  const key = page.asked.at(-1);
  assert.equal(key.options.headers["Content-Type"], "text/plain");
  assert.equal(bearer(key), "Bearer " + TOKEN);
  alive = false;
  const before = page.asked.length;
  assert.equal(await page.brainSession.send("/api/key", options), null);
  assert.deepEqual(page.asked.slice(before).map((r) => r.path), ["/alive"]);
  assert.equal(page.stored.size, 0);
});

test("session_js_sends_no_secret_when_the_answer_lacks_the_proof", async () => {
  for (const proof of [undefined, "q".repeat(64), ""]) {
    const page = tab("#c=" + CODE, daemon(proof));
    await page.brainSession.ready;
    assert.equal(await page.brainSession.send("/api/key", { method: "POST", body: "secret" }), null);
    assert.ok(!page.asked.some((r) => r.path === "/api/key"), String(proof));
    assert.equal(page.stored.size, 0);
  }
});

test("the code goes to /session alone, and every other request carries the token", async () => {
  const page = tab("#c=" + CODE, daemon(PROOF));
  await page.brainSession.request("/api/status");
  const [session, status] = page.asked;
  assert.equal(session.path, "/session");
  assert.equal(session.options.body, CODE);
  assert.equal(session.options.mode, undefined, "fetch in its default mode sends the true Origin");
  assert.equal(bearer(status), "Bearer " + TOKEN);
  assert.ok(!JSON.stringify(status).includes(CODE));
});

test("session_js_keeps_nothing_that_outlives_the_tab", () => {
  for (const kept of ["localStorage", "indexedDB", "document.cookie", "caches"]) {
    assert.ok(!SOURCE.includes(kept), kept);
  }
});

test("session_js_clears_the_fields_and_says_why_when_storage_throws", async () => {
  // A token that cannot be removed: the fields are cleared, the line said, and it is not used again.
  let down = false;
  const page = tab("#c=" + CODE, (path, options) => {
    if (down) throw new TypeError("failed to fetch");
    return daemon(PROOF)(path, options);
  }, null, ["removeItem"]);
  assert.equal(await page.brainSession.ready, true);
  down = true;
  assert.equal(await page.brainSession.request("/api/status"), null);
  assert.deepEqual(page.fields.map((f) => f.value), ["", ""]);
  assert.deepEqual(said(page), [STOPPED]);
  down = false;
  const before = page.asked.length;
  assert.equal(await page.brainSession.request("/api/status"), null);
  assert.equal(page.asked.length, before, "the kept token was used after the stop");

  // A session that cannot be kept is no session.
  const unkept = tab("#c=" + CODE, daemon(PROOF), null, ["setItem"]);
  assert.equal(await unkept.brainSession.ready, false);
  assert.deepEqual(unkept.fields.map((f) => f.value), ["", ""]);
  assert.deepEqual(said(unkept), [STOPPED]);
});

test("session_js_sends_no_cookie", async () => {
  const page = tab("#c=" + CODE, daemon(PROOF));
  await page.brainSession.ready;
  await page.brainSession.send("/api/x", { method: "POST", body: "k" });
  assert.deepEqual(page.asked.map((r) => r.path), ["/session", "/alive", "/api/x"]);
  for (const r of page.asked) {
    assert.equal(r.options.credentials, "omit", r.path);
  }
});

test("session_js_takes_a_code_pasted_into_a_stopped_page", async () => {
  // A page whose code was never spent, given the fallback address: only the fragment changes.
  const page = tab("", daemon(PROOF));
  assert.equal(await page.brainSession.ready, false);
  assert.deepEqual(said(page), [OPEN]);
  page.location.hash = "#c=" + CODE;
  page.heard.hashchange();
  assert.equal(await page.brainSession.ready, true);
  assert.equal(page.location.hash, "", "the code stayed in the address bar");
  assert.deepEqual(said(page), []);
  const answer = await page.brainSession.request("/api/status");
  assert.ok(answer && answer.ok);
  assert.equal(bearer(page.asked.at(-1)), "Bearer " + TOKEN);
  // A fragment with no code in it changes nothing.
  page.location.hash = "#other";
  page.heard.hashchange();
  assert.equal(await page.brainSession.ready, true);
});

test("session_js_an_older_code_answering_last_does_not_end_the_newer_session", async () => {
  // Code A is out when code B is pasted; B is answered, then A with a 401.
  const A = "a".repeat(64);
  const B = "b".repeat(64);
  const NEWER = "n".repeat(64);
  let answerA;
  const page = tab("#c=" + A, (path, options) => {
    if (path === "/session" && options.body === A) {
      return new Promise((done) => { answerA = () => done(json(401, {})); });
    }
    if (path === "/session") return json(200, { token: NEWER, proof: PROOF });
    return json(200, {});
  });
  const first = page.brainSession.ready;
  page.location.hash = "#c=" + B;
  page.heard.hashchange();
  assert.equal(page.location.hash, "", "the code stayed in the address bar");
  assert.equal(await page.brainSession.ready, true);
  answerA();
  // The older start gives the newer one's outcome.
  assert.equal(await first, true);
  assert.deepEqual(said(page), []);
  assert.equal(JSON.parse(page.stored.get("brain-session")).token, NEWER);
  const answer = await page.brainSession.request("/api/status");
  assert.ok(answer && answer.ok);
  assert.equal(bearer(page.asked.at(-1)), "Bearer " + NEWER);
});

// A tab live on TOKEN whose requests with TOKEN are held until `answer(status, body)`, and with
// a code pasted that the daemon answers at once with NEWER.
const NEWER = "n".repeat(64);
const NEWER_PROOF = "q".repeat(64);
// With `holdSpend`, the pasted code's /session is held too, until `out.spend()`.
function heldOld({ holdSpend = false } = {}) {
  const out = {};
  out.page = tab("#c=" + CODE, (path, options) => {
    if (path === "/session") {
      if (options.body === CODE) return json(200, { token: TOKEN, proof: PROOF });
      const newer = json(200, { token: NEWER, proof: NEWER_PROOF });
      if (!holdSpend) return newer;
      return new Promise((done) => { out.spend = () => done(newer); });
    }
    // Only the first request on the old token is held; any later one is answered at once, so a
    // secret sent on it is seen rather than waited for.
    if (bearer({ options }) === "Bearer " + TOKEN && !out.answer) {
      return new Promise((done, failed) => {
        out.answer = (status, body) => done(json(status, body));
        out.respond = (response) => done(response);
        out.fail = () => failed(new TypeError("failed to fetch"));
      });
    }
    if (path === "/alive") return json(200, { proof: NEWER_PROOF });
    return json(200, {});
  });
  // Pastes a code; `paste` also waits for it to be spent.
  out.pasteNow = () => {
    out.page.location.hash = "#c=" + "b".repeat(64);
    out.page.heard.hashchange();
  };
  out.paste = async () => {
    out.pasteNow();
    assert.equal(await out.page.brainSession.ready, true);
  };
  out.liveOnNewer = async () => {
    assert.deepEqual(said(out.page), []);
    assert.equal(JSON.parse(out.page.stored.get("brain-session")).token, NEWER);
    const answer = await out.page.brainSession.request("/api/status");
    assert.ok(answer && answer.ok);
    assert.equal(bearer(out.page.asked.at(-1)), "Bearer " + NEWER);
  };
  return out;
}
const settle = () => new Promise((done) => setImmediate(done));

test("session_js_an_old_requests_401_does_not_end_the_newer_session", async () => {
  const t = heldOld();
  assert.equal(await t.page.brainSession.ready, true);
  const old = t.page.brainSession.request("/api/status");
  await settle();
  await t.paste();
  t.answer(401, {});
  assert.equal(await old, null, "the old request's caller gets null");
  await t.liveOnNewer();
});

test("session_js_an_old_proof_does_not_end_the_newer_session_or_send", async () => {
  for (const [status, body] of [[401, {}], [200, { proof: PROOF }]]) {
    const t = heldOld();
    assert.equal(await t.page.brainSession.ready, true);
    const sent = t.page.brainSession.send("/api/secret", { method: "POST", body: "key" });
    await settle();
    assert.equal(t.page.asked.at(-1).path, "/alive");
    await t.paste();
    t.answer(status, body);
    assert.equal(await sent, null, `${status}`);
    assert.ok(!t.page.asked.some((r) => r.path === "/api/secret"), `a secret went at ${status}`);
    await t.liveOnNewer();
  }
});

test("session_js_a_page_stopped_while_a_send_proves_itself_sends_nothing", async () => {
  // The send's /alive is held; a second request on the same session answers 401, or cannot
  // connect, and stops the page; then /alive answers with the right proof.
  for (const second of ["401", "no connection"]) {
    let answerAlive;
    const page = tab("#c=" + CODE, (path) => {
      if (path === "/session") return json(200, { token: TOKEN, proof: PROOF });
      if (path === "/alive") {
        return new Promise((done) => { answerAlive = () => done(json(200, { proof: PROOF })); });
      }
      if (path === "/api/other") {
        if (second === "401") return json(401, {});
        throw new TypeError("failed to fetch");
      }
      return json(200, {});
    });
    assert.equal(await page.brainSession.ready, true);
    const sent = page.brainSession.send("/api/secret", { method: "POST", body: "key" });
    await settle();
    assert.equal(await page.brainSession.request("/api/other"), null);
    assert.deepEqual(said(page), [STOPPED], second);
    answerAlive();
    assert.equal(await sent, null, second);
    assert.ok(!page.asked.some((r) => r.path === "/api/secret"), `a secret went after ${second}`);
  }
});

test("session_js_a_code_pasted_into_a_page_that_stopped_brings_it_to_life", async () => {
  const page = tab("#c=" + CODE, (path) => {
    if (path === "/session") return json(200, { token: TOKEN, proof: PROOF });
    if (path === "/api/other") return json(401, {});
    return json(200, {});
  });
  assert.equal(await page.brainSession.ready, true);
  assert.equal(await page.brainSession.request("/api/other"), null);
  assert.deepEqual(said(page), [STOPPED]);
  page.location.hash = "#c=" + "b".repeat(64);
  page.heard.hashchange();
  assert.equal(await page.brainSession.ready, true);
  assert.deepEqual(said(page), []);
  const answer = await page.brainSession.request("/api/status");
  assert.ok(answer && answer.ok);
});

test("session_js_an_old_request_failing_while_a_pasted_code_is_spent_ends_nothing", async () => {
  // The old session's request and the pasted code's spend are both out; the request fails first.
  for (const failing of ["401", "no connection"]) {
    const t = heldOld({ holdSpend: true });
    assert.equal(await t.page.brainSession.ready, true);
    const old = t.page.brainSession.request("/api/status");
    await settle();
    t.pasteNow();
    await settle();
    if (failing === "401") t.answer(401, {});
    else t.fail();
    assert.equal(await old, null, `the old caller at ${failing}`);
    t.spend();
    assert.equal(await t.page.brainSession.ready, true, failing);
    assert.deepEqual(t.page.fields.map((f) => f.value), ["typed", "typed"], failing);
    await t.liveOnNewer();
  }
});

test("session_js_an_answer_for_an_ended_session_is_null_whatever_it_says", async () => {
  // A request is out; a second answers 401 and the page stops; the first then answers 200.
  let answerFirst;
  const page = tab("#c=" + CODE, (path) => {
    if (path === "/session") return json(200, { token: TOKEN, proof: PROOF });
    if (path === "/api/first") return new Promise((done) => { answerFirst = done; });
    if (path === "/api/second") return json(401, {});
    return json(200, {});
  });
  assert.equal(await page.brainSession.ready, true);
  const first = page.brainSession.request("/api/first");
  await settle();
  assert.equal(await page.brainSession.request("/api/second"), null);
  assert.deepEqual(said(page), [STOPPED]);
  const before = page.asked.length;
  answerFirst(json(200, { filled: "for a stopped page" }));
  assert.equal(await first, null, "the stopped page's caller got its answer");
  assert.deepEqual(said(page), [STOPPED]);
  assert.deepEqual(page.fields.map((f) => f.value), ["", ""]);
  assert.equal(page.asked.length, before);

  // An old request that answers 200 after a newer code is kept.
  const t = heldOld();
  assert.equal(await t.page.brainSession.ready, true);
  const old = t.page.brainSession.request("/api/status");
  await settle();
  await t.paste();
  t.answer(200, { filled: "for the old session" });
  assert.equal(await old, null, "the old session's caller got its answer");
  assert.deepEqual(t.page.fields.map((f) => f.value), ["typed", "typed"]);
  await t.liveOnNewer();
});

test("session_js_a_page_stopped_while_the_proof_is_read_sends_nothing", async () => {
  // /alive answers, but its body is held; a second request answers 401 and stops the page; then
  // the body gives the right proof.
  let giveProof;
  const page = tab("#c=" + CODE, (path) => {
    if (path === "/session") return json(200, { token: TOKEN, proof: PROOF });
    if (path === "/alive") {
      return { ok: true, status: 200, json: () => new Promise((done) => { giveProof = done; }) };
    }
    if (path === "/api/other") return json(401, {});
    return json(200, {});
  });
  assert.equal(await page.brainSession.ready, true);
  const sent = page.brainSession.send("/api/secret", { method: "POST", body: "key" });
  // One bounded wait, not a loop: a send that never reads the body ends red here.
  await settle();
  assert.ok(giveProof, "send() did not read the proof from /alive");
  assert.equal(await page.brainSession.request("/api/other"), null);
  giveProof({ proof: PROOF });
  assert.equal(await sent, null);
  assert.ok(!page.asked.some((r) => r.path === "/api/secret"), "a secret went");
});

test("session_js_a_code_pasted_while_the_proof_is_read_sends_nothing", async () => {
  // /alive on the old session answers, its body held; a new code is pasted and kept; then the
  // body gives the old session's right proof.
  const t = heldOld();
  assert.equal(await t.page.brainSession.ready, true);
  const sent = t.page.brainSession.send("/api/secret", { method: "POST", body: "key" });
  await settle();
  assert.equal(t.page.asked.at(-1).path, "/alive");
  let giveProof;
  t.respond({ ok: true, status: 200, json: () => new Promise((done) => { giveProof = done; }) });
  await settle();
  assert.ok(giveProof, "send() did not read the proof from /alive");
  await t.paste();
  giveProof({ proof: PROOF });
  assert.equal(await sent, null);
  assert.ok(!t.page.asked.some((r) => r.path === "/api/secret"), "a secret went on the old token");
  await t.liveOnNewer();
});
