#!/usr/bin/env python3
"""Tests for check-notices.py in a made up checkout, with a stub cargo."""

import ast
import io
import json
import os
import re
import runpy
import subprocess
import sys
import tarfile
import tempfile
import warnings
import zipfile
from pathlib import Path

SCRIPT = Path(__file__).with_name("check-notices.py")
CRATE = "  one 1.0.0  https://crates.io/crates/one/1.0.0\n"
# An archive's top folder, named here so that no line with the library's name holds a version:
# brain-repo-rules reads one there as a pin of ONNX Runtime.
TOP = "brain-9.9.9"
# As much of each licence as shows which one it is.
MIT = "Copyright (c) One\nThe above copyright notice and this permission notice shall be included in all copies\n"
APACHE = "Apache License\nVersion 2.0, January 2004\n"
BSD = "Redistributions of source code must retain this. Neither the name\n"
WTFPL = "DO WHAT THE FUCK YOU WANT TO PUBLIC LICENSE\n"
SQLCIPHER = {"sqlcipher/LICENSE-sqlcipher": BSD, "sqlcipher/LICENSE-libtomcrypt": WTFPL}
MPL = "Mozilla Public License Version 2.0\n"
NOTICE = (
    "SQLite\nONNX Runtime\nCopyright (c) Microsoft Corporation\nThe Windows library is built by omit\n"
)
OURS = {
    "NOTICE": NOTICE,
    "LICENSE": "Apache License",
    "THIRD-PARTY-CRATES.txt": f"The crates brain is built from\n\nMIT License (MIT), used by:\n{CRATE}\n{MIT}",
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


def tarred(what, entries):
    """`entries` are (name, text), or (name, type, what it links to)."""
    with tarfile.open(what, "w:gz") as pack:
        for name, *entry in entries:
            member = tarfile.TarInfo(name)
            if len(entry) == 2:
                member.type, member.linkname = entry
                pack.addfile(member)
            else:
                member.size = len(entry[0])
                pack.addfile(member, io.BytesIO(entry[0].encode()))


def files(held, kind="folder", ours=OURS, more=()):
    """`more` are entries put in an archive after `held`, or paths to link in a folder."""
    with tempfile.TemporaryDirectory() as box:
        root = Path(box, "checkout")
        put(root, ours)
        what = Path(box, {"folder": "brain-9.9.9", "tar": "brain-9.9.9.tar.gz", "mcpb": "brain-9.9.9.mcpb"}[kind])
        if kind == "folder":
            put(what, held)
            for path in more:
                (what / path).symlink_to(what / "NOTICE")
        elif kind == "mcpb":
            with zipfile.ZipFile(what, "w") as pack:
                for path, text in [*held.items(), *more]:
                    with warnings.catch_warnings():
                        warnings.simplefilter("ignore")
                        pack.writestr(path, text)
        else:
            tarred(what, [*((f"brain-9.9.9/{path}", text) for path, text in held.items()), *more])
        return run(root, "files", what)


def listed(*under, text=""):
    """The checkout's own files, with the crate named one listed under each licence, as about.hbs
    lays them out, and `text` below the last."""
    parts = "".join(f"\n{'=' * 80}\nA licence ({licence}), used by:\n\n{CRATE}\n{'-' * 80}\n" for licence in under)
    return OURS | {"THIRD-PARTY-CRATES.txt": f"The crates brain is built from\n{parts}\n{text}"}


def checkout(box, tree, ours, sources, build, model, clarified="", other=None):
    root = Path(box, "checkout").resolve()
    put(root, ours | {"about.toml": f'targets = [\n    "t",\n    "u",\n]\n{clarified}', "crates/brain/Cargo.toml": "", "crates/brain/build.rs": model})
    put(root / "registry", {"one/Cargo.toml": "", "two-src/Cargo.toml": ""})
    put(root / "registry/one", dict(sources))
    put(root / "registry/two-src", {"LICENSE": MIT.replace("One", "Two \u2014 and others")})
    put(root / "registry/sqlcipher-src", {"LICENSE": MIT, "Cargo.toml": ""} | SQLCIPHER)
    packages = [
        {"name": "brain", "version": "9.9.9", "source": None, "manifest_path": f"{root}/crates/brain/Cargo.toml"},
        {"name": "objc2", "version": "1.0.0", "source": "registry", "manifest_path": f"{root}/registry/objc2/Cargo.toml"},
        {"name": "objc2-foundation", "version": "1.0.0", "source": "registry", "manifest_path": f"{root}/registry/objc2-foundation/Cargo.toml"},
        {"name": "one", "version": "1.0.0", "source": "registry", "manifest_path": f"{root}/registry/one/Cargo.toml"},
        {"name": "sqlcipher-src", "version": "4.0.0", "source": "registry", "manifest_path": f"{root}/registry/sqlcipher-src/Cargo.toml"},
        {"name": "two-src", "version": "2.0.0", "source": "registry", "manifest_path": f"{root}/registry/two-src/Cargo.toml"},
    ]
    own = f"brain v9.9.9 ({root}/crates/brain)|Apache-2.0\n"
    other = (tree, build) if other is None else other
    for target, (normal, more) in (("t", (tree, build)), ("u", other)):
        put(root / "bin", {f"normal,no-proc-macro {target}": own + normal, f"normal,build {target}": own + normal + more})
    put(root / "bin", {"metadata": json.dumps({"packages": packages})})
    stub = root / "bin/cargo"
    stub.write_text(
        f'#!/bin/sh\ncase "$1" in\ntree) [ "$2 $3 $4 $5 $7" = "--locked -p brain -e --target" ] && cat "{root}/bin/$6 $8" ;;\n'
        f'*) cat "{root}/bin/metadata" ;;\nesac\n'
    )
    stub.chmod(0o755)
    return root


def crates(tree, ours=OURS, sources=(), build="", model="", whole=False, clarified="", other=None):
    """`tree` is what cargo tree prints, and `other` that and its build for the second target; `sources` are files in the crate named one, with their text,
    all there are when `whole`, or beside its MIT licence. `clarified` is the end of about.toml."""
    with tempfile.TemporaryDirectory() as box:
        sources = dict(sources) if whole else {"LICENSE": MIT} | dict(sources)
        root = checkout(box, tree, ours, sources, build, model, clarified, other)
        return run(root, "crates", PATH=f"{root}/bin:{os.environ['PATH']}")


def added(tree, ours, sources, build=""):
    """What `add` makes of the crates' notices in `ours`, and what `crates` then says of them."""
    with tempfile.TemporaryDirectory() as box:
        root = checkout(box, tree, ours, sources, build, "")
        path = f"{root}/bin:{os.environ['PATH']}"
        done = run(root, "add", root / "THIRD-PARTY-CRATES.txt", PATH=path)
        text = (root / "THIRD-PARTY-CRATES.txt").read_text("utf-8")
        return done, text, run(root, "crates", PATH=path)


def holds(label, true):
    passed.append(bool(true))
    print(("ok   " if passed[-1] else "FAIL ") + label)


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
refused("a LICENSE that is not is refused", files(LINUX | {"LICENSE": "Apache License x"}, "tar"), "LICENSE is not this checkout's")
passes("an archive that lists its folders passes", files(LINUX, "tar", more=[("brain-9.9.9/lib", tarfile.DIRTYPE, "")]))
passes("a .mcpb that lists its folders passes", files(MCPB, "mcpb", more=[("server/", "")]))
for name in ("msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll"):
    refused(f"{name} is refused", files(WINDOWS | {name: ""}, "tar"), f"{name} ships and no notice")
bare = OURS | {"NOTICE": NOTICE.replace("built by omit", "")}
refused(
    "a Windows library that NOTICE does not call omit's build is refused",
    files(WINDOWS | {"NOTICE": bare["NOTICE"]}, "tar", bare),
    "lib/onnxruntime.dll: NOTICE does not say",
)
for word in ("ONNX Runtime", "Copyright (c) Microsoft Corporation"):
    less = OURS | {"NOTICE": NOTICE.replace(word, "")}
    refused(f"a library with no {word!r} in NOTICE is refused", files(LINUX | {"NOTICE": less["NOTICE"]}, "tar", less), "lib/libonnxruntime.so: NOTICE does not say")
refused("ONNX Runtime's notices without it are refused", files(without(LINUX, "lib/libonnxruntime.so")), "a notice of nothing")
refused("an archive with no brain is refused", files(without(LINUX, "brain")), "there is no brain")

RUNTIME = ("lib/LICENSE", "lib/ThirdPartyNotices.txt", "lib/onnxruntime.dll", "lib/libonnxruntime.so")
for name, held, library in (
    ("Windows", WINDOWS, "lib/onnxruntime.dll"),
    ("Linux", LINUX, "lib/libonnxruntime.dylib or lib/libonnxruntime.so"),
):
    bare = {k: v for k, v in held.items() if k not in RUNTIME}
    refused(f"a {name} archive with no lib is refused", files(bare, "tar"), f"ships without {library}")
refused(
    "a Windows archive with another system's library is refused",
    files(without(WINDOWS, "lib/onnxruntime.dll") | {"lib/libonnxruntime.so": ""}, "tar"),
    "brain.exe ships without lib/onnxruntime.dll",
)

# Of two entries with one path an unpacked folder holds the last, and a reader may take either.
for kind, top in (("tar", "brain-9.9.9/"), ("mcpb", "")):
    held = LINUX if kind == "tar" else MCPB
    for name in ("NOTICE", next(k for k in held if k.endswith("brain"))):
        refused(f"{name} twice in a {kind} is refused", files(held, kind, more=[(top + name, held[name])]), f"{name} is in it more than once")
refused("a second top level folder is refused", files(LINUX, "tar", more=[("other/NOTICE", NOTICE)]), "2 top level folders")
refused("a file beside the release's folder is refused", files(LINUX, "tar", more=[("NOTICE", NOTICE)]), "2 top level folders")
for kind, name in ((tarfile.SYMTYPE, "symlink"), (tarfile.LNKTYPE, "hardlink"), (tarfile.FIFOTYPE, "pipe")):
    refused(
        f"a {name} in place of a library is refused",
        files(without(LINUX, "lib/libonnxruntime.so"), "tar", more=[(f"{TOP}/lib/libonnxruntime.so", kind, f"{TOP}/brain")]),
        "lib/libonnxruntime.so is not a plain file",
    )
    refused(
        f"a {name} in place of a notice is refused",
        files(without(LINUX, "NOTICE"), "tar", more=[("brain-9.9.9/NOTICE", kind, "nowhere")]),
        "NOTICE is not a plain file",
    )
link = zipfile.ZipInfo("server/brain")
link.external_attr = 0o120755 << 16
refused("a symlink in a .mcpb is refused", files(without(MCPB, "server/brain"), "mcpb", more=[(link, "/bin/sh")]), "server/brain is not a plain file")
refused("a symlink in a folder is refused", files(without(LINUX, "brain"), more=["brain"]), "brain is not a plain file")

# The Python that macOS brings is 3.9: no match, and no tomllib.
try:
    parsed = ast.parse(SCRIPT.read_text(), feature_version=(3, 9))
    imported = {name.name for node in ast.walk(parsed) if isinstance(node, ast.Import) for name in node.names}
    imported |= {node.module for node in ast.walk(parsed) if isinstance(node, ast.ImportFrom)}
    passed.append("tomllib" not in imported)
except SyntaxError:
    passed.append(False)
print(("ok   " if passed[-1] else "FAIL ") + "it runs with the Python macOS brings")

ONE = "one v1.0.0|MIT\n"
passes("a crate the notices list passes", crates(ONE))
# What cargo tree prints for a crate with a license-file and no licence field.
refused("a crate with no licence field is refused", crates("one v1.0.0|\n"), "not what an empty licence field asks")
TWO = "two v2.0.0|MIT\n"
refused("a crate only the second target has is refused", crates(ONE, other=(ONE + TWO, "")), "two 2.0.0 (MIT) is compiled in")
refused("a source crate only its build uses is refused", crates(ONE, other=(ONE, "two-src v2.0.0|MIT\n")), "two-src 2.0.0 (MIT) is compiled in")
refused("a crate only the first has is refused", crates(ONE + TWO, other=(ONE, "")), "two 2.0.0 (MIT) is compiled in")
refused("a crate they do not list is refused", crates(ONE + "two v2.0.0|MIT\n"), "two 2.0.0 (MIT) is compiled in")
refused("another version of a listed crate is refused", crates("one v1.0.1|MIT\n"), "one 1.0.1 (MIT) is compiled in")
refused("a crate from git is refused as any other", crates("two v2.0.0 (https://x)|MIT\n"), "two 2.0.0")
refused("a tree with no crate is refused", crates(""), "names no crate")
SOURCE = "https://crates.io/crates/one/1.0.0"
for says, under in (
    ("MPL-2.0", ["MPL-2.0"]),
    ("MIT OR MPL-2.0", ["MPL-2.0"]),
    ("MPL-2.0 AND (MIT OR Apache-2.0)", ["MPL-2.0", "MIT"]),
    ("(MIT OR Apache-2.0) AND MPL-2.0", ["MPL-2.0", "MIT"]),
):
    one = {"LICENSE-MPL": MPL, "LICENSE-MIT": MIT}
    ours = listed(*under, text=MPL + MIT)
    refused(f"{says} taken with the MPL and no source named is refused", crates(f"one v1.0.0|{says}\n", ours, one, whole=True), SOURCE)
    passes(f"{says} with its source named passes", crates(f"one v1.0.0|{says}\n", ours | {"NOTICE": NOTICE + SOURCE}, one, whole=True))
passes("an MPL crate taken under MIT passes", crates("one v1.0.0|MIT OR MPL-2.0\n"))
refused("a licence that is not all it asks is refused", crates("one v1.0.0|MIT AND ISC\n"), "is not what MIT AND ISC asks")
refused("C no notice is named for is refused", crates(ONE, sources={"vendor/x.c": ""}), "holds C or C++")
for name in ("x.hpp", "x.hh", "x.hxx", "x.h", "x.HPP", "x.cc", "x.cpp", "x.cxx", "x.s", "x.S", "x.asm"):
    refused(f"a library that is {name} alone is refused", crates(ONE, sources={f"include/{name}": ""}), "holds C or C++")
for name in ("tests", "test", "benches", "examples", "compare", "perl"):
    passes(f"C in a crate's {name} passes", crates(ONE, sources={f"{name}/x.c": ""}))
refused("a source crate only a build uses is refused", crates(ONE, build="two-src v2.0.0|MIT\n"), "two-src 2.0.0 (MIT) is compiled in")
passes("a build tool passes", crates(ONE, build="cc v2.0.0|MIT\n"))
model = "https://huggingface.co/who/model/resolve/abc"
refused("a model NOTICE does not name is refused", crates(ONE, model=model), "who/model")
passes("a model it names passes", crates(ONE, OURS | {"NOTICE": NOTICE + "who/model"}, model=model))
part = {"src/tables/LICENSE-PART": "Copyright (c)\n  The Part"}
refused("a licence inside a crate that the notices do not hold is refused", crates(ONE, sources=part), "src/tables/LICENSE-PART")
passes("a licence inside a crate that they hold passes", crates(ONE, listed("MIT", text=MIT + "Copyright (c) The Part"), part))
passes("the crate's own licence inside it again passes", crates(ONE, sources={"src/LICENSE": MIT}))
two = {"LICENSE": MIT + "and for some of it\nCopyright (c) The Part"}
refused("a crate's own licence that the notices do not hold is refused", crates(ONE, sources=two), "its LICENSE")
passes("a crate's own licence that they hold passes", crates(ONE, listed("MIT", text=two["LICENSE"]), two))

# Under a choice the files of the licences not taken may be left out, and nothing else.
for choice in ("MIT OR Apache-2.0", "MIT/Apache-2.0", "(MIT OR Apache-2.0) AND MIT"):
    tree = f"one v1.0.0|{choice}\n"
    both = {"LICENSE-MIT": MIT, "LICENSE-APACHE": APACHE}
    passes(f"the file of the licence not taken of {choice} may be left out", crates(tree, sources=both, whole=True))
    for name, text in (
        ("NOTICE", "One, by its authors"),
        ("ThirdPartyNotices.txt", "Copyright (c) Another"),
        ("THIRD_PARTY", "Copyright (c) Another"),
        ("LICENSE-THIRD-PARTY", APACHE + "Copyright (c) Another"),
        ("COPYRIGHT", "Copyright (c) Another"),
        ("LICENSE-ANOTHER", APACHE),
        ("LICENSE", "Its table is another's"),
    ):
        refused(f"its {name} may not, under {choice}", crates(tree, sources=both | {name: text}, whole=True), f"does not hold its {name}:")
        passes(f"its {name} held passes, under {choice}", crates(tree, listed("MIT", text=MIT + text), both | {name: text}, whole=True))
    refused(f"a file of the licence taken of {choice} may not", crates(tree, listed("MIT", text="another's"), both, whole=True), "does not hold its LICENSE-MIT:")
    refused(f"the licence taken of {choice} with no file is refused", crates(tree, sources={"LICENSE-APACHE": APACHE}, whole=True), "it has no file of MIT, the licence taken")
refused("a crate with no licence file is refused", crates(ONE, sources={}, whole=True), "it has no file of MIT, the licence taken")
# Each licence taken is asked for: one of two is not enough, and one unknown here is no pass.
half = "one v1.0.0|MIT AND ISC\n"
ISC = "Permission to use for any purpose with or without fee is hereby granted, provided that\n"
refused("half of MIT AND ISC with no text is refused", crates(half, listed("MIT", "ISC", text=MIT)), "it has no file of ISC")
passes("both halves, each with a file, pass", crates(half, listed("MIT", "ISC", text=MIT + ISC), {"LICENSE-ISC": ISC}))
cut = {"src/queue.rs": "/* Permission to use for any purpose with or without fee\n * is hereby granted, provided that\n */"}
said = "/* Permission to use for any purpose with or without fee\n * is hereby granted, provided that"
clarify = '[one.clarify]\nlicense = "ISC"\n[[one.clarify.files]]\npath = "src/queue.rs"\nlicense = "ISC"\n'
isc = "one v1.0.0|ISC\n"
passes("a licence cut from the source about.toml names passes", crates(isc, listed("ISC", text=said), cut, whole=True, clarified=clarify))
refused("a licence cut from source it does not name is refused", crates(isc, listed("ISC", text=said), cut, whole=True), "it has no file of ISC")
refused("a named file without the licence is refused", crates(isc, listed("ISC", text="mod"), {"src/queue.rs": "mod"}, whole=True, clarified=clarify), "it has no file of ISC")
refused("a text that is not in the named file is refused", crates(isc, listed("ISC", text=ISC), {"src/queue.rs": "mod"}, whole=True, clarified=clarify), "it has no file of ISC")
carried = f"\n{'=' * 80}\nAlso carried, by:\n  one 1.0.0  LICENSE\n{'-' * 80}\n\n{MIT}"
for order, does in ((("MIT", "ISC"), passes), (("ISC", "MIT"), lambda *a: refused(*a, "it has no file of ISC"))):
    does(
        f"a text of the ISC listed under {order[-1]}, {'passes' if does is passes else 'is refused'}",
        crates(half, listed(*order, text=said + carried), cut, clarified=clarify),
    )

# A licence of what a crate carries is not the crate's own, held or not.
for name in ("vendor/foo/LICENSE", "THIRD-PARTY-LICENSE", "NOTICE"):
    for below in ("", "x"):
        refused(
            f"a crate under MIT with {name} alone is refused, {'with' if below else 'with no'} more in it",
            crates(ONE, listed("MIT", text=MIT + below), {name: MIT + below}, whole=True),
            "it has no file of MIT",
        )
passes("vendor/foo/LICENSE held beside the crate's own passes", crates(ONE, listed("MIT", text=MIT + "Copyright (c) Foo"), {"vendor/foo/LICENSE": MIT + "Copyright (c) Foo", "LICENSE": MIT}, whole=True))
refused("and not held is refused", crates(ONE, sources={"vendor/foo/LICENSE": MIT + "Copyright (c) Foo"}), "does not hold its vendor/foo/LICENSE")
nested = clarify.replace("src/queue.rs", "vendor/foo/LICENSE")
passes("a file below the root that about.toml names passes", crates(isc, listed("ISC", text=ISC), {"vendor/foo/LICENSE": ISC}, whole=True, clarified=nested))

# SQLite's blessing has no file, so NOTICE says it.
under = "BSD-3-Clause AND MIT AND WTFPL AND blessing"
cipher = f"\n{'=' * 80}\nSource code ({under}), used by:\n  sqlcipher-src 4.0.0  https://crates.io/crates/sqlcipher-src/4.0.0\n\n{MIT}{BSD}{WTFPL}"
ours = OURS | {"THIRD-PARTY-CRATES.txt": OURS["THIRD-PARTY-CRATES.txt"] + cipher}
blessed = NOTICE + "public domain (https://www.sqlite.org/copyright.html)"
built = f"sqlcipher-src v4.0.0|{under}\n"
passes("SQLite's blessing in NOTICE passes", crates(ONE, ours | {"NOTICE": blessed}, build=built))
refused("SQLite's blessing not in NOTICE is refused", crates(ONE, ours, build=built), "sqlcipher-src 4.0.0: NOTICE does not say 'public domain")
refused("a text that is not the crate's own is no file of it", crates("one v1.0.0|ISC\n", listed("ISC", text=ISC), {}, whole=True), "it has no file of ISC")
for unknown in ("NCSA", "blessing"):
    refused(
        f"{unknown}, which has no words here, is refused",
        crates(f"one v1.0.0|MIT AND {unknown}\n", listed("MIT", unknown, text=MIT)),
        f"taken under {unknown}, which has no words",
    )
DFS = "UNICODE, INC. LICENSE AGREEMENT - DATA FILES AND SOFTWARE\n"
passes("Unicode-DFS-2016 with its file passes", crates("one v1.0.0|Unicode-DFS-2016\n", listed("Unicode-DFS-2016", text=DFS), {"LICENSE": DFS}, whole=True))
refused("Unicode-DFS-2016 without it is refused", crates("one v1.0.0|MIT AND Unicode-DFS-2016\n", listed("MIT", "Unicode-DFS-2016", text=MIT)), "it has no file of Unicode-DFS-2016")
# Every licence about.toml accepts has words, or a crate under it could never pass.
accepted = re.search(r"^accepted = \[(.*?)\]", SCRIPT.parent.parent.joinpath("about.toml").read_text(), re.M | re.S)[1]
known = next(ast.literal_eval(n.value) for n in parsed.body if isinstance(n, ast.Assign) and n.targets[0].id == "SAYS")
passed.append(set(re.findall(r'"([^"]+)"', accepted)) <= known.keys())
print(("ok   " if passed[-1] else "FAIL ") + "every licence about.toml accepts has its words")
passes("a licence of a crate's tests passes", crates(ONE, sources={"tests/x/LICENSE": "The tests'"}))
for name in ("license.rs", "license.pm", "license.py", "license.sh"):
    passes(f"source named {name} passes", crates(ONE, sources={f"src/{name}": "mod"}))

# What the made up checkout above does not reach is asked of the script's own functions.
script = runpy.run_path(str(SCRIPT))
NATIVE = {
    "aws-lc-sys": ["AWS Libcrypto (AWS-LC)", "the fiat-crypto authors"],
    "esaxx-rs": ["Yuta Mori", "Daisuke Okanohara"],
    "libsqlite3-sys": ["SQLite"],
    "openssl-src": ["the OpenSSL Project Authors"],
    "openssl-sys": ["the OpenSSL Project Authors"],
    "sqlcipher-src": ["ZETETIC LLC"],
}
with tempfile.TemporaryDirectory() as box:
    put(Path(box), {"x.c": ""})
    for name, words in NATIVE.items():
        file = "THIRD-PARTY-CRATES.txt" if name in ("aws-lc-sys", "esaxx-rs") else "NOTICE"
        for word in words:
            held = {file: " ".join(w for w in words if w != word)}
            holds(f"{name} without {word!r} is refused", script["native"](name, Path(box), held) == [f"{file} does not say {word!r}"])
        holds(f"{name} with its notice passes", script["native"](name, Path(box), {file: " ".join(words)}) == [])


def bare(name, under="Apache-2.0", needed=()):
    return script["unsaid"](name, Path("x"), {under}, dict(needed), [], {}, {})


for name in (
    "objc2-app-kit",
    "objc2-application-services",
    "objc2-core-foundation",
    "objc2-core-graphics",
    "objc2-core-services",
):
    holds(f"{name}, published with no licence file, passes", not bare(name))
holds("another crate with none is refused", bare("one"))
holds("one of them taken under another licence is refused", bare("objc2-core-services", "MIT"))
holds("one of them that now has a file is read as any other", bare("objc2-core-services", needed={Path("x/NOTICE"): "x"}))
# MIT's text names a holder, and these publish no file and no line that does, so NOTICE names both: who
# wrote the crates they began as, and who upstream names now.
AUTHOR = "Copyright (c) Steven Sheldon. Copyright 2026 Mads Marquart."
for name in ("objc2", "objc2-encode", "objc2-foundation"):
    for notice, want, label in (
        (AUTHOR, [], "passes with its author in NOTICE"),
        ("", [f"NOTICE does not say {AUTHOR!r}"], "with no author in NOTICE is refused"),
    ):
        wrong = script["unsaid"](name, Path("x"), {"MIT"}, {}, [], {"NOTICE": notice}, {})
        holds(f"{name}, under MIT with no file, {label}", wrong == want)
holds("this checkout's NOTICE names their author", AUTHOR in (SCRIPT.parent.parent / "NOTICE").read_text("utf-8"))
holds("a licence with an exception is that licence", script["ways"]("MIT WITH x AND ISC") == [{"MIT", "ISC"}])
holds("NOTICE does not name LibTomCrypt, which is not compiled in", "tomcrypt" not in (SCRIPT.parent.parent / "NOTICE").read_text().lower())
header = (SCRIPT.parent.parent / "about.hbs").read_text().splitlines()[0]
holds("the crates' notices do not call every crate compiled in", (script["CRATES"], header.split(",")[0]) in script["BRAIN"] and "compiled into" not in header)

# The crates compiled in are asked of about.toml's targets alone.
about, release = (SCRIPT.parent.parent.joinpath(f).read_text("utf-8") for f in ("about.toml", ".github/workflows/release.yml"))
targets = set(re.findall(r'"([^"]+)"', re.search(r"^targets = \[(.*?)\]", about, re.M | re.S)[1]))
released = set(re.findall(r"target=([\w-]+); exe=", release))
holds("about.toml names every target a release is built for", targets == released)
refused("a listing that links to another crate is refused", crates(ONE, OURS | {"THIRD-PARTY-CRATES.txt": OURS["THIRD-PARTY-CRATES.txt"].replace("crates/one", "crates/other")}), "one 1.0.0 (MIT) is compiled in")
passes("two crates under one licence are both listed", crates(ONE + TWO, OURS | {"THIRD-PARTY-CRATES.txt": OURS["THIRD-PARTY-CRATES.txt"].replace(CRATE, CRATE + "  two 2.0.0  https://crates.io/crates/two/2.0.0\n")}))
refused("a checkout with no NOTICE is refused", crates(ONE, without(OURS, "NOTICE"), model=model), "NOTICE does not say 'who/model'")
refused("a model another crate fetches is refused", crates(ONE, sources={"build.rs": model}), "one builds in who/model")
passes("a file that by its name is no licence need not be held", crates(ONE, sources={"README.md": "How to use it"}))
# Both licences are asked of the one file, so a reader that takes either alone fails on the other.
ZLIB = "provided 'as-is', without any express or implied\n"
both = nested.replace('license = "ISC"', 'license = "Zlib AND ISC"')
passes("a file named for two licences is read for both", crates("one v1.0.0|Zlib AND ISC\n", listed("Zlib", "ISC", text=ISC + ZLIB), {"vendor/foo/LICENSE": ISC + ZLIB}, whole=True, clarified=both))
passes("a folder named licenses passes", crates(ONE, sources={"licenses/x.txt": ""}))
passes("the licence not taken may be left out inside the crate too", crates("one v1.0.0|MIT OR Apache-2.0\n", sources={"LICENSE-APACHE": APACHE, "src/LICENSE-APACHE": APACHE}))
gone = clarify.replace("src/queue.rs", "src/gone.rs")
refused("a named file that is gone is refused", crates(isc, listed("ISC", text=said), cut, whole=True, clarified=gone), "it has no file of ISC")
passes("a second named file is read", crates(isc, listed("ISC", text=said), cut, whole=True, clarified=gone + clarify))

done, text, then = added(ONE, OURS, {"LICENSE": MIT, "NOTICE": "One, by its authors"}, "two-src v2.0.0|MIT\n")
passes("what cargo-about leaves out is added", done)
passes("and the notices then pass, a long dash or not", then)
passed.append(all(text.count(w) == 1 for w in ("  two-src 2.0.0  https://crates.io/crates/two-src/2.0.0\n", "  one 1.0.0  NOTICE\n", "One, by its authors", MIT)))
print(("ok   " if passed[-1] else "FAIL ") + "each is there once")
# cargo-about writes MIT's template where a crate has no file. It goes where NOTICE names the author
# instead, and stays, to be refused, where any other crate is listed with them.
template = "Copyright (c) <year> <copyright holders>\n"
for also, label in (((), "of the crates NOTICE names"), (("two",),  "shared with another crate")):
    used = "".join(f"  {n} 1.0.0  https://crates.io/crates/{n}/1.0.0\n" for n in ("objc2", "objc2-foundation", *also))
    part = f"\n{'=' * 80}\nMIT License (MIT), used by:\n{used}{'-' * 80}\n\n{template}\n{MIT}"
    ours = OURS | {"THIRD-PARTY-CRATES.txt": OURS["THIRD-PARTY-CRATES.txt"] + part, "NOTICE": NOTICE + AUTHOR}
    tree = ONE + "".join(f"{n} v1.0.0|MIT\n" for n in ("objc2", "objc2-foundation", *also))
    done, text, then = added(tree, ours, {"LICENSE": MIT})
    passes(f"add runs over a section {label}", done)
    if also:
        holds(f"the template of a section {label} is kept", template in text)
        refused(f"and a section {label} is refused", then, "no copyright line")
    else:
        holds(f"the template of a section {label} is taken out", template not in text and "see NOTICE" in text)
        passes(f"and a section {label} passes", then)
blank = OURS | {"THIRD-PARTY-CRATES.txt": OURS["THIRD-PARTY-CRATES.txt"] + "Copyright (c) <year> <owner>"}
refused("a licence with no holder's name is refused", crates(ONE, blank), "no copyright line")
with tempfile.TemporaryDirectory() as box:
    for args in ([], ["files"], ["add"], ["add", "x", "y"], ["other", "x"]):
        refused(f"called with {args} it says how it is used", run(Path(box), *args), "Usage:")
sys.exit(0 if all(passed) else 1)
