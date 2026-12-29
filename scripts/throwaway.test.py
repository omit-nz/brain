#!/usr/bin/env python3
"""throwaway.py against a stand-in brain, with the person's folders beside a temporary folder of its
own: a live check pointed outside that folder starts nothing, and one inside runs and writes only there.
"""

import json
import os
import pathlib
import subprocess
import sys
import tempfile
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "throwaway.py"

failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name, flush=True)
    if not ok:
        print(said)
        failed += 1


with tempfile.TemporaryDirectory() as tmp:
    root = pathlib.Path(tmp).resolve()
    person, scratch = root / "person", root / "scratch"
    person.mkdir()
    scratch.mkdir()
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
    base = {"PATH": os.environ["PATH"], "HOME": str(person), "USERPROFILE": str(person),
            "TMPDIR": str(scratch)}

    def run(brain_home, user, code="0", **more):
        done = subprocess.run(
            [sys.executable, "-I", str(SCRIPT), str(brain_home), str(user), str(brain), code],
            env={**base, **more}, capture_output=True, text=True)
        return done.returncode, done.stdout, done.stderr

    link = scratch / "link"
    link.symlink_to(person)
    b, u = scratch / "b", scratch / "u"
    for name, brain_home, user, says, more in [
        ("the person's home", b, person, "set HOME", {}),
        ("a link to the person's home", b, link, "set HOME", {}),
        ("the temporary folder itself as the home", b, scratch, "set HOME", {}),
        ("the person's home as the store", person, u, "set BRAIN_HOME", {}),
        ("the temporary folder itself as the store", scratch, u, "set BRAIN_HOME", {}),
        ("a folder no list would hold as the store", person / "x", u, "set BRAIN_HOME", {}),
        ("a link to the person's home as the store", link, u, "set BRAIN_HOME", {}),
        ("a home as the temporary folder", person / "b", person / "u", "set TMPDIR", {"TMPDIR": str(person)}),
    ]:
        code, _, err = run(brain_home, user, **more)
        check(f"{name} is refused, saying what to set",
              code == 1 and "refusing to start brain" in err and says in err, f"{code} {err}")
    check("a refused run wrote nothing", not list(person.iterdir()) and list(scratch.iterdir()) == [link],
          str(list(root.rglob("*"))))

    code, out, err = run(b, u, "7", CODEX_HOME=str(person / ".codex"), BRAIN_HOME=str(person / "own"),
                         CLAUDE_CONFIG_DIR=str(person / ".claude"),
                         XDG_DATA_HOME=str(person / "data"), ORT_DYLIB_PATH="/ort")
    check("a throwaway run passes, with brain's own exit code", code == 7, f"{code} {err}")
    check("a throwaway run writes only in its folders",
          not list(person.iterdir()) and (b / "written").is_file() and (u / "written").is_file(),
          str(list(root.rglob("written"))))
    given = json.loads(out or "{}")
    check("nothing of the person's reaches brain",
          not [k for k, v in given.items() if k != "PATH" and str(person) in v]
          and "ORT_DYLIB_PATH" not in given, out)
    check("brain is told the temporary folder", given.get("BRAIN_TEST_TEMP") == str(scratch), out)

    # The Python scripts change what `env` gives them, so the check stands on its own too.
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(HERE))
    import throwaway
    for name in ("CODEX_HOME", "CLAUDE_CONFIG_DIR"):
        os.environ.pop(name, None)
    os.environ.update(base)
    tempfile.tempdir = str(scratch)
    good = throwaway.env(b, u)
    check("the environment it makes passes its own check", throwaway.refusal(good) is None)
    for name in ("CODEX_HOME", "CLAUDE_CONFIG_DIR"):
        for which, folder in (("the home folder itself", person), ("a folder in the home", person / "x")):
            why = throwaway.refusal({**good, name: str(folder)})
            check(f"{name} at {which} is refused", bool(why) and name in why, str(why))
        why = throwaway.refusal({**good, name: str(u / "client")})
        check(f"{name} in the temporary folder passes", why is None, str(why))
    why = throwaway.refusal({**good, "USERPROFILE": str(person)})
    check("the person's USERPROFILE is refused, whatever HOME is", bool(why) and "USERPROFILE" in why, str(why))
    for name in ("HOME", "USERPROFILE", "BRAIN_HOME"):
        for how, env in (("no", {k: v for k, v in good.items() if k != name}), ("an empty", {**good, name: ""})):
            why = throwaway.refusal(env)
            check(f"{how} {name} is refused", bool(why) and name in why, str(why))

    def exits():
        try:
            return f"let through {throwaway.temp()}"
        except SystemExit as e:
            return "" if "set TMPDIR" in str(e) else str(e)

    # Whatever HOME says: the account's own home folder, and one that holds it.
    with mock.patch.object(throwaway, "account_home", lambda: scratch / "homes/person"):
        (scratch / "homes/person").mkdir(parents=True)
        for name, folder in (("the account's home", scratch / "homes/person"),
                             ("a folder that holds it", scratch), ("the root of the disk", root.anchor)):
            tempfile.tempdir = str(folder)
            check(f"{name} is no temporary folder", not exits(), exits())

    # Nobody to ask whose home it is, as on Windows, in a run that is already in a throwaway home.
    with mock.patch.dict(os.environ, {"HOME": str(u), "USERPROFILE": str(u)}):
        for how, missing in (("no user database", mock.patch.dict(sys.modules, {"pwd": None})),
                             ("no entry in it", mock.patch("pwd.getpwuid", side_effect=KeyError))):
            with missing:
                tempfile.tempdir = str(scratch)
                check(f"with {how} a throwaway home is not taken for the person's",
                      exits() == f"let through {scratch}", exits())
                tempfile.tempdir = str(u)
                check(f"with {how} the home folder is no temporary folder", not exits(), exits())

    # A disk that ignores case, as a Mac's does, stood in for under `root`: every question of the
    # disk is asked in small letters, the names there.
    def folded(ask):
        def answer(path, *args, **kwargs):
            name = os.fspath(path) if isinstance(path, (str, os.PathLike)) else ""
            if name.startswith(str(root)):
                path = str(root) + name[len(str(root)):].lower()
            return ask(path, *args, **kwargs)
        return answer

    with mock.patch.object(os, "stat", folded(os.stat)), mock.patch.object(os, "lstat", folded(os.lstat)):
        tempfile.tempdir = str(root / "PERSON")
        check("the home by another case is no temporary folder", not exits(), exits())
        tempfile.tempdir = str(root / "SCRATCH")
        why = throwaway.refusal(good)
        check("a folder in the temporary one by another case passes", why is None, str(why))
        why = throwaway.refusal({**good, "HOME": str(scratch)})
        check("the temporary folder by another case is no home", bool(why) and "set HOME" in why, str(why))

sys.exit(1 if failed else 0)
