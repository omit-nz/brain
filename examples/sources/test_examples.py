#!/usr/bin/env python3
"""The example sources against the built brain.

    python3 -I examples/sources/test_examples.py <brain binary>

Each example, replaying its fixture, is run through `brain source check`: every line is taken, a
cursor ends it, every closed hour has its points zeros included, and a second run from that
cursor repeats the closed hours unchanged. Then each example's live path runs against a server on
this computer, with a stand-in for `security`. Every run has a scratch HOME and BRAIN_HOME, and
nothing is written outside a temporary folder.
"""

import http.server
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import threading
from datetime import datetime, timedelta, timezone

HERE = pathlib.Path(__file__).resolve().parent
BRAIN = str(pathlib.Path(sys.argv[1]).resolve())
HOUR = timedelta(hours=1)

failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name, flush=True)
    if not ok:
        print(said)
        failed += 1


def points(lines):
    """Every measure of `lines` keyed by its hour end, name and dims, and the records' ids."""
    found = {}
    for line in lines:
        for m in line.get("measures", []):
            found[(line["at"], m["name"], tuple(sorted(m["dims"].items())))] = m["value"]
    return found


def run(script, args, env):
    done = subprocess.run([sys.executable, "-I", str(HERE / script), *args], env=env,
                          capture_output=True, text=True, timeout=120)
    lines = [json.loads(l) for l in done.stdout.splitlines()]
    return done.returncode, lines, done.stderr


def stamp(t):
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


def hour_ends(first, count):
    t = datetime(2026, 12, 7, first, tzinfo=timezone.utc)
    return [stamp(t + HOUR * i) for i in range(count)]


# Worked by hand from each fixture: the four closed hours ending 09:00 to 12:00, and the open
# hour from 12:00 that the saved time (12:20) leaves out.
ERRORS = {
    (at, "errors", (("app", "shop"), ("release", release))): value
    for release, values in {"shop@1.4.2": [3, 0, 212, 0], "shop@1.4.3": [0, 0, 5, 2]}.items()
    for at, value in zip(hour_ends(9, 4), values)
}
ANALYTICS = {
    (at, name, (("site", site),)): value
    for (site, name), values in {
        ("shop.example.com", "pageviews"): [120, 0, 45, 80],
        ("shop.example.com", "sessions"): [40, 0, 15, 22],
        ("blog.example.com", "pageviews"): [7, 0, 0, 3],
        ("blog.example.com", "sessions"): [4, 0, 0, 2],
    }.items()
    for at, value in zip(hour_ends(9, 4), values)
}
CASES = [("errors.py", "errors.json", ERRORS), ("analytics.py", "analytics.json", ANALYTICS)]


def served(pages, query):
    """The saved page the query asks for: the second when it carries the first's next cursor."""
    one = pages[1] if "cursor=0%3A1%3A0" in query else pages[0]
    return one["body"], one["link"]


class Fake(http.server.BaseHTTPRequestHandler):
    """Answers each path from a fixture, and keeps what it was asked and by whom."""

    answers = {}
    asked = []

    def do_GET(self):
        self.asked.append((self.path, self.headers.get("Authorization")))
        path, _, query = self.path.partition("?")
        answer = self.answers[path]
        # A path answers with a body, or with a function of the query that gives it and a Link.
        body, link = answer(query) if callable(answer) else (answer, None)
        body = json.dumps(body).encode()
        self.send_response(200)
        if link:
            self.send_header("Link", link)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


with tempfile.TemporaryDirectory() as tmp:
    root = pathlib.Path(tmp).resolve()
    user = root / "user"
    user.mkdir()
    (root / "bin").mkdir()
    marker = root / "security-asked"
    # A stand-in for the Keychain's tool: it says what it was asked and answers with a token.
    security = root / "bin" / "security"
    security.write_text(f'#!/bin/sh\necho "$@" >> "{marker}"\necho token-from-keychain\n')
    security.chmod(0o755)
    env = {"HOME": str(user), "USERPROFILE": str(user), "BRAIN_HOME": str(user / "brain-home"),
           "PATH": f"{root / 'bin'}:/usr/bin:/bin"}
    for key in ("SystemRoot", "SYSTEMROOT"):
        if key in os.environ:
            env[key] = os.environ[key]

    for script, fixture, expected in CASES:
        name = script.removesuffix(".py")
        path = str(HERE / script)
        saved = str(HERE / "fixtures" / fixture)
        first = subprocess.run([BRAIN, "source", "check", "python3", "-I", path, "--replay", saved],
                               env=env, capture_output=True, text=True, timeout=120)
        refused = re.findall(r"^line \d+:.*$", first.stdout, re.M)
        cursor = re.search(r"^cursor (.+)$", first.stdout, re.M)
        check(f"{name}: brain takes every line and a cursor ends the run",
              first.returncode == 0 and not refused and cursor, first.stdout + first.stderr)
        cursor = cursor.group(1) if cursor else ""

        code, lines, said = run(script, ["--replay", saved], {**env, "BRAIN_SOURCE_CURSOR": ""})
        check(f"{name}: every closed hour has its points, zeros included, and no open hour",
              code == 0 and points(lines) == expected, f"{said}\n{points(lines)}")

        again = subprocess.run(
            [BRAIN, "source", "check", "/usr/bin/env", f"BRAIN_SOURCE_CURSOR={cursor}",
             "python3", "-I", path, "--replay", saved],
            env=env, capture_output=True, text=True, timeout=120)
        check(f"{name}: a run from that cursor is taken", again.returncode == 0
              and again.stdout == first.stdout, again.stdout + again.stderr)
        code, second, said = run(script, ["--replay", saved], {**env, "BRAIN_SOURCE_CURSOR": cursor})
        check(f"{name}: a run from that cursor repeats the closed hours unchanged",
              code == 0 and second == lines, said)
        check(f"{name}: a replay never calls security", not marker.exists())

    code, lines, said = run("errors.py", ["--replay", str(HERE / "fixtures/errors.json")], env)
    issues = [l for l in lines if "measures" not in l and "cursor" not in l]
    check("errors: an issue is its id, time, link, keys and a gist of counts, no title",
          code == 0 and [i["id"] for i in issues] == ["4812", "4830"]
          and all(set(i) == {"id", "rev", "at", "gist", "about", "link"} for i in issues)
          and "ana@" not in json.dumps(lines) and "TypeError" not in json.dumps(lines),
          json.dumps(issues))
    check("errors: an issue's last-seen time is its rev and its date, as the tracker gave it",
          issues[0]["rev"] == issues[0]["at"] == "2026-12-07T10:41:07.120934Z", json.dumps(issues))
    check("errors: an issue names its app and, when the tracker says, its release",
          issues[0]["about"] == [{"app": "shop"}, {"release": "shop@1.4.2"}]
          and issues[1]["about"] == [{"app": "shop"}], json.dumps(issues))

    for script, more in [("errors.py", ["--org", "o", "--project", "p"]),
                         ("analytics.py", ["--site", "a=b"])]:
        name = script.removesuffix(".py")
        done = subprocess.run([sys.executable, "-I", str(HERE / script), "--base-url",
                               "http://stats.example.com", *more],
                              env=env, capture_output=True, text=True)
        check(f"{name}: a base url that is not https is refused before the Keychain is read",
              done.returncode != 0 and "https" in done.stderr and done.stdout == ""
              and not marker.exists(), done.stdout + done.stderr)

    plain = json.loads((HERE / "fixtures/errors.json").read_text())
    plain["issues"][0]["body"][0]["permalink"] = "http://errors.example.com/issues/4812/"
    insecure = root / "insecure.json"
    insecure.write_text(json.dumps(plain))
    code, lines, said = run("errors.py", ["--replay", str(insecure)], env)
    check("errors: a link that is not https is left out, and the issue is kept",
          code == 0 and "link" not in lines[0] and lines[0]["id"] == "4812", json.dumps(lines[:1]))

    for script, more in [("errors.py", ["--org", "o", "--project", "p"]),
                         ("analytics.py", ["--site", "a=b"])]:
        name = script.removesuffix(".py")
        done = subprocess.run([sys.executable, "-I", str(HERE / script), "--base-url",
                               "https://127.0.0.1:1", *more], capture_output=True, text=True,
                              env={**env, "BRAIN_SOURCE_CURSOR": "not a time"})
        check(f"{name}: a cursor that is not a time ends the run with no cursor",
              done.returncode != 0 and done.stdout == "" and "is not a time" in done.stderr and done.stderr.startswith(name)
              and not marker.exists(), done.stdout + done.stderr)
    empty = {**plain, "stats": {}}
    quiet = root / "quiet.json"
    quiet.write_text(json.dumps(empty))
    cut = root / "cut.json"
    cut.write_text(json.dumps({**plain, "issues": plain["issues"][:1]}))
    code, lines, said = run("errors.py", ["--replay", str(cut)], env)
    check("errors: saved issues that end before their last page end the run with no cursor",
          code != 0 and lines == [] and "end before the page" in said, said)
    code, lines, said = run("errors.py", ["--replay", str(quiet)], env)
    check("errors: a window in which the tracker names no release has no hour records",
          code == 0 and [l.get("id") for l in lines if "measures" in l] == []
          and lines[-1] == {"cursor": "2026-12-07T12:00:00Z"}, json.dumps(lines))

    # An issue id of 10 digits, as a hosted tracker numbers them, is an ordinary id: the issue is taken.
    numbered = json.loads((HERE / "fixtures/errors.json").read_text())
    numbered["issues"][0]["body"][0]["id"] = "4012345678"
    by_number = root / "by-number.json"
    by_number.write_text(json.dumps(numbered))
    done = subprocess.run([BRAIN, "source", "check", "python3", "-I", str(HERE / "errors.py"),
                           "--replay", str(by_number)], env=env, capture_output=True, text=True,
                          timeout=120)
    check("errors: an issue with a 10-digit id is taken",
          done.returncode == 0 and "record 4012345678: at " in done.stdout
          and "record 4830: at " in done.stdout and not re.search(r"^line \d+:", done.stdout, re.M),
          done.stdout + done.stderr)

    # A commit hash is a release name whatever digits it holds, and a release named by digits alone
    # reads as a phone number and is refused: it costs its own hours and no other release's.
    sha = "3f786850123fdab836ed7e6dc881de23001bc4a2"
    named = json.loads((HERE / "fixtures/errors.json").read_text())
    named["stats"][sha] = named["stats"]["shop@1.4.3"]
    named["stats"]["021555123456"] = named["stats"].pop("shop@1.4.3")
    by_name = root / "by-name.json"
    by_name.write_text(json.dumps(named))
    done = subprocess.run([BRAIN, "source", "check", "python3", "-I", str(HERE / "errors.py"),
                           "--replay", str(by_name)], env=env, capture_output=True, text=True,
                          timeout=120)
    taken = re.findall(r"^record errors:shop:(\S+):2026-\S+: at \S+, 2 keys, 1 measure$", done.stdout,
                       re.M)
    refused = re.findall(r"^line \d+: an id, key, measure, dimension, title or gist looks like", done.stdout, re.M)
    check("errors: a commit hash is taken as a release and a number is refused with its own hours only",
          done.returncode == 0 and sorted(taken) == sorted([sha] * 4 + ["shop@1.4.2"] * 4)
          and len(refused) == 4, done.stdout + done.stderr)

    done = subprocess.run([sys.executable, "-I", str(HERE / "analytics.py"), "--base-url",
                           "https://127.0.0.1:1", "--site", "no-id"], env=env,
                          capture_output=True, text=True)
    check("analytics: a site without a website id is refused",
          done.returncode != 0 and done.stdout == "" and "<name>=<website id>" in done.stderr,
          done.stdout + done.stderr)
    for script in ("errors.py", "analytics.py"):
        done = subprocess.run([sys.executable, "-I", str(HERE / script)], env=env,
                              capture_output=True, text=True)
        check(f"{script.removesuffix('.py')}: with nothing to read it says what is missing",
              done.returncode != 0 and done.stdout == "" and "without --replay" in done.stderr,
              done.stdout + done.stderr)

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fake)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_port}"
    now = datetime.now(timezone.utc).replace(minute=0, second=0, microsecond=0)
    cursor = stamp(now - 3 * HOUR)
    live = {**env, "BRAIN_SOURCE_CURSOR": cursor}

    errors = json.loads((HERE / "fixtures/errors.json").read_text())
    Fake.answers = {"/api/0/projects/acme/shop/issues/": lambda q: served(errors["issues"], q),
                    "/api/0/organizations/acme/events-stats/": errors["stats"]}
    code, lines, said = run("errors.py", ["--base-url", base, "--org", "acme", "--project", "shop"], live)
    hours = [l for l in lines if l.get("id", "").startswith("errors:")]
    sent = dict((p.split("?")[0], p) for p, _ in Fake.asked)
    check("errors: a live run asks from the cursor, with the token from the Keychain",
          code == 0 and "start=" + cursor.removesuffix("Z") in sent["/api/0/organizations/acme/events-stats/"]
          .replace("%3A", ":") and {a for _, a in Fake.asked} == {"Bearer token-from-keychain"}
          and "find-generic-password -s brain-errors -w" in marker.read_text(), said + str(Fake.asked))
    issue_asks = [p for p, _ in Fake.asked if "/issues/" in p]
    check("errors: a live run follows the Link header to the next page of issues",
          [l["id"] for l in lines if "measures" not in l and "cursor" not in l] == ["4812", "4830"]
          and len(issue_asks) == 2 and "cursor" not in issue_asks[0]
          and "cursor=0%3A1%3A0" in issue_asks[1], f"{issue_asks}\n{said}")
    endless = {"link": '<https://e.example.com/>; rel="next"; results="true"; cursor="0:1:0"',
               "body": []}
    Fake.answers["/api/0/projects/acme/shop/issues/"] = lambda q: (endless["body"], endless["link"])
    try:
        done = subprocess.run([sys.executable, "-I", str(HERE / "errors.py"), "--base-url", base,
                               "--org", "acme", "--project", "shop"], env=live,
                              capture_output=True, text=True, timeout=60)
    except subprocess.TimeoutExpired:
        done = subprocess.CompletedProcess([], 0, "", "never stopped paging")
    check("errors: a window of more pages than the cap ends the run with no cursor",
          done.returncode != 0 and done.stdout == "" and "20 pages" in done.stderr,
          done.stdout + done.stderr)
    Fake.answers["/api/0/projects/acme/shop/issues/"] = lambda q: served(errors["issues"], q)
    check("errors: a live run reports each hour from the cursor on",
          len(hours) >= 3 and hours[0]["at"] == stamp(now - 2 * HOUR), json.dumps(hours[:1]))

    umami = json.loads((HERE / "fixtures/analytics.json").read_text())["sites"]
    Fake.answers = {"/api/websites/id-shop/pageviews": umami["shop.example.com"],
                    "/api/websites/id-blog/pageviews": umami["blog.example.com"]}
    Fake.asked.clear()
    marker.unlink()
    code, lines, said = run("analytics.py", ["--base-url", base, "--site", "shop.example.com=id-shop",
                                             "--site", "blog.example.com=id-blog"], live)
    hours = [l for l in lines if l.get("id", "").startswith("analytics:")]
    start_ms = int((now - 3 * HOUR).timestamp() * 1000)
    check("analytics: a live run asks each site from the cursor, with the token from the Keychain",
          code == 0 and len(Fake.asked) == 2
          and all(f"startAt={start_ms}&" in p for p, _ in Fake.asked)
          and {a for _, a in Fake.asked} == {"Bearer token-from-keychain"}
          and "find-generic-password -s brain-analytics -w" in marker.read_text(), said + str(Fake.asked))
    check("analytics: a live run reports each hour from the cursor on",
          len(hours) >= 3 and hours[0]["at"] == stamp(now - 2 * HOUR), json.dumps(hours[:1]))

    check("analytics: a live run asks for hours in UTC",
          all("unit=hour&timezone=UTC" in p for p, _ in Fake.asked), str(Fake.asked))

    server.shutdown()
    for script, more in [("errors.py", ["--org", "acme", "--project", "shop"]),
                         ("analytics.py", ["--site", "shop.example.com=id-shop"])]:
        done = subprocess.run([sys.executable, "-I", str(HERE / script), "--base-url",
                               "https://127.0.0.1:1", *more], env=live,
                              capture_output=True, text=True)
        check(f"{script.removesuffix('.py')}: a service that cannot be reached ends the run "
              "with no cursor", done.returncode != 0 and done.stdout == ""
              and done.stderr.startswith(script), done.stdout + done.stderr)

    # A Keychain with no such token ends the run, and says which service it looked under.
    (root / "empty").mkdir()
    refuse = root / "empty" / "security"
    refuse.write_text('#!/bin/sh\necho "no such item" >&2\nexit 44\n')
    refuse.chmod(0o755)
    for script, more, service in [("errors.py", ["--org", "acme", "--project", "shop"], "brain-errors"),
                                  ("analytics.py", ["--site", "shop.example.com=id-shop"],
                                   "brain-analytics")]:
        done = subprocess.run([sys.executable, "-I", str(HERE / script), "--base-url",
                               "https://127.0.0.1:1", *more],
                              env={**env, "PATH": f"{root / 'empty'}:/usr/bin:/bin"},
                              capture_output=True, text=True)
        check(f"{script.removesuffix('.py')}: a Keychain with no token ends the run with no cursor",
              done.returncode != 0 and done.stdout == "" and service in done.stderr
              and "no such item" in done.stderr, done.stdout + done.stderr)

sys.exit(1 if failed else 0)
