"""way-back-check.py goes red for what would strand a person: a file an earlier brain keeps that is
changed, added or taken away, and an earlier brain that complains and still exits 0."""

import contextlib
import importlib.util
import pathlib
import sqlite3
import sys
import tempfile

# Nothing is left beside the script.
sys.dont_write_bytecode = True
here = pathlib.Path(__file__).parent
spec = importlib.util.spec_from_file_location("check", here / "way-back-check.py")
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)


def red(why, act, *args):
    try:
        act(*args)
    except SystemExit as said:
        assert why in str(said), said
    else:
        raise AssertionError(f"{why!r} was not caught")


with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as root:
    folder = check.Folder(pathlib.Path(root).resolve())
    folder.data.mkdir()

    def sql(name, *said):
        with contextlib.closing(sqlite3.connect(folder.data / name)) as db:
            for one in said:
                db.execute(one)
            db.commit()

    sql("store.db", "CREATE TABLE meta(key TEXT, value TEXT)", "INSERT INTO meta VALUES('v', '3')")
    sql("transcripts.db", "CREATE TABLE meta(key TEXT, value TEXT)",
        "INSERT INTO meta VALUES('brain', '0.13.2')")
    (folder.data / "store.made").write_text("")
    before = folder.files()

    # The graph's own files, a lock and which brain ran last are no change.
    sql("work.db", "CREATE TABLE work_nodes(id TEXT)")
    (folder.data / "room-scheduled").mkdir()
    (folder.data / "room-scheduled/x.json").write_text("{}")
    (folder.data / "room-scheduled.lock").write_text("")
    (folder.data / "writer.lock").write_text("")
    sql("transcripts.db", "UPDATE meta SET value = '0.14.0'")
    check.same("nothing", before, folder.files())

    sql("store.db", "UPDATE meta SET value = '4'")
    red("changed data/store.db, ['meta']", check.same, "a step", before, folder.files())
    sql("store.db", "UPDATE meta SET value = '3'", "CREATE INDEX i ON meta(key)")
    red("changed data/store.db, ['(tables)']", check.same, "an index", before, folder.files())
    sql("store.db", "DROP INDEX i")
    check.same("nothing", before, folder.files())
    # The pipe's name is left out by its whole path; nothing like it is.
    (folder.data / "infer.pipe").write_text("one")
    check.same("nothing", before, folder.files())
    (folder.data / "infer.pipe").write_text("two")
    check.same("nothing", before, folder.files())
    for near in ["data/infer.pipe.old", "data/infer-pipe", "data/rooms/infer.pipe", "config/infer.pipe"]:
        path = folder.root / "brain" / near
        path.parent.mkdir(exist_ok=True)
        path.write_text("one")
        held = folder.files()
        red(f"added {near}", check.same, "it", before, held)
        path.write_text("two")
        red(f"changed {near}", check.same, "it", held, folder.files())
        path.unlink()
    (folder.data / "other.json").write_text("{}")
    red("added data/other.json", check.same, "it", before, folder.files())
    (folder.data / "other.json").unlink()
    # The copy of a new day is no change; one that was there and differs, or is gone, is.
    copy = folder.data / "store-copies/store-2.db"
    copy.parent.mkdir()
    copy.write_bytes(b"")
    check.same("a new day", before, folder.files())
    held = folder.files()
    copy.unlink()
    red("removed data/store-copies/store-2.db", check.same, "it", held, folder.files())
    (folder.data / "store.made").unlink()
    red("removed data/store.made", check.same, "it", before, folder.files())

check.unhappy("it", "pass 1: 0 added, 0 changed, 0 moved, 0 removed, 0 skipped\n")
for said in [
    "Error: this database has schema version 4, newer than this brain's 3; update brain",
    "pass 2 failed: database disk image is malformed",
]:
    red("it said: ", check.unhappy, "it", said)
print("way-back-check.test.py: ok")
