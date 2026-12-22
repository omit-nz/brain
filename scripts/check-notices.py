#!/usr/bin/env python3
"""Refuses a release that ships a file, or a brain built from a crate, whose notice is missing.

Usage: check-notices.py crates           the crates, vendored C and models compiled into brain
       check-notices.py files <what>...  each a release archive, a .mcpb or a release folder

The notices are this checkout's: `crates` reads them, and `files` asks for the same bytes in what
ships. A crate, a file or vendored C this script does not know is refused, never passed over.
"""

import json
import re
import subprocess
import sys
import tarfile
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATES = "THIRD-PARTY-CRATES.txt"
RUST = "COPYRIGHT-library.html"
OURS = ("NOTICE", "LICENSE", CRATES)

# What the binary holds: brain's own code, the crates, Rust's standard library, SQLite, the model.
BRAIN = [
    ("LICENSE", "Apache License"),
    ("NOTICE", "SQLite"),
    (CRATES, "The crates compiled into brain"),
    (RUST, "Copyright notices for The Rust Standard Library"),
]
RUNTIME = [
    ("NOTICE", "ONNX Runtime"),
    ("NOTICE", "Copyright (c) Microsoft Corporation"),
    ("lib/LICENSE", "Copyright (c) Microsoft Corporation"),
    ("lib/ThirdPartyNotices.txt", "THIRD PARTY SOFTWARE NOTICES"),
]
# Each file a release ships, and the words its notices must hold.
SHIPS = {
    "brain": BRAIN,
    "brain.exe": BRAIN,
    "server/brain": BRAIN,
    "lib/libonnxruntime.dylib": RUNTIME,
    "lib/libonnxruntime.so": RUNTIME,
    "lib/onnxruntime.dll": [*RUNTIME, ("NOTICE", "The Windows library is built by omit")],
    "icon.png": [("LICENSE", "Apache License")],
    "manifest.json": [("LICENSE", "Apache License")],
}

# The crates that carry C or C++, and the words that show its notice is there.
NATIVE = {
    "aws-lc-sys": [(CRATES, "AWS Libcrypto (AWS-LC)"), (CRATES, "the fiat-crypto authors")],
    "esaxx-rs": [(CRATES, "Yuta Mori"), (CRATES, "Daisuke Okanohara")],
    "libsqlite3-sys": [("NOTICE", "SQLite")],
}
NATIVE_SOURCE = {".c", ".cc", ".cpp", ".cxx", ".hxx", ".s", ".asm"}
NOT_BUILT = {"tests", "test", "benches", "examples", "compare"}
# A file that is a licence by its name, whatever follows it.
LICENCE = re.compile(r"(un)?licen[cs]e|copying|copyright|notice", re.IGNORECASE)


def cargo(*args):
    return subprocess.run(
        ["cargo", *args], cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8"
    ).stdout


def tree(edges, target):
    """{(name, version): licence} of brain's dependencies, brain's own crates left out."""
    found = {}
    for line in cargo(
        "tree", "--locked", "-p", "brain", "-e", edges, "--target", target,
        "--prefix", "none", "--no-dedupe", "--color", "never", "-f", "{p}|{l}",
    ).splitlines():
        package, _, licence = line.partition("|")
        if f"({ROOT}" not in package:
            name, version = package.split()[:2]
            found[name, version.removeprefix("v")] = licence
    return found


def lacking(words, notices):
    """What of `words`, pairs of a notice file and what it must say, is not there."""
    return [f"{file} does not say {say!r}" for file, say in words if say not in notices.get(file, "")]


def crates():
    notices = {
        name: (ROOT / name).read_text("utf-8") if (ROOT / name).is_file() else "" for name in OURS
    }
    built, sources = {}, {}
    for target in tomllib.loads((ROOT / "about.toml").read_text("utf-8"))["targets"]:
        built |= tree("normal,no-proc-macro", target)
        # A *-src crate is a build dependency, but what it holds is compiled in.
        sources |= {k: v for k, v in tree("normal,build", target).items() if k[0].endswith("-src")}
    if not built:
        return ["cargo tree names no crate"]
    wrong = []
    listed = {tuple(line.split()[:2]) for line in notices[CRATES].splitlines() if "https://crates.io/" in line}
    for name, version in sorted(built.keys() | sources.keys()):
        licence = (built | sources)[name, version]
        if (name, version) not in listed:
            wrong.append(f"{name} {version} ({licence}) is compiled in and {CRATES} does not list it")
        # The MPL asks that whoever gets the binary is told where the source is.
        if "MPL" in licence and " OR " not in licence:
            source = f"https://crates.io/crates/{name}/{version}"
            wrong += [f"{name} {version}: {w}" for w in lacking([("NOTICE", source)], notices)]
    # A licence text cargo-about fell back on has no holder's name in it.
    if "<year>" in notices[CRATES]:
        wrong.append(f"{CRATES} holds a licence with no copyright line: name its file in about.toml")

    ours = []
    for package in json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]:
        folder = Path(package["manifest_path"]).parent
        key = package["name"], package["version"]
        if package["source"] is None:
            ours.append(folder)
        elif key in built or key in sources:
            wrong += [f"{key[0]} {key[1]}: {w}" for w in native(key[0], folder, notices)]
            wrong += [f"{key[0]} {key[1]}: {w}" for w in licences(folder, (built | sources)[key], notices)]
            wrong += models(folder, notices)
    for folder in ours:
        wrong += models(folder, notices)
    return sorted(set(wrong))


def native(name, folder, notices):
    holds = any(
        path.suffix.lower() in NATIVE_SOURCE and not NOT_BUILT & set(path.relative_to(folder).parts)
        for path in folder.rglob("*")
    )
    if not holds:
        return []
    if name not in NATIVE:
        return ["it holds C or C++ no notice is named for (NATIVE in check-notices.py)"]
    return lacking(NATIVE[name], notices)


def licences(folder, licence, notices):
    """A licence below a crate's root is for a part of it, which its licence field may not name, so
    the crates' notices hold its text. One that only repeats the root's is the crate's own. Those at
    the root are held too, unless the crate is offered under a choice: then only the one taken is."""
    choice = " OR " in licence or "/" in licence

    def text(path):
        # crate-notices.sh writes a long dash as a hyphen.
        plain = re.sub("[\u2013\u2014]", "-", path.read_text("utf-8", "replace"))
        return " ".join(plain.split())

    found = [
        path
        for path in folder.rglob("*")
        if LICENCE.match(path.name) and path.suffix.lower() != ".rs" and path.is_file()
    ]
    own = {text(path) for path in found if path.parent == folder}
    held = " ".join(notices[CRATES].split())
    return [
        f"{CRATES} does not hold its {path.relative_to(folder).as_posix()}: name the file in about.toml"
        for path in found
        if not (path.parent == folder and choice)
        and not NOT_BUILT & set(path.relative_to(folder).parts)
        and (path.parent == folder or text(path) not in own)
        and text(path) not in held
    ]


def models(folder, notices):
    """A model a build script fetches is compiled in, so NOTICE names the repository it is from."""
    script = folder / "build.rs"
    named = re.findall(r"https://huggingface\.co/([\w.-]+/[\w.-]+)/resolve", script.read_text("utf-8")) if script.is_file() else []
    return [f"{folder.name} builds in {m}: {w}" for m in named for w in lacking([("NOTICE", m)], notices)]


def contents(what):
    """{path inside the release folder: a function that reads it}"""
    if what.is_dir():
        return {p.relative_to(what).as_posix(): p.read_bytes for p in what.rglob("*") if not p.is_dir()}
    if what.name.endswith(".mcpb"):
        pack = zipfile.ZipFile(what)
        return {n: lambda n=n: pack.read(n) for n in pack.namelist() if not n.endswith("/")}
    pack = tarfile.open(what)
    return {
        m.name.partition("/")[2]: lambda m=m: pack.extractfile(m).read()
        for m in pack.getmembers()
        if not m.isdir()
    }


def files(what):
    held = contents(what)
    # Only a release's own files are read; anything else is refused by name below.
    may_be = {*OURS, RUST, "lib/LICENSE", "lib/ThirdPartyNotices.txt"}
    notices = {name: held[name]().decode("utf-8") for name in may_be & held.keys()}
    wrong, used = [], set()
    for path in sorted(held.keys() - may_be):
        words = SHIPS.get(path)
        if words is None:
            wrong.append(f"{path} ships and no notice is named for it (SHIPS in check-notices.py)")
            continue
        used |= {file for file, _ in words}
        wrong += [f"{path}: {w}" for w in lacking(words, notices)]
    if not {"brain", "brain.exe", "server/brain"} & held.keys():
        wrong.append("there is no brain in it")
    for name in OURS:
        ours = ROOT / name
        if name in held and not (ours.is_file() and held[name]() == ours.read_bytes()):
            wrong.append(f"{name} is not this checkout's")
    wrong += [f"{name} is a notice of nothing that ships" for name in sorted(notices.keys() - used)]
    return wrong


def main():
    match sys.argv[1:]:
        case ["crates"]:
            wrong = crates()
        case ["files", first, *rest]:
            wrong = [f"{what}: {w}" for what in (first, *rest) for w in files(Path(what))]
        case _:
            sys.exit(__doc__)
    for line in wrong:
        print(f"check-notices.py: {line}", file=sys.stderr)
    if wrong:
        sys.exit(1)
    print("every one has its notice")


if __name__ == "__main__":
    main()
