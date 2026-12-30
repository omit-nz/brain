// brain's session for this tab. One page has one session: a page is entered by a load alone, and
// what would give it another session loads it again. The launch code comes in the address's
// fragment, which no server or Referer sees; as the page loads it is taken out of the address bar
// and spent for a session whose token and proof live in this tab's sessionStorage alone. Every
// request waits for that and carries the token. The first that fails to connect or answers 401
// ends the session: the token is dropped, every field is cleared and nothing more is sent. A
// secret goes only after a fresh answer from /alive gives back the proof, which no program that
// took the port has seen.
"use strict";

const brainSession = (() => {
  const KEY = "brain-session";
  const OPEN = "Open this page from brain.";
  const STOPPED = "brain stopped or restarted. Open it again from brain.";
  const CODE = /^#c=([0-9a-f]{64})$/;

  // The page's one session, its token and its proof: null until `start` has it, once `stop` has
  // run, and once the page leaves.
  let session = null;
  // Set once this page is on its way out to a reload: a code still being spent then gives it
  // nothing, and what the tab keeps is for the next page.
  let leaving = false;

  // Drops the token, clears every field and says `line`. The first line said stays: a later
  // stop adds no second one.
  // The fields are cleared and the line said first, so storage that throws leaves no typed key in
  // the page and still says why.
  function stop(line) {
    session = null;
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
      // This page does not read it again.
    }
  }

  // Takes the page's session, once, as it loads: for the code in the address if there is one, else
  // the one this tab kept from before a reload. A page with neither, or whose code is refused, was
  // not opened from brain. A session that cannot be kept cannot be used.
  async function start() {
    const found = CODE.exec(location.hash);
    let line = found ? STOPPED : OPEN;
    let got = null;
    try {
      if (found) {
        history.replaceState(null, "", location.pathname + location.search);
        // No cookie: those of 127.0.0.1 are shared by every port, so another local server's would
        // be sent to brain.
        const answer = await fetch("/session", { method: "POST", body: found[1], credentials: "omit" });
        line = answer.status === 401 ? OPEN : STOPPED;
        got = answer.ok ? await answer.json() : null;
      } else {
        got = JSON.parse(sessionStorage.getItem(KEY));
      }
    } catch {
      // No answer, or one that is no session, or storage that throws. The line below says so.
    }
    if (leaving) {
      return false;
    }
    if (got && typeof got.token === "string" && typeof got.proof === "string") {
      const { token, proof } = got;
      try {
        if (found) {
          sessionStorage.setItem(KEY, JSON.stringify({ token, proof }));
        }
        session = { token, proof };
        return true;
      } catch {
        // A session that cannot be kept: the line below says so.
      }
    }
    stop(line);
    return false;
  }

  // Whether this page has a session, once the code in its address is spent.
  const ready = start();

  function leave() {
    leaving = true;
    session = null;
    location.reload();
  }

  // A code pasted into a tab already on its page changes only the fragment, and loads nothing.
  addEventListener("hashchange", () => {
    if (CODE.test(location.hash)) {
      leave();
    }
  });

  // A page the browser kept whole, and brings back on Back or Forward, was not loaded either.
  addEventListener("pageshow", (event) => {
    if (event.persisted) {
      leave();
    }
  });

  // A request with the token, or null if it fails, or if the session has ended before it is sent
  // or before it answers, whatever the answer says.
  async function asked(path, options = {}) {
    if (!session) {
      return null;
    }
    const headers = new Headers(options.headers);
    headers.set("Authorization", "Bearer " + session.token);
    const sent = Object.assign({}, options, { headers, credentials: "omit" });
    const answer = await fetch(path, sent).catch(() => null);
    if (session && (!answer || answer.status === 401)) {
      stop(STOPPED);
    }
    return session && answer;
  }

  // Whether the daemon answers with the session's proof now. The session is looked at again once
  // the answer's body is read, since the page can stop in that wait.
  async function proven() {
    const answer = await asked("/alive", { method: "POST" });
    const said = answer && answer.ok ? await answer.json().catch(() => null) : null;
    if (session && (!said || said.proof !== session.proof)) {
      stop(STOPPED);
    }
    return session !== null;
  }

  // A request with the token, or null once the session has ended.
  async function request(path, options) {
    await ready;
    return asked(path, options);
  }

  // Sends a secret or a file, only once the daemon has just proved itself.
  async function send(path, options) {
    await ready;
    return (await proven()) ? asked(path, options) : null;
  }

  return { ready, request, send };
})();
