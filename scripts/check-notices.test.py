#!/usr/bin/env python3
"""Tests for check-notices.py in a made up checkout, with a stub cargo."""

import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

SCRIPT = Path(__file__).with_name("check-notices.py")
CRATE = "  one 1.0.0  https://crates.io/crates/one/1.0.0\n"
NOTICE = (
    "SQLite\nONNX Runtime\nCopyright (c) Microsoft Corporation\nThe Windows library is built by omit\n"
)
OURS = {
    "NOTICE": NOTICE,
    "LICENSE": "Apache License",
    "THIRD-PARTY-CRATES.txt": "The crates compiled into brain\n" + CRATE,
}
HELD = OURS | {"COPYRIGHT-library.html": "Copyright notices for The Rust Standard Library"}
LINUX = HELD | {
    "brain": "",
    "lib/libonnxruntime.so": "",
    "lib/LICENSE": "Copyright (c) Microsoft Corporation",
    "lib/ThirdPartyNotices.txt": "THIRD PARTY SOFTWARE NOTICES",
}
WINDOWS = {k: v for k, v in LINUX.items() if k not in ("brain", "lib/libonnxruntime.so")} | dict.fromkeys(
    ("brain.exe", "lib/onnxruntime.dll"), ""
)
MCPB = HELD | {"server/brain": "", "icon.png": "", "manifest.json": ""}


def put(folder, held):
    for path, text in held.items():
        (folder / path).parent.mkdir(parents=True, exist_ok=True)
        (folder / path).write_text(text)


def run(root, *args, **env):
    (root / "scripts").mkdir(exist_ok=True)
    script = root / "scripts/check-notices.py"
    script.write_bytes(SCRIPT.read_bytes())
    return subprocess.run([sys.executable, "-I", script, *args], capture_output=True, text=True, env=os.environ | env)


def files(held, kind="folder", ours=OURS):
    with tempfile.TemporaryDirectory() as box:
        root = Path(box, "checkout")
        put(root, ours)
        what = Path(box, {"folder": "brain-9.9.9", "tar": "brain-9.9.9.tar.gz", "mcpb": "brain-9.9.9.mcpb"}[kind])
        if kind == "folder":
            put(what, held)
        elif kind == "mcpb":
            with zipfile.ZipFile(what, "w") as pack:
                for path, text in held.items():
                    pack.writestr(path, text)
        else:
            with tarfile.open(what, "w:gz") as pack:
                for path, text in held.items():
                    member = tarfile.TarInfo(f"brain-9.9.9/{path}")
                    member.size = len(text)
                    pack.addfile(member, io.BytesIO(text.encode()))
        return run(root, "files", what)


def crates(tree, ours=OURS, sources=(), build="", model=""):
    """`tree` is what cargo tree prints; `sources` are files in the crate named one, with their text."""
    with tempfile.TemporaryDirectory() as box:
        root = Path(box, "checkout").resolve()
        put(root, ours | {"about.toml": 'targets = ["t"]', "crates/brain/Cargo.toml": "", "crates/brain/build.rs": model})
        put(root / "registry", {"one/Cargo.toml": ""} | {f"one/{s}": text for s, text in dict(sources).items()})
        packages = [
            {"name": "brain", "version": "9.9.9", "source": None, "manifest_path": f"{root}/crates/brain/Cargo.toml"},
            {"name": "one", "version": "1.0.0", "source": "registry", "manifest_path": f"{root}/registry/one/Cargo.toml"},
        ]
        own = f"brain v9.9.9 ({root}/crates/brain)|Apache-2.0\n"
        put(root / "bin", {"normal": own + tree, "build": own + tree + build, "metadata": json.dumps({"packages": packages})})
        stub = root / "bin/cargo"
        stub.write_text(
            f'#!/bin/sh\ncase "$*" in\n*normal,build*) cat "{root}/bin/build" ;;\n'
            f'tree*) cat "{root}/bin/normal" ;;\n*) cat "{root}/bin/metadata" ;;\nesac\n'
        )
        stub.chmod(0o755)
        return run(root, "crates", PATH=f"{root}/bin:{os.environ['PATH']}")


def without(held, name):
    return {k: v for k, v in held.items() if k != name}


passed = []


def passes(label, done):
    passed.append(done.returncode == 0)
    print(("ok   " if passed[-1] else "FAIL ") + label + ("" if passed[-1] else f": {done.stderr}"))


def refused(label, done, why):
    passed.append(done.returncode == 1 and why in done.stderr)
    print(("ok   " if passed[-1] else "FAIL ") + label + ("" if passed[-1] else f": {done.returncode} {done.stderr}"))


passes("a release folder with every notice passes", files(LINUX))
passes("an archive with every notice passes", files(LINUX, "tar"))
passes("a Windows archive with every notice passes", files(WINDOWS, "tar"))
passes("a .mcpb with every notice passes", files(MCPB, "mcpb"))
for name in HELD:
    refused(f"a .mcpb without {name} is refused", files(without(MCPB, name), "mcpb"), f"{name} does not say")
for name in (*HELD, "lib/LICENSE", "lib/ThirdPartyNotices.txt"):
    refused(f"an archive without {name} is refused", files(without(LINUX, name), "tar"), f"{name} does not say")
refused("a file no notice is named for is refused", files(LINUX | {"lib/other.so": ""}, "tar"), "lib/other.so ships")
refused("a file in a hidden folder is refused", files(LINUX | {".x/y": ""}), ".x/y ships")
refused("a notice that is not the checkout's is refused", files(LINUX | {"NOTICE": NOTICE + "x"}), "not this checkout's")
for name in ("msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll"):
    refused(f"{name} is refused", files(WINDOWS | {name: ""}, "tar"), f"{name} ships and no notice")
bare = OURS | {"NOTICE": NOTICE.replace("built by omit", "")}
refused(
    "a Windows library that NOTICE does not call omit's build is refused",
    files(WINDOWS | {"NOTICE": bare["NOTICE"]}, "tar", bare),
    "lib/onnxruntime.dll: NOTICE does not say",
)
refused("ONNX Runtime's notices without it are refused", files(without(LINUX, "lib/libonnxruntime.so")), "a notice of nothing")
refused("an archive with no brain is refused", files(without(LINUX, "brain")), "there is no brain")

ONE = "one v1.0.0|MIT\n"
passes("a crate the notices list passes", crates(ONE))
refused("a crate they do not list is refused", crates(ONE + "two v2.0.0|MIT\n"), "two 2.0.0 (MIT) is compiled in")
refused("another version of a listed crate is refused", crates("one v1.0.1|MIT\n"), "one 1.0.1 (MIT) is compiled in")
refused("a crate from git is refused as any other", crates("two v2.0.0 (https://x)|MIT\n"), "two 2.0.0")
refused("a tree with no crate is refused", crates(""), "names no crate")
refused("an MPL crate with no source named is refused", crates("one v1.0.0|MPL-2.0\n"), "https://crates.io/crates/one/1.0.0")
passes("an MPL crate offered under MIT too passes", crates("one v1.0.0|MIT OR MPL-2.0\n"))
refused("C no notice is named for is refused", crates(ONE, sources={"vendor/x.c": ""}), "holds C or C++")
passes("C in a crate's tests passes", crates(ONE, sources={"tests/x.c": ""}))
refused("a source crate only a build uses is refused", crates(ONE, build="two-src v2.0.0|MIT\n"), "two-src 2.0.0")
passes("a build tool passes", crates(ONE, build="cc v2.0.0|MIT\n"))
model = "https://huggingface.co/who/model/resolve/abc"
refused("a model NOTICE does not name is refused", crates(ONE, model=model), "who/model")
passes("a model it names passes", crates(ONE, OURS | {"NOTICE": NOTICE + "who/model"}, model=model))
part = {"LICENSE": "", "src/tables/LICENSE-PART": "Copyright (c)\n  The Part"}
refused("a licence inside a crate that the notices do not hold is refused", crates(ONE, sources=part), "src/tables/LICENSE-PART")
whole = OURS | {"THIRD-PARTY-CRATES.txt": OURS["THIRD-PARTY-CRATES.txt"] + "Copyright (c) The Part\n"}
passes("a licence inside a crate that they hold passes", crates(ONE, whole, part))
passes("the crate's own licence inside it again passes", crates(sources=part | {"LICENSE": part["src/tables/LICENSE-PART"]}, tree="one v1.0.0|MIT OR ISC\n"))
two = {"LICENSE": "Apache License, and for some of it\nCopyright (c) The Part"}
refused("a crate's own licence that the notices do not hold is refused", crates(ONE, sources=two), "its LICENSE")
passes("a crate's own licence that they hold passes", crates(ONE, OURS | {"THIRD-PARTY-CRATES.txt": OURS["THIRD-PARTY-CRATES.txt"] + two["LICENSE"]}, two))
for choice in ("MIT OR ISC", "MIT/ISC"):
    passes(f"a licence not taken of {choice} passes", crates(f"one v1.0.0|{choice}\n", sources=two))
passes("a licence of a crate's tests passes", crates(ONE, sources={"tests/x/LICENSE": "The tests'"}))
passes("source named as a licence passes", crates(ONE, sources={"src/license.rs": "mod"}))
blank = OURS | {"THIRD-PARTY-CRATES.txt": OURS["THIRD-PARTY-CRATES.txt"] + "Copyright (c) <year> <owner>"}
refused("a licence with no holder's name is refused", crates(ONE, blank), "no copyright line")
sys.exit(0 if all(passed) else 1)
