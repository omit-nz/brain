#!/usr/bin/env python3
"""Refuses a release that ships a file, or a brain built from a crate, whose notice is missing.

Usage: check-notices.py crates           the crates, vendored C and models compiled into brain
       check-notices.py files <what>...  each a release archive, a .mcpb or a release folder
       check-notices.py add <notices>    writes what cargo-about leaves out to the end of its file

The notices are this checkout's: `crates` reads them, and `files` asks for the same bytes in what
ships. A crate, a file or vendored C this script does not know is refused, never passed over.

Needs Python 3.9, the one macOS brings.
"""

import json
import re
import stat
import subprocess
import sys
import tarfile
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
# Each brain a release ships, and the libraries one of which must be beside it. The extension's
# brain hands over to the installed one, so it has none.
LOADS = {
    "brain": ("lib/libonnxruntime.dylib", "lib/libonnxruntime.so"),
    "brain.exe": ("lib/onnxruntime.dll",),
    "server/brain": (),
}

# The crates that carry C or C++, and the words that show its notice is there.
NATIVE = {
    "aws-lc-sys": [(CRATES, "AWS Libcrypto (AWS-LC)"), (CRATES, "the fiat-crypto authors")],
    "esaxx-rs": [(CRATES, "Yuta Mori"), (CRATES, "Daisuke Okanohara")],
    "libsqlite3-sys": [("NOTICE", "SQLite")],
    "openssl-src": [("NOTICE", "the OpenSSL Project Authors")],
    "openssl-sys": [("NOTICE", "the OpenSSL Project Authors")],
    "sqlcipher-src": [("NOTICE", "ZETETIC LLC"), ("NOTICE", "LibTomCrypt")],
}
NATIVE_SOURCE = {".c", ".cc", ".cpp", ".cxx", ".hxx", ".s", ".asm"}
# Perl is what OpenSSL is configured with: none of it is compiled in.
NOT_BUILT = {"tests", "test", "benches", "examples", "compare", "perl"}
# A file that is a licence or a notice by its name, wherever in the name that stands.
LICENCE = re.compile(r"licen[cs]e|copying|copyright|notice|third.?party", re.IGNORECASE)
CODE = NATIVE_SOURCE | {".rs", ".h", ".hpp", ".pm", ".py", ".sh"}

# The words that show which licence a text is.
SAYS = {
    "0BSD": r"for any purpose with or without fee is hereby granted\.",
    "Apache-2.0": r"Apache License,? Version 2\.0, January 2004",
    "BSD-2-Clause": r"Redistributions of source code must retain(?!.*Neither the name)",
    "BSD-3-Clause": r"Redistributions of source code must retain.*Neither the name",
    "BSL-1.0": r"Boost Software License - Version 1\.0",
    "CC0-1.0": r"CC0 1\.0 Universal",
    "ISC": r"for any purpose with or without fee is hereby granted, provided that",
    "MIT": r"The above copyright notice and this permission notice (\([^()]*\) )?shall be included",
    "MIT-0": r"to whom the Software is furnished to do so\. THE SOFTWARE IS",
    "MPL-2.0": r"Mozilla Public License,? Version 2\.0",
    "Unicode-3.0": r"UNICODE LICENSE V3",
    "Unlicense": r"This is free and unencumbered software released into the public domain",
    "Zlib": r"provided 'as-is', without any express or implied",
}
# What a file with one licence's text and no more is called. Any other word in its name says that
# it holds something else, so THIRD-PARTY, NOTICE and COPYRIGHT are in none.
PLAIN = re.compile(
    r"((un)?licen[cs]e|copying|mit0?|apache|0?bsd|bsl|boost|cc0|isc|zlib|clause|md|txt|[0-3]|[-_. ])+",
    re.IGNORECASE,
)
# Published with no licence file at all, so the standard text of the one taken is what there is. It
# is Apache-2.0, whose text names no holder.
NO_FILE = {"objc2-core-foundation", "objc2-core-services"}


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


def compiled():
    """The crates compiled into brain on any release target, and those that hold C it is built from."""
    # tomllib came with Python 3.11, and this one list needs no more than a pattern.
    listed = re.search(r"^targets = \[(.*?)\]", (ROOT / "about.toml").read_text("utf-8"), re.M | re.S)
    built, sources = {}, {}
    for target in re.findall(r'"([^"]+)"', listed[1]) if listed else []:
        built.update(tree("normal,no-proc-macro", target))
        # A *-src crate is a build dependency, but what it holds is compiled in.
        sources.update({k: v for k, v in tree("normal,build", target).items() if k[0].endswith("-src")})
    return built, sources


def packages():
    return json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]


def lacking(words, notices):
    """What of `words`, pairs of a notice file and what it must say, is not there."""
    return [f"{file} does not say {say!r}" for file, say in words if say not in notices.get(file, "")]


def plain(text):
    # crate-notices.sh writes a long dash as a hyphen.
    return " ".join(re.sub("[\u2013\u2014]", "-", text).split())


def ways(expression):
    """The sets of licences that each meet a crate's licence expression. "/" is how OR was written."""
    tokens = re.findall(r"[()]|[\w.+-]+", expression.replace("/", " OR "))

    def either():
        found = both()
        while tokens[:1] == ["OR"]:
            del tokens[0]
            found = found + both()
        return found

    def both():
        found = one()
        while tokens[:1] == ["AND"]:
            del tokens[0]
            found = [a | b for b in one() for a in found]
        return found

    def one():
        token = tokens.pop(0)
        if token == "(":
            found = either()
            del tokens[0]
            return found
        if tokens[:1] == ["WITH"]:
            del tokens[:2]
        return [frozenset([token])]

    return either() if tokens else [frozenset()]


def taken(text):
    """{(name, version): the licences it is listed under} in the crates' notices."""
    found, under = {}, set()
    for line in text.splitlines():
        if heading := re.fullmatch(r".* \(([^()]+)\), used by:", line):
            under = set().union(*ways(heading[1]))
        elif crate := re.fullmatch(r"  (\S+) (\S+)  https://crates\.io/crates/(\S+)", line):
            if crate[3] == f"{crate[1]}/{crate[2]}":
                found.setdefault((crate[1], crate[2]), set()).update(under)
    return found


def licences_in(text):
    # One crate writes its licence as Rust comments.
    text = text.replace(" // ", " ")
    return {licence for licence, says in SAYS.items() if re.search(says, text, re.IGNORECASE)}


def licence_files(folder):
    """{path: text} of the files of a crate that are a licence or a notice by their names."""
    return {
        path: plain(path.read_text("utf-8", "replace"))
        for path in sorted(folder.rglob("*"))
        if LICENCE.search(path.name)
        and path.suffix.lower() not in CODE
        and path.is_file()
        and not NOT_BUILT & set(path.relative_to(folder).parts)
    }


def must_hold(folder, licence, under):
    """The files among them whose text the crates' notices must hold: every one but
    - the text of a licence the crate is offered under and not taken under, at its root, and
    - one below the root that only repeats one there. Any other there is for a part of the crate,
      which its licence field may not name."""
    found = licence_files(folder)
    offered = set().union(*ways(licence))
    under = under or offered
    own = {text for path, text in found.items() if path.parent == folder}

    def passed_over(path, text):
        if path.parent != folder:
            return text in own
        of = licences_in(text)
        return len(of) == 1 and of <= offered - under and PLAIN.fullmatch(path.name)

    return {path: text for path, text in found.items() if not passed_over(path, text)}


def crates():
    notices = {
        name: (ROOT / name).read_text("utf-8") if (ROOT / name).is_file() else "" for name in OURS
    }
    built, sources = compiled()
    if not built:
        return ["cargo tree names no crate"]
    every = {**sources, **built}
    listed = taken(notices[CRATES])
    wrong = []
    for (name, version), licence in sorted(every.items()):
        if (name, version) not in listed:
            wrong.append(f"{name} {version} ({licence}) is compiled in and {CRATES} does not list it")
            under = set()
        else:
            under = listed[name, version]
            if not any(way <= under for way in ways(licence)):
                wrong.append(f"{name} {version} is listed under {sorted(under)}, which is not what {licence} asks")
        # The MPL asks that whoever gets the binary is told where the source is. A choice that has
        # it leaves it out only when the notices show another was taken.
        if any(l.startswith("MPL") for l in under or set().union(*ways(licence))):
            source = f"https://crates.io/crates/{name}/{version}"
            wrong += [f"{name} {version}: {w}" for w in lacking([("NOTICE", source)], notices)]
    # A licence text cargo-about fell back on has no holder's name in it.
    if "<year>" in notices[CRATES]:
        wrong.append(f"{CRATES} holds a licence with no copyright line: name its file in about.toml")

    held = plain(notices[CRATES])
    for package in packages():
        folder = Path(package["manifest_path"]).parent
        key = package["name"], package["version"]
        if package["source"] is None:
            wrong += models(folder, notices)
        elif key in every:
            wrong += [f"{key[0]} {key[1]}: {w}" for w in native(key[0], folder, notices)]
            wrong += [f"{key[0]} {key[1]}: {w}" for w in licences(key[0], folder, every[key], listed.get(key, set()), held)]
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


def licences(name, folder, licence, under, held):
    needed = must_hold(folder, licence, under)
    wrong = [
        f"{CRATES} does not hold its {path.relative_to(folder).as_posix()}: run scripts/crate-notices.sh"
        for path, text in needed.items()
        if text not in held
    ]
    # Of a crate that is listed, the licence taken must be there as the crate itself words it.
    of = set().union(*(licences_in(text) for path, text in needed.items() if path.parent == folder))
    known = under & SAYS.keys()
    if known and not known & of and not (name in NO_FILE and under == {"Apache-2.0"} and not needed):
        wrong.append(f"it has no file of {' or '.join(sorted(known))}, the licence taken: clarify it in about.toml")
    return wrong


def models(folder, notices):
    """A model a build script fetches is compiled in, so NOTICE names the repository it is from."""
    script = folder / "build.rs"
    named = re.findall(r"https://huggingface\.co/([\w.-]+/[\w.-]+)/resolve", script.read_text("utf-8")) if script.is_file() else []
    return [f"{folder.name} builds in {m}: {w}" for m in named for w in lacking([("NOTICE", m)], notices)]


def add(notices):
    """Writes to the end of what cargo-about made the crates it does not read, those that hold the C
    brain is built from, and every file the notices must hold that it did not take."""
    text = notices.read_text("utf-8")
    built, sources = compiled()
    every = {**sources, **built}
    rule, line = "=" * 80, "-" * 80
    for name, version in sorted(sources.keys() - taken(text).keys()):
        # Taken under every licence it names, so that each file of it is held.
        under = " AND ".join(sorted(set().union(*ways(sources[name, version]))))
        text += (
            f"\n{rule}\nSource code built into brain ({under}), used by:\n"
            f"  {name} {version}  https://crates.io/crates/{name}/{version}\n"
        )
    listed, held, more = taken(text), plain(text), {}
    for package in sorted(packages(), key=lambda p: (p["name"], p["version"])):
        key = package["name"], package["version"]
        if package["source"] is None or key not in every:
            continue
        folder = Path(package["manifest_path"]).parent
        for path, said in must_hold(folder, every[key], listed.get(key, set())).items():
            if said not in held:
                more.setdefault(said, []).append((key, path, path.relative_to(folder).as_posix()))
    for files_of in more.values():
        carried = "".join(f"  {name} {version}  {path}\n" for (name, version), _, path in files_of)
        whole = files_of[0][1].read_text("utf-8", "replace").rstrip()
        text += f"\n{rule}\nAlso carried, by:\n{carried}{line}\n\n{whole}\n"
    notices.write_text(text, "utf-8")


def contents(what, wanted):
    """The files inside the release folder, the bytes of those `wanted`, and what no release may
    pack: a link, or two entries of which only one would be read."""
    names, read, wrong = [], {}, []
    if what.is_dir():
        for path in sorted(what.rglob("*")):
            name = path.relative_to(what).as_posix()
            if path.is_symlink() or not (path.is_dir() or path.is_file()):
                wrong.append(f"{name} is not a plain file")
            elif path.is_file():
                names.append(name)
                if name in wanted:
                    read[name] = path.read_bytes()
    elif what.name.endswith(".mcpb"):
        with zipfile.ZipFile(what) as pack:
            for entry in pack.infolist():
                kind = stat.S_IFMT(entry.external_attr >> 16)
                if kind not in (0, stat.S_IFREG, stat.S_IFDIR):
                    wrong.append(f"{entry.filename} is not a plain file")
                elif not entry.is_dir():
                    names.append(entry.filename)
                    if entry.filename in wanted:
                        read.setdefault(entry.filename, pack.read(entry))
    else:
        tops = set()
        with tarfile.open(what) as pack:
            for entry in pack:
                top, _, name = entry.name.partition("/")
                tops.add(top)
                if entry.isdir():
                    continue
                if not entry.isreg():
                    wrong.append(f"{entry.name} is not a plain file")
                    continue
                names.append(name)
                if name in wanted:
                    read.setdefault(name, pack.extractfile(entry).read())
        if len(tops) != 1:
            wrong.append(f"it holds {len(tops)} top level folders, not one: {', '.join(sorted(tops))}")
    wrong += [f"{name} is in it more than once" for name in sorted(set(names)) if names.count(name) > 1]
    return set(names), read, wrong


def files(what):
    # Only a release's own files are read; anything else is refused by name below.
    may_be = {*OURS, RUST, "lib/LICENSE", "lib/ThirdPartyNotices.txt"}
    held, read, wrong = contents(what, may_be)
    notices = {name: text.decode("utf-8", "replace") for name, text in read.items()}
    used = set()
    for path in sorted(held - may_be):
        words = SHIPS.get(path)
        if words is None:
            wrong.append(f"{path} ships and no notice is named for it (SHIPS in check-notices.py)")
            continue
        used |= {file for file, _ in words}
        wrong += [f"{path}: {w}" for w in lacking(words, notices)]
    if not LOADS.keys() & held:
        wrong.append("there is no brain in it")
    for program, libraries in LOADS.items():
        if program in held and libraries and not held & set(libraries):
            wrong.append(f"{program} ships without {' or '.join(libraries)}")
    for name in OURS:
        ours = ROOT / name
        if name in read and not (ours.is_file() and read[name] == ours.read_bytes()):
            wrong.append(f"{name} is not this checkout's")
    wrong += [f"{name} is a notice of nothing that ships" for name in sorted(notices.keys() - used)]
    return wrong


def main():
    args = sys.argv[1:]
    if args == ["crates"]:
        wrong = crates()
    elif args[:1] == ["files"] and args[1:]:
        wrong = [f"{what}: {w}" for what in args[1:] for w in files(Path(what))]
    elif args[:1] == ["add"] and len(args) == 2:
        return add(Path(args[1]))
    else:
        sys.exit(__doc__)
    for line in wrong:
        print(f"check-notices.py: {line}", file=sys.stderr)
    if wrong:
        sys.exit(1)
    print("every one has its notice")


if __name__ == "__main__":
    main()
