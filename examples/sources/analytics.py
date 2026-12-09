#!/usr/bin/env python3
"""A brain source for Umami web analytics.

    python3 -I analytics.py --base-url https://stats.example.com \
        --site shop.example.com=<website id> --site blog.example.com=<website id>

It prints counts, no people: one record per closed hour, carrying `sessions` and `pageviews`
measures for each site, zero included (Umami leaves out an hour with no visits, so the gaps are
filled here). A closed hour never changes, so a later run that repeats it repeats it unchanged.
The last line is the cursor, the end of the last closed hour.

The token is read from the Keychain only, since a source's environment holds nothing else:

    security add-generic-password -s brain-analytics -a "$USER" -w

--replay <file> reads a saved response instead of the network and never calls `security`. The
file holds the time it was saved ("now"), where its window began ("start") and, for each site's
name, the pageviews response ("sites"). A saved window is fixed, so a replay ignores
BRAIN_SOURCE_CURSOR.
"""

import argparse
import json
import os
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timedelta, timezone

HOUR = timedelta(hours=1)
MEASURES = ("sessions", "pageviews")


def die(why):
    sys.exit(f"analytics.py: {why}")


def parse(text):
    """RFC 3339, or Umami's `2026-12-07 08:00:00` (UTC, as the request asks for)."""
    text = text.replace(" ", "T").replace("Z", "+00:00")
    t = datetime.fromisoformat(text)
    return t.replace(tzinfo=timezone.utc) if t.tzinfo is None else t.astimezone(timezone.utc)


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
    url = args.base_url.rstrip("/") + path + "?" + urllib.parse.urlencode(params)
    request = urllib.request.Request(url, headers={"Authorization": f"Bearer {token}"})
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return json.load(response)
    except (OSError, ValueError) as e:
        die(f"{path}: {e}")


def fetch(args):
    require_https(args.base_url)
    now = datetime.now(timezone.utc)
    cursor = os.environ.get("BRAIN_SOURCE_CURSOR", "")
    try:
        start = floor_hour(parse(cursor)) if cursor else floor_hour(now) - 24 * HOUR
    except ValueError:
        die(f"the cursor {cursor!r} is not a time")
    token = keychain_token(args.keychain_service)
    ms = lambda t: int(t.timestamp() * 1000)
    sites = {name: get(args, token, f"/api/websites/{site}/pageviews",
                       {"startAt": ms(start), "endAt": ms(floor_hour(now)), "unit": "hour",
                        "timezone": "UTC"})
             for name, site in args.site}
    return {"now": stamp(now), "start": stamp(start), "sites": sites}


def hour_records(saved):
    start, end = parse(saved["start"]), floor_hour(parse(saved["now"]))
    series = {(name, measure): {parse(p["x"]): p["y"] for p in response[measure]}
              for name, response in saved["sites"].items() for measure in MEASURES}
    t = start
    while t < end:
        at = stamp(t + HOUR)
        yield {"id": f"analytics:{at}", "rev": 1, "at": at,
               "about": [{"app": name} for name in sorted(saved["sites"])],
               "measures": [{"name": measure, "value": points.get(t, 0), "unit": "count",
                             "window": "PT1H", "dims": {"site": name}}
                            for (name, measure), points in sorted(series.items())]}
        t += HOUR


def site(text):
    name, _, site_id = text.partition("=")
    if not name or not site_id:
        raise argparse.ArgumentTypeError("a site is <name>=<website id>")
    return name, site_id


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--base-url")
    ap.add_argument("--site", type=site, action="append", default=[])
    ap.add_argument("--keychain-service", default="brain-analytics")
    ap.add_argument("--replay", help="a saved response; reads no network and no Keychain")
    args = ap.parse_args()
    if args.replay:
        with open(args.replay) as f:
            saved = json.load(f)
    elif args.base_url and args.site:
        saved = fetch(args)
    else:
        ap.error("--base-url and a --site are required without --replay")
    for record in hour_records(saved):
        print(json.dumps(record))
    print(json.dumps({"cursor": stamp(max(parse(saved["start"]), floor_hour(parse(saved["now"]))))}))


if __name__ == "__main__":
    main()
