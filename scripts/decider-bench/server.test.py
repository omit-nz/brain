#!/usr/bin/env python3
"""How the bench runs llama-server and asks it, with no model and no network."""

import pathlib
import sys
import tempfile
import unittest
import unittest.mock
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import server  # noqa: E402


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


class Slots(unittest.TestCase):
    def test_a_slot_written_on_the_screen_is_not_filled(self):
        sent = []
        llama = server.Server.__new__(server.Server)
        llama.card = {"protocol": "yesno", "prompt": "<s>{situation}|{question}<a>"}
        top = [{"token": "Yes", "logprob": -0.1}]
        answer = {"completion_probabilities": [{"top_logprobs": top}]}
        llama.request = lambda path, body: sent.append(body) or answer
        llama.ask("a {question} b", "Is {situation} it?")
        self.assertEqual(sent[0]["prompt"], "<s>a {question} b|Is {situation} it?<a>")


class Runtime(unittest.TestCase):
    def test_the_server_listens_on_loopback_and_takes_its_key_from_the_environment(self):
        card = {"args": ["--ctx-size", "8"]}
        args, env = server.command("llama-server", "m.gguf", card, "cpu", 4321, "made-up-key")
        self.assertEqual(args[args.index("--host") + 1], "127.0.0.1")
        self.assertEqual(args.count("--host"), 1)
        self.assertNotIn("--api-key", args)
        self.assertFalse(any("made-up-key" in str(a) for a in args))
        self.assertEqual(env["LLAMA_API_KEY"], "made-up-key")

    def test_the_cache_is_owner_only_and_another_users_folder_is_refused(self):
        with tempfile.TemporaryDirectory() as temp:
            cache = pathlib.Path(temp) / "cache"
            cache.mkdir(mode=0o777)
            cache.chmod(0o777)
            server.private_folder(cache)
            self.assertEqual(cache.stat().st_mode & 0o777, 0o700)
            with unittest.mock.patch("os.getuid", return_value=cache.stat().st_uid + 1):
                with self.assertRaises(PermissionError):
                    server.private_folder(cache)

    def test_an_unpacked_runtime_is_never_reused(self):
        with tempfile.TemporaryDirectory() as temp:
            temp = pathlib.Path(temp)
            with zipfile.ZipFile(temp / "a.zip", "w") as packed:
                packed.writestr("bin/llama-server", "made up")
            first = server.unpack(temp / "a.zip", temp)
            (first / "bin" / "llama-server").write_text("tampered")
            second = server.unpack(temp / "a.zip", temp)
            self.assertNotEqual(first, second)
            self.assertEqual((second / "bin" / "llama-server").read_text(), "made up")


if __name__ == "__main__":
    unittest.main()
