# brain-seal

All the cryptography of brain's team sync, in one crate: what is sealed, how, and under which
keys, and the signatures of a computer's identity. It does no input or output, opens no database and depends on no other part of brain.

**It has not been independently audited.** Do not rely on it to protect anything yet. Team sync
is planned and in no release, and nothing calls this crate.

[DESIGN.md](DESIGN.md) writes down every byte and gives the vectors.

## Fuzzing

With a nightly toolchain and `cargo-fuzz`, from this folder:

```sh
cargo +nightly fuzz run open_file
cargo +nightly fuzz run open_payload
cargo +nightly fuzz run join_decode
cargo +nightly fuzz run unpad
cargo +nightly fuzz run unwrap
```
