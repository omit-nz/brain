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

## Sealing a file under an epoch key

A file blob is:

```text
suite (1 byte, value 1) | file nonce (32) | commitment (32) | ciphertext | tag (16)
```

The AEAD is XChaCha20-Poly1305 over the padded note. The place is the organisation, the log, the
epoch (u32) and the file id, 52 bytes, and is not stored in the blob. The associated data is the
suite byte, the file nonce and then the place. The commitment is not in it: it is checked before
anything is decrypted.

Both derivations are HKDF-SHA256 with the epoch key as input and the file nonce as salt:

- `info = "brain/v1/file" | suite byte | place`: the first 32 bytes are the AEAD key and the next
  24 its nonce, 56 bytes in all.
- `info = "brain/v1/commit" | "brain/v1/file" | suite byte | place`: the 32 byte commitment.

So a stored blob is its padded length and 81 bytes.

A reader checks in this order and stops at the first that fails:

1. the SHA-256 of the blob is the one the signed payload names;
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
org = 22222222222222222222222222222222
log = 33333333333333333333333333333333
epoch = 00000007
file_id = 44444444444444444444444444444444
file_nonce = 5555555555555555555555555555555555555555555555555555555555555555
plain = 61206e6f746520696e20612073686172656420666f6c646572
```

What it seals to: its length, its first bytes (suite, file nonce, commitment), its tag and the
SHA-256 of all of it.

```text
file.length = 1051
file.start = 0155555555555555555555555555555555555555555555555555555555555555555f5ac78e9f1a7013395be0d4307a8589515897f8bfe9e8ca30456941b69f7f6d
file.tag = 3876be5431d0d593d61382aac5a52fa6
file.sha256 = 9bc2a11e5abcbc81b646413dcacb9cf44073fa0df66b91be0f9686a0aa3409de
```
