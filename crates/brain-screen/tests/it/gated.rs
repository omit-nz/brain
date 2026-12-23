//! Every title, address and document a review named as gated, with the never rows it was gated
//! by: what the head at 31e13c04 gated and what each round since found. A window gated once
//! stays gated, so a change that lets one through turns its row red. A new guard adds its rows
//! here. A row gives what the probe read, never what it failed to read, so the stops that turn on
//! another probe answer are held in gate.rs, which drives the probe call by call: a missing
//! title or a missing address, a locked or idle screen, secure input, a never app, a sensitive
//! app, a password field, a private window or one of unknown privacy, web in an uncatalogued
//! app, and a window changed or a tab switched while it was read.

use std::path::Path;

use brain_screen::{Gated, Kind, Never, read};

use crate::{Rows, browser, editor, on, probe};

/// The window as the probe gives it.
enum W {
    Title(&'static str),
    Url(&'static str),
    /// A document under the fixture folder, under a neutral title.
    Doc(&'static str),
    /// A document reached through a link, or under `/`: Unix only.
    UnixDoc(&'static str),
}
use W::{Doc, Title, UnixDoc, Url};

/// A never row as `(kind, key, names)`. `raw` is a folder row written past the store's checks;
/// `<root>` in a key is the fixture folder.
type N = (&'static str, &'static str, &'static [&'static str]);

const TUI: N = ("client", "tui", &[]);
const KR: N = (
    "client",
    "kr",
    &["Kowhai-Rata Joinery", "kowhai-rata.example"],
);
const LETTERS: N = ("folder", "Private Letters", &[]);
const ARCHIVE: N = ("folder", "<root>/Archive", &[]);
const MARKS: N = ("client", "marks", &["!!!", "tuiglass.example"]);
const GONE: N = (
    "client",
    "gone",
    &[
        "Ruru Cartage",
        "rurucartage.example",
        "desk@rurucartage.example",
    ],
);
const G: Gated = Gated::Client;
const F: Gated = Gated::Folder;

#[rustfmt::skip]
const ROWS: &[(&str, W, &[N], Gated)] = &[
    // 31e13c04: titles and addresses.
    ("31e1", Title("quote.md - tui glassworks"), &[TUI], G),
    ("31e1", Title("tui-glassworks - Editor"), &[TUI], G),
    ("31e1", Title("~/jobs/Tui_Glassworks/quote.md"), &[TUI], G),
    ("31e1", Title("Re: accounts@tuiglass.example - Draft"), &[TUI], G),
    ("31e1", Url("https://tuiglass.example/"), &[TUI], G),
    ("31e1", Url("https://crm.TUIGLASS.example:8443/a"), &[TUI], G),
    ("31e1", Title("~/notes/private letters/bank.md - Made Up"), &[LETTERS], F),
    ("31e1", Title("Private Letters"), &[LETTERS], F),
    // 31e13c04: documents.
    ("31e1", Doc("clients/tui/quote.md"), &[TUI], F),
    ("31e1", Doc("journal/today.md"), &[], F),
    ("31e1", Doc("journal/body.md"), &[], F),
    ("31e1", Doc("broken/plain.md"), &[], F),
    ("31e1", Doc("Private Letters/a.txt"), &[LETTERS], F),
    ("31e1", Doc("Tui Glassworks/quote.txt"), &[TUI], G),
    ("31e1", Doc("work/tui glassworks 2026/plan.txt"), &[TUI], G),
    ("31e1", Doc("work/tui-glassworks/quote.txt"), &[TUI], G),
    ("31e1", Doc("work/Tui_Glassworks/quote.txt"), &[TUI], G),
    ("31e1", Doc("jobs/Kowhai-Rata Joinery/quote.txt"), &[KR], G),
    ("31e1", Doc("jobs/Kowhai_Rata Joinery/quote.txt"), &[KR], G),
    ("31e1", Doc("jobs/kowhai-rata.example/quote.txt"), &[KR], G),
    ("31e1", Doc("jobs/kowhai_rata.example/quote.txt"), &[KR], G),
    ("31e1", Doc("jobs/kowhai rata joinery/quote.txt"), &[KR], G),
    ("31e1", Doc("open/missing.md"), &[], F),
    // 31e13c04: sensitive sites, off by default, and a never site.
    ("31e1", Url("https://vault.bitwarden.com/#/login"), &[], Gated::Sensitive),
    ("31e1", Url("https://www.paypal.com/myaccount/summary"), &[], Gated::Sensitive),
    ("31e1", Url("https://www.nhs.uk/nhs-app/"), &[], Gated::Sensitive),
    ("31e1", Url("https://outlook.live.com/mail/0/"), &[], Gated::Sensitive),
    ("31e1", Url("https://web.whatsapp.com/"), &[], Gated::Sensitive),
    ("31e1", Url("https://mail.google.com/mail/u/0"), &[], Gated::Sensitive),
    ("31e1", Url("https://docs.made-up-wiki.example/plan"), &[("site", "made-up-wiki.example", &[])], Gated::Never(Kind::Site)),
    // 31e13c04: a client renamed, then dropped from the directory, by the names its row kept.
    ("31e1", Title("Ruru Cartage - invoice.md"), &[GONE], G),
    ("31e1", Title("ssh desk@rurucartage.example"), &[GONE], G),
    ("31e1", Title("rurucartage.example - Files"), &[GONE], G),
    // 31e13c04 and round 6 I1: an empty title or a blank one.
    ("31e1", Title(""), &[], Gated::NoTitle),
    ("r6 I1", Title("  "), &[], Gated::NoTitle),
    // Round 5 M2: a slug of a spaced name.
    ("r5 M2", Title("kowhai-rata-joinery - Editor"), &[KR], G),
    ("r5 M2", Title("kowhai_rata_joinery - Editor"), &[KR], G),
    // Round 6.
    ("r6 I2", Title("Ka\u{304}inga Glassworks - Editor"), &[("client", "ka", &["Kāinga Glassworks"])], G),
    ("r6 I2", Title("Tui\u{a0}Glassworks - Editor"), &[TUI], G),
    ("r6 I2", Title("tui.glassworks - Editor"), &[TUI], G),
    ("r6 I2", Title("東京建設の見積 - Editor"), &[("client", "jp", &["東京建設"])], G),
    ("r6 I2", Doc("MÉDICAL/x.txt"), &[("folder", "Médical", &[])], F),
    ("r6 I2", Doc("Me\u{301}dical/x.txt"), &[("folder", "Médical", &[])], F),
    ("r6 I3", UnixDoc("link/quote.md"), &[], F),
    ("r6 I4", Doc("clients"), &[], F),
    ("r6 I4", Doc("work/tui-glassworks"), &[TUI], G),
    ("r6 I5", Url("https://tuiglass.example/"), &[("client", "t", &["https://tuiglass.example"])], G),
    ("r6 I5", Url("https://tuiglass.example/"), &[("client", "t", &["*.tuiglass.example"])], G),
    ("r6 I5", Url("https://tuiglass.example/"), &[("client", "t", &["www.tuiglass.example"])], G),
    ("r6 I7", Url("docs.made-up-wiki.example/plan"), &[], Gated::NoAddress),
    ("r6 M1", Url("data:,a.b"), &[], Gated::NoAddress),
    ("r6 I7", Url("https://intranet/"), &[], Gated::NoAddress),
    ("r6 I7", Doc("Archive/x.txt"), &[ARCHIVE], F),
    ("r6 I7", Doc("open/big.md"), &[], F),
    ("r6 M2", Title("Plan - Made Up"), &[("client", "gone", &[])], Gated::Unreadable),
    // Round 7.
    ("r7 I1", Title("~/notes/🔒/bank.txt - Made Up"), &[("folder", "🔒", &[])], F),
    ("r7 I1", Doc("🔒/bank.txt"), &[("folder", "🔒", &[])], F),
    ("r7 I2", Title("Invoices - tuiglass.example"), &[("client", "t", &["https://tuiglass.example"])], G),
    ("r7 I2", Title("Invoices - tuiglass.example"), &[("client", "t", &["www.tuiglass.example"])], G),
    ("r7 I4", Doc("Archive"), &[ARCHIVE], F),
    ("r7 I4", Url("https://tuiglass.example/"), &[("client", "t", &[".tuiglass.example"])], G),
    ("r7 I4", Url("https://tuiglass.example/"), &[("client", "t", &["tuiglass.example/portal"])], G),
    ("r7 M1", Title("Kea Joineryの見積 - Editor"), &[("client", "kea", &[])], G),
    ("r7 M1", Title("見積Kea Joinery"), &[("client", "kea", &[])], G),
    ("r7 M1", Title("Ruru建設の見積"), &[("client", "mix", &["Ruru建設"])], G),
    // Round 8.
    ("r8 I1", Title("Kea工房 - Editor"), &[("client", "space", &["Kea 工房"])], G),
    // Round 9.
    ("r9 I1", Title("Tui Glassworks™ - Brand guide"), &[TUI], G),
    ("r9 I1", Title("Moa Signs - quote.md"), &[("client", "tm", &["Moa Signs™"])], G),
    ("r9 I1", Doc("Tui Glassworks™ assets/quote.txt"), &[TUI], G),
    ("r9 I2", UnixDoc("open/diary.md"), &[], F),
    ("r9 I3", Title("!!! - quote.md"), &[MARKS], G),
    ("r9 I3", Doc("!!!/quote.txt"), &[MARKS], G),
    ("r9 I3", Title("=\u{338}=\u{338} - quote.md"), &[("client", "ne", &["≠≠"])], G),
    ("r9 I3", Title("🔒 quote.md"), &[("client", "m", &["🔒", "!!!"])], G),
    ("r9 I4", Title("x.txt - Archive - Editor"), &[ARCHIVE], F),
    ("r9 I4", Doc("jobs/sealed/x.md"), &[("folder", "jobs/sealed", &[])], F),
    ("r9 I5", Url("https://xn--kinga-fwa.example/"), &[("client", "a", &["kāinga.example"])], G),
    ("r9 I5", Url("https://xn--rr-guab.example/"), &[("site", "rūrū.example", &[])], Gated::Never(Kind::Site)),
    ("r9 I6", Url("https://tuiglass.example/"), &[("client", "t", &["https://me@tuiglass.example"])], G),
    ("r9 I6", Url("https://tuiglass.example/"), &[("client", "t", &["@tuiglass.example"])], G),
    ("r9 M1", Title("大阪建設の見積"), &[("client", "o", &["大阪 建設"])], G),
    ("r9 M1", Title("名古屋 建設の見積"), &[("client", "n", &["名古屋建設"])], G),
    ("r9 M1", Title("키위건설의 견적"), &[("client", "k", &["키위건설"])], G),
    ("r9 M2", UnixDoc("x.txt"), &[("folder", "/", &[])], F),
    // Round 10.
    ("r10 I1", Title("kāinga.example - Brand guide"), &[("client", "a", &["www.kāinga.example"])], G),
    ("r10 I1", Title("kāinga.example - Brand guide"), &[("client", "a", &["https://kāinga.example"])], G),
    ("r10 I1", Title("kāinga.example - Brand guide"), &[("client", "a", &["kāinga.example/portal"])], G),
    ("r10 I1", Title("kāinga.example - Brand guide"), &[("client", "a", &["https://me@www.kāinga.example"])], G),
    ("r10 I1", Title("kāinga.example - Brand guide"), &[("client", "a", &["www.xn--kinga-fwa.example"])], G),
    ("r10 I2", UnixDoc("open/alias"), &[], F),
    ("r10 I3", Title("Tui Glassworks℠ - Brand guide"), &[TUI], G),
    ("r10 I3", Title("x - private - Editor"), &[("folder", "clients\\private\\", &[])], F),
    ("r10 M1", Title("Plan - Made Up"), &[("raw", " ", &[])], Gated::Unreadable),
    ("r10 M2", Title("Ruru Glassworks™ - Brand guide"), &[("client", "g", &["Ruru GlassworksTM"])], G),
    ("r10 M4", Url("https://Ä\u{fffd}.rūrū.example/"), &[("site", "rūrū.example", &[])], Gated::Never(Kind::Site)),
    // Round 11.
    ("r11 M1", Title("Moa SignsTM - quote.md"), &[("client", "tm", &["Moa Signs™"])], G),
    ("r11 M1", Doc("Moa SignsTM assets/quote.txt"), &[("client", "tm", &["Moa Signs™"])], G),
    ("r11 M2", Title("키위건\u{d7cb}의 견적"), &[("client", "k", &["키위건\u{d7cb}"])], G),
    ("r11 M2", Title("키위\u{a965}의 견적"), &[("client", "k", &["키위\u{a965}"])], G),
    // Round 12: a sign that decomposes to letters or digits, typed against a name, and a name
    // held as the letters of the sign a title writes.
    ("r12 I1", Title("Tui Glassworks\u{33C7} - quote"), &[TUI], G),
    ("r12 I1", Title("Tui Glassworks\u{32CF} - quote"), &[TUI], G),
    ("r12 I1", Title("\u{33CD}Tui Glassworks - quote"), &[TUI], G),
    ("r12 I1", Title("Tui Glassworks\u{1F16B} - quote"), &[TUI], G),
    ("r12 I1", Title("Tui Glassworks\u{1D40}\u{1D39} - quote"), &[TUI], G),
    ("r12 I1", Title("1\u{FE0F}\u{20E3}Tui Glassworks - Notes"), &[TUI], G),
    ("r12 I1", Title("1\u{FE0F}\u{20E3}Private Letters"), &[LETTERS], F),
    ("r12 I1", Title("Moa Signs™ - quote.md"), &[("client", "tm", &["Moa SignsTM"])], G),
    ("r12 I3", Title("Kea Joinery의 견적"), &[("client", "kea", &[])], G),
    ("r12 I3", Title("견적Kea Joinery"), &[("client", "kea", &[])], G),
    ("r12 I3", Title("見積 Kea Joinery"), &[("client", "kea", &[])], G),
    // A private folder given through a link holds by where it leads, and a domain typed in
    // letters is found by its ASCII host.
    ("r12 I4", UnixDoc("vault/x.txt"), &[("folder", "<root>/alias", &[])], F),
    ("r12 I4", Title("ssh xn--kinga-fwa.example"), &[("client", "a", &["www.kāinga.example"])], G),
    // A folder path that ends in a wildcard holds what is under it; one with no comparable form
    // cannot be held, so the never list is unreadable.
    ("r12 M1", Doc("Archive/x.txt"), &[("folder", "<root>/Archive/*", &[])], F),
    ("r12 M1", UnixDoc("vault/x.txt"), &[("folder", "<root>/alias/**/", &[])], F),
    ("r12 M1", Title("x - sealed - Editor"), &[("folder", "jobs\\sealed\\*", &[])], F),
    ("r12 M1", UnixDoc("x.txt"), &[("folder", "/*", &[])], F),
    ("r12 M1", UnixDoc("x.txt"), &[("raw", "<root>/Gone/..", &[])], Gated::Unreadable),
    ("r12 M1", Doc("Archive/x.txt"), &[("folder", "<root>/Archive/**/*", &[])], F),
    // Characters that show as nothing: inside a word, between two, in a name, and the selectors
    // of a symbol on either side.
    ("r12 M2", Title("Tui Glass\u{ad}works - Editor"), &[TUI], G),
    ("r12 M2", Title("Tui Glass\u{200b}works™ - Editor"), &[TUI], G),
    ("r12 M2", Title("Tui\u{200b}Glassworks™ - Editor"), &[TUI], G),
    ("r12 M2", Title("Moa Si\u{ad}gns™ - Editor"), &[("client", "tm", &["Moa SignsTM"])], G),
    ("r12 M2", Title("Moa\u{200b}Signs™ - Editor"), &[("client", "tm", &["Moa SignsTM"])], G),
    ("r12 M2", Title("Tui Glassworks - Editor"), &[("client", "tg", &["Tui Glass\u{ad}works"])], G),
    ("r12 M2", Title("\u{2764} - Editor"), &[("folder", "\u{2764}\u{fe0f}", &[])], F),
    ("r12 M2", Title("\u{2764}\u{fe0f}\u{2764}\u{fe0f}"), &[("folder", "\u{2764}\u{2764}", &[])], F),
    // Round 13: a note that cannot be read, and a document of any name that does not resolve.
    ("r13", Doc("open/latin.md"), &[], F),
    ("r13", Doc("open/missing.txt"), &[], F),
    // A folder key with no name to hold it by.
    ("r13", Title("Plan - Made Up"), &[("raw", "./", &[])], Gated::Unreadable),
    ("r13", Title("Plan - Made Up"), &[("raw", "\u{200e}", &[])], Gated::Unreadable),
    // A root folder has no part to name, and still holds the titles that show a path.
    ("r13", Title("/etc/hosts - Editor"), &[("folder", "/", &[])], F),
    // One letter with no symbol is the whole name, whatever is typed against it.
    ("r13", Title("Q - quote.md"), &[("folder", "Q.", &[])], F),
    ("r13", Title("Q - quote.md"), &[("folder", "Q\u{2122}", &[])], F),
    ("r13", Title("Q - quote.md"), &[("folder", "Q\u{200e}", &[])], F),
    ("r13", Title("Q - quote.md"), &[("folder", "(Q)", &[])], F),
    // With a symbol it is held by the two together, without what else is typed against them.
    ("r13", Title("C++ - q"), &[("client", "tm", &["C++\u{2122}"])], G),
    ("r13", Title("C++ - q"), &[("folder", "C++\u{1D40}\u{1D39}", &[])], F),
    ("r13", Title("C++ - q"), &[("folder", "C++.", &[])], F),
    ("r13", Title("C\u{ad}++ - q"), &[("folder", "C++", &[])], F),
    // One letter that can be a word stays one beside a symbol.
    ("r13", Title("東の見積 - Editor"), &[("folder", "東+", &[])], F),
    ("r13", Title("집 - Editor"), &[("folder", "집+", &[])], F),
    // Hangul fillers show as nothing.
    ("r13", Title("Tui Glass\u{115f}works - Editor"), &[TUI], G),
    ("r13", Title("Tui Glass\u{1160}works - Editor"), &[TUI], G),
    ("r13", Title("Tui Glass\u{3164}works - Editor"), &[TUI], G),
    ("r13", Title("Tui Glass\u{ffa0}works - Editor"), &[TUI], G),
    // A Korean name is found before a particle, and with or without its space.
    ("r13", Title("기아의 견적"), &[("client", "k", &["기아"])], G),
    ("r13", Title("키위건설의 견적"), &[("client", "k", &["키위 건설"])], G),
    // An Old Korean letter is Hangul too: a name that ends in one ends where another script starts.
    ("r13", Title("키위\u{119e}v2 - Editor"), &[("client", "k", &["키위\u{119e}"])], G),
    ("r13", Title("키위\u{a965}v2 - Editor"), &[("client", "k", &["키위\u{a965}"])], G),
    ("r14", Title("키위\u{d7cb}v2 - Editor"), &[("client", "k", &["키위\u{d7cb}"])], G),
    // A stored key with `..` in it names no folder, whether or not it resolves.
    ("r14", Title("Plan - Made Up"), &[("raw", "clients/..", &[])], Gated::Unreadable),
];

#[test]
fn every_window_named_as_gated_stays_gated() {
    let notes = tempfile::tempdir().unwrap();
    let root = notes.path();
    tree(root);
    let mut wrong = Vec::new();
    for (round, window, rows, want) in ROWS {
        let mut store = Rows::default();
        for &(kind, key, names) in *rows {
            let key = key.replace("<root>", &root.to_string_lossy());
            let kind = match kind {
                "client" => Kind::Client,
                "folder" => Kind::Folder,
                "site" => Kind::Site,
                "raw" => {
                    store.raw.push(("folder", key));
                    continue;
                }
                other => panic!("{round}: no never row of kind {other}"),
            };
            let names = names.iter().map(|n| n.to_string()).collect();
            store.never.push(Never { kind, key, names });
        }
        let rules = crate::rules(&store);
        let (mut p, what) = match window {
            Title(t) => {
                let mut p = probe(editor());
                p.window_title = [Some((*t).into()), Some((*t).into())].into();
                (p, *t)
            }
            Url(u) => {
                let mut p = probe(browser());
                p.browser_url = [Some((*u).into())].into();
                (p, *u)
            }
            Doc(d) | UnixDoc(d) => {
                if matches!(window, UnixDoc(_)) && !cfg!(unix) {
                    continue;
                }
                let mut p = probe(editor());
                p.document = [Some(root.join(d))].into();
                (p, *d)
            }
        };
        let got = read(&mut p, &on(), &rules);
        if got.as_ref().err() != Some(want) {
            wrong.push(format!("{round}: {what}: {got:?}, not {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The folders, notes, floors and links the document rows name.
fn tree(root: &Path) {
    for dir in [
        "clients/tui",
        "journal",
        "broken",
        "open",
        "store",
        "Archive",
        "work/tui-glassworks",
        "vault",
    ] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    let floor = "min_tier = \"commercial\"\n";
    std::fs::write(root.join("clients/.brain-floor.toml"), floor).unwrap();
    std::fs::write(root.join("broken/.brain-floor.toml"), "not toml [").unwrap();
    let no_ai = "---\ntags: [no-ai]\n---\nA made-up day.\n";
    std::fs::write(root.join("journal/today.md"), no_ai).unwrap();
    std::fs::write(root.join("journal/body.md"), "A made-up day. #no-ai\n").unwrap();
    std::fs::write(root.join("store/3f9a"), no_ai).unwrap();
    let big = "a".repeat(usize::try_from(brain_note::MAX_NOTE_BYTES).unwrap() + 1);
    std::fs::write(root.join("open/big.md"), big).unwrap();
    std::fs::write(root.join("open/latin.md"), b"A made-up caf\xe9. #no-ai\n").unwrap();
    #[cfg(unix)]
    for (link, to) in [
        ("link", "clients/tui"),
        ("open/diary.md", "store/3f9a"),
        ("open/alias", "journal/today.md"),
        ("alias", "vault"),
    ] {
        std::os::unix::fs::symlink(root.join(to), root.join(link)).unwrap();
    }
    // Every other document named is a plain file.
    for (_, window, _, _) in ROWS {
        if let Doc(d) | UnixDoc(d) = window {
            let path = root.join(d);
            if !d.starts_with("open/missing.") && std::fs::symlink_metadata(&path).is_err() {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, "x").unwrap();
            }
        }
    }
}
