//! The two writes and one removal Task 8 and Task 14 add to `fs`, as their plans freeze them.
//! These pin names and signatures only; none of it is called here.

use std::io;
use std::path::Path;

use brain_platform::fs::{BatchWrite, Privacy, remove_unchanged, replace_unchanged_batch};

type Check<'a> = &'a dyn Fn(&[u8]) -> bool;

#[test]
fn a_batch_of_writes_gives_one_result_a_file() {
    let _: fn(&Path, &[BatchWrite<'_>], Privacy) -> Vec<io::Result<()>> = replace_unchanged_batch;
}

#[test]
fn a_removal_is_checked_against_the_bytes_it_would_remove() {
    let _: fn(&Path, &Path, Check<'_>) -> io::Result<()> = remove_unchanged;
}

#[test]
fn a_batch_write_names_the_file_the_check_and_the_bytes() {
    let always = |_: Option<&[u8]>| true;
    let write = BatchWrite {
        rel: Path::new("a.md"),
        unchanged: &always,
        bytes: b"new",
    };
    assert_eq!(write.bytes, b"new");
}
