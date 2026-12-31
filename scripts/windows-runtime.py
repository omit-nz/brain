#!/usr/bin/env python3
"""Refuses a Windows release folder that needs anything a clean Windows does not have.

brain.exe and lib/onnxruntime.dll must be in it. They have the Visual C++ runtime linked in
(.cargo/config.toml, build-ort.sh), so no part of it is packed or has to be installed. A program or
library here that imports a DLL Windows does not bring, by WINDOWS and WINDOWS_SETS below, is
refused even when that DLL is packed beside brain.exe, where Windows would load it. An extra DLL that
nothing here imports, and that imports only what Windows brings, passes this script, and
check-notices.py is what refuses it.

Usage: windows-runtime.py <folder holding brain.exe>
"""

import struct
import sys
from pathlib import Path

# What Windows brings, of what brain and ONNX Runtime load. Add a name only for a DLL that is part
# of Windows itself: a build machine has more in System32, the Visual C++ runtime among it.
WINDOWS = {
    "advapi32.dll",
    "bcrypt.dll",
    "bcryptprimitives.dll",
    "combase.dll",
    "crypt32.dll",
    "dbghelp.dll",
    "dxgi.dll",
    "kernel32.dll",
    "ntdll.dll",
    "ole32.dll",
    "oleaut32.dll",
    "propsys.dll",
    "rpcrt4.dll",
    "setupapi.dll",
    "shell32.dll",
    "shlwapi.dll",
    "user32.dll",
    "userenv.dll",
    "ws2_32.dll",
    "wtsapi32.dll",
}
# Windows' own names for parts of itself, the C runtime of Windows 10 and later among them.
WINDOWS_SETS = ("api-ms-win-", "ext-ms-win-")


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
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    folder = Path(sys.argv[1])
    code = sorted(p for p in folder.rglob("*") if p.suffix.lower() in (".exe", ".dll") and p.is_file())
    for needed in ("brain.exe", "lib/onnxruntime.dll"):
        if folder / needed not in code:
            sys.exit(f"windows-runtime.py: there is no {needed} in {folder}")
    wrong = [
        f"windows-runtime.py: {path.relative_to(folder).as_posix()} loads {name}, which is not named as part of Windows"
        for path in code
        for name in imports(path)
        if name.lower() not in WINDOWS and not name.lower().startswith(WINDOWS_SETS)
    ]
    if wrong:
        sys.exit("\n".join(wrong))


if __name__ == "__main__":
    main()
