//! What team sync asks before a note's text goes out: brain's index, as every shared reader reads
//! it.

use std::path::Path;

use anyhow::Result;
use brain_index::Index;
use brain_note::rel_key;
use brain_sync::folder::Judged;

/// What the index in `data` says of the text of hash `text` at `rel` in the vault `vault`, the
/// hash of the very bytes to be sent; no note is read here. `Clear` only where a pass has read that
/// text and a shared reader is given it: no filter holds it, no floor covers it, and
/// `Sharing::effective` over the record makes it shared. Whatever cannot be asked is `NotYet`, so
/// nothing goes out and it is asked again.
pub fn judge(data: &Path, vault: &Path, rel: &Path, text: [u8; 32]) -> Judged {
    verdict(asked(data, vault, rel, text))
}

fn verdict(asked: Result<Option<bool>>) -> Judged {
    match asked {
        Ok(Some(true)) => Judged::Clear,
        Ok(Some(false)) => Judged::Held,
        Ok(None) | Err(_) => Judged::NotYet,
    }
}

/// The index is opened for each note, so a pass never reads one that was rebuilt under it.
fn asked(data: &Path, vault: &Path, rel: &Path, text: [u8; 32]) -> Result<Option<bool>> {
    let index = Index::open(data)?;
    index.check(vault)?;
    index.shares(&rel_key(rel), text)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use brain_index::files;
    use brain_note::Vault;
    use brain_platform::clock::{Clock, SystemClock};
    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};
    use sha2::{Digest, Sha256};

    use super::*;

    struct Indexed {
        _dir: tempfile::TempDir,
        data: PathBuf,
        vault: Vault,
    }

    /// A vault holding `notes`, read by one pass, with no folder shared. Only the daemon shares
    /// one, so what a shared folder lets go is tested at `Index::shares`, in brain-index.
    fn indexed(notes: &[(&str, &str)]) -> Indexed {
        let dir = tempfile::tempdir().unwrap();
        let (data, root) = (dir.path().join("data"), dir.path().join("vault"));
        for made in [&data, &root] {
            create_dir_private(made).unwrap();
        }
        for (rel, text) in notes {
            put(&root, rel, text);
        }
        let vault = Vault::open(&root).unwrap();
        brain_index::upgrade::ready(&data, &vault, SystemClock.now()).unwrap();
        let mut index = Index::open(&data).unwrap();
        index.reindex(&vault, SystemClock.now()).unwrap();
        Indexed {
            _dir: dir,
            data,
            vault,
        }
    }

    fn put(root: &Path, rel: &str, text: &str) {
        write_atomic(root, Path::new(rel), text.as_bytes(), Privacy::Private).unwrap();
    }

    fn hash(text: &str) -> [u8; 32] {
        Sha256::digest(text).into()
    }

    impl Indexed {
        fn judged(&self, rel: &str, text: &str) -> Judged {
            judge(&self.data, &self.vault.root, Path::new(rel), hash(text))
        }
    }

    #[test]
    fn only_a_yes_of_the_index_is_clear() {
        assert_eq!(verdict(Ok(Some(true))), Judged::Clear);
        assert_eq!(verdict(Ok(Some(false))), Judged::Held);
        assert_eq!(verdict(Ok(None)), Judged::NotYet);
        assert_eq!(verdict(Err(anyhow::anyhow!("no index"))), Judged::NotYet);
    }

    #[test]
    fn a_text_is_judged_as_the_index_read_it() {
        let found = indexed(&[("team/a.md", "one\n")]);
        let read = found.judged("team/a.md", "one\n");
        assert_eq!(read, Judged::Held, "nothing is shared");
        // The same size, so only the words tell the two apart. The file says one thing and the
        // bytes to be sent another: the bytes are what is asked about.
        put(&found.vault.root, "team/a.md", "two\n");
        assert_eq!(found.judged("team/a.md", "one\n"), Judged::Held);
        assert_eq!(found.judged("team/a.md", "two\n"), Judged::NotYet);
        assert_eq!(found.judged("team/new.md", "one\n"), Judged::NotYet);
    }

    #[test]
    fn an_index_that_cannot_be_asked_lets_nothing_go() {
        let found = indexed(&[("team/a.md", "one\n")]);
        // Another vault than the index's, though the path and the words are the very same.
        let other = tempfile::tempdir().unwrap();
        put(other.path(), "team/a.md", "one\n");
        let asked = judge(
            &found.data,
            other.path(),
            Path::new("team/a.md"),
            hash("one\n"),
        );
        assert_eq!(asked, Judged::NotYet);

        put(&found.data, files::CACHE, "not a database");
        assert_eq!(found.judged("team/a.md", "one\n"), Judged::NotYet);
    }
}
