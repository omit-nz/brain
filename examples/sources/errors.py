#!/usr/bin/env python3
"""A brain source for an error tracker with a Sentry-compatible API (GlitchTip serves it too).

    python3 -I errors.py --base-url https://errors.example.com --org acme --project shop

It prints counts and links, no people: one record per issue seen since the cursor (its id, its
last-seen time, a link, the app and the release as the tracker names it, and a gist of counts;
never the issue's title, which can carry a customer's name or address), and one record per closed
hour and release the tracker returns in that run, each with an `errors` measure, zero included (a
record each, so a release name brain refuses costs only its own hours). A release the tracker
leaves out of a run gets no record in it. A closed hour never changes, so a later run that repeats
it repeats it unchanged. The last line is the cursor, the end of the last closed hour.

The token is read from the Keychain only, since a source's environment holds nothing else:

    security add-generic-password -s brain-errors -a "$USER" -w

--replay <file> reads a saved response instead of the network and never calls `security`. The
file holds the time it was saved ("now"), where its window began ("start"), the project's slug
("project"), the issues responses ("issues", a list of pages, each its "link" header and its
"body") and the events-stats response ("stats"). A saved window is fixed, so a replay
ignores BRAIN_SOURCE_CURSOR.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timedelta, timezone

HOUR = timedelta(hours=1)
# Sentry's Link header, as GlitchTip sends it too: `<url>; rel="next"; results="true"; cursor="0:100:0"`.
NEXT = re.compile(r'rel="next";\s*results="(true|false)";\s*cursor="([^"]*)"')
# A window that needs more pages than this is refused rather than cut short.
MAX_PAGES = 20


def die(why):
    sys.exit(f"errors.py: {why}")


def parse(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00")).astimezone(timezone.utc)


def stamp(t):
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


def floor_hour(t):
    return t.replace(minute=0, second=0, microsecond=0)


def keychain_token(service):
    done = subprocess.run(["security", "find-generic-password", "-s", service, "-w"],
                          capture_output=True, text=True)
    if done.returncode != 0:
        die(f"no token under the Keychain service {service}: {done.stderr.strip()}")
    return done.stdout.strip()


def require_https(base_url):
    # The token goes only to https, or to this computer for a test.
    base = urllib.parse.urlsplit(base_url)
    if base.scheme != "https" and base.hostname not in ("127.0.0.1", "localhost"):
        die("--base-url must be https")


def get(args, token, path, params):
    url = args.base_url.rstrip("/") + path + "?" + urllib.parse.urlencode(params, doseq=True)
    request = urllib.request.Request(url, headers={"Authorization": f"Bearer {token}"})
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return json.load(response), response.headers.get("Link")
    except (OSError, ValueError) as e:
        die(f"{path}: {e}")


def issue_pages(page):
    """Every page of issues, following the Link header until it says no more results."""
    pages, cursor = [], None
    while True:
        if len(pages) == MAX_PAGES:
            die(f"more than {MAX_PAGES} pages of issues in one window")
        body, link = page(cursor)
        pages.append(body)
        found = NEXT.search(link or "")
        if not found or found.group(1) != "true":
            return pages
        cursor = found.group(2)


def saved_page(saved):
    """The saved pages, one after another: each is {"link": <Link header>, "body": [issues]}."""
    pages = iter(saved)

    def page(cursor):
        try:
            one = next(pages)
        except StopIteration:
            die("the saved issues end before the page their Link header promises")
        return one["body"], one.get("link")

    return page


def fetch(args):
    require_https(args.base_url)
    now = datetime.now(timezone.utc)
    cursor = os.environ.get("BRAIN_SOURCE_CURSOR", "")
    try:
        start = floor_hour(parse(cursor)) if cursor else floor_hour(now) - 24 * HOUR
    except ValueError:
        die(f"the cursor {cursor!r} is not a time")
    token = keychain_token(args.keychain_service)
    since = start.strftime("%Y-%m-%dT%H:%M:%S")
    path = f"/api/0/projects/{args.org}/{args.project}/issues/"
    params = {"query": f"lastSeen:>={since}", "sort": "date", "limit": 100}
    issues = issue_pages(lambda cursor: get(args, token, path,
                                            {**params, **({"cursor": cursor} if cursor else {})}))
    stats, _ = get(args, token, f"/api/0/organizations/{args.org}/events-stats/",
                {"query": f"project:{args.project}", "field": ["release", "count()"],
                 "yAxis": "count()", "interval": "1h", "topEvents": 10, "start": since,
                 "end": floor_hour(now).strftime("%Y-%m-%dT%H:%M:%S")})
    return {"now": stamp(now), "start": stamp(start), "project": args.project,
            "issues": issues, "stats": stats}


def issue_record(issue):
    app = issue["project"]["slug"]
    about = [{"app": app}]
    release = (issue.get("lastRelease") or {}).get("version")
    if release:
        about.append({"release": release})
    record = {"id": str(issue["id"]), "rev": issue["lastSeen"], "at": issue["lastSeen"],
              "gist": f'{issue["count"]} events, {issue["userCount"]} users, '
                      f'level {issue["level"]}.',
              "about": about}
    if issue.get("permalink", "").startswith("https://"):
        record["link"] = issue["permalink"]
    return record


def hour_records(saved):
    app = saved["project"]
    start, end = parse(saved["start"]), floor_hour(parse(saved["now"]))
    series = {release: {ts: counts[0]["count"] for ts, counts in group["data"]}
              for release, group in saved["stats"].items()}
    t = start
    while t < end:
        at = stamp(t + HOUR)
        for release, counts in sorted(series.items()):
            yield {"id": f"errors:{app}:{release}:{at}", "rev": 1, "at": at,
                   "about": [{"app": app}, {"release": release}],
                   "measures": [{"name": "errors", "value": counts.get(int(t.timestamp()), 0),
                                 "unit": "count", "window": "PT1H",
                                 "dims": {"app": app, "release": release}}]}
        t += HOUR


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--base-url")
    ap.add_argument("--org")
    ap.add_argument("--project")
    ap.add_argument("--keychain-service", default="brain-errors")
    ap.add_argument("--replay", help="a saved response; reads no network and no Keychain")
    args = ap.parse_args()
    if args.replay:
        with open(args.replay) as f:
            saved = json.load(f)
        saved["issues"] = issue_pages(saved_page(saved["issues"]))
    elif args.base_url and args.org and args.project:
        saved = fetch(args)
    else:
        ap.error("--base-url, --org and --project are required without --replay")
    for page in saved["issues"]:
        for issue in page:
            print(json.dumps(issue_record(issue)))
    for record in hour_records(saved):
        print(json.dumps(record))
    print(json.dumps({"cursor": stamp(max(parse(saved["start"]), floor_hour(parse(saved["now"]))))}))


if __name__ == "__main__":
    main()
