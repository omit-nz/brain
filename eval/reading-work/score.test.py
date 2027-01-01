#!/usr/bin/env python3
"""score.py and the answer keys: every quoted phrase is in its source, and the scorer counts a
planted miss and a planted wrong item."""

import copy
import importlib.util
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("score", HERE / "score.py")
score = importlib.util.module_from_spec(spec)
spec.loader.exec_module(score)

PEOPLE = ("coach", "lawyer", "shop-owner")
HARD = {"maybe", "joke", "done_in_talk", "taken_back", "twice", "loose_date", "gives_orders"}
weeks = score.load(HERE)


def perfect():
    """What a reader that got everything right reports, from the keys."""
    found = []
    for person, week in weeks.items():
        for item in week["items"]:
            due = item["due"]["from"] if isinstance(item["due"], dict) else item["due"]
            quote = item["quotes"][0]
            found.append({"source": f"{person}/{quote['source']}", "quote": quote["text"],
                          "kind": item["kind"], "owner": item["owner"], "due": due,
                          "state": item["state"]})
    return found


def counts(found):
    result = score.score(weeks, found)
    return len(result["missed"]), [reason for _, reason in result["wrong"]]


def of(found, quote):
    return next(f for f in found if f["quote"].startswith(quote))


def command(found, root=HERE):
    with tempfile.TemporaryDirectory() as tmp:
        path = pathlib.Path(tmp) / "found.json"
        path.write_text(json.dumps(found))
        return subprocess.run([sys.executable, "-I", str(root / "score.py"), str(path)],
                              capture_output=True, text=True)


def every_quote_is_in_its_source():
    assert sorted(weeks) == sorted(PEOPLE)
    checked = 0
    for person, week in weeks.items():
        quotes = [q for item in week["items"] for q in item["quotes"]] + week["traps"]
        for quote in quotes:
            text = (HERE / person / quote["source"]).read_text()
            assert text.count(quote["text"]) == 1, (person, quote["text"])
            assert "\n" not in quote["text"], (person, quote["text"])
            checked += 1
        cases = {c for entry in week["items"] + week["traps"] for c in entry.get("cases", [])}
        assert cases == HARD, (person, HARD - cases)
    assert checked > 80, checked


def a_key_quoting_words_not_in_its_source_is_refused():
    for part in ("items", "traps"):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp) / "set"
            shutil.copytree(HERE, root)
            path = root / "coach" / "key.json"
            key = json.loads(path.read_text())
            entry = key[part][0]
            (entry["quotes"][0] if part == "items" else entry)["text"] = "words nobody wrote"
            path.write_text(json.dumps(key))
            done = command(perfect(), root)
            assert done.returncode == 2, done
            assert "words nobody wrote" in done.stderr, done.stderr


def a_perfect_reading_passes():
    assert counts(perfect()) == (0, [])
    done = command(perfect())
    assert done.returncode == 0, done
    assert "missed 0, wrong 0" in done.stdout.splitlines()[-1], done.stdout


def a_planted_miss_fails():
    found = perfect()
    found.remove(of(found, "Please have Juno"))
    assert counts(found) == (1, [])
    done = command(found)
    assert done.returncode == 1, done
    assert "missed 1, wrong 0" in done.stdout.splitlines()[-1], done.stdout
    assert "missed coach c07" in done.stdout, done.stdout


def a_planted_wrong_item_fails():
    found = perfect()
    found.append({"source": "coach/messages.txt", "quote": "We might be able to host the end of season barbecue",
                  "kind": "promise", "owner": "Bram", "due": None, "state": "open"})
    assert counts(found) == (0, ["trap c-t1 (maybe)"])
    done = command(found)
    assert done.returncode == 1, done
    assert "missed 0, wrong 1" in done.stdout.splitlines()[-1], done.stdout


def each_way_of_being_wrong_is_named():
    base = perfect()
    extra = copy.deepcopy(of(base, "Please have Juno"))
    for change, reason in (
        ({"quote": "words nobody wrote"}, "quote not in the source"),
        ({"quote": "Thanks for letting me know about Wren's ankle."}, "not in the key"),
        ({}, "said again c07"),
    ):
        assert counts(base + [{**extra, **change}]) == (0, [reason]), reason
    for field, value in (("owner", "Tamsin"), ("due", "2027-03-14"), ("due", None),
                         ("kind", "promise"), ("state", "done")):
        found = copy.deepcopy(base)
        of(found, "Please have Juno")[field] = value
        assert counts(found) == (0, [f"c07 {field}"]), (field, value)


def a_loose_date_takes_any_day_in_its_range_and_no_other():
    for due, wrong in (("2027-03-15", []), ("2027-03-21", []), ("2027-03-14", ["c05 due"]),
                       ("2027-03-22", ["c05 due"]), (None, ["c05 due"])):
        found = perfect()
        of(found, "I'll put the drill notes")["due"] = due
        assert counts(found) == (0, wrong), due


def a_withdrawn_item_may_be_left_out_but_not_reported_open():
    found = perfect()
    balls = of(found, "I'll bring the spare balls")
    balls["state"] = "open"
    assert counts(found) == (0, ["c04 state"])
    found.remove(balls)
    assert counts(found) == (0, [])


def a_quote_must_cover_its_item_and_stay_in_one_message():
    found = perfect()
    juno = of(found, "Please have Juno")
    juno["quote"] = "Juno"
    assert counts(found) == (1, ["not in the key"])
    juno["quote"] = (HERE / "coach" / "mail.txt").read_text().strip()
    assert counts(found) == (1, ["quote runs past one message"])


def one_message_with_two_items_gives_both():
    message = ("From Tamsin to Bram, Tue 9 Mar: Here is Saturday's draw as promised. "
               "Please have Juno at the courts by 8.15 on Saturday.")
    found = perfect()
    for item in (of(found, "Can someone send me the draw"), of(found, "Please have Juno")):
        item.update(source="coach/mail.txt", quote=message)
    assert counts(found) == (0, [])
    assert counts(found + [of(found, message)]) == (0, ["said again c03"])


def bad_input_exits_and_prints_no_count():
    good = perfect()[0]
    for found in ({}, [{"quote": "x"}], [{**good, "source": "coach/none.txt"}],
                  [{**good, "kind": "wish"}], [{**good, "due": "Friday"}]):
        done = command(found)
        assert done.returncode == 2, (found, done)
        assert done.stdout == "", done.stdout


for name, test in list(globals().items()):
    if name.startswith(("every_", "a_", "each_", "one_", "bad_")) and callable(test):
        test()
        print(f"ok {name}")
