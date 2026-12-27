//! Looks for what must stay in brain's record: in the bytes of every file, and in every value of
//! every table of a database.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};

use crate::Home;
use crate::money::{self, HELD_BACK, ODD};

/// A whole id, whatever it is glued to (`rec_`, or the `n` of a `\n` in JSON), or a whole hash or
/// trace id of 16, 32, 40 or 64 hex digits that stands alone. Four digits between two hyphens are
/// not one: `-8420` is an amount.
static MADE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}|\b(?:[0-9a-f]{64}|[0-9a-f]{40}|[0-9a-f]{32}|[0-9a-f]{16})\b",
    )
    .unwrap()
});

/// Bytes that are no text, with the digits right beside them and between them. A hash kept as bytes
/// can hold such digits by chance.
static BROKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9]*\x{FFFD}[0-9\x{FFFD}]*").unwrap());

/// The statement that made a search table.
static FTS5: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\busing\s+["'`\[]?fts5\b"#).unwrap());

/// The column `walk` gives the words of a search table's index under. No table has one so named.
const TERMS: &str = "(terms)";

/// A word that is digits alone.
fn bare(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit())
}

/// A bare number so short that it turns up by chance in a binary file, an id or a hash. Nine
/// digits or more do not.
fn chancy(word: &str) -> bool {
    bare(word) && word.len() < 9
}

/// Whether `text` holds `number` with no digit on either side.
fn whole(text: &str, number: &str) -> bool {
    text.match_indices(number).any(|(at, _)| {
        !text[..at].ends_with(|c: char| c.is_ascii_digit())
            && !text[at + number.len()..].starts_with(|c: char| c.is_ascii_digit())
    })
}

/// The `words` in `text`: a short bare number as a whole number outside ids and hashes, any other
/// anywhere.
fn in_text<'a>(text: &str, words: &[&'a str]) -> Vec<&'a str> {
    // Only a short number needs it, and the bytes of a whole database are slow to go through.
    let left = if words.iter().any(|w| chancy(w)) {
        MADE.replace_all(text, " ")
    } else {
        Cow::Borrowed(text)
    };
    words
        .iter()
        .copied()
        .filter(|w| {
            if chancy(w) {
                whole(&left, w)
            } else {
                text.contains(w)
            }
        })
        .collect()
}

/// The `words` in bytes a table holds, as `in_text` finds them. Where some of the bytes are no text,
/// a short bare number right beside one of those is left out. Chance can leave one elsewhere in a
/// hash too, beside a control byte say, and that one is found.
fn in_blob<'a>(value: &[u8], words: &[&'a str]) -> Vec<&'a str> {
    let text = match String::from_utf8_lossy(value) {
        Cow::Borrowed(text) => return in_text(text, words),
        Cow::Owned(text) => text,
    };
    // Ids and hashes first, so that none loses a digit to `BROKEN` and is no longer known as one.
    let left = MADE.replace_all(&text, " ");
    let left = BROKEN.replace_all(&left, " ");
    words
        .iter()
        .copied()
        .filter(|w| {
            if chancy(w) {
                whole(&left, w)
            } else {
                text.contains(w)
            }
        })
        .collect()
}

/// The bare numbers of `words` that `value` is, plus or minus.
fn in_integer<'a>(value: i64, words: &[&'a str]) -> Vec<&'a str> {
    let digits = value.unsigned_abs().to_string();
    words.iter().copied().filter(|w| **w == digits).collect()
}

/// The bare numbers of `words` that `value` is, in cents or in dollars, plus or minus.
fn in_real<'a>(value: f64, words: &[&'a str]) -> Vec<&'a str> {
    // Wider than the gap between two stored numbers at eleven digits, and far under a cent.
    let near = 1e-4;
    words
        .iter()
        .copied()
        .filter(|w| bare(w))
        .filter(|w| {
            let cents: f64 = w.parse().unwrap();
            [value, value * 100.0]
                .iter()
                .any(|v| (v.abs() - cents).abs() < near)
        })
        .collect()
}

/// One value of a database, where it stands.
pub(crate) struct Cell<'a> {
    pub(crate) table: &'a str,
    /// `table`, `virtual`, or `shadow` for one a virtual table keeps its own data in.
    pub(crate) kind: &'a str,
    pub(crate) column: &'a str,
    pub(crate) value: ValueRef<'a>,
}

/// Gives `each` every value of every table of the database at `path`, and every word in the index of
/// a search table, under `TERMS`. It panics on a table it cannot read, and on a virtual table whose
/// rows give no value at all.
pub(crate) fn walk(path: &Path, mut each: impl FnMut(Cell)) {
    let at = path.display();
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap_or_else(|e| panic!("{at}: {e}"));
    let tables: Vec<(String, String, String)> = conn
        .prepare(
            "SELECT l.name, l.type, ifnull(s.sql, '') FROM pragma_table_list l
             LEFT JOIN main.sqlite_schema s ON s.type = 'table' AND s.name = l.name
             WHERE l.schema = 'main' AND l.type <> 'view'",
        )
        .and_then(|mut s| {
            s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })
        .unwrap_or_else(|e| panic!("{at}: {e}"));
    for (n, (table, kind, sql)) in tables.iter().enumerate() {
        let mut read = || -> rusqlite::Result<(usize, usize)> {
            let mut all = conn.prepare(&format!(
                "SELECT * FROM main.\"{}\"",
                table.replace('"', "\"\"")
            ))?;
            let columns: Vec<String> = all.column_names().map(str::to_string).collect();
            let (mut rows, mut held) = (0, 0);
            let mut found = all.query([])?;
            while let Some(row) = found.next()? {
                rows += 1;
                for (i, column) in columns.iter().enumerate() {
                    let value = row.get_ref(i)?;
                    held += usize::from(value != ValueRef::Null);
                    each(Cell {
                        table,
                        kind,
                        column,
                        value,
                    });
                }
            }
            Ok((rows, held))
        };
        let (rows, held) = read().unwrap_or_else(|e| panic!("{at}: {table} cannot be read: {e}"));
        assert!(
            kind != "virtual" || rows == 0 || held > 0,
            "{at}: {table} cannot be read: its {rows} rows give no value"
        );
        if kind != "virtual" || !FTS5.is_match(sql) {
            continue;
        }
        // The rows of a search table can be another table's, so its index is read as well. The
        // table that lists its words is temporary: the file stays read only.
        let mut read = || -> rusqlite::Result<()> {
            conn.execute_batch(&format!(
                "CREATE VIRTUAL TABLE temp.terms{n} USING fts5vocab(main, \"{}\", row)",
                table.replace('"', "\"\"")
            ))?;
            let mut all = conn.prepare(&format!("SELECT term FROM temp.terms{n}"))?;
            let mut found = all.query([])?;
            while let Some(row) = found.next()? {
                each(Cell {
                    table,
                    kind,
                    column: TERMS,
                    value: row.get_ref(0)?,
                });
            }
            Ok(())
        };
        read().unwrap_or_else(|e| panic!("{at}: the index of {table} cannot be read: {e}"));
    }
}

/// Where each of `words` stands in `files`, a line each: the file, and the table and column when
/// a value of a database holds it. A database is told by its header.
pub(crate) fn search(files: &[PathBuf], words: &[&str]) -> Vec<String> {
    // All read before any database is opened, which may make or remove the files beside it.
    let bytes: HashMap<&Path, Vec<u8>> = files
        .iter()
        .map(|p| (p.as_path(), fs::read(p).unwrap()))
        .collect();
    let database = |p: &Path| {
        bytes
            .get(p)
            .is_some_and(|b| b.starts_with(b"SQLite format 3\0"))
    };
    let beside_one = |p: &Path| {
        let name = p.to_string_lossy();
        ["-wal", "-shm", "-journal"]
            .iter()
            .filter_map(|end| name.strip_suffix(end))
            .any(|base| database(Path::new(base)))
    };
    let sure: Vec<&str> = words.iter().copied().filter(|w| !chancy(w)).collect();
    let mut found = Vec::new();
    for path in files {
        let at = path.display();
        let text = String::from_utf8_lossy(&bytes[path.as_path()]);
        let searched = if database(path) || beside_one(path) {
            &sure[..]
        } else {
            words
        };
        found.extend(
            in_text(&text, searched)
                .iter()
                .map(|w| format!("{at}: {w}")),
        );
        if !database(path) {
            continue;
        }
        walk(path, |cell| {
            let held = match cell.value {
                ValueRef::Integer(n) => in_integer(n, words),
                ValueRef::Real(n) => in_real(n, words),
                ValueRef::Text(t) => in_text(&String::from_utf8_lossy(t), words),
                // Text kept as bytes. A search table's own pages are left out: `walk` gives the
                // words in them.
                ValueRef::Blob(b) if cell.kind != "shadow" => in_blob(b, words),
                ValueRef::Blob(_) | ValueRef::Null => Vec::new(),
            };
            found.extend(
                held.iter()
                    .map(|w| format!("{at}: {}.{}: {w}", cell.table, cell.column)),
            );
        });
    }
    found
}

/// A database at `name` in `dir` that `sql` made.
fn made(dir: &Path, name: &str, sql: &str) -> PathBuf {
    let path = dir.join(name);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(sql).unwrap();
    path
}

/// Where the held back words stand in `path`, without the folder it is in.
fn found_in(path: &Path) -> Vec<String> {
    words_in(path, HELD_BACK)
}

/// Where `words` stand in `path`, without the folder it is in.
fn words_in(path: &Path, words: &[&str]) -> Vec<String> {
    let folder = format!(
        "{}{}",
        path.parent().unwrap().display(),
        std::path::MAIN_SEPARATOR
    );
    search(&[path.to_path_buf()], words)
        .iter()
        .map(|line| line.replace(&folder, ""))
        .collect()
}

const ID: &str = "01a2b6cd-8420-7215-8420-980bf277fa91";

#[test]
fn an_amount_is_found_as_text_as_a_number_and_below_zero() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("brain.log");
    for text in [
        "8420",
        "-8420",
        "a 8420, b",
        "{\"cents\":-8420}",
        &format!("{ID}-8420"),
        &format!("rec_{ID}-8420"),
        "rec_-8420",
        r#"{"body":"paid\n-8420"}"#,
    ] {
        fs::write(&log, text).unwrap();
        assert_eq!(found_in(&log), ["brain.log: 8420"], "{text}");
        let db = made(
            dir.path(),
            "text.db",
            &format!(
                "DROP TABLE IF EXISTS t; CREATE TABLE t(v TEXT); INSERT INTO t VALUES ('{text}')"
            ),
        );
        assert_eq!(found_in(&db), ["text.db: t.v: 8420"], "{text}");
    }
    for (n, (value, word)) in [
        ("8420", "8420"),
        ("-8420", "8420"),
        ("-9215", "9215"),
        ("125000", "125000"),
        ("8420.0", "8420"),
        ("-84.2", "8420"),
        ("CAST('cents 8420' AS BLOB)", "8420"),
        // `paid 8420` after a byte that is no text.
        ("x'ff706169642038343230'", "8420"),
    ]
    .iter()
    .enumerate()
    {
        let name = format!("number{n}.db");
        let db = made(
            dir.path(),
            &name,
            &format!(
                "CREATE TABLE \"a \"\"b\"(k, cents); INSERT INTO \"a \"\"b\" VALUES (1, {value})"
            ),
        );
        assert_eq!(
            found_in(&db),
            [format!("{name}: a \"b.cents: {word}")],
            "{value}"
        );
    }
}

/// What the search of the bytes alone, as it was before, cannot see.
#[test]
fn a_number_sqlite_stores_as_a_number_is_not_in_the_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let db = made(
        dir.path(),
        "cache.db",
        "CREATE TABLE t(cents INTEGER); INSERT INTO t VALUES (8420)",
    );
    let bytes = fs::read(&db).unwrap();
    assert_eq!(
        money::holds(&String::from_utf8_lossy(&bytes)),
        Vec::<&str>::new()
    );
    assert_eq!(found_in(&db), ["cache.db: t.cents: 8420"]);
}

#[test]
fn the_same_digits_in_an_id_a_hash_or_a_longer_time_are_not_an_amount() {
    let dir = tempfile::tempdir().unwrap();
    let hash = format!("{}a8420f9215c125000d", "0b".repeat(23));
    assert_eq!(hash.len(), 64);
    let texts = [
        ID.to_string(),
        ID.to_uppercase(),
        format!("notes/{ID}.md"),
        format!("rec_{ID}"),
        format!("{ID}_rec"),
        format!(r#"{{"body":"seen\n{ID}"}}"#),
        format!("sha256:{hash}"),
        hash[24..].to_string(),
        hash[32..].to_string(),
        hash[48..].to_string(),
        // A run id and a span id as `traces.db` holds them: a version 4 id with no hyphens, whole
        // and its first 16 digits.
        "8420d711b81d4cc79215cb188c125000".to_string(),
        "8420a0cb921545ac".to_string(),
        "2026-12-27T10:11:12.084201Z".to_string(),
        "1798363275678420396".to_string(),
        "91250001".to_string(),
    ];
    for (n, text) in texts.iter().enumerate() {
        let log = dir.path().join("brain.log");
        fs::write(&log, text).unwrap();
        assert_eq!(found_in(&log), Vec::<String>::new(), "{text}");
        let db = made(
            dir.path(),
            &format!("{n}.db"),
            &format!("CREATE TABLE t(v TEXT); INSERT INTO t VALUES ('{text}')"),
        );
        assert_eq!(found_in(&db), Vec::<String>::new(), "{text}");
    }
    // Digits by chance in bytes that are no text, as in a hash kept as bytes. In the second a digit
    // stands before the broken byte too.
    for (n, hash) in ["ff3834323000", "31ff3834323000"].iter().enumerate() {
        let db = made(
            dir.path(),
            &format!("bytes{n}.db"),
            &format!(
                "CREATE TABLE t(hash BLOB, at INTEGER);
                 INSERT INTO t VALUES (x'{hash}', 1798363275678420396)"
            ),
        );
        assert!(money::holds(&String::from_utf8_lossy(&fs::read(&db).unwrap())).contains(&"8420"));
        assert_eq!(found_in(&db), Vec::<String>::new(), "{hash}");
    }
    // An id in such bytes is taken out whole, whatever stands beside it.
    let hex: String = ID.bytes().map(|b| format!("{b:02x}")).collect();
    let db = made(
        dir.path(),
        "id.db",
        &format!("CREATE TABLE t(v BLOB); INSERT INTO t VALUES (x'ff{hex}ff')"),
    );
    assert_eq!(found_in(&db), Vec::<String>::new());
}

/// Names and figures with a point or a comma, between bytes that are no text.
#[test]
fn a_name_or_a_pointed_figure_is_found_in_the_bytes_of_a_database_and_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let named: Vec<&str> = HELD_BACK.iter().copied().filter(|w| !bare(w)).collect();
    assert_eq!(named.len(), 7);
    for (n, word) in named.iter().enumerate() {
        let name = format!("{n}.db");
        let hex: String = word.bytes().map(|b| format!("{b:02x}")).collect();
        let db = made(
            dir.path(),
            &name,
            &format!("CREATE TABLE t(v BLOB); INSERT INTO t VALUES (x'ff{hex}ff')"),
        );
        assert_eq!(
            found_in(&db),
            [format!("{name}: {word}"), format!("{name}: t.v: {word}")]
        );
        for end in ["-wal", "-shm", "-journal"] {
            let clean = made(dir.path(), &format!("{n}{end}.db"), "CREATE TABLE t(v)");
            let beside = dir.path().join(format!("{n}{end}.db{end}"));
            // A first byte of zero is a journal that is done with.
            fs::write(&beside, format!("\0 {word} 8420 \0")).unwrap();
            assert_eq!(
                search(&[clean, beside.clone()], HELD_BACK),
                [format!("{}: {word}", beside.display())]
            );
        }
    }
}

/// A change still in the log beside a database is read with the database.
#[test]
fn an_amount_still_in_the_log_beside_a_database_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.db");
    let open = Connection::open(&path).unwrap();
    open.execute_batch(
        "PRAGMA journal_mode = WAL; CREATE TABLE t(cents, shop);
         PRAGMA wal_checkpoint(TRUNCATE);
         INSERT INTO t VALUES (-8420, 'COFFEE CART')",
    )
    .unwrap();
    let log = dir.path().join("cache.db-wal");
    assert_eq!(
        search(&[log.clone(), path.clone()], HELD_BACK),
        [
            format!("{}: COFFEE CART", log.display()),
            format!("{}: t.cents: 8420", path.display()),
            format!("{}: t.shop: COFFEE CART", path.display()),
        ]
    );
}

/// A row that is deleted can leave its bytes in the file, where no table gives them. brain's own
/// connections wipe them (`secure_delete`); this one does not.
#[test]
fn an_odd_amount_that_stands_only_in_freed_bytes_is_found() {
    let dir = tempfile::tempdir().unwrap();
    for (n, (text, seen)) in [
        ("739182645.07", &["739182645"][..]),
        ("73918264507", &["739182645", "73918264507"]),
        ("739,182,645", &["739,182,645"]),
        ("-739,182,645.07", &["739,182,645", "739,182,645.07"]),
    ]
    .iter()
    .enumerate()
    {
        let name = format!("{n}.db");
        let db = made(
            dir.path(),
            &name,
            &format!(
                "PRAGMA secure_delete = OFF; CREATE TABLE t(v TEXT);
                 INSERT INTO t VALUES ('paid {text} in all'); DELETE FROM t"
            ),
        );
        walk(&db, |cell| {
            assert_ne!(cell.table, "t", "the row is still there")
        });
        let want: Vec<String> = seen.iter().map(|w| format!("{name}: {w}")).collect();
        assert_eq!(words_in(&db, ODD), want, "{text}");
    }
}

/// A row written and then deleted before a checkpoint is in the log alone, where a bare number is
/// not looked for: the odd amount is found there, and 8420 beside it is not.
#[test]
fn an_odd_amount_deleted_while_still_in_the_log_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.db");
    let open = Connection::open(&path).unwrap();
    open.execute_batch(
        "PRAGMA secure_delete = ON; PRAGMA journal_mode = WAL; CREATE TABLE t(v TEXT);
         PRAGMA wal_checkpoint(TRUNCATE);
         INSERT INTO t VALUES ('paid 8420 and 739182645.07 in all'); DELETE FROM t",
    )
    .unwrap();
    let log = dir.path().join("cache.db-wal");
    assert_eq!(
        search(&[log.clone(), path], &[HELD_BACK, ODD].concat()),
        [format!("{}: 739182645", log.display())]
    );
}

/// The odd amount as a number, which is in no bytes as digits.
#[test]
fn an_odd_amount_is_found_as_a_number() {
    let dir = tempfile::tempdir().unwrap();
    for (n, (value, word)) in [
        ("73918264507", "73918264507"),
        ("-73918264507", "73918264507"),
        ("739182645", "739182645"),
        ("739182645.07", "73918264507"),
        ("-739182645.07", "73918264507"),
        ("73918264507.0", "73918264507"),
        // The next number up that can be stored, as a sum can leave it.
        ("73918264507.00002", "73918264507"),
    ]
    .iter()
    .enumerate()
    {
        let name = format!("{n}.db");
        let db = made(
            dir.path(),
            &name,
            &format!("CREATE TABLE t(cents); INSERT INTO t VALUES ({value})"),
        );
        assert_eq!(
            words_in(&db, ODD),
            [format!("{name}: t.cents: {word}")],
            "{value}"
        );
    }
}

#[test]
fn a_word_with_nothing_in_it_is_no_number() {
    assert!(!bare(""));
    assert!(bare("8420"));
}

/// The rows of a search table can be read from another table, so a word left in its index alone is
/// in no row. An amount with a point or a comma, and a name of two words, are cut there: not found.
#[test]
fn an_amount_left_only_in_a_search_index_is_found() {
    let dir = tempfile::tempdir().unwrap();
    for (n, (text, seen)) in [
        ("paid 8420 in all", &["8420"][..]),
        ("paid -73918264507 in all", &["739182645", "73918264507"]),
        ("paid 1,250.00 at COFFEE CART", &[]),
    ]
    .iter()
    .enumerate()
    {
        let name = format!("{n}.db");
        let db = made(
            dir.path(),
            &name,
            &format!(
                "PRAGMA secure_delete = ON;
                 CREATE TABLE kept(id INTEGER PRIMARY KEY, body TEXT);
                 CREATE VIRTUAL TABLE \"a \"\"b\" USING fts5(
                     body, content = 'kept', content_rowid = 'id');
                 INSERT INTO kept VALUES (1, '{text}');
                 INSERT INTO \"a \"\"b\"(rowid, body) SELECT id, body FROM kept;
                 UPDATE kept SET body = 'nothing here'"
            ),
        );
        walk(&db, |cell| {
            if cell.column == "body" {
                assert_eq!(cell.value, ValueRef::Text(b"nothing here"));
            }
        });
        let mut found = words_in(&db, &[HELD_BACK, ODD].concat());
        // A long number is looked for in the bytes too, where the index's pages hold it.
        found.retain(|line| line.contains(TERMS));
        let want: Vec<String> = seen
            .iter()
            .map(|w| format!("{name}: a \"b.{TERMS}: {w}"))
            .collect();
        assert_eq!(found, want, "{text}");
    }
}

/// brain's own search tables keep no text of their own: a read of one gives the text of the table
/// it was made from, and its index is read beside it.
#[test]
fn the_search_tables_give_their_own_text() {
    let h = Home::new();
    h.init();
    let conn = Connection::open(h.index_db()).unwrap();
    conn.execute_batch(
        "INSERT INTO session_exchanges(uuid, session, at, until, agent, text)
         VALUES ('u', 's', 1767225600000, 1767225600000, 0, 'paid 8420 in all')",
    )
    .unwrap();
    drop(conn);
    let found = found_in(&h.index_db());
    for (table, column) in [
        ("session_exchanges", "text"),
        ("session_exchanges_fts", "text"),
        ("session_exchanges_fts", TERMS),
    ] {
        let line = format!("cache.db: {table}.{column}: 8420");
        assert!(found.contains(&line), "{line} not in {found:?}");
    }
}

#[test]
#[should_panic(expected = "gone cannot be read: no such module: nomodule")]
fn a_virtual_table_no_module_reads_fails_the_search() {
    let dir = tempfile::tempdir().unwrap();
    let db = made(
        dir.path(),
        "cache.db",
        "CREATE TABLE t(v); PRAGMA writable_schema = ON;
         INSERT INTO sqlite_schema VALUES
             ('table', 'gone', 'gone', 0, 'CREATE VIRTUAL TABLE gone USING nomodule(x)')",
    );
    found_in(&db);
}

#[test]
#[should_panic(expected = "words cannot be read: its 1 rows give no value")]
fn a_search_table_that_gives_no_text_fails_the_search() {
    let dir = tempfile::tempdir().unwrap();
    let db = made(
        dir.path(),
        "cache.db",
        "CREATE VIRTUAL TABLE words USING fts5(body, content = '');
         INSERT INTO words(rowid, body) VALUES (1, 'paid 8420')",
    );
    found_in(&db);
}
