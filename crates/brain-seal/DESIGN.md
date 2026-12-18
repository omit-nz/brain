# brain-seal: the design

Every byte this crate writes. It has not been independently audited. Integers are big endian.
Ids (organisation, log, file) are 16 bytes. Fields follow each other with no separator or length
unless one is written here.

## Padding

A stored length says little about what is in it. `padded_len(n)` is Padmé with a floor: take
`n' = max(n, 4096)`, `E = floor(log2 n')`, `S = floor(log2 E) + 1`, and round `n'` up to a
multiple of `2^(E - S)`. A length that rounds past the largest u64 stays at the largest u64.

A padded value is the length of the bytes as a u32, the bytes, then zeros up to
`padded_len(4 + length)`. A reader refuses any other total length and any pad byte that is not
zero.

## Sealing under an epoch key

Files, the sealed part of a payload and back links have one envelope, with one extra field in a
back link:

```text
file blob:  suite (1 byte, value 1) | file nonce (32) | commitment (32) | ciphertext | tag (16)
payload:    suite (1 byte, value 1) | nonce (24) | commitment (32) | ciphertext | tag (16)
back link:  suite (1 byte, value 1) | from_epoch (u32) | nonce (24) | commitment (32) | ciphertext | tag (16)
```

The AEAD is XChaCha20-Poly1305. The commitment is not in the associated data: it is checked before
anything is decrypted.

| sealed | place | associated data | plaintext |
|---|---|---|---|
| file blob | org, log, epoch (u32), file id: 52 bytes, not stored | suite, file nonce, place | padded |
| payload | the entry's header bytes | suite, nonce, header | padded |
| back link | org, log, the new epoch (u32), `from_epoch` (u32): 40 bytes | suite, place | the previous epoch key, 32 bytes, not padded |

`from_epoch` is the epoch of the old key. It is stored in the link in the clear and is the last
field of the place, so a link opens only to the epoch it names.

The derivations are HKDF-SHA256 with the epoch key as input and the file nonce, or the nonce, as
salt. A label is `brain/v1/file`, `brain/v1/meta` or `brain/v1/back`:

- `info = label | suite byte | place`: the first 32 bytes are the AEAD key. A file takes the next
  24 as its AEAD nonce, 56 bytes in all. A payload and a back link use their stored nonce as the
  AEAD nonce.
- `info = "brain/v1/commit" | label | suite byte | place`: the 32 byte commitment.

So a stored blob is its padded length and 81 bytes, a sealed payload its padded length and 73,
and a back link 109 bytes. No id is stored in a blob: the reader knows its place from the signed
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
from_epoch = 00000006
file_id = 44444444444444444444444444444444
file_nonce = 5555555555555555555555555555555555555555555555555555555555555555
nonce = 666666666666666666666666666666666666666666666666
plain = 61206e6f746520696e20612073686172656420666f6c646572
header = 616e20656e74727920686561646572
```

What each seals to: its length, its first bytes (suite, front, random, commitment), its tag and the
SHA-256 of all of it.

```text
file.length = 1051
file.start = 0155555555555555555555555555555555555555555555555555555555555555555f5ac78e9f1a7013395be0d4307a8589515897f8bfe9e8ca30456941b69f7f6d
file.tag = 3876be5431d0d593d61382aac5a52fa6
file.sha256 = 9bc2a11e5abcbc81b646413dcacb9cf44073fa0df66b91be0f9686a0aa3409de

payload.length = 1049
payload.start = 016666666666666666666666666666666666666666666666669ef8cae533ec5554e6b56e7be9e5409d0f729b449596732993e93efca45a9cd7
payload.tag = 9a2348759d58345a14fe129217224ae4
payload.sha256 = bdc8ad374f137ae0b92ab1ce93248dfa5d3eb545ee53bdb46fc9b2f1c9183cb6

back.length = 006d
back.start = 010000000666666666666666666666666666666666666666666666666638f1a927dfe6776705978e07e930d7cb47a4f6ad860a74959009b792c553fecb
back.tag = 210431a798770ff1eebb8b45e5454a4e
back.sha256 = 6c5e8d116c70eb92eff2e6c981fab30423d298f0fbab2c28cfb38014325370bf
```
