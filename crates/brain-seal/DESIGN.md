# brain-seal: the design

Every byte this crate writes. It has not been independently audited. Integers are big endian.
Ids (organisation, log, file) are 16 bytes. Fields follow each other with no separator or length
unless one is written here.

## Padding

A stored length says little about what is in it. `padded_len(n)` is Padmé with a floor: take
`n' = max(n, 4096)`, `E = floor(log2 n')`, `S = floor(log2 E) + 1`, and round `n'` up to a
multiple of `2^(E - S)`.

A padded value is the length of the bytes as a u32, the bytes, then zeros up to
`padded_len(4 + length)`. A reader refuses any other total length and any pad byte that is not
zero.

## Sealing under an epoch key

Files, the sealed part of a payload and back links have one envelope:

```text
suite (1 byte, value 1) | random (R) | commitment (32) | ciphertext | tag (16)
```

The AEAD is XChaCha20-Poly1305. Its associated data is the suite byte, the random bytes, the
commitment and then the place.

| sealed | R | place | label | plaintext |
|---|---|---|---|---|
| file blob | 32, the file nonce | org, log, epoch (u32), file id | `brain/v1/file` | padded |
| payload | 24, the nonce | the entry's header bytes | `brain/v1/meta` | padded |
| back link | 24, the nonce | org, log, the new epoch (u32) | `brain/v1/back` | the previous epoch key, 32 bytes, not padded |

Both derivations are HKDF-SHA256 with the epoch key as input and the random bytes as salt:

- `info = label | place`: the first 32 bytes are the AEAD key. A file takes the next 24 as its
  AEAD nonce. A payload and a back link use their random bytes as the nonce.
- `info = "brain/v1/commit" | label | place`: the 32 byte commitment.

So a stored blob is its padded length and 81 bytes, a sealed payload its padded length and 73,
and a back link 105 bytes. No id is stored in a blob: the reader knows its place from the signed
payload that names it.

A reader checks in this order and stops at the first that fails:

1. for a file, the SHA-256 of the blob is the one the signed payload names;
2. the suite byte is 1;
3. the commitment, compared in constant time, before anything is decrypted;
4. the AEAD tag, then the padding.

## Vectors

Built from the layouts above by a separate program (Python's `hmac` and `hashlib`, and an
XChaCha20-Poly1305 written for it and checked against draft-irtf-cfrg-xchacha-03 A.3.1), so the
crate is not checked only against itself. `the_published_vectors_open` reads them from this file.
The test of the AEAD itself is that draft vector. Inputs:

```text
epoch_key = 1111111111111111111111111111111111111111111111111111111111111111
old_epoch_key = 7777777777777777777777777777777777777777777777777777777777777777
org = 22222222222222222222222222222222
log = 33333333333333333333333333333333
epoch = 00000007
file_id = 44444444444444444444444444444444
file_nonce = 5555555555555555555555555555555555555555555555555555555555555555
nonce = 666666666666666666666666666666666666666666666666
plain = 61206e6f746520696e20612073686172656420666f6c646572
header = 616e20656e74727920686561646572
```

What each seals to: its length, its first bytes (suite, random, commitment), its tag and the
SHA-256 of all of it.

```text
file.length = 1051
file.start = 0155555555555555555555555555555555555555555555555555555555555555554a5c332edb2303c426e3111f485b206978a771d4819c1e1c335610d3f9eb3dad
file.tag = 2eb8e6d81e5b920312aa45323486c31e
file.sha256 = 302f754a4f08f14ea4bdd89854f6cc683c29c9f30e3cf54919a81ae96095ecbe

payload.length = 1049
payload.start = 0166666666666666666666666666666666666666666666666642c91d1c03609d71cd15dbe72430edf222bc137a289db22fe76df5cc51b475c3
payload.tag = b19422e3da2ecd602ad7f9fce0a0b980
payload.sha256 = 90960df7feadb0ba0e8b3bba51ef436a850bb7ebffdb0212106e328a8ed5a1ff

back.length = 0069
back.start = 0166666666666666666666666666666666666666666666666658985050f220a4d34a90e7d06438071ee3d1bfe2b37fa68981202fb3a50ea6cc
back.tag = 75f95eca122ade2df1631ac857ea9dc5
back.sha256 = a4a85af6962541fee8d27cab036b3bad2ff878a4430a1d41d74f9d9f79a087f6
```
