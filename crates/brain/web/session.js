// brain's session for this tab. The launch code comes in the address's fragment, which no
// server or Referer sees; as the page loads, or when an address with a code is pasted into the
// tab and only the fragment changes, it is taken out of the address bar and spent for a
// session whose token and proof live in this tab's sessionStorage alone. Every request waits for
// that and carries the token. The first that fails to connect or answers 401 ends the session:
// the token is dropped, every field is cleared and nothing more is sent. A secret goes only after
// a fresh answer from /alive gives back the proof, which no program that took the port has seen.
"use strict";

const brainSession = (() => {
  const KEY = "brain-session";
  const OPEN = "Open this page from brain.";
  const STOPPED = "brain stopped or restarted. Open it again from brain.";
  const CODE = /^#c=([0-9a-f]{64})$/;

  // Set once the session has ended: a token storage would not let go of is not used again.
  let ended = false;
  // Which call of `start` is the latest. A session is the start it came from, with its token and
  // its proof, taken together once per call: an answer for it may keep a session, end one or send
  // anything only while it is still the latest start's. One rule for `start`, `request` and
  // `proven`. Ending a session moves `latest` on, so no answer still out for it does any of that.
  let latest = 0;

  function still(n) {
    return n === latest;
  }

  // Stops the page, unless the answer is for a session that is no longer the tab's.
  function end(n, line) {
    if (still(n)) {
      stop(line);
    }
  }

  function held() {
    if (ended) {
      return null;
    }
    try {
      const kept = JSON.parse(sessionStorage.getItem(KEY));
      return kept && typeof kept.token === "string" && typeof kept.proof === "string" ? kept : null;
    } catch {
      return null;
    }
  }

  // Drops the token, clears every field and says `line`. The first line said stays: a later
  // stop adds no second one.
  // The fields are cleared and the line said first, so storage that throws leaves no typed key in
  // the page and still says why.
  function stop(line) {
    ended = true;
    latest += 1;
    for (const field of document.querySelectorAll("input, textarea")) {
      field.value = "";
    }
    if (!document.getElementById("brain-stopped")) {
      const said = document.createElement("p");
      said.id = "brain-stopped";
      said.textContent = line;
      document.body.prepend(said);
    }
    try {
      sessionStorage.removeItem(KEY);
    } catch {
      // `ended` keeps the token from being used again.
    }
  }

  // Keeps the session in this tab, or says it cannot.
  function keep(session) {
    try {
      sessionStorage.setItem(KEY, JSON.stringify({ token: session.token, proof: session.proof }));
      return true;
    } catch {
      return false;
    }
  }

  // Spends the code in the address, if there is one, for this tab's session. A page with neither
  // a code nor a session, or whose code is refused, was not opened from brain.
  async function start() {
    const mine = ++latest;
    const found = CODE.exec(location.hash);
    if (!found) {
      if (held() === null) {
        stop(OPEN);
        return false;
      }
      return true;
    }
    history.replaceState(null, "", location.pathname + location.search);
    // No cookie: those of 127.0.0.1 are shared by every port, so another local server's would be
    // sent to brain.
    const answer = await fetch("/session", { method: "POST", body: found[1], credentials: "omit" })
      .catch(() => null);
    const session = answer && answer.ok ? await answer.json().catch(() => null) : null;
    // A code pasted while this one was out has its own start, whose outcome is this one's too.
    // Safe though `stop` moves `latest` as well, only because nothing stops the page while the
    // latest start is out.
    if (!still(mine)) {
      return ready;
    }
    if (!session || typeof session.token !== "string" || typeof session.proof !== "string") {
      end(mine, answer && answer.status === 401 ? OPEN : STOPPED);
      return false;
    }
    // A session that cannot be kept cannot be used.
    if (!keep(session)) {
      stop(STOPPED);
      return false;
    }
    // A page stopped before is live again with this session, and no longer says it stopped.
    ended = false;
    const line = document.getElementById("brain-stopped");
    if (line) {
      line.remove();
    }
    return true;
  }

  // Whether this tab has a session, once the code in its address is spent.
  let ready = start();

  // An address with a code pasted into a tab already on its page changes only the fragment, and
  // loads nothing: the code is spent by the same path as at load.
  addEventListener("hashchange", () => {
    if (CODE.test(location.hash)) {
      ready = start();
    }
  });

  // The tab's session once `ready` is in: its token, its proof and the start it came from, or
  // null once it has ended.
  async function current() {
    await ready;
    const kept = held();
    if (!kept) {
      stop(STOPPED);
      return null;
    }
    return { token: kept.token, proof: kept.proof, n: latest };
  }

  // A request with `session`'s token, or null if it fails or `session` is no longer the tab's when
  // it answers, whatever the answer says: every answer passes here. A failure ends `session` only.
  async function asked(session, path, options = {}) {
    const headers = Object.assign({}, options.headers, { Authorization: "Bearer " + session.token });
    const sent = Object.assign({}, options, { headers, credentials: "omit" });
    const answer = await fetch(path, sent).catch(() => null);
    if (!answer || answer.status === 401 || !still(session.n)) {
      end(session.n, STOPPED);
      return null;
    }
    return answer;
  }

  // A request with the token, or null once the session has ended.
  async function request(path, options = {}) {
    const session = await current();
    return session && asked(session, path, options);
  }

  // Whether the daemon answers with `session`'s proof now, while it is still the tab's. `asked`
  // checks that as the answer comes; it is checked again here because reading the answer's body
  // waits, and the page can stop or take a new code in that wait.
  async function proven(session) {
    const answer = await asked(session, "/alive", { method: "POST" });
    const said = answer && answer.ok ? await answer.json().catch(() => null) : null;
    if (!said || said.proof !== session.proof || !still(session.n)) {
      end(session.n, STOPPED);
      return false;
    }
    return true;
  }

  // Sends a secret or a file, only once the daemon has just proved itself to the same session.
  async function send(path, options) {
    const session = await current();
    if (!session || !(await proven(session))) {
      return null;
    }
    return asked(session, path, options);
  }

  return {
    get ready() {
      return ready;
    },
    request,
    send,
  };
})();
