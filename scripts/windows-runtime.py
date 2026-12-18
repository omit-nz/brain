#!/usr/bin/env python3
"""Puts the Visual C++ runtime beside brain.exe and brain-tray.exe, and refuses a folder that still lacks a part of it.

A clean Windows has none of it, so brain.exe there cannot start. The folder of the program is where
Windows looks first, for brain.exe and for the libraries it loads.

Usage: windows-runtime.py <folder holding brain.exe and brain-tray.exe> [<folder holding the runtime>]
The second is found in the installed Visual Studio when not given.
"""

import os
import shutil
import struct
import subprocess
import sys
from pathlib import Path

RUNTIME = ("msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll")
# What the redistributable brings and Windows does not.
# msvcp1xx only: Windows ships its own msvcp_win.dll and msvcp60.dll.
NOT_WINDOWS = ("msvcp1", "vcruntime", "concrt", "vcomp", "vccorlib")


def redist():
    vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
    studio = subprocess.run(
        [vswhere, "-latest", "-products", "*", "-property", "installationPath"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout.strip()
    found = sorted(
        Path(studio).glob("VC/Redist/MSVC/[0-9]*/x64/Microsoft.VC*.CRT"),
        key=lambda p: [int(n) for n in p.parts[-3].split(".")],
    )
    if not found:
        sys.exit(f"windows-runtime.py: no Visual C++ runtime under {studio}")
    return found[-1]


def imports(path):
    """The names in a PE file's import and delay import tables."""
    data = path.read_bytes()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    count, optional_size = struct.unpack_from("<H12xH", data, pe + 6)
    optional = pe + 24
    directories = optional + (112 if struct.unpack_from("<H", data, optional)[0] == 0x20B else 96)
    sections = [
        struct.unpack_from("<IIII", data, optional + optional_size + 40 * i + 8)
        for i in range(count)
    ]

    def offset(address):
        for size, start, raw_size, raw in sections:
            if start <= address < start + max(size, raw_size):
                return address - start + raw
        sys.exit(f"windows-runtime.py: {path.name} points outside its sections")

    names = []
    # The directory's number, its entry's size and where in the entry the name is.
    for directory, entry, name_at in ((1, 20, 12), (13, 32, 4)):
        address = struct.unpack_from("<I", data, directories + 8 * directory)[0]
        while address:
            name = struct.unpack_from("<I", data, offset(address) + name_at)[0]
            if not name:
                break
            start = offset(name)
            names.append(data[start : data.index(b"\0", start)].decode("ascii"))
            address += entry
    return names


def main():
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    folder = Path(sys.argv[1])
    source = Path(sys.argv[2]) if len(sys.argv) == 3 else redist()
    for name in RUNTIME:
        if not (source / name).is_file():
            sys.exit(f"windows-runtime.py: {source} has no {name}")
        shutil.copyfile(source / name, folder / name)

    beside = {p.name.lower() for p in folder.glob("*.dll")}
    programs = [folder / "brain.exe", folder / "brain-tray.exe"]
    for path in [*programs, *folder.glob("*.dll"), *folder.glob("lib/*.dll")]:
        for name in imports(path):
            if name.lower().startswith(NOT_WINDOWS) and name.lower() not in beside:
                sys.exit(f"windows-runtime.py: {path.name} needs {name}, which is not beside brain.exe")


if __name__ == "__main__":
    main()
