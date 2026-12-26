#!/usr/bin/env python3
"""Tests for windows-runtime.py over made-up PE files that hold an import table and no code."""

import struct
import subprocess
import sys
import tempfile
from pathlib import Path

SCRIPT = Path(__file__).with_name("windows-runtime.py")
RUNTIME = ("msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll")


def pe(*needs, delayed=()):
    # One section at address 0x1000 and file offset 0x200: the two import tables, then their names.
    table = bytearray(20 * (len(needs) + 1))
    delay = bytearray(32 * (len(delayed) + 1))
    names = bytearray()

    def named(need):
        address = 0x1000 + len(table) + len(delay) + len(names)
        names.extend(need.encode() + b"\0")
        return address

    for i, need in enumerate(needs):
        struct.pack_into("<I", table, 20 * i + 12, named(need))
    for i, need in enumerate(delayed):
        struct.pack_into("<I", delay, 32 * i + 4, named(need))
    body = bytes(table + delay + names)
    head = bytearray(0x200)
    struct.pack_into("<I", head, 0x3C, 0x40)
    head[0x40:0x44] = b"PE\0\0"
    struct.pack_into("<H12xH", head, 0x46, 1, 240)
    struct.pack_into("<H", head, 0x58, 0x20B)
    struct.pack_into("<I", head, 0x58 + 112 + 8, 0x1000)
    struct.pack_into("<I", head, 0x58 + 112 + 8 * 13, 0x1000 + len(table))
    struct.pack_into("<IIII", head, 0x58 + 240 + 8, len(body), 0x1000, len(body), 0x200)
    return bytes(head) + body


def run(exe_needs, library_needs, redist=RUNTIME, delayed=(), tray_needs=()):
    with tempfile.TemporaryDirectory() as box:
        folder, source = Path(box, "brain"), Path(box, "redist")
        (folder / "lib").mkdir(parents=True)
        source.mkdir()
        (folder / "brain.exe").write_bytes(pe(*exe_needs, delayed=delayed))
        (folder / "brain-tray.exe").write_bytes(pe(*tray_needs))
        (folder / "lib" / "onnxruntime.dll").write_bytes(pe(*library_needs))
        for name in redist:
            (source / name).write_bytes(pe("KERNEL32.dll"))
        done = subprocess.run(
            [sys.executable, "-I", SCRIPT, folder, source], capture_output=True, text=True
        )
        return done, {p.name for p in folder.glob("*.dll")}


def check(label, ok):
    print(("ok   " if ok else "FAIL ") + label)
    return ok


done, beside = run(["KERNEL32.dll", "VCRUNTIME140.dll"], ["MSVCP140.dll", "VCRUNTIME140_1.dll"])
passed = [
    check("a folder whose runtime imports are all met passes", done.returncode == 0),
    check("the runtime lands beside brain.exe", beside == set(RUNTIME)),
]
done, _ = run(["VCRUNTIME140.dll"], ["VCOMP140.DLL"])
passed.append(check("a library's unmet runtime import is refused", "VCOMP140.DLL" in done.stderr))
done, _ = run(["concrt140.dll"], [])
passed.append(check("an unmet import of brain.exe is refused", "concrt140.dll" in done.stderr))
done, _ = run([], ["MSVCP140_2.dll"])
passed.append(check("an unmet msvcp import is refused", "MSVCP140_2.dll" in done.stderr))
done, _ = run([], [], delayed=["vcomp140.dll"])
passed.append(check("a delay import of vcomp140.dll is refused", "vcomp140.dll" in done.stderr))
done, _ = run(["msvcp_win.dll"], [])
passed.append(check("Windows' own msvcp_win.dll is not asked for", done.returncode == 0))
done, _ = run([], [], redist=RUNTIME[:3])
passed.append(check("a runtime folder short a file is refused", "has no vcruntime140_1.dll" in done.stderr))
done, _ = run([], [], tray_needs=["concrt140.dll"])
passed.append(check("the_install_carries_brain_tray", "brain-tray.exe needs concrt140.dll" in done.stderr))
sys.exit(0 if all(passed) else 1)
