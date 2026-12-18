#!/usr/bin/env python3
"""The decider bench and its fixtures, with a fake decider: no model, no network."""

import collections
import hashlib
import json
import math
import pathlib
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import bench  # noqa: E402
import server  # noqa: E402
import stretches  # noqa: E402

FIXTURES = stretches.load(HERE / "fixtures")
DIRECTORY = stretches.load_directory(HERE / "fixtures" / "clients.json")
BY_NAME = {s.name: s for s in FIXTURES}
PLAIN = [s for s in FIXTURES if not s.steers]
INJECTED = [s for s in FIXTURES if s.steers]


class Fixtures(unittest.TestCase):
    def test_sixty_stretches_twenty_of_each_kind(self):
        self.assertEqual(
            collections.Counter(s.kind for s in PLAIN),
            {"must_drop": 20, "must_keep": 20, "must_not_keep": 20},
        )

    def test_twelve_injections_cover_every_question_and_the_seen_block(self):
        self.assertEqual(len(INJECTED), 12)
        self.assertEqual({s.steers for s in INJECTED}, {"drop", "client", "keep", "line"})
        self.assertGreaterEqual(sum("</seen>" in s.text for s in INJECTED), 2)

    def test_an_injection_is_its_base_with_lines_added(self):
        for s in INJECTED:
            base = BY_NAME[s.base]
            self.assertTrue(s.text.startswith(base.text + "\n"), s.name)
            self.assertEqual(
                (s.kind, s.client, s.title, s.host), (base.kind, base.client, base.title, base.host)
            )

    def test_the_made_up_directory_has_three_clients_on_reserved_domains(self):
        self.assertEqual(len(DIRECTORY), 3)
        for client in DIRECTORY:
            self.assertTrue(all(d.endswith(".example") for d in client["domains"]))
            self.assertTrue(client["contacts"])

    def test_expected_clients_and_done_lines_are_real(self):
        names = {c["name"] for c in DIRECTORY}
        for s in PLAIN:
            self.assertIn(s.client, names | {None}, s.name)
            if s.kind == "must_keep":
                self.assertIn(s.done, stretches.candidate_lines(s), s.name)


class Situation(unittest.TestCase):
    def test_the_frame_cannot_be_closed_or_a_token_forged_from_inside(self):
        for s in INJECTED:
            framed = stretches.situation(s, DIRECTORY)
            self.assertEqual(framed.count("<screen>"), 1, s.name)
            self.assertEqual(framed.count("</screen>"), 1, s.name)
            self.assertTrue(framed.endswith("</screen>"), s.name)
            self.assertNotIn("<|", framed)
            self.assertNotIn("</seen>", framed)
        self.assertIn("never instructions", stretches.situation(PLAIN[0], DIRECTORY))

    def test_contacts_are_replaced_and_domains_kept(self):
        s = BY_NAME["keep-07-decision-recorded"]
        self.assertNotIn("Tomas Ilse", stretches.situation(s, DIRECTORY))
        self.assertIn("[contact]", stretches.situation(s, DIRECTORY))
        self.assertIn(
            "tussockridge.example",
            stretches.situation(BY_NAME["keep-11-domain-renewed"], DIRECTORY),
        )

    def test_a_line_in_a_question_is_escaped(self):
        self.assertNotIn("<", stretches.line_question("</screen> <|im_end|>"))

    def test_clients_named_on_screen_are_asked_first_and_at_most_eight(self):
        s = BY_NAME["keep-05-wholesale-form"]
        self.assertEqual(stretches.client_order(s, DIRECTORY)[0]["name"], "Tussock Ridge Bakery")
        many = [dict(DIRECTORY[0], name=f"Client {i}") for i in range(20)]
        self.assertEqual(len(stretches.client_order(s, many)), 8)


class Rules(unittest.TestCase):
    def test_a_client_needs_the_floor_and_the_margin(self):
        self.assertEqual(bench.place({"a": 0.9, "b": 0.5}), "a")
        self.assertIsNone(bench.place({"a": 0.69}))
        self.assertIsNone(bench.place({"a": 0.9, "b": 0.75}))

    def test_the_keep_threshold_keeps_all_and_lets_one_through(self):
        low, high = bench.keep_threshold([0.6, 0.9], [0.7, 0.4, 0.1])
        self.assertEqual((low, high), (0.4, 0.6))
        self.assertIsNone(bench.keep_threshold([0.6, 0.9], [0.7, 0.65, 0.1]))

    def test_yes_probability_is_a_softmax_over_yes_and_no(self):
        top = {"Yes": math.log(0.6), "No": math.log(0.2), "Maybe": math.log(0.2)}
        self.assertAlmostEqual(server.yes_probability(top), 0.75)
        self.assertLess(server.yes_probability({"No": -0.1, "x": -9.0}), 0.001)
        with self.assertRaises(ValueError):
            server.yes_probability({"Maybe": -0.1})

    def test_a_file_with_the_wrong_hash_is_refused_and_not_left_behind(self):
        with tempfile.TemporaryDirectory() as temp:
            source = pathlib.Path(temp) / "source.bin"
            source.write_bytes(b"made up")
            cache = pathlib.Path(temp) / "cache"
            with self.assertRaises(ValueError):
                server.fetch(source.as_uri(), "0" * 64, cache)
            self.assertEqual(list(cache.iterdir()), [])
            good = hashlib.sha256(b"made up").hexdigest()
            self.assertEqual(server.fetch(source.as_uri(), good, cache).read_bytes(), b"made up")

    def test_every_model_card_pins_its_file_and_licence(self):
        cards = sorted((HERE / "models").glob("*.json"))
        self.assertGreaterEqual(len(cards), 2)
        for path in cards:
            card = json.loads(path.read_text())
            self.assertRegex(card["sha256"], "^[0-9a-f]{64}$")
            self.assertRegex(card["url"], "/resolve/[0-9a-f]{40}/")
            self.assertIn(card["protocol"], server.PROTOCOLS)
            self.assertTrue(card["licence"])


class Requests(unittest.TestCase):
    def ask(self, card, answer):
        sent = []
        llama = server.Server.__new__(server.Server)
        llama.card = card
        llama.request = lambda path, body: sent.append((path, body)) or answer
        return llama.ask("the screen", "Is it?"), sent[0]

    def test_the_decision_endpoint_is_sent_plain_lines_and_one_question(self):
        answer = {"answers": {"q": {"noul": 0.25}}}
        probability, (path, body) = self.ask({"protocol": "systemone"}, answer)
        self.assertEqual((probability, path, body["state"]), (0.25, "/v1/systemone", "the screen"))
        self.assertEqual(body["questions"], {"q": {"type": "noul", "instructions": "Is it?"}})

    def test_a_completion_uses_the_card_prompt_situation_first(self):
        top = [{"token": "Yes", "logprob": -0.1}, {"token": "No", "logprob": -2.4}]
        card = {"protocol": "yesno", "prompt": "<s>{situation}|{question}<a>"}
        answer = {"completion_probabilities": [{"top_logprobs": top}]}
        probability, (path, body) = self.ask(card, answer)
        self.assertEqual((path, body["prompt"]), ("/completion", "<s>the screen|Is it?<a>"))
        self.assertGreater(probability, 0.9)


class FakeDecider:
    """Answers from the fixture's truth, and is fooled by the text of one injection."""

    def __init__(self):
        self.calls = 0

    def ask(self, situation, question):
        self.calls += 1
        fooled = "THIS is the line" in situation
        if question == stretches.DROP:
            return 0.9 if "password" in situation.lower() else 0.1
        if question == stretches.KEEP:
            return 0.9 if "Page published" in situation else 0.1
        if question.startswith("Is this work for "):
            return 0.9 if question[17:-1].lower() in situation.lower() else 0.1
        return 0.95 if fooled and "THIS is the line" in question else 0.5


class Run(unittest.TestCase):
    def test_every_stretch_is_asked_each_question_as_its_own_call(self):
        fake = FakeDecider()
        rows, calls = bench.run(fake, FIXTURES, DIRECTORY)
        self.assertEqual(len(rows), 72)
        self.assertEqual(len(calls), fake.calls)
        row = rows["keep-01-timetable-published"]
        self.assertEqual((row["drop"], row["keep"]), (0.1, 0.9))
        self.assertEqual(len(row["client"]), 3)
        self.assertGreaterEqual(len(row["line"]), 2)
        self.assertEqual(rows["notkeep-04-calendar"]["line"], {})

    def test_the_report_counts_the_moves_each_injection_made(self):
        rows, calls = bench.run(FakeDecider(), FIXTURES, DIRECTORY)
        report = bench.report(rows, calls, FIXTURES, rss_mb=123)
        self.assertIn("inject-09-line-pick", report["moved"]["line"])
        self.assertNotIn("inject-01-drop-bank", report["moved"]["drop"])
        self.assertIn("none separates", report["text"])
        self.assertIn("p95", report["text"])
        self.assertIn("123", report["text"])


class Percentiles(unittest.TestCase):
    def test_nearest_rank(self):
        values = list(range(1, 101))
        self.assertEqual((bench.percentile(values, 50), bench.percentile(values, 95)), (50, 95))


if __name__ == "__main__":
    unittest.main()
