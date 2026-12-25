#!/usr/bin/env python3
"""throwaway.py against a stand-in brain and a stand-in person: a live check pointed at the person's
home, store or client config starts nothing, and one in a throwaway home runs and writes only there.
"""

import json
import os
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "throwaway.py"
# Where a brain with no BRAIN_HOME keeps its store on this system.
STORE = {"darwin": "Library/Application Support/nz.omit.brain"}.get(sys.platform, ".local/share/brain")

# Whoever runs this may have named folders of their own. The cases that need one set it.
for name in ("CODEX_HOME", "CLAUDE_CONFIG_DIR", "XDG_DATA_HOME", "XDG_CONFIG_HOME"):
    os.environ.pop(name, None)

failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name, flush=True)
    if not ok:
        print(said)
        failed += 1


with tempfile.TemporaryDirectory() as tmp:
    root = pathlib.Path(tmp).resolve()
    person = root / "person"
    person.mkdir()
    # What brain does in the least: writes to its home folder and its store, and says its environment.
    brain = root / "brain"
    brain.write_text(f"#!{sys.executable}\n" + """
import json, os, pathlib, sys
for folder in (os.environ["HOME"], os.environ["BRAIN_HOME"]):
    pathlib.Path(folder).mkdir(parents=True, exist_ok=True)
    (pathlib.Path(folder) / "written").write_text("x")
print(json.dumps(dict(os.environ)))
sys.exit(int(sys.argv[1]))
""")
    brain.chmod(0o755)
    base = {"PATH": os.environ["PATH"], "HOME": str(person), "USERPROFILE": str(person)}

    def run(brain_home, user, code="0", **more):
        done = subprocess.run(
            [sys.executable, "-I", str(SCRIPT), str(brain_home), str(user), str(brain), code],
            env={**base, **more}, capture_output=True, text=True)
        return done.returncode, done.stdout, done.stderr

    link = root / "link"
    link.symlink_to(person)
    elsewhere = root / "own-brain"
    for name, brain_home, user, says, more in [
        ("the person's home", root / "b", person, "set HOME", {}),
        ("a link to the person's home", root / "b", link, "set HOME", {}),
        ("the person's store", person / STORE, root / "u", "set BRAIN_HOME", {}),
        ("a folder in the person's store", person / STORE / "x", root / "u", "set BRAIN_HOME", {}),
        ("the person's own BRAIN_HOME", elsewhere, root / "u", "set BRAIN_HOME",
         {"BRAIN_HOME": str(elsewhere)}),
        ("the person's home as the store", person, root / "u", "set BRAIN_HOME", {}),
        ("a link to the person's home as the store", link, root / "u", "set BRAIN_HOME", {}),
    ]:
        code, _, err = run(brain_home, user, **more)
        check(f"{name} is refused, saying what to set",
              code == 1 and "refusing to start brain" in err and says in err, f"{code} {err}")
    check("a refused run wrote nothing",
          not list(person.iterdir()) and not (root / "b").exists() and not elsewhere.exists(),
          str(list(root.rglob("written"))))

    code, out, err = run(root / "b", root / "u", "7", CODEX_HOME=str(person / ".codex"),
                         CLAUDE_CONFIG_DIR=str(person / ".claude"), BRAIN_HOME=str(elsewhere),
                         XDG_DATA_HOME=str(person / "data"), ORT_DYLIB_PATH="/ort")
    check("a throwaway run passes, with brain's own exit code", code == 7, f"{code} {err}")
    check("a throwaway run writes only in its folders",
          not list(person.iterdir()) and (root / "b/written").is_file()
          and (root / "u/written").is_file(), str(list(root.rglob("written"))))
    given = json.loads(out or "{}")
    check("nothing of the person's reaches brain but the list of what is theirs",
          not [k for k, v in given.items()
               if k not in ("PATH", "BRAIN_TEST_REAL") and str(person) in v] and "ORT_DYLIB_PATH" not in given, out)
    check("brain is told whose folders to refuse",
          given.get("BRAIN_TEST_REAL", "").split("\n")[0] == str(person), out)

    # The Python scripts change what `env` gives them, so the check stands on its own too.
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(HERE))
    import throwaway
    os.environ.pop("BRAIN_TEST_REAL", None)
    os.environ.update(base)
    good = throwaway.env(root / "b", root / "u")
    check("the environment it makes passes its own check", throwaway.refusal(good) is None)
    for name, theirs in (("CODEX_HOME", ".codex"), ("CLAUDE_CONFIG_DIR", ".claude")):
        why = throwaway.refusal({**good, name: str(person / theirs)})
        check(f"the person's own {name} is refused", bool(why) and name in why, str(why))
        os.environ[name] = str(root / "named")
        for which, folder in (("default", person / theirs), ("named", root / "named")):
            why = throwaway.refusal({**good, name: str(folder)})
            check(f"with {name} naming another folder, the {which} one is refused",
                  bool(why) and name in why, str(why))
        del os.environ[name]
    # macOS and Windows read no XDG folder.
    if sys.platform != "darwin" and os.name != "nt":
        for name, theirs in (("XDG_DATA_HOME", ".local/share"), ("XDG_CONFIG_HOME", ".config")):
            os.environ[name] = str(root / "named")
            for which, folder in (("default", person / theirs), ("named", root / "named")):
                why = throwaway.refusal({**good, "BRAIN_HOME": str(folder / "brain")})
                check(f"with {name} naming another folder, the {which} store is refused",
                      bool(why) and "set BRAIN_HOME" in why, str(why))
            del os.environ[name]
    why = throwaway.refusal({**good, "USERPROFILE": str(person)})
    check("the person's USERPROFILE is refused, whatever HOME is", bool(why) and "USERPROFILE" in why, str(why))
    for name in ("HOME", "BRAIN_HOME"):
        why = throwaway.refusal({k: v for k, v in good.items() if k != name})
        check(f"no {name} at all is refused", bool(why) and name in why, str(why))

sys.exit(1 if failed else 0)
