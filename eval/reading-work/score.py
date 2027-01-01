#!/usr/bin/env python3
"""Counts what a reader missed and got wrong over the made up weeks beside this file.

    score.py <found.json>

found.json is a list of items, each with source ("coach/mail.txt"), quote (words copied from it),
kind, owner, due ("YYYY-MM-DD" or null) and state. Exits 0 with nothing missed or wrong, 1
otherwise, and 2 when it cannot score: a bad key or a bad found.json.
"""

import datetime
import json
import pathlib
import sys

KINDS = ("order", "promise", "agreed")
STATES = ("open", "done", "withdrawn")
FIELDS = ("source", "quote", "kind", "owner", "due", "state")


class Bad(Exception):
    pass


def load(root):
    """Each person's key with their texts, refused unless every quoted phrase is in its source."""
    weeks = {}
    for path in sorted(pathlib.Path(root).glob("*/key.json")):
        week = json.loads(path.read_text())
        week["texts"] = {p.name: p.read_text() for p in path.parent.glob("*.txt")}
        quotes = [q for item in week["items"] for q in item["quotes"]] + week["traps"]
        for quote in quotes:
            if quote["text"] not in week["texts"].get(quote["source"], ""):
                raise Bad(f"{path.parent.name}: {quote['source']} does not say: {quote['text']}")
        weeks[path.parent.name] = week
    if not weeks:
        raise Bad(f"no key.json under {root}")
    return weeks


def span(text, quote):
    start = text.find(quote)
    return (start, start + len(quote))


def covers(found, key):
    """Whether the found span holds at least half of the key's."""
    return 2 * (min(found[1], key[1]) - max(found[0], key[0])) >= key[1] - key[0]


def day(value):
    try:
        return datetime.date.fromisoformat(value).isoformat() == value
    except (TypeError, ValueError):
        return False


def differs(found, item):
    """The fields in which a found item disagrees with the key item it quotes."""
    due, want = found["due"], item["due"]
    if isinstance(want, dict):
        due_right = due is not None and want["from"] <= due <= want["to"]
    else:
        due_right = due == want
    right = {
        "kind": found["kind"] == item["kind"],
        "owner": str(found["owner"]).casefold() == item["owner"].casefold(),
        "due": due_right,
        "state": found["state"] == item["state"],
    }
    return [name for name, ok in right.items() if not ok]


def match(edges):
    """The most found items that can each have a key item of their own: {key: found}. An edge set
    is tried before the next one, and a later one never unmatches anything."""
    held = {}
    placed = set()

    def place(f, allowed, seen):
        for k in allowed[f]:
            if k in seen:
                continue
            seen.add(k)
            if k not in held or place(held[k], allowed, seen):
                held[k] = f
                return True
        return False

    allowed = {}
    for tier in edges:
        for f, keys in tier.items():
            allowed[f] = allowed.get(f, []) + [k for k in keys if k not in allowed.get(f, [])]
        for f in allowed:
            if f not in placed and place(f, allowed, set()):
                placed.add(f)
    return held


def score(weeks, found):
    if not isinstance(found, list):
        raise Bad("found.json is not a list")
    items = {(person, item["id"]): item for person, week in weeks.items() for item in week["items"]}
    near, exact, unmatched = {}, {}, {}
    for number, one in enumerate(found):
        if not isinstance(one, dict) or any(name not in one for name in FIELDS):
            raise Bad(f"item {number} lacks one of: {', '.join(FIELDS)}")
        person, _, source = str(one["source"]).partition("/")
        week = weeks.get(person)
        if week is None or source not in week["texts"]:
            raise Bad(f"item {number}: no such source: {one['source']}")
        if one["kind"] not in KINDS or one["state"] not in STATES:
            raise Bad(f"item {number}: kind is one of {KINDS}, state one of {STATES}")
        if one["due"] is not None and not day(one["due"]):
            raise Bad(f"item {number}: due is YYYY-MM-DD or null")
        text, quote = week["texts"][source], str(one["quote"]).strip()
        if not quote or quote not in text:
            unmatched[number] = "quote not in the source"
            continue
        if "\n\n" in quote:
            unmatched[number] = "quote runs past one message"
            continue
        at = span(text, quote)
        near[number] = [
            key for key, item in items.items()
            if key[0] == person
            and any(q["source"] == source and covers(at, span(text, q["text"]))
                    for q in item["quotes"])
        ]
        exact[number] = [key for key in near[number] if not differs(one, items[key])]
        traps = [t for t in week["traps"]
                 if t["source"] == source and covers(at, span(text, t["text"]))]
        if near[number]:
            unmatched[number] = f"said again {near[number][0][1]}"
        elif traps:
            unmatched[number] = f"trap {traps[0]['id']} ({', '.join(traps[0]['cases'])})"
        else:
            unmatched[number] = "not in the key"

    held = match([exact, near])
    wrong = []
    for key, number in held.items():
        del unmatched[number]
        fields = differs(found[number], items[key])
        if fields:
            wrong.append((number, f"{key[1]} {', '.join(fields)}"))
    wrong += unmatched.items()
    missed = [key for key, item in items.items()
              if key not in held and item["state"] != "withdrawn"]
    required = sum(item["state"] != "withdrawn" for item in items.values())
    return {"required": required, "missed": missed, "wrong": sorted(wrong)}


def main(argv):
    if len(argv) != 1:
        print("usage: score.py <found.json>", file=sys.stderr)
        return 2
    try:
        weeks = load(pathlib.Path(__file__).resolve().parent)
        found = json.loads(pathlib.Path(argv[0]).read_text())
        result = score(weeks, found)
    except (Bad, OSError, ValueError) as error:
        print(f"score.py: {error}", file=sys.stderr)
        return 2
    for person, item in result["missed"]:
        print(f"missed {person} {item}")
    for number, reason in result["wrong"]:
        print(f"wrong item {number} ({found[number]['source']}): {reason}")
    print(f"required {result['required']}, found {len(found)}, "
          f"missed {len(result['missed'])}, wrong {len(result['wrong'])}")
    return 1 if result["missed"] or result["wrong"] else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
