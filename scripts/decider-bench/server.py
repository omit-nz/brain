"""A pinned llama-server, a pinned model file, and P(yes) from it over loopback."""

import hashlib
import json
import math
import os
import pathlib
import platform
import re
import secrets
import socket
import subprocess
import tarfile
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile

BUILD = "b13368"
RELEASE = f"https://github.com/ggml-org/llama.cpp/releases/download/{BUILD}/llama-{BUILD}-bin-"
ASSETS = {
    ("Darwin", "arm64"): (
        "macos-arm64.tar.gz",
        "615d610946ca893197d29d6fe4fced29db4a65aafc06c6883617902cdf8b066c",
    ),
    ("Linux", "x86_64"): (
        "ubuntu-x64.tar.gz",
        "20bc773e5520fd593df1cd7f51d9845f4b7e565296fbda940db739727358ba83",
    ),
    ("Linux", "aarch64"): (
        "ubuntu-arm64.tar.gz",
        "d8d87879ea308f4f3e6bfcd2ed2b913e39da20d1da890958607be6aa51494580",
    ),
    ("Windows", "AMD64"): (
        "win-cpu-x64.zip",
        "6ddc1b22f4d41c191097cb1474e6ccc64d76f006c2b178cb04c61e64cddc103f",
    ),
}
PROTOCOLS = ("systemone", "yesno")
LOAD_SECONDS = 600
CALL_SECONDS = 600


def private_folder(path):
    """The folder, made if needed, readable and writable by this user alone."""
    path.mkdir(parents=True, exist_ok=True)
    if hasattr(os, "getuid"):
        if path.stat().st_uid != os.getuid():
            raise PermissionError(f"{path} belongs to another user")
        path.chmod(0o700)


def fetch(url, sha256, cache):
    """The file at `url` in `cache`, verified. A file that does not verify is removed."""
    private_folder(cache)
    path = cache / urllib.parse.unquote(url.rsplit("/", 1)[1])
    if not path.exists():
        part = path.with_name(path.name + ".part")
        with urllib.request.urlopen(url) as source, open(part, "wb") as out:
            while chunk := source.read(1 << 20):
                out.write(chunk)
        part.replace(path)
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        while chunk := file.read(1 << 20):
            digest.update(chunk)
    if digest.hexdigest() != sha256:
        path.unlink()
        raise ValueError(f"{path.name}: sha256 is {digest.hexdigest()}, wanted {sha256}")
    return path


def unpack(archive, cache):
    """A new folder holding the archive, so nothing left by an earlier run is ever executed."""
    folder = pathlib.Path(tempfile.mkdtemp(prefix=f"llama-{BUILD}-", dir=cache))
    if archive.name.endswith(".zip"):
        with zipfile.ZipFile(archive) as packed:
            packed.extractall(folder)
    else:
        with tarfile.open(archive) as packed:
            safe = {"filter": "data"} if hasattr(tarfile, "data_filter") else {}
            packed.extractall(folder, **safe)
    return folder


def binary(cache):
    """llama-server from the pinned release archive, verified and unpacked on every run."""
    name, sha256 = ASSETS[(platform.system(), platform.machine())]
    folder = unpack(fetch(RELEASE + name, sha256, cache), cache)
    wanted = "llama-server.exe" if platform.system() == "Windows" else "llama-server"
    return next(folder.rglob(wanted))


def yes_probability(top):
    """The softmax over "Yes" and "No" of the first answer token's log-probabilities.

    None when neither is among the likeliest tokens: the model did not answer.
    """
    if "Yes" not in top and "No" not in top:
        return None
    # One missing from the list is less likely than everything in it.
    floor = min(top.values()) - 10.0
    yes, no = top.get("Yes", floor), top.get("No", floor)
    return 1.0 / (1.0 + math.exp(no - yes))


def command(program, model, card, device, port, key):
    """The arguments and environment: loopback only, the key never in the arguments."""
    offload = ["--device", "none", "-ngl", "0"] if device == "cpu" else ["-ngl", "999"]
    args = [str(program), "-m", str(model), "--host", "127.0.0.1", "--port", str(port)]
    args += ["--no-ui", "--parallel", "1", "--cache-ram", "0", *offload, *card["args"]]
    return args, {**os.environ, "LLAMA_API_KEY": key}


class Server:
    """llama-server on 127.0.0.1 with a key passed in its environment, never its arguments."""

    def __init__(self, program, model, card, device, log):
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        self.card = card
        self.key = secrets.token_hex(16)
        self.url = f"http://127.0.0.1:{port}"
        self.log = log
        args, env = command(program, model, card, device, port, self.key)
        self.out = open(log, "wb")
        self.process = subprocess.Popen(args, stdout=self.out, stderr=subprocess.STDOUT, env=env)

    def __enter__(self):
        started = time.monotonic()
        while time.monotonic() - started < LOAD_SECONDS:
            if self.process.poll() is not None:
                break
            try:
                self.request("/health")
                self.load_seconds = time.monotonic() - started
                return self
            except (urllib.error.URLError, ConnectionError, TimeoutError):
                time.sleep(0.5)
        self.__exit__()
        tail = self.log.read_text(errors="replace")[-3000:]
        raise RuntimeError(f"llama-server did not come up:\n{tail}")

    def __exit__(self, *_):
        self.process.terminate()
        try:
            self.process.wait(30)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.out.close()

    def request(self, path, body=None):
        request = urllib.request.Request(
            self.url + path,
            data=None if body is None else json.dumps(body).encode(),
            headers={"Content-Type": "application/json", "Authorization": f"Bearer {self.key}"},
        )
        # A proxy set in the environment must not see a loopback call.
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        try:
            with opener.open(request, timeout=CALL_SECONDS) as response:
                return json.load(response)
        except urllib.error.HTTPError as error:
            if path == "/health":
                raise
            raise RuntimeError(f"{path}: {error.code} {error.read().decode()[:500]}") from error

    def ask(self, situation, question):
        if self.card["protocol"] == "systemone":
            answer = self.request(
                "/v1/systemone",
                {
                    "state": situation,
                    "questions": {"q": {"type": "noul", "instructions": question}},
                },
            )
            return answer["answers"]["q"]["noul"]
        # Both slots in one pass, so text that spells a slot's name is never filled in turn.
        slots = {"situation": situation, "question": question}
        prompt = re.sub(r"\{(situation|question)\}", lambda slot: slots[slot[1]], self.card["prompt"])
        answer = self.request(
            "/completion",
            {
                "prompt": prompt,
                "n_predict": 1,
                "n_probs": 200,
                "cache_prompt": True,
            },
        )
        first = answer["completion_probabilities"][0]["top_logprobs"]
        return yes_probability({t["token"]: t["logprob"] for t in first})

    def resident_mb(self):
        pid = str(self.process.pid)
        if platform.system() == "Windows":
            args = ["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"]
            line = subprocess.run(args, capture_output=True, text=True, check=True).stdout
            return int("".join(c for c in line.split('","')[-1] if c.isdigit())) // 1024
        args = ["ps", "-o", "rss=", "-p", pid]
        return int(subprocess.run(args, capture_output=True, text=True, check=True).stdout) // 1024
