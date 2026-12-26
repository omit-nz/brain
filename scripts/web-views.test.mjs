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
    Headers,
    asked,
    fields,
    stored,
    lines: [],
    heard: {},
    reloads: 0,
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
    location: { hash, pathname: "/status", search: "", reload: () => { page.reloads += 1; } },
    history: { replaceState: (_, __, to) => { page.location.hash = ""; page.replaced = to; } },
    document: {
      querySelectorAll: (selector) => (selector === "input, textarea" ? fields : []),
      getElementById: (id) => page.lines.find((el) => el.id === id) || null,
      createElement: () => ({}),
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

const headers = (r) => new Headers(r.options.headers);
const bearer = (r) => headers(r).get("Authorization");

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
    // The host's cap on connections.
    [() => json(503, null), STOPPED],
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
  assert.equal(headers(key).get("Content-Type"), "text/plain");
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

test("session_js_stops_when_alive_is_refused_or_says_nothing_it_can_read", async () => {
  const unread = { ok: true, status: 200, json: async () => { throw new SyntaxError("no JSON"); } };
  for (const alive of [json(503, null), unread]) {
    const page = tab("#c=" + CODE, (path) => (path === "/alive" ? alive : daemon(PROOF)(path)));
    const options = { method: "POST", body: "secret" };
    assert.equal(await page.brainSession.send("/api/key", options), null);
    assert.equal(await page.brainSession.send("/api/key", options), null);
    assert.deepEqual(page.asked.map((r) => r.path), ["/session", "/alive"], `${alive.status}`);
    assert.equal(page.stored.size, 0);
    assert.deepEqual(page.fields.map((f) => f.value), ["", ""]);
    assert.deepEqual(said(page), [STOPPED]);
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
  assert.ok(!JSON.stringify([status, ...headers(status)]).includes(CODE));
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

const settle = () => new Promise((done) => setImmediate(done));
const PASTED = "b".repeat(64);
const NEWER = "n".repeat(64);
const NEWER_PROOF = "q".repeat(64);

// A daemon that gives TOKEN for CODE and NEWER for PASTED, and answers a request on TOKEN with
// `old()`.
function twoCodes(old) {
  return (path, options) => {
    if (path === "/session") {
      return options.body === CODE
        ? json(200, { token: TOKEN, proof: PROOF })
        : json(200, { token: NEWER, proof: NEWER_PROOF });
    }
    return bearer({ options }) === "Bearer " + TOKEN ? old() : json(200, {});
  };
}

// Pastes `hash` into the address of `page`, which changes the fragment alone.
function paste(page, hash) {
  page.location.hash = hash;
  page.heard.hashchange();
}

// The page a browser shows once `page` has reloaded itself, or `page` if it did not.
function after(page, answers) {
  if (page.reloads === 0) return page;
  return tab(page.location.hash, answers, JSON.parse(page.stored.get("brain-session") ?? "null"));
}

test("session_js_a_code_pasted_right_after_a_request_was_called_gives_its_session", async () => {
  for (const state of ["stopped", "live"]) {
    const answers = twoCodes(() => json(401, {}));
    const page = tab(state === "live" ? "#c=" + CODE : "", answers);
    assert.equal(await page.brainSession.ready, state === "live");
    const early = page.brainSession.request("/api/early");
    paste(page, "#c=" + PASTED);
    assert.equal(await early, null, state);
    const now = after(page, answers);
    assert.equal(await now.brainSession.ready, true, state);
    assert.deepEqual(said(now), [], state);
    assert.equal(JSON.parse(now.stored.get("brain-session")).token, NEWER, state);
    const answer = await now.brainSession.request("/api/status");
    assert.ok(answer && answer.ok, state);
    assert.equal(bearer(now.asked.at(-1)), "Bearer " + NEWER, state);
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

test("session_js_a_pasted_code_reloads_the_page_and_is_not_spent_by_it", async () => {
  // On a page that never had a session, one that is live, and one that stopped.
  for (const state of ["no session", "live", "stopped"]) {
    const page = tab(state === "no session" ? "" : "#c=" + CODE, twoCodes(() => json(401, {})));
    await page.brainSession.ready;
    if (state === "stopped") {
      assert.equal(await page.brainSession.request("/api/status"), null);
      assert.deepEqual(said(page), [STOPPED]);
    }
    const before = page.asked.length;
    // A fragment with no code in it reloads nothing.
    for (const hash of ["", "#other", "#c=short"]) paste(page, hash);
    assert.equal(page.reloads, 0, state);
    paste(page, "#c=" + PASTED);
    await settle();
    assert.equal(page.reloads, 1, state);
    assert.equal(page.location.hash, "#c=" + PASTED, "the code is there for the load");
    assert.equal(page.asked.length, before, `the old page sent something: ${state}`);
  }
});

test("session_js_a_page_brought_back_whole_reloads", async () => {
  const page = tab("#c=" + CODE, daemon(PROOF));
  await page.brainSession.ready;
  page.heard.pageshow({ persisted: false });
  assert.equal(page.reloads, 0, "an ordinary load reloaded");
  page.heard.pageshow({ persisted: true });
  assert.equal(page.reloads, 1);
});

test("session_js_a_page_on_its_way_out_leaves_the_stored_session_alone", async () => {
  // A request is out when the page is brought back whole, over a newer session in the tab; it
  // fails, or answers, before the reload.
  for (const end of ["no connection", "401", "200"]) {
    let settleOld;
    const page = tab("#c=" + CODE, twoCodes(() => new Promise((done, failed) => {
      settleOld = () => (end === "no connection"
        ? failed(new TypeError("failed to fetch"))
        : done(json(Number(end), { filled: "for the old session" })));
    })));
    assert.equal(await page.brainSession.ready, true);
    const old = page.brainSession.request("/api/status");
    await settle();
    const newer = JSON.stringify({ token: NEWER, proof: NEWER_PROOF });
    page.stored.set("brain-session", newer);
    page.heard.pageshow({ persisted: true });
    settleOld();
    assert.equal(await old, null, end);
    assert.equal(page.stored.get("brain-session"), newer, end);
    assert.deepEqual(said(page), [], end);
  }
});

test("session_js_a_page_that_leaves_while_its_code_is_spent_changes_nothing", async () => {
  // The answer to the code comes well after the page was told to reload, by a pasted code or as
  // one brought back whole, and a newer session is in the tab by then.
  const ways = {
    pasted: (page) => paste(page, "#c=" + PASTED),
    whole: (page) => page.heard.pageshow({ persisted: true }),
  };
  for (const [way, leave] of Object.entries(ways)) {
    for (const end of ["a session", "401", "no connection"]) {
      const at = `${way}, ${end}`;
      let answer;
      const page = tab("#c=" + CODE, () => new Promise((done, failed) => {
        answer = {
          "a session": () => done(json(200, { token: TOKEN, proof: PROOF })),
          401: () => done(json(401, null)),
          "no connection": () => failed(new TypeError("failed to fetch")),
        }[end];
      }));
      const waiting = [
        page.brainSession.request("/api/status"),
        page.brainSession.send("/api/secret", { method: "POST", body: "key" }),
      ];
      await settle();
      const newer = JSON.stringify({ token: NEWER, proof: NEWER_PROOF });
      page.stored.set("brain-session", newer);
      leave(page);
      await settle();
      answer();
      assert.equal(await page.brainSession.ready, false, at);
      assert.deepEqual(await Promise.all(waiting), [null, null], at);
      assert.deepEqual([...page.stored], [["brain-session", newer]], at);
      assert.deepEqual(page.asked.map((r) => r.path), ["/session"], at);
      assert.deepEqual(said(page), [], at);
      assert.deepEqual(page.fields.map((f) => f.value), ["typed", "typed"], at);
      assert.equal(page.reloads, 1, at);
    }
  }
});

test("session_js_keeps_the_headers_it_is_given_in_any_form", async () => {
  const page = tab("#c=" + CODE, daemon(PROOF));
  const type = ["Content-Type", "text/plain"];
  for (const given of [new Headers([type]), [type], { [type[0]]: type[1], authorization: "other" }]) {
    await page.brainSession.request("/api/status", { headers: given });
    assert.deepEqual([...headers(page.asked.at(-1))], [
      ["authorization", "Bearer " + TOKEN],
      ["content-type", "text/plain"],
    ]);
  }
});

test("session_js_a_secret_waiting_when_a_code_is_pasted_is_not_sent", async () => {
  // The send waits on /alive, or on the body of its answer, when the code is pasted.
  for (const held of ["the answer", "its body"]) {
    let give;
    const wait = (value) => new Promise((done) => { give = () => done(value); });
    const page = tab("#c=" + CODE, (path) => {
      if (path !== "/alive") return daemon(PROOF)(path);
      if (held === "the answer") return wait(json(200, { proof: PROOF }));
      return { ok: true, status: 200, json: () => wait({ proof: PROOF }) };
    });
    assert.equal(await page.brainSession.ready, true);
    const sent = page.brainSession.send("/api/secret", { method: "POST", body: "key" });
    await settle();
    assert.ok(give, `the send did not wait on ${held}`);
    paste(page, "#c=" + PASTED);
    give();
    assert.equal(await sent, null, held);
    assert.deepEqual(page.asked.map((r) => r.path), ["/session", "/alive"], held);
  }
});

test("session_js_a_send_called_while_the_code_is_spent_waits_and_proves_first", async () => {
  let spend;
  const spent = new Promise((done) => { spend = done; });
  const page = tab("#c=" + CODE, async (path) => {
    if (path === "/session") await spent;
    return daemon(PROOF)(path);
  });
  const sent = page.brainSession.send("/api/secret", { method: "POST", body: "key" });
  await settle();
  assert.deepEqual(page.asked.map((r) => r.path), ["/session"]);
  spend();
  const answer = await sent;
  assert.ok(answer && answer.ok, "the send did not wait for the session");
  assert.deepEqual(page.asked.map((r) => r.path), ["/session", "/alive", "/api/secret"]);
});

test("session_js_a_code_loaded_over_an_old_session_keeps_the_new_one_alone", async () => {
  const page = tab("#c=" + PASTED, twoCodes(() => json(401, {})), { token: TOKEN, proof: PROOF });
  assert.equal(await page.brainSession.ready, true);
  assert.deepEqual([...page.stored], [
    ["brain-session", JSON.stringify({ token: NEWER, proof: NEWER_PROOF })],
  ]);
  const answer = await page.brainSession.request("/api/status");
  assert.ok(answer && answer.ok);
  assert.deepEqual(page.asked.map(bearer), [null, "Bearer " + NEWER]);
  assert.deepEqual(said(page), []);
});

test("session_js_a_request_called_after_a_stop_sends_nothing", async () => {
  const page = tab("#c=" + CODE, twoCodes(() => json(401, {})));
  assert.equal(await page.brainSession.request("/api/status"), null);
  const before = page.asked.length;
  assert.equal(await page.brainSession.request("/api/status"), null);
  assert.equal(await page.brainSession.send("/api/key", { method: "POST", body: "secret" }), null);
  assert.equal(page.asked.length, before);
  assert.deepEqual(said(page), [STOPPED]);
});
