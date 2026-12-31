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


def run(exe=(), library=(), delayed=(), beside=()):
    with tempfile.TemporaryDirectory() as box:
        folder = Path(box, "brain")
        (folder / "lib").mkdir(parents=True)
        (folder / "brain.exe").write_bytes(pe("KERNEL32.dll", *exe, delayed=delayed))
        (folder / "lib/onnxruntime.dll").write_bytes(pe("KERNEL32.dll", *library))
        for name in beside:
            (folder / name).write_bytes(pe("KERNEL32.dll"))
        return check_folder(folder)


def check_folder(folder):
    return subprocess.run([sys.executable, "-I", SCRIPT, folder], capture_output=True, text=True)


passed = []


def check(label, ok):
    passed.append(ok)
    print(("ok   " if ok else "FAIL ") + label)


def refused(label, done, *why):
    check(label, done.returncode == 1 and all(w in done.stderr for w in why))


done = run(["api-ms-win-crt-runtime-l1-1-0.dll", "WS2_32.dll", "ntdll.dll"], ["SETUPAPI.dll", "dxgi.dll"])
check("a folder that loads only what Windows brings passes", done.returncode == 0)
# What reading the screen loads: windows, the session, UI Automation and its strings.
screen = ["combase.dll", "OLEAUT32.dll", "propsys.dll", "RPCRT4.dll", "USER32.dll", "WTSAPI32.dll"]
check("a brain.exe that reads the screen passes", run(screen).returncode == 0)
# `brain open` asks Windows which program opens a web page.
check("a brain.exe that opens a page passes", run(["SHLWAPI.dll"]).returncode == 0)
refused("the C runtime of an older Windows is refused", run(["msvcrt.dll"]), "brain.exe loads msvcrt.dll")
for name in RUNTIME:
    refused(f"brain.exe loading {name} is refused", run([name]), f"brain.exe loads {name}")
    refused(f"a library loading {name} is refused", run((), [name]), f"lib/onnxruntime.dll loads {name}")
refused("a runtime DLL packed beside does not excuse it", run(["VCRUNTIME140.dll"], beside=RUNTIME), "VCRUNTIME140.dll")
refused("a delay import is refused", run(delayed=["vcomp140.dll"]), "brain.exe loads vcomp140.dll")
refused("a DLL no one named is refused", run(["another.dll"]), "another.dll")
refused("every one is named at once", run(["VCRUNTIME140.dll"], ["MSVCP140.dll"]), "VCRUNTIME140.dll", "MSVCP140.dll")
with tempfile.TemporaryDirectory() as box:
    folder = Path(box)
    refused("a folder with no brain.exe is refused", check_folder(folder), "no brain.exe")
    (folder / "brain.exe").write_bytes(pe("KERNEL32.dll"))
    refused("a folder with no library is refused", check_folder(folder), "no lib/onnxruntime.dll")
    (folder / "lib/onnxruntime.dll").mkdir(parents=True)
    refused("a folder named as the library is not one", check_folder(folder), "no lib/onnxruntime.dll")
    (folder / "lib/onnxruntime.dll").rmdir()
    (folder / "lib/onnxruntime.dll").write_bytes(pe("KERNEL32.dll"))
    (folder / "another.dll").mkdir()
    check("a folder named as a library is passed over", check_folder(folder).returncode == 0)
sys.exit(0 if all(passed) else 1)
