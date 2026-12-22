// brain's session for this tab. The launch code comes in the address's fragment, which no
// server or Referer sees; it is taken out of the address bar and spent for a session whose token
// and proof live in this tab's sessionStorage alone. Every request carries the token. The first
// that fails to connect or answers 401 ends the session: the token is dropped, every field is
// cleared and nothing more is sent. A secret goes only after a fresh answer from /alive gives
// back the proof, which no program that took the port has seen.
"use strict";

const brainSession = (() => {
  const KEY = "brain-session";

  function held() {
    try {
      const kept = JSON.parse(sessionStorage.getItem(KEY));
      return kept && typeof kept.token === "string" && typeof kept.proof === "string" ? kept : null;
    } catch {
      return null;
    }
  }

  // Drops the token and clears every field. Said once, however often it is called.
  function stop() {
    sessionStorage.removeItem(KEY);
    for (const field of document.querySelectorAll("input, textarea")) {
      field.value = "";
    }
    let said = document.getElementById("brain-stopped");
    if (!said) {
      said = document.createElement("p");
      said.id = "brain-stopped";
      document.body.prepend(said);
    }
    said.textContent = "brain stopped or restarted. Open it again from brain.";
  }

  // Spends the code in the address, if there is one, for this tab's session.
  async function start() {
    const found = /^#c=([0-9a-f]{64})$/.exec(location.hash);
    if (!found) {
      return held() !== null;
    }
    history.replaceState(null, "", location.pathname + location.search);
    const answer = await fetch("/session", { method: "POST", body: found[1] }).catch(() => null);
    const session = answer && answer.ok ? await answer.json().catch(() => null) : null;
    if (!session || typeof session.token !== "string" || typeof session.proof !== "string") {
      stop();
      return false;
    }
    sessionStorage.setItem(KEY, JSON.stringify({ token: session.token, proof: session.proof }));
    return true;
  }

  // A request with the token, or null once the session has ended.
  async function request(path, options = {}) {
    const session = held();
    if (!session) {
      stop();
      return null;
    }
    const headers = Object.assign({}, options.headers, { Authorization: "Bearer " + session.token });
    const answer = await fetch(path, Object.assign({}, options, { headers })).catch(() => null);
    if (!answer || answer.status === 401) {
      stop();
      return null;
    }
    return answer;
  }

  // Whether the daemon answers with this session's proof now.
  async function proven() {
    const session = held();
    const answer = await request("/alive", { method: "POST" });
    const said = answer && answer.ok ? await answer.json().catch(() => null) : null;
    if (!session || !said || said.proof !== session.proof) {
      stop();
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

  return { start, request, send };
})();
