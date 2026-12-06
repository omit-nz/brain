#!/usr/bin/env python3
"""Reports one search miss into a throwaway brain over a copy of the notes, folds it into a copy of
a cases file, and runs the search gate on that copy, so the new case's result shows end to end.

    scripts/miss-e2e.py --cases <cases.jsonl> --query <q> --source <note path in the vault>
        [--expected <e>] [--truth <t>] [--vault <dir>] [--data <dir>] [--binary <path>]

The throwaway brain is the search gate's own (`home()` in eval-search.py): a copy of the vault and
a backup of the installed index. Besides `target/` when it builds brain, nothing outside its
temporary folder is written. The query and note are arguments, so the script holds no one's notes.
It exits as the gate does; the same binary is both releases, so a red case shows as `fail` and
blocks nothing. It needs a real vault, its index and ONNX Runtime to mean anything; its test runs it
against a stand-in brain.
"""

import argparse
import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("eval_search", HERE / "eval-search.py")
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)


def main():
    data = gate.HOME / "Library/Application Support/nz.omit.brain"
    args = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    for name in ("--cases", "--query", "--source"):
        args.add_argument(name, required=True)
    args.add_argument("--expected", default="what the search missed")
    args.add_argument("--truth", default="see the source")
    args.add_argument("--vault", type=pathlib.Path, default=gate.HOME / "omit-brain")
    args.add_argument("--data", type=pathlib.Path, default=data)
    args.add_argument("--binary")
    args = args.parse_args()
    vault = args.vault.resolve()
    binary = args.binary
    if not binary:
        subprocess.run(["cargo", "build", "--release", "-p", "brain"], cwd=HERE.parent, check=True,
                       stdout=sys.stderr)
        binary = HERE.parent / "target/release/brain"
    binary = str(pathlib.Path(binary).resolve())
    # The throwaway brain reads a copy: a path into the vault names the same note there.
    source = pathlib.Path(args.source)
    if source.is_absolute() and source.resolve().is_relative_to(vault):
        source = source.resolve().relative_to(vault)
    runtime = os.environ.get("ORT_DYLIB_PATH") or next(
        (str(p) for p in args.data.glob("bin/brain-current/lib/*onnxruntime*")), "")
    with tempfile.TemporaryDirectory(prefix="brain-miss-e2e-") as tmp:
        root = pathlib.Path(tmp).resolve()
        env = gate.home(binary, root / "e2e", vault, args.data, runtime)
        gate.run(binary, env, "misses", "report", "--query", args.query, "--kind", "missing",
                 "--expected", args.expected, "--truth", args.truth, "--source", str(source))
        cases = root / "cases.jsonl"
        cases.write_bytes(pathlib.Path(args.cases).read_bytes())
        gate.run(binary, env, "misses", "cases", "--into", str(cases))
        added = json.loads(cases.read_text().splitlines()[-1])
        print(f"added case {added['id']} {'measured' if added['expect'] else 'not measured'}",
              flush=True)
        done = subprocess.run([sys.executable, str(HERE / "eval-search.py"), str(cases),
                               "--candidate", binary, "--last", binary, "--vault", str(vault),
                               "--data", str(args.data)])
    sys.exit(done.returncode)


if __name__ == "__main__":
    main()
