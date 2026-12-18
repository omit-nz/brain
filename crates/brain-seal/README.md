# brain-seal

All the cryptography of brain's team sync, in one crate. So far it holds how a stored length is
padded. It does no input or output, opens no database and depends on no other part of brain.

**It has not been independently audited.** Do not rely on it to protect anything yet. Team sync
is planned and in no release, and nothing calls this crate.

[DESIGN.md](DESIGN.md) writes down every byte.

## Fuzzing

With a nightly toolchain and `cargo-fuzz`, from this folder:

```sh
cargo +nightly fuzz run unpad
```
