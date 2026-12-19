# Team sync: the design

Planned: no release syncs anything yet. This page says what is being built, so it can be read and checked before anyone relies on it. The cryptography has not been independently audited.

Team sync is planned to share folders of Markdown between the computers of a team through a relay that stores ciphertext and cannot open it.

## What the relay sees

| Planned: the relay sees | Planned: the relay never sees |
| --- | --- |
| random ids for the organisation, each log and each blob | names, paths or folder names |
| one public key per computer, the same in every log that lists it, with a right and an end date | who a key belongs to |
| how many computers each log and the organisation have, which computers share which folders and which are admins | the contents of any file |
| when access changes, epoch numbers, entry counts and sequence numbers | plaintext hashes |
| padded sizes and the number of key wraps in each control entry | the times written inside sealed changes |
| request times, network addresses and each computer's clock: a request carries its time, which the relay checks against its own and does not store | any key that opens anything |
| which computer's key made each request and wrote each entry, so that computer's addresses and active times across its folders, and how often it writes to each | |

Planned: a member sees every person and computer in the team, and nothing of a folder they were not granted: not that it exists, not when it is written, not how many there are.

## The bytes

Planned. Integers are big endian. Ids are 16 bytes. A list or a byte string is a u32 count and then its items. An optional value is one byte, 0 or 1, and then the value.

### Entry

A log is a chain of entries. The code is `crates/brain-wire/src/entry.rs`.

```text
domain (u32 length 14, then "brain entry v1") | suite (1 byte, value 1) | org (16) | log (16) |
seq (u64) | prev (32) | epoch (u32) | author (32) | blobs (u32 count, 32 each) |
payload (u32 length, then bytes) | signature (64)
```

`prev` is the SHA-256 of the whole entry before it, and all zeros for the first. `author` is the Ed25519 access key that signs everything before the signature. Everything before the payload is the header, which the sealed part of the payload is bound to.

### Payload

The code is `crates/brain-seal/src/payload.rs`.

```text
wraps (u32 count, each a u32 length and a wrap) | back link (optional, a u32 length and a link) |
sealed (u32 length, then bytes)
```

The wraps and the back link are in the clear and name no one. The sealed part is a signed change to the team or a folder, or a signed batch of file changes.

### Blob, sealed payload and back link

```text
file blob:  suite (1) | file nonce (32) | commitment (32) | ciphertext | tag (16)
payload:    suite (1) | nonce (24) | commitment (32) | ciphertext | tag (16)
back link:  suite (1) | from_epoch (u32) | nonce (24) | commitment (32) | ciphertext | tag (16)
```

The cipher is XChaCha20-Poly1305. The commitment is checked before anything is opened. A file and a sealed payload are padded with Padmé, with a floor of 4096 bytes, before they are sealed. A blob is stored under the SHA-256 of its bytes.

### Key wrap

A log's key is wrapped to each computer that may read it with HPKE in base mode: the X-Wing KEM (X25519 with ML-KEM-768, KEM id `0x647a`), HKDF-SHA256 and ChaCha20-Poly1305.

```text
suite (1) | encapsulated key (1120) | ciphertext | tag (16)
```

### Vectors

The layouts above are pinned by vectors built by a separate program. They are written out, with their inputs, in `crates/brain-seal/DESIGN.md`. The SHA-256 of each sealed result:

```text
file.sha256    = 9bc2a11e5abcbc81b646413dcacb9cf44073fa0df66b91be0f9686a0aa3409de
payload.sha256 = bdc8ad374f137ae0b92ab1ce93248dfa5d3eb545ee53bdb46fc9b2f1c9183cb6
back.sha256    = 6c5e8d116c70eb92eff2e6c981fab30423d298f0fbab2c28cfb38014325370bf
```

The key wrap is checked against a published vector of the rust-hpke repository.

## Check it yourself

These run today, against the code in this repository.

- The relay links none of the listed crates that could open what it stores: `cargo test -p brain-repo-rules the_relay_never_links_a_decryptor`, or read the output of `cargo tree -p brain-relay -e normal,build,dev --target all --all-features`.
- The sealed bytes are the ones written down: `cargo test -p brain-seal the_published_vectors_open`.
- What the relay takes and refuses: `cargo test -p brain-relay`.

A deployed relay runs whatever its operator deployed. These checks say what the code does, not what a server runs. The design therefore keeps the contents of files, and their names and paths, out of the server's reach whatever code it runs. It can still see everything in the first column above.

## Limits

- Planned: key wraps and identity signatures are post-quantum hybrid. The relay's access keys, request signatures, entry signatures and tickets are Ed25519 alone.
- Planned: the post-quantum libraries have had no independent audit. If ML-KEM or ML-DSA is broken, what remains is the X25519 and Ed25519 half.
- Planned: removing a computer asks it to delete the copies it received that it has not changed since. It may never do so, and nothing reaches copies made elsewhere.
- Planned: a computer that leaves while offline keeps its copies.
- Planned: a removal takes effect log by log.
- Planned: a removed member's ticket stays valid until it ends. It can fill join requests, but stores no blob and makes no log. Anyone holding a team ticket can keep all five join requests open and stop every join until the ticket ends; a limit by address slows this and does not stop it.
- Planned: a malicious update of the client reads everything.
- Planned: a relay can withhold or delete.
- Planned: a relay working with a removed computer can hide every newer entry from one member, who then keeps sealing under the old key. With a removed owner it could also make folder logs, add computers and change keys for that member; with a removed writer it could put files into that member's folder; with a removed owner it could make that member's computer believe it was removed and wipe. No change to the client alone prevents this.
- Planned: a forged grant on the relay opens nothing, and a forged removal never wipes.
- Planned: a dishonest relay working with a stolen owner key can use up a log's epoch numbers, which only a new team cures.
- Planned: one stolen owner computer can take a folder for good, or the team's relay, the recovery kit included. The cure is a new folder, or a new team, made from a copy that survives.
- Planned: whoever holds the recovery kit decides between two owners.
- Planned: an owner who is made a member keeps every folder until removed from it.
- Planned: the 72 hour delay on recovery is enforced by the relay alone.
