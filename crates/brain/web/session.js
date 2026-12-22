// brain's session for this tab. The launch code comes in the address's fragment, which no
// server or Referer sees; as the page loads it is taken out of the address bar and spent for a
// session whose token and proof live in this tab's sessionStorage alone. Every request waits for
// that and carries the token. The first that fails to connect or answers 401 ends the session:
// the token is dropped, every field is cleared and nothing more is sent. A secret goes only after
// a fresh answer from /alive gives back the proof, which no program that took the port has seen.
"use strict";

const brainSession = (() => {
  const KEY = "brain-session";
  const OPEN = "Open this page from brain.";
  const STOPPED = "brain stopped or restarted. Open it again from brain.";

  function held() {
    try {
      const kept = JSON.parse(sessionStorage.getItem(KEY));
      return kept && typeof kept.token === "string" && typeof kept.proof === "string" ? kept : null;
    } catch {
      return null;
    }
  }

  // Drops the token, clears every field and says `line`. The first line said stays: a later
  // stop adds no second one.
  function stop(line) {
    sessionStorage.removeItem(KEY);
    for (const field of document.querySelectorAll("input, textarea")) {
      field.value = "";
    }
    if (!document.getElementById("brain-stopped")) {
      const said = document.createElement("p");
      said.id = "brain-stopped";
      said.textContent = line;
      document.body.prepend(said);
    }
  }

  // Spends the code in the address, if there is one, for this tab's session. A page with neither
  // a code nor a session, or whose code is refused, was not opened from brain.
  async function start() {
    const found = /^#c=([0-9a-f]{64})$/.exec(location.hash);
    if (!found) {
      if (held() === null) {
        stop(OPEN);
        return false;
      }
      return true;
    }
    history.replaceState(null, "", location.pathname + location.search);
    const answer = await fetch("/session", { method: "POST", body: found[1] }).catch(() => null);
    const session = answer && answer.ok ? await answer.json().catch(() => null) : null;
    if (!session || typeof session.token !== "string" || typeof session.proof !== "string") {
      stop(answer && answer.status === 401 ? OPEN : STOPPED);
      return false;
    }
    sessionStorage.setItem(KEY, JSON.stringify({ token: session.token, proof: session.proof }));
    return true;
  }

  // Whether this tab has a session, once the code in its address is spent.
  const ready = start();

  // A request with the token, or null once the session has ended.
  async function request(path, options = {}) {
    await ready;
    const session = held();
    if (!session) {
      stop(STOPPED);
      return null;
    }
    const headers = Object.assign({}, options.headers, { Authorization: "Bearer " + session.token });
    const answer = await fetch(path, Object.assign({}, options, { headers })).catch(() => null);
    if (!answer || answer.status === 401) {
      stop(STOPPED);
      return null;
    }
    return answer;
  }

  // Whether the daemon answers with this session's proof now.
  async function proven() {
    await ready;
    const session = held();
    const answer = await request("/alive", { method: "POST" });
    const said = answer && answer.ok ? await answer.json().catch(() => null) : null;
    if (!session || !said || said.proof !== session.proof) {
      stop(STOPPED);
      return false;
    }
    return true;
  }

  // Sends a secret or a file, only once the daemon has just proved itself.
  async function send(path, options) {
    if (!(await proven())) {
      return null;
    }
    return request(path, options);
  }

  return { ready, request, send };
})();
