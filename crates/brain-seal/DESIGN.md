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

## The keys of a computer

A computer keeps one secret, its device seed, 32 random bytes. Each key it needs in an
organisation is the first 32 bytes of HKDF-SHA256 with the device seed as input, the organisation
id as salt and an info string:

| key | info | used as |
|---|---|---|
| identity, Ed25519 | `brain/v1/identity/ed25519` | the Ed25519 private key |
| identity, ML-DSA-65 | `brain/v1/identity/ml-dsa` | the FIPS 204 seed, as `KeyGen_internal` takes it |
| access | `brain/v1/access` | an Ed25519 private key, for the relay |
| wrap | `brain/v1/wrap-key` | an X-Wing seed, the 32 byte private key |

So one computer in two organisations shows no key in common, and the relay, which sees the access
key, learns nothing of the identity key.

## Identity signatures

An identity is an Ed25519 key and an ML-DSA-65 key. A signature is both halves over one domain
string and one message, and it holds only if both verify:

- Ed25519 signs the domain's length (one byte), the domain and then the message. It is
  deterministic.
- ML-DSA-65 signs the message with the domain as its FIPS 204 context string, so a domain is at
  most 255 bytes. It is hedged: it takes fresh randomness each time.

An `IdentitySignature` is the suite byte (1), the 64 byte Ed25519 signature and the 3309 byte
ML-DSA signature: 3374 bytes. An `IdentityPublic` is the 32 byte Ed25519 key and the 1952 byte
ML-DSA key: 1984 bytes, and the hash of an identity, `IdentityPublic::hash`, is the SHA-256 of those
1984 bytes alone (the vector `identity.encoded.sha256`, built by `vector-tools/gen_signed_vectors.py`
with OpenSSL's keys). Ed25519 is verified strictly, so a key of small order signs nothing. A
suite byte other than 1 is refused when a signature is read and when it is checked.

ML-DSA-65 needs a deep stack. Measured on a thread of a set size on macOS, aarch64, the least that
passed of the sizes tried, with the size below it that did not:

| step | debug build | release build |
|---|---|---|
| key generation (`DeviceSeed::identity`) | 320 KiB (256 failed) | 160 KiB (128 failed) |
| signing | 224 KiB (192 failed) | 96 KiB (64 failed) |
| verifying | 160 KiB (128 failed) | 64 KiB (48 failed) |

Key generation is the deepest. A thread that generates a key, signs or verifies should have at
least 1 MiB, which is three times the debug figure; `an_identity_works_on_a_one_mebibyte_stack`
runs all three on such a thread, so a dependency that grows its stack fails there and not in a
caller's thread. The tests' own threads have 2 MiB.

## Wrapping a key to a computer

A key, or a join message, is sealed to one computer with HPKE (RFC 9180) in base mode: the X-Wing
KEM (X25519 with ML-KEM-768, KEM id `0x647a`, the variant that rejects an X25519 shared secret of
all zeros), HKDF-SHA256 and ChaCha20-Poly1305, with empty associated data. No wrap is sealed to
X25519 alone and there is no way to read one.

```text
suite (1 byte, value 1) | encapsulated key (1120) | ciphertext | tag (16)
```

A wrap of a 32 byte key is 1169 bytes. Nothing in it names who it is for. The HPKE info is the
bytes `brain/v1/wrap`, the suite byte, a kind byte, the organisation, the log and the epoch (u32),
so a wrap opens only for the place and the purpose it was made for. The kind is 0 for a log key,
1 for a join challenge, 2 for a reveal and 3 for a welcome.

A computer's wrap key is the X-Wing seed derived above: its public half is the 1184 byte ML-KEM-768
key and then the 32 byte X25519 key, 1216 bytes, as the X-Wing draft expands a seed. A public key
that is not a valid ML-KEM key, or whose X25519 half is a point of small order, is refused when a
key is wrapped to it, since no secret key opens a wrap to such a key. The points of small order are
the u-coordinates 0, 1, p - 1, two of order 8 (`e0eb7a7c...49b800` and `5f9c95bc...9f1157` as 32
little endian bytes) and 0 and 1 again written as p and p + 1, each with or without the top bit,
which X25519 ignores. A suite byte other than 1, a wrong length and an encapsulated key whose
X25519 part is of low order are refused when a wrap is opened.

## Vectors

Built from the layouts above by a separate program (Python's `hmac` and `hashlib`, and an
XChaCha20-Poly1305 written for it and checked against draft-irtf-cfrg-xchacha-03 A.3.1), so the
crate is not checked only against itself. `the_published_vectors_open` reads them from this file.
`vector-tools/gen_seal_vectors.py` is that program (run `python3 -I gen_seal_vectors.py`; it asserts the draft vector before it prints), and `vector-tools/lowest.py` checks that every small order spelling above gives zeros through X25519. Neither is part of any build or of CI. The computer key and signature vectors below are built with the OpenSSL commands described with them.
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

The keys and signature of a computer are built by OpenSSL 4.1 from the layouts above, with Python
for the HKDF: the Ed25519 and ML-DSA-65 keys from the derived seeds, an Ed25519 signature over
the framed message, and a deterministic ML-DSA-65 signature with the domain as `context-string`,
which OpenSSL verified too. `ml_dsa_65_matches_a_published_vector` checks the ML-DSA half against
a NIST ACVP FIPS 204 `sigVer` case, ML-DSA-65, external interface, pure, one marked passed
(vsId 42, group 3, test 44), copied without its private key from
`https://github.com/usnistgov/ACVP-Server`, file
`gen-val/json-files/ML-DSA-sigVer-FIPS204/internalProjection.json`, into
`tests/it/vectors/acvp-ml-dsa-65.json`.

```text
device_seed = 0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20
domain = 627261696e2074657374207631
message = 61206d65737361676520746f207369676e

identity.ed25519 = 0c5edc33c750b18cd5873ab1773b56c1416ec67219e3e97833a8dab4d787eefb
identity.ml_dsa.sha256 = 11591a1b18016b8355c72f470478ca81725106ee0be78e6d40d0ca70c5100d30
identity.encoded.sha256 = af1bf22d72185df20a6eb86f85fc3311ca2e99cdf42c5b4b3b1e0f756131eae6
relay.public = 13adc82a995d86c8e4679f02cfd1b7ee54b31ff771462bbd70b0e06fc8cb1426
identity.signature = 01a59ac746a606f55ae24cbf8f1083965fd24b2e3d8bca4aa051ec743a5770307092e6b7ba727a8850724766ab748b4a83fdff45920c239ed307a5b465d7f28e006450027b709d4793846d2d0ab78e3a76920fa48039f3b28afbad66c30d5bb4c3df87a814176208417b9616cec4ede458dba41aee44ffc9bb505b14a07df2b6997ffb3dd0bc069c273641e579bd99911dfc84c850f365758f0ecca9c9515d070bc495f34f9d6085ec9a0c93ad8aa7160f8a9e557bec24fe6f05c78b39ba31322b2aad8cbf34e3b0624b2fb2a8153b7feb47ed0a0795902c218c693da5004c96eda795cfc1c8dbb36738af870548ea7a05af2a53092e597997907b67f0c76299b4c5ca71857a9fb975d1155a06b039810922f6938d186fd76d66f4aa9988684c6c9234f4323f246dc00cc4b540aa0118729f83db82b510fe1390579bd999cad7cd2779d42b222fe3398c3864ff3fafd6e027456eac1e40ee3023bcaf984e3a527dc1e2b7c98c6bdddbffa1ece1028a0794c342a2e8db2887261de83c2b0dcc8f15ab3049cd3010b842d4374893a800e456701ab4336c0beb827b2d6923a541f7bcba425e9b130f9118497063533ac3b767a00b4868bd172d57b8eb976b8e3fc81a9dfb6ecb86195cd1daacaf97b99a7f9651b0e6b25bb75d42d8bfa69ed62d74053864108fc06b678afe6283ca88f89ebbe54c5e13c3ebf55e7c9959d1a6d4adff556b3c9bf54b5b863eeaca7c869c5c5ea2cf85ce80c2a5467599152e3055cea288c0380b08c2601ac4d2aabb138c495d4536ec90b00a74e6186631c0b2c3ee88a7db6458eec0c608dc7f7035a0556466504063367680ffd7ceb21975e1d041c948afd449f988f491999dd3860376fcd111656373ceb0a6d19e3e5eaf468d607acf5eda1bec429408c9355e9227faa7fd4e69919d5bc54f3a2f691f942e11ad8256cfa3d028ad32e4b65976a6e5baea78886501b7e761aacabd5390181974c69ea2d79311f78bf07545b92bd7270005d419a63a8e6f6d9abf885318c6acbaccfaed44b6c6bfc1d1689c15608964ad73efa42b054353d5806cdaa45411416189de407490bf10a0c3693b4c0faa7c1717dd39ae1fadba2eedbf473a86304ee8e0bb90434f765062bc1bc10c20f540e7787d3b0772819318799b3455b524a93a99d49c73f6fe8b77ae3e2e3958fbcdefd3161c1f83bdaba9da5ab8c2a7fe56508c0d318e9015239be0e0fe947f9efe4e4a49c981983c462775ff975eaeadc072b67750a831f2def2e92dd20f659546b37a9257f14c16772092edddb2f724579cdca48bb50c67fd3ddbf482111bc82a6ef4065f717e9a727ad06f2035697b38a406e3d6036b16d999a0de3bb537b348a7978ab14a35d87ab49eabd13d756d19b53752db4de2064880395afdf61d699fd5612da9cb13004ce2020977c61bb21ed89698db73b69f74ae8494d59dbac9c0151d1d6bfec64d7db9f3a6f87fe37ac0959741cceebd528c88eff672cddd6b395241d33ef70c8e14730d5508a473b0550659322e82f99205058d49c911b88f3dd995435a91a9f218b908032c60f85b51c111dcac84bb5c2a2e3b18c8ff5200ad2b30dda0ae865bca3fc233b2c9c8dbb1d38285dea94bac9c716c38ecad1f9113c0c6f5266d047f0620472299aa22092597f6bd92ada2e0af60dba9f224b1867e559c4649137790979e355b38d91818a197b592cc5496a1126baddb72b0c055b86c7b8517195ba3388d3e7503b6e5574c8cbe31caae85cab6765a5b75a1608a299e9dc84bb4fe8df9aed58eacfff58b831f6a23c1e9427261eaa95599bbf715e8fbec4e94ba3b59180b9b23eb15fe05090e769c4c0c9adb62e251a6e47f2b14cc1897fada4286dc711450448ee81062202c2dac81d7f00d0b08c627951bb3a68655f186dc020715f127ecc6b7867f34799f58a7700f528be7f122780472f34b97b8b81df2a6f5c404fd0f4352ce17825b091d690f24c7eb5345d2d9e8355dc4455e653f52874eba52d40b0376061641c28f30dac8af64b42a65b917b24b44238e394a4fa4c4ca79903d84458781d0b55bd942d76fad7917205c6be24a767677d8220c34037051103a3096e7af7434d0bb366266d4f18e9a79f75a945ff10388517a25faa32d8f032624b23743ac84aa980494622e8ea00265b17b921a2f8930bee57141fd6cba22ad246d93c5d04129cf38ac0569ac9dd196452bd213b256b1661ebff257d9cead2d0c90f22d1c86b4dbc53fce6fc274c06cdeb4dee4cc0b1fba1931ee1b3b9fb0113e023503e978a0e3086b88f9fd17ce41f1dea0f3ef2a256fba254f5f8e8d45d593c8ed78ec1f248ae4ed8fc5850897a3855e4831d611b030146e76282d728caae182be82dda93fdf8e2f61d810a391eb2c0fd551c8a581286ecabb973730364be25a8b4870ff4fb17150771cbfb061b2ff6e49eb244b7aac5838771faef6bd9eafaf5a3431da92ec5d7e7ba2ed3abdff9e4468eeb4161329dbdbbeb90c429a73212b6fa4aff3de00da630d91df3bf42d668b5b92ee52a70b4596731d10ce4a3ffc995211318703676a83ca87efd68f9b292851776f474c62817c47d1c66bfcbb7ad5c936bb39840482d140cb83913c9ef99fbdefcd1e9bafa61d542547f92ffbc181eb340911666927968a9aa60dbe28d94aed41a229bdd8b392009b4488540fe5c7fb732c4643f862ab5e8cf1a2d82ce0d6c6e3e0e1a72c869ca362181b14da47730751926c9e2ea63287599f315745cb1576a97e9e6abfabeac2b47063511862e2039a16d31fdbd6b3c7e3e69f7795314b88a0a9bcee32024dbf5282b770c1689fd045ed5c287defb03cc48459d1b31219de5e6ad0f11a2bb21e0384dc723c0e4e695c73475833aff2aa5dcfc0642dc6c332aeffd8088dae7877dd19c6b45dfa0cc7196e5f2642f2d0a9260386d6dadfa17974534027c48339a117ee09e55c4fbcfacd213422dd12edd562c467904aabdf725a2e75eee8528e897c4b631ee402eeb3d1ee7515f55250ff1964514c663c4fa6a95e39625c19e917125341f402b6902eb868b9dcd9cf92d4750ea40639938e9be44cb22f713ce253b3a960cb9cbf4a92407c1f530e8c194ac36ee5d0dfefba99e52792c1d188469a37e2b6eb9b97c35145d343e7742f378e0ef8955d0d5be86cb291f8dcb961f67a28a42cd7500302f58bb16d4e90eb7ea153252cd9428820a24e83ca22d7c8dabb18b60ea3450523ee818a699085ee3f757c1914240d87214696e7afd417a995fc0399475cb5f2d4bb683444870927420aee85c7002303484a69f3ce5c6f1c482d7f60c4e805420897bd6cd170fb7d393aeefa8c8949ad55cf1107834bc7df01eb65325614852a9a9a1a90867a775a855fe1f849aaa5dd75b5f9be84707e017c52bdf611bc003dee1b4ef137b809b6834d2380d614caf4a9259daa8ac2b6260f4ed34a23dcf24453879b9fb974690a67610667fde150a80f4f51b928c8f2cdee772d37cba78ef10efc0ff42d9271be9de8cef99821ed827dd34671cc4296ec4d002d04e10c3165182f384b8b86334dfe33ae990b328fbf685c91433a94f5d219971e4e3975a7ab8a59062de7b2cc71cb6c8c01ff371e3dff3f9c410f3f1ff84a22fad7d20823aa5305270976d41636f2008deaa55a3338725522e84698eb9feadc8fc92147794699b0c57485d2c0a958d78d99fe25349127211a180a6dd2b7aa9b3c9ebc6404e025cceb6b50422aa7becf7b3a4c5fa924e246ac3caed712c04d65531122decff076217f3d138c50a0afe65006ec5b15c21f53fbdc6a3dc6868a89e497c6f4479beea3824f121a372304119e059854727ce4db2eed3258823462ed177f1a93cd370100eb2f76b01b0583b08ba7d95e89aa020e27e76bd9c4441c258221eef910a0dfb80df23d494f8958609d5856cb456a56fd66a816b6099540f0b1d469091c2b2d82a1f6024e47eb7eec1ae195b9bab041d77926e413ce4aa0ce771a6864c3f233358ee7dfc96eb1b0f3739d35fa6444da283397d9ada89911669c8cfd2e83ef2c9c93c66341333e3886a3c3eedbf5d4c6819b3697f5441b1f952178462bc989bd9e6152258827dd65d35d39d7e10552f718d900ca86b2dca67d9f993a734314a97eb37dd7a657480151b40b9f5599df5fe2c11073e84831a2c7bab1e6f04e925c12836d6c2160dbcd7e489ca709b41b9fb203023a0d811a889446bbcf6363d00fe1f8d143531f7107f7afcbcb3676b5045bbe8e1dd380b8641b8bd4582036d7d5045f0f969edc3df2bd28711b1917f9a84c49a7750eaa58950b3fdcb8a086bef9d85056f5adcc225eb69c98efcd6405c379798e26113d30a3fd5c37de88bc30043c49ac9b90570a5ad53efe6c922c777cff69194a1e84eaa0d6b514d6e27b96d8454a32a6efeeac732455a618ead9bf20fae2b42b5ccd5eb7250117c6e2c09a84f3e7d64313fe7574ddc51147c43ed760e1928ba47e600e7e0b0f71f765c1d693130bf99222284b5b53fb615b8b69d4b0b110857ab16eb93748be41220687ca4b8e0a8ead9debee5443f543c04799d6721d883b4b35bb2d14787a38e299fcf08d06c640610ecebb15b44b023291f63ca3a8d47ca1f1e25088e36af4a4822a135a0b9172b581859b85720c62adceaf1697457abd217f9167d0b50482aee91f49505a941012303b484e96bf636da5aab6d51b5686b0cfd8eb2b2e7adeeafb00000000000000000000000000000000000000040911171e24
```

The wrap key's public half is built independently from the seed `e44f...` that the table above
derives, with Python's `hashlib` for SHAKE256 and OpenSSL for ML-KEM-768 and X25519, the
construction that reproduces the published public key `pkRm` of the vector below. Wrapping is
checked against the base mode entry of `test-vectors/pq-6433c8f.json` in the rust-hpke
repository (KEM `0x647a`, KDF 1, AEAD 3): its first encryption is copied into
`tests/it/vectors/rust-hpke-x-wing.json`, and `an_x_wing_wrap_matches_the_published_vector` opens
it through the function that opens every wrap.

```text
wrap.public.sha256 = b3770b2854e2db130a14a8e5eea30321140053f9ef24a8c420ce2a4fe2540412
```

## Control operations

A control entry holds one operation, signed by the identity of the computer that acts. One
encoding writes every operation, and every other signed or sealed value after it. Integers are big
endian. A fixed size field (an id, a hash, a public key) is written as it is. A string or a byte
string is a u32 length and then its bytes, and a list a u32 count and then its items; a count that
promises more items than there are bytes left is refused. An option is 0, or 1 and the value. An
enum is a tag byte and then its fields in declaration order. A reader refuses an unknown tag, a
length that runs past its bytes, a string that is not UTF-8 and any trailing byte. No variant
holds an `Op`, so decoding never recurses.

```text
Op            0 TeamOp | 1 FolderOp
TeamOp        0 Genesis person (16) name (string) recovery Device first Device
              1 Change Proposable | 2 Propose (list of Proposable)
              3 Approve (list of 32 byte hashes) | 4 Withdraw (list of 32 byte hashes)
              5 NewEpoch epoch (u32) | 6 Confirm device (16)
Proposable    0 AddDevice person (16) name (string) Device | 1 RemoveDevice device (16)
              2 SetRole person (16) Role | 3 ReplaceRecovery Device
Role          0 Owner | 1 Member
Device        id (16) | computer (string) | identity (1984) | wrap (1216) | access (32)
FolderOp      0 Create name (string) members (list of Member) | 1 Grant Member
              2 Revoke device (16) | 3 NewEpoch epoch (u32)
Member        device (16) | computer (string) | identity (1984) | wrap (1216) | access (32)
              | right Held | not_after (option of u64)
Held          0 Read | 1 Write | 2 Admin | 3 Recover | 4 Removed until_seq (u64)
```

The vectors are built by a separate program (Python, `vector-tools/gen_op_vectors.py`, run as
`python3 -I gen_op_vectors.py`), from the layouts above. The fixtures are
patterns: an id, a key or a hash is one byte repeated. A `Device` has id `51`, name `laptop`,
identity `52` repeated 32 times and then `53` repeated 1952 times, wrap `54` and access `55`; the
recovery `Device` of the genesis is `56`, `recovery`, `57` then `58`, `59`, `5a`. A `Member` has
device `61`, name `desk`, identity `62` then `63`, wrap `64`, access `65`, right `Removed` at 9
and `not_after` 1000. The person is `71`, named `Ada`. `op.team` is a `Propose` of `SetRole` to
owner and `RemoveDevice` of `51`; `op.genesis` has the recovery device and then the first;
`op.folder` is a `Create` of `notes` with one member.

An operation of every other tag pins it, so a tag that moves fails a test. `op.change` is a
`Change` of an `AddDevice` of `Bo` for person `71` with the `laptop` device, and `op.recovery` a
`Change` of a `ReplaceRecovery` of the recovery device. `op.role.member` is a `Change` of a
`SetRole` of `71` to member. `op.approve` approves hashes of `81` and `82`, `op.withdraw` withdraws
one of `83`, `op.epoch.team` and `op.epoch.folder` start epoch 7, and `op.confirm` confirms device
`51`. `op.grant.read`, `.write`, `.admin` and `.recover` each grant the `Member` above with that
right and no `not_after`, and `op.revoke` revokes device `61`. `Held::Removed` is in `op.folder`.
The long ones are given as a length and a SHA-256, because their tag is deep inside them.

```text
op.team = 0002000000020271717171717171717171717171717171000151515151515151515151515151515151
op.genesis.length = 198f
op.genesis.start = 0000717171717171717171717171717171710000000341646156565656565656565656565656565656000000087265636f766572795757575757575757575757
op.genesis.sha256 = d05b46e39b4c02a07541b6b615606b053d2e625b79828a72a8846e047116d72d
op.folder.length = 0cd9
op.folder.start = 0100000000056e6f7465730000000161616161616161616161616161616161000000046465736b62626262626262626262626262626262626262626262626262
op.folder.sha256 = 24145c40dccaa09bddfca5fa334fcd8ad0283ad4de86dcd70b1afb1e3910b84b
op.change.length = 0cd3
op.change.sha256 = cc97ec479316000a20cb893085219a503e723c9d41d00386f10c4bfd685e544e
op.recovery.length = 0cbf
op.recovery.sha256 = 7d26fa2720b26f45b60bbfa896c6b806f6007810cda8b254495e22c30290e238
op.role.member = 0001027171717171717171717171717171717101
op.approve = 00030000000281818181818181818181818181818181818181818181818181818181818181818282828282828282828282828282828282828282828282828282828282828282
op.withdraw = 0004000000018383838383838383838383838383838383838383838383838383838383838383
op.epoch.team = 000500000007
op.confirm = 000651515151515151515151515151515151
op.grant.read.length = 0cbc
op.grant.read.sha256 = 0cdf916249bff7bc4f955eb55f4b954940414dd19caf0663e7b625d32e2df6a9
op.grant.write.length = 0cbc
op.grant.write.sha256 = 519b92121fcfed99c7a0d6d70ed5269602a645fe5ccf04fccb9ae9a8cc3602f5
op.grant.admin.length = 0cbc
op.grant.admin.sha256 = a5980c849f3f53c43c83b0d78ad94d549f778088848260a9afc81c7e7271a5b0
op.grant.recover.length = 0cbc
op.grant.recover.sha256 = 6e3bdd321bbd723fd25bca9d9bc9299ec22d69fc574ab3101d7d40ab03ef2a3a
op.revoke = 010261616161616161616161616161616161
op.epoch.folder = 010300000007
```

## Payloads and changes

An entry's payload is a clear part and a sealed part. The clear part is the anonymous key wraps
of the log's key and, on a `NewEpoch`, the previous key sealed under the new one. The sealed part
is `seal_payload` over a `Sealed`, which is a control operation or a batch of changes, each signed
by the identity of the computer that wrote it. They are written as above.

```text
Position      org (16) | log (16) | seq (u64) | prev (32) | epoch (u32)
Clear         wraps (list of byte strings) | back (option of a byte string)
Payload       clear | sealed (byte string)
Sealed        0 SignedOp | 1 SignedChanges
SignedOp      op | by (16) | signature (3374)
SignedChanges changes | signature (3374)
Changes       device (16) | at_ms (u64) | changes (list of 1 to 200 Change)
Change        actor (0 Agent, 1 Unrecorded) | act
Act           0 Put file (16) base (option of u64) blob (32) path (string)
              1 Move file (16) base (u64) path (string)
              2 Delete file (16) base (u64) | 3 Probe file (16) blob (32)
```

A signature covers the place of the entry, its clear part and then the signed body, so a body
cannot be moved to another place and the wraps cannot be swapped:

- an operation: domain `brain op v1`, message `Position | Clear | by | Op`;
- changes: domain `brain changes v1`, message `Position | Clear | Changes`.

Nothing signs a `Payload`: the signature is inside its sealed part, so it has no domain.

The vectors are built by a separate program (Python, `vector-tools/gen_payload_vectors.py`, run as
`python3 -I gen_payload_vectors.py`; it needs OpenSSL 4.1 or later and checks each signature with
OpenSSL before it prints it). `Position` is org `22`, log `33`, seq 5, prev
`44`, epoch 7. The clear part holds the wraps `91` (8 bytes) and `92` (4 bytes) and the back link
`93` (6 bytes). The payload's sealed part is `a1` repeated 10 times. A fake signature is the suite
byte 1, `81` 64 times and `82` 3309 times, for the encodings that are only read: `signed_op.fake`
is a `NewEpoch` to 7 by `51`, and `sealed.op` is it under tag 0. `changes` holds a `Put` with a
base, a `Move`, a `Delete`, a `Probe` and a `Put` with no base, by device `51` at 123456 ms, the
`Put`s and the `Delete` as an agent, the `Move` and the `Probe` as unrecorded. `signed_changes.fake` and `sealed.changes` are it with the
fake signature. The real signatures are made by OpenSSL 4.1: Ed25519 over the domain's length,
the domain and the message, and ML-DSA-65 deterministic with the domain as its context string, by
the identity of the device seed and organisation `22` above, whose Ed25519 key is
`0c5edc33c750b18cd5873ab1773b56c1416ec67219e3e97833a8dab4d787eefb`. `signed_op.signature` signs the `NewEpoch` and
`signed_changes.signature` the changes, each in the place and the clear part above, and a test
opens both and signs them again for the Ed25519 half, which is deterministic.

```text
position = 22222222222222222222222222222222333333333333333333333333333333330000000000000005444444444444444444444444444444444444444444444444444444444444444400000007
signed_op.fake.length = 0d44
signed_op.fake.start = 00050000000751515151515151515151515151515151018181818181818181818181818181818181818181818181818181818181818181818181818181818181
signed_op.fake.sha256 = 067b03061a2ccf6fdfdd505b95de64ff0d69399a100b88bfefc1c595c8f2bec0
changes = 51515151515151515151515151515151000000000001e240000000050000f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1010000000000000003b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b100000006612f622e6d640101f2f2f2f2f2f2f2f2f2f2f2f2f2f2f2f2000000000000000400000004632e6d640002f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f300000000000000050103f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b20000f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f500b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1000000066e65772e6d64
signed_changes.fake.length = 0e3a
signed_changes.fake.start = 51515151515151515151515151515151000000000001e240000000050000f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1010000000000000003b1b1b1b1b1b1b1b1b1
signed_changes.fake.sha256 = 589eac0957bb250ac6121ea3219d19020010e99f5c2e01edfa1f9c2c5f35d6b5
sealed.op.length = 0d45
sealed.op.start = 00000500000007515151515151515151515151515151510181818181818181818181818181818181818181818181818181818181818181818181818181818181
sealed.op.sha256 = 909567f431d34736e1116a8919d397e1185ac0278ed58721f7b7f42dc1f515cb
sealed.changes.length = 0e3b
sealed.changes.start = 0151515151515151515151515151515151000000000001e240000000050000f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1010000000000000003b1b1b1b1b1b1b1b1
sealed.changes.sha256 = 4766047ecb5140b0cd12cac38b62705e6c74841dc49854a6f32fcfb4b36e392c
clear = 0000000200000008919191919191919100000004929292920100000006939393939393
payload = 00000002000000089191919191919191000000049292929201000000069393939393930000000aa1a1a1a1a1a1a1a1a1a1
signed_op.signature = 010072e19bbfab481a43efcc6d2de0757a685b24ee9ad66f18a18c7bf0e809ffd93cdfe499ffa0cb112ae7011e04962703427304d07a4a81720a386ad83ab0240a85872e22538673f398bdab740275a836d5c5d530ae74c380d2a3502f400d56e4613fe31d8e2c14de14e895ed4bc1eeb0035bf1df11d881e6c5750c24a1cacef8ea768f7f699cc470a5841b780c0c60627f28f034fb1cd2329fda41963c879638bcc3117e071195ead4a27be10288cf8c124efc4ea75a8bc02429af2c34f7d97893ec336e00da0bfe85458114a667fdc5fbd49c431fa5a710dbb4122d80f6e50e831e7c9af423d445e0e08e7c96b562bbca3110e29be28f6ff77bf58b1afe7a9312c60c72023d13eb632f74e1f38acd4f40e028ed16c2aa80c253803e55978dc2fb3a168e767bbdd4e498a3d50457e478d82afabf439b77ad8a76a1662e17b6dd9f2f8777698c82726c0393d8ca2a5e9a2c572da6fdd065ffede9aa7d2a7faa19d8b1f28703ddbfec8b0be1f4fcdc3fdcf25d8b7096ca7671bc0696dc3f1ef3c152355b39e2d4fd5550d6e84e2b3c78c42f85ce1480e8f43b2c81222417c1c5d5b2d40c483659ca51a209f3ef616dd1e0d671b34469efb39e29915288104e729b148af27e5a8a8a7f2440e69e6cd4ae0dde2db5890c44ecc7e9caa6b3ae61635e0aa3f0c9f72ea3088e089cf99ae490cdf39a2e8a1abc498b837e55e1ed61ee6d2113b5564c8e5760246a2319d570a68fc32f9fbf755f232cd3ab8debe6670761bdf3ab0d45a2455aa971e3505e107b134406e37d8110e259fe8ef09669bc50cec8422dc493a106bd36d423b9f485ce8241d92bfd9c725bf15b4939edb12658863955b6835d5f2e954da838f93df754d3e8486a513059f74ba50bfc388af2fd84bda1d67522bd7a81f2ee562db87cd0dff7b9d4e9b5e8135fa8ab2d5436c730df465196e0b4a573e0eb69f24e379adfdd694feae9363ec14dfbf6344c2ea3894266d85f8fa4a9c7ae8177b3f9affebfe59d2c868a5c5bd9c5a610aeb01c1f5ab929d221215281c70ddb8e2a4a6d0577fd7188685052331ec1545c6acb1d1f65bfbcd6e68855306badf997c6982845032f8de10f9a2696c757a638bc9d931a99d6efe22daf6628ec99395dfccefbb584b126c85912f10853056d72a51d0d1530a525bb93f730ee8ca129d08ec3e0734f4d0cb905a456ffc7049c79544dc4fa92e199a23a167e1d5459486ee255f2ee6c3d7311140349cdd701d95a77bc85ee09626781208e7b5f7ff76e26ec297f1b05b99eff79cd288a0692567037d72cc7f4099026a09e8fb050e444ac5c5fc720d4bd61326686e3763834de9202664cd05a8910ae11a57948dfb3a73b97ca5cb55370511d519f338485251a62fdec14d16addb6f336cc8627e63d2124bf5a749dc63716d1d9bb3573dd9135bab4d81d5b94bd70f85e40d814fef05f17c6fd7d671e1f63f12ebc417856e658c96a23f23b7b0df933905ce911e21c3e13ec88367f010cee8b868dbc110b9feeeea3576380a6b98dfd9aaea8d5dc09ab036430024637c6653b9ad56bf15f7bf29fbe61c2e9c5e7d78903e98541630c26d077448ad94a9fb11d5421933abe8e7c0324ae80046d8157e9422a36125a5f20deb74ce33dbf2726548435dfdd4efd30eace179158cae3a2cdd59b2f833631842dab98942bbbe16832fc23de6439cc7e06a591a3ffb047a5b6768122bc7c42525af07b60449b6ceff1c9e8a092dd3339b39d9b7f598778066f374e5819076a8e1e0f5fed3780bf1f8adf6a8361e2c5bc6356e550d427ea787315b4c3a0c5077ec15512608ed33a2d9ed2e2456965518e5226f824a58bb2ab38bdaba3f90ba174267e9e9fc17d8e1301b25e561a8819da811c994fe53ed7fea4f0446500b233ab6ae3e8ab926c9e3f097117aecd28f8e2bd46f5f2653bde91ba055589634aae9a7c869f0e6c3910e87e5947d520c6cb599f556dd34c9e39c7d9f4e7736f014103bda221cdfa357fc135a2f9c9b774d75ee1af6292be4e800aca1694af1213b26cc29de10951b82db62faf579bf319543cd6e7c29af3aeada03c6dae3299d9747cdf443b3a86c5152c31e5c924f9598338fae949d749fd7571ce27c15172d6cc55f224430182725f701ae13fd7c62e3f4e224c4f6b99441c91bd3a1943e317052f829aa3336ecf0902dd981610e0aa2e18901025507ba51ebf597a7061388a20a7683f609277f9c44eb13dbdd2528bfdfd23a7cc664e4c8be6c1d62b1134381bc604743abc5fd135742d81791f0ce25d77ab3a0da44705da414922e89619ada82e6e3bd79d5bae6e061e9db62e6cb504bf44e3a991d4de20b6cee70df204d5740f4e1f49ee499e15b30bf4a1bc34e870e118d034892b643a21ec6f111ae89aaa26ee79645acfe1b7cd4e4e49c7676466139b3b735384ca3ecc1c127bc12bc98c1e82e84c4bb51a5122e9c1bcfeeefb312d1eb956d0bea67e3236ab0cb75ee4627c599cb152d1b60b6033b9bb7647930668c94d26ff0d09296310a8ee8b3e0579dcefc9c44ea14304d61bc4e4d2fed80f75cfa1cb6503f2b42ce378ef8109692eabc7665f26063044aa8d1943da7a199c0f69c3039aaf31a18e6679d3e64fa2fe720ccbe6073869b7ef06313308e0fa1dc316bbb1137cc2a781ad3770fdf04e7f6299d7af07d51053c4ac9e9c52223fec234a57073789bbab16149b6c2228417bf0c963f34683c23d2c72b5c660fba8e38977e15e9484eca01bcb7f6d42b2d55a7b07002b8bde7d6d5ab94814486b68c7ee73fcf4ec3b1c3921ec92b8cb93ee241f54e7b0c4c9036445656e7fec210f5416c5c0068e3263d67f835723bce9e9455ba8622438598f64b836a8bc049a2396a249ef46af40fa40615ee02dfe9c4aee4fbf262a197ea917da5a18249300df54f1b78b6624858b67a01878d78d7d68ff0b970b635b07c0ee2f034a23b1198aea0bb919a40600764c7c9fb19e0ca942e99529e133b09c8d8598eb432dc5d2a8f06e6bd09af37ce21e1f88a7b0cb5c69eecf7b063a5aa5a27214756ad6a3a7fbf5f6289fae4b5d6974ee9426481b7afd360e51579c8bef1c4005547e6fff4deedd4853e756f286bc8b25bc824fffe83f7c7adfaf199620d2f919aff58a492a9e9f6114030f3951514851d223c30cf7931612861574066c6c2257edf9abe2c134d0aedbaca589a1932a2f63ff0d2a593fc309d8695ffeb7852d044da4be28f746f5ec31af92547783be230dc8c3108871010f18e071fb784c0b29046bbd135116770289835616e8cfd0193389b19442e28d964e38fb97adc68415358d1b704295c098ccaa708ad1c0c47f2d8380ccb2669a7c06992e5d8c123efec224533b8a47996f01885c1e22312f10c5e2c328badcbe5893d1ca3dbab8023f8e8fd6628dec4594565d7c7603b9189b03a4fde8ef3b248399829ba8678e5117dc1b3fab09f84b4a62e4abc42ba4a18fa4b8261b2a39dbd9dc25e4f72e8a215ac867d77a95afa22c1873ac116f445aad58991efa45c304c18a70df2c09ad78b25f0b073843b2599461355ce53c93528f53c7f547759306542f6533845b2a3d5af1ddccd5548a1416b85b19ee8ab9b8cdbd5b31f7e3c95dd8b16686411b00ff8f5660758a91e065f319bedfcb12b2f112c2be3841b8d4ce8ba2938086b03997ff23339946adfa1b350ae9982597a66e65de7cc61a343254bb43e035c8b2bb63e8ff33ca9ab724eb9e3f1dbaba40eb751c4bb5533e7a30ffb4ac918b270973cbc63650b0098b9b5694ad13ccc8e8f3339a8ee6a9b66122f4cdeff87f25c761bb065789cc0996bcb39eee9c64bc901f233528b1072eee557876066b79daf84e7573363e2f117d04708adf9896221e9e3ad75cb838341efc95d5dddafa209f4315aa0ffa6a5f7275d3896db54c969f28e4bb36b864dcefd3c204f9ea119f284b196875cbb04f22a6e6b406dec36a3de6df261f65e90e5c0f0e57d4fe77853816841976e75fb594f298aeb8ade433967166762ccb4bef12731c76660625d34dac3590a2c8b03d5b23adf9c5b2c4f0ba3ed207e9eecec75b82c9c733969351a69172b2888a443b7a3dcc204b7cd13a5e72104e341b50d0191ebf2fc832a120351f34cddb40142d4b51d99ca08faac1cabc15ba070467b8226e0d01e202f2ad1f9df576f6a623e246df7eeb110dd0d6c8705d57c8693f4d514774749eb72a048e08df236ba4101a6b2230108e1bb674f2933120283059bea8efe1570299228696ca4ff673f87b0222ac851c0055cec886d877f14b49fc6f9c8922e44660ec5e4d1763b03713c08bb826c96ef887d72a2f1b201bdf1b42443099c0b047f6ba9e7a48c3a8c3d7cb5da26d369435ef92bc8d707851d88c5cfbf67eaaf38ded441fd363c33692952e78038a44b38731893b542bed262b8b0ce7fc3ea50d60163771e288d06a670cb08823f1e3b8ef4a0af92c3cf9a67cf778c84cafef589a3a4b730336e38dd0df76d5c00b86a8d1c47efd300bfb6b7ec92777af000dd9ae912e7a22c381d4378751b40b0fc592342cb9aa72fa4a2689ba41de05835c74620d7d5a8f0475a4ded0a271087b77bc436bdbd7f7a1d1b47866b73a7a26839fa987ccd0484b030fe7c1e5e22bbbbfff93b212e204b9437bc1a43d4cb51ce93aff524217c6ccf11132729fed01051832475d8abcd6fc0775ccdde90f2c344392f9003c585e63909db2b5b6ec09394e4f8cb3000000000000000000000000050f141a252b
signed_changes.signature = 019cfb183451d0b5b0403c5d96590c711b3ce28219438b6f516c7770859bbad0ebe3906f22cc8e0ec04572c8ebda3833a5a8af5449ca7349fcb267a1f1f525a10928d20b4aa537dd1f6953e44249fade25ac67a666a1737bd0f7eb12b14dcc697d7f7c10ca677855a636789f1ee59f083d80a43cc071df89f126059e907fd4e0c0ef56b929e3d55cdb8205989d2786cd4c56c96644d7d3ef6a7269d9fad034bceb7ae3b99425398fbc49c1a84e0e877320cc1f36251117323241d0eab2a8c18259d9141c7e184888a4a1ab028a5775f2e3422546698de44b89b9897e757f6b72de949981f52329e6f3b075e1eb7c885fa4caef94b2431bfc56797fcbd0770b38e89ad186e6245c8aa24850455f166275da61ab942527afaf29aa0e9bc077d79235a454157d256cd833deb7221d09adfc702f6ccbfcc6761641426b59471f31186e7efc7b7e738b39e8c897c1cecf269a3415d28f853bad89423c38f2e022a0dcd0b13855e7274c66658893c4badb2e588807d4a60c8a2275ca7eb7952d93d3099bd5576d41da6521fa848d3b73eea03bae33b76e450d41e3e8cf39119f9889ca8d543846eadc9ac2de49cb1c04b3b7bad8fdb7e704fd8270ba56b3d89953c7f2f02f74415290fbde709f1de404370c5804322d1b581d850e335cc0856ce9e9a1c7c07be08c6a6da5091fb4221128e491431456c04fb70d703955e5dcddef65a80ff1d631dc2d03958764adf042b35bddb0d209067b372dc18154476b19d99f20a0ef4c53c3b258bc7d88c78140cf15783ca36a7b56597ad1a199175bd28b9ae31ca262c1661c7f95c5c2e3b1e619cc55f2911039a5c99fabc94f09e05e3a6a23483c468c734a9aebae297ba1d5fa232e6cb740ba9c0e18a4d7138dd29674333bb7ab4b062f03bfd529295de1a7bab44000b019d1e3a96daf66c9d7403e239783efc22645538c238b082c4ee1e053db826b199629d977fbbe33c37f000f4a6f953f072b9fbabf0e91766d432c2a1ab2fb070db04e21e43586d554d0a2e178ba2f1784d7361c9539b0ce6eef15838c7f24e470a605944944b7b8c05ba5d50bac876cd51236f9fa5678778a747414ccce93d40fcf7c2d132fd85cf9b667f31eb5513df6c3af9f4fbf67e5b3fb0b55985d3ce5f9ace4b58ddf818bc6cb4c88c90f9f54f9b2fbdd908e847081e6d6877af32f15657b8a6bcec8be58e31989d8bfeee2812fc4e4d2b62cd7768e31468102d1ec375b0a2463fc09579eb858146acc923c57d82a922ebf0de41a1b44d9f30f3722360f0bfae84a61b4494b0e141e9e36f1772916451f3a1d6fcb285e6ba2aa81a05748437131c3a69b830e7de6a3d1306c317b69449e9b26c36da7ca7a90fbbb0aa6f4a0dd701c3d42073b6cb4064d0768e50ae7153d8c93488b73f70b0962f613a3c03def265a1ed483688115fc22abc17a43c2a3f719641559e7efa3dbde7cb55234019ad0f8a68228a91266336bf2d19d5f2f19b82eec0b0d894986281305b43b9dd9af0d5149c003dd51df0fc31f82daeaadc592947491b1a47db186c8b6b71e685bd74765b2014909ebea29b079e774655bf601c9265cbc5a45038332cb53fa75c8123eecfa7980ad92210e68e7cb83c86d6ae93e48a98b956e36ed7f5f2841e6e7e437e2320278c5780b5ec400a1b678cc5d305fb1434afca173d777bd71a2d0df7ba3448bfe87ceb0d529096841ebcb4b75968859b67b6e3b08cdd7f6d63314601974609f1a10203cc7524f6e1f896e9393843f400cb07daf32745ed8dd41cb5e5de5caa2b8306dbefd62c32d84e7ff9bf3a6c6486caf10088e0133d2b2742b002c6cf855955623ad70a1607893b0e45fa700dd9bc200449ee79ffe183f2df7c76646e4f1280bb0c6f7eb264ac0b246925ee19504e6f3d35f038accce7fc726f058e2c5e0256d54c362191e74317af3ff32fb967b2ebd2c9f289c634eefeb840aedb31c0e2469336946f548b5164dcd5b8f46815855523ae742b8e2ee7a14c857f76520c94bbc14f9a0173933eb117ea464ebfb3fea7fbb008fef6855ac415fc8676a2d404fba6254c29dfe5d304ef78d47e93bd5a67de1d1ed05c67e06e23b70bb14e0e8204f593e8845068a7bab38f9f142f78bc22c03a89bbf5d435499163a49dc03d9c474253f9a82c78b577a9d29c8538ea8da6cfa0d456c05f30dd7147515f0de040d62e88e334da916787011bebcbf5ef67b403c91aef16e13b60716e97a21e58f6028caa0344be20278841118f7dd151819a80d015b9b1667fd643e591d6deab19caa23148254e400a2c7191ce36ed20800cc5e0b2cbc2bdc280acb33b0cbd470b6de2393d4169c2b2b452177b1c445827843bf8a2f408432070775c1a5bc5e4bf1f95837589f42c33c8980ca52c37883ff47eec086b6217901b26de9fcb3bd9fcda24aaf1e2c0d7fcc4a9acbae92646fd71da2709400c72cd5058138274bb704c32f084799c95413fdb4798e01d954838ce57cdaa91dd06ed5ee47ef2690885c5a55737fae5a174a259e792f0cfa14db4ea213c9f6cbaf8012ceb225e30a1aee056f0c863c3fa85f97b7839b0e370591bd7e2c8e17dd37d828b1f1be58f34988d7560e601f518b2c2399a759e71cc30ac4537ba4b87c09de6cf49cda7c2bef082d97ef847115f2b2af0f9597b89dee50e733d1cfd485a926969c6f395122f4f122eacb5649da9bf3640c877353c940bc7e3f04359c027ad5d61cf5618cb270d8ba74e3e8efc8de433129a9f1fdbf31be433c82c1378520659fad1a8bb202868402e9be842ca31ab7131dea103cc04a59de1eba90de842d2dfdb260e7a59a46b505d1f4670c349435ebbf82789aa9e4e8c94d3fecd00d4058d7f2bc89e8530fa51625b192c4c0747dc96ff9e98d7ea0464e08413f521cd0707f3d9cd1acecb84935d6425f3ceb93a4c288a11398330ede15f0383cab1479e7030ff02b6723d703a88a535a64da12606ac16cdbbb9550767aa62f3d32a3eb6780e651702c98d187352225de6077ac205a4f94ce95288f34efe3be1017be87b20df888b0c7f52a888d31669ba922bbdfeb991538091e338891836f238a12159abf7200f3a45f3463b84e0d657289ba133216ecb6705b4769d897f32782cb94ed6de8ce7bedec466986356d695991d4d069abc4298f7b1df1cfa37277e470334a32686eff5cd4381e4fc1699b0b1e6fd6bf982bca43cf82f3689623026a4d8baf02c7f1c1a9a0d823216043505fafea98c7bd5769adb10251f45bcd70a11cc792b56d25beaef693ee746e11610d5197aac30647936b388f491a481f37b587daf1d68baa77a68a5e3e52a0974868b7acce91d62d7b45c0ab6aef363def1055f017803b23c558a18fc3c5b1440713c78785e316a129afcc00419cc1c6fb7cee7e29f80ac4e88909a1a82370e0de912f502b631d6e24be4b798c03af40e90d89efc3f659c2fe43dfa9b4e7408baa1650d5216292e52d632542a87c435f47645cd019f5585d2c01aa56110d0ab972940aebe2cfb4ec342d5f9be99c91d52f8a88d8df1eaf9a733d698f925bae351d6bb921d062a8dc4ae5286a539265da11bfea5a4939ce225097d4832ec25e30de43048336868f25d43335b024ff9bb81b42508550d2aa4391902a8d01144546613a21df5ef5124a6357510366c21d00a0387d4732c25efa455a219979f8f2c6444a6778b59d16ead0f35ad955a9df7c375d7dade05067c44d36869b870f974d6715ed57ad5858ff43e0dc1b2f504223de00499c00465e20c4fee1c3b12ef61f3c77c1abb64755809653855ba2dd72ecda3218f21c3bfa25c535a283ed468f93608201cea316a5dfcf019fc9df780486639eb6130db8a175ef036f58e6188d6f041cc7b6baf4185993260e002ec66326ebc8dfe5a52a3868cf86007be8d7df0c61e184b82705c375f4710044184b8d4e2d2b1e4ef44464b3f74159ce2ddda8e79bf959ef45cf1b6f4eb68274d46392e37884dfced6076f1688d4e4d24426e2aacc79b9422ca6a233c6a17509fb6363c10ef25ef67d26ba182609b18ddebc4300df4b7c11d8eb209bae30eaeef13670743c480a4bd81be4c492a493a83a8e39073921c0dcecc8905b6739e0e457abf77f25dd0c4b6333b4fb604c9b110e839257e3cc6edf8e0137008e9c2f0a6f7d90fbfbd389a00c6258c50f6700c5ef78ed8a65aa82fa96a3313148e35e920bf8ae8e5443a280ff2ccb5601562c72b7c3b392ade6b1a0506366c4cc720b031b00251ea4ca368dde7ddaca744bdd76a0e47c80834c3c3cf01906ec522cb9720c5aa270b3cffed25a385f42c27e95dd7803cf2be96405a6bb79a73e5343fcfa7f4957f91f02a6fcfaefb815458e05eb70b86d4220aaf5482b86c43da04a9687b8b9dc211b9988c429fe25ea73b363c855a43e7b57665e7860882d41ea4173c3bb9427ef83f7e53c0a12812858f1bc67db7862114eec42957de4822f564125bdc4be49057ea19fa091c5a1ef06c45ec69e6e3db034194ef9f757508e36e24b385b47f7abc451c7bd2376b372c0b1a412ba23cd41b120f33f50019bb3caf27538c5c72c95de0c1aacd210ac025081a2c03dc15552a0af3bbbfbe7e903cb7dd3fe23be237df7a48fba8319ea146f4cfa9562141331834cd3387f45b3a4d4dea96531b588b27e4e07b106a89142438dacbcc9d107838f061920378f939cb8bdd8de1c7a9294bccaccd7f0fa0250657ebafe132d374465888eb1c8e8f300000000000000070a151f2530
```

## The rules of a log

A reader replays a log in order and judges each control entry by the state the entries before it
left. An entry it refuses changes nothing, and the log goes on; a refused first entry
ends it, since there is no state yet. Each refusal names its rule. The walk for keys below is
stricter about places: one entry out of position stops it whole.

- `position`: the entry is of this organisation and log, and later than the last one taken. The
  very next one names that entry's hash as `prev`. A genesis is entry 1 with a zero `prev`. The
  caller checks the whole hash chain and passes every control entry: an entry it leaves out is
  only a gap to these rules.
- `unlisted`, `signature`: the signer is listed in the state, and both halves of its signature hold.
- `author`: the access key that signed the entry is the one of the computer that signed the
  operation, which that computer's signature does not cover. An `Approve` the kit signed is sent by
  any confirmed computer of an owner.
- `epoch`: a `NewEpoch` has its entry's epoch, higher than the log's and at most 2147483647, or
  above that at most 64 past the log's, so no rotation uses up the numbers of later ones. Every
  other entry has the log's epoch, which starts at 1.
- `back link`: a `NewEpoch`, and no other entry, has a back link, and it links the log's epoch.
- `wraps`: the clear part holds as many wraps as the operation has new recipients. A wrap names no
  one, so a reader counts them and cannot see whom each is for: that the key goes to those listed
  and to no one removed is up to the computer that writes the entry. A `NewEpoch` of a team log
  wraps to every computer not removed and to the recovery kit; a genesis to the kit and the first
  computer; adding a computer or replacing the kit to the new one. An `Approve` has one for each
  computer its proposals add and each kit they bring in, one they also remove or replace included.

Who may write:

- `not an owner`: a member writes nothing.
- An owner is a person with the role and a confirmed computer, for every rule here but where one
  says the role alone counts. The relay list gives Admin to a confirmed owner computer, Read to
  every other one, Recover to the kit, and to each removed one a removal up to the entry that
  removed it (`until_seq`).
- `recovery key`: the kit only adds a computer to a person with the role of owner, one with no
  confirmed computer left included, replaces itself and approves. It is never removed, only replaced.
- `second yes`: with two or more owners (as above), adding a computer, a new kit, a change of who is
  an owner and the removal of another owner's computer are not written alone. Only the kit writes
  the first two alone. The computer that added one not yet confirmed takes it back alone. For a
  change of who is an owner and for a removal the role alone counts, with or without a confirmed
  computer. Setting the role of owner is not written alone even on one who has it.
- `unconfirmed`: a computer nobody has confirmed writes nothing, so whoever was added cannot
  remove its adder or replace the kit before it is vouched for.
- `confirm`: a confirmed owner computer confirms one not yet confirmed. The first computer and those
  the kit adds are born confirmed.
- A computer added for a person the team does not have makes them a member, under the name given.
  One added for a person it has changes neither their role nor their name.
- `listed`: no id or key is listed twice, or again after it was removed or replaced.
- `wrap key`: a key can be wrapped to every computer and kit listed, here and in a folder: its
  ML-KEM half reads as a key and its X25519 half is not of small order. Else brain could make no
  `NewEpoch` while it is listed.
- `name`: no two people who have a computer have one name, whatever the capitals. A person with
  none left keeps no name from another.
- `full`, `unknown computer`, `unknown person`, `last owner`: 200 computers at most, and 8 more that
  only a change the recovery kit writes itself adds, not one it approves, since it lets an owner
  back in and can remove no one; a removal or a role names one the team has; and the last owner is
  neither demoted nor left without a computer.
- One removed, and a kit replaced, holds the team's key until a `NewEpoch` follows.

A second yes:

- `proposal`: a `Propose` holds at least one change, each possible now after those before it, and is
  named by its entry's hash. An `Approve` or a `Withdraw` names at least one pending one, each once,
  and takes all or none, made in the order named. A proposal also lapses when one of its changes can
  no longer be made. It also lapses when its proposer is no longer an owner's computer, and an
  `Approve` is refused where that is so when its turn comes. It holds at most 32 changes, and one
  computer has at most 8 pending.
- `approver`: a computer of an owner who did not propose it and whom none of its changes
  is about, or the recovery kit where the team has no such owner. Each proposal of an `Approve` is
  judged when its turn comes, as if it had an entry of its own: who signed it and who sent it must
  still have the right. A proposal whose changes are about each
  of the other owners is left to the kit, so a second yes does not hold back an owner who has
  the kit too.
- `withdrawer`: the owner who proposed it, from whichever computer of theirs, or an owner whom
  none of its changes is about.
- A computer added by an approved proposal is unconfirmed, and its adder is the proposer.

A folder log follows the rules above for `position`, `signature`, `author`, `epoch` and `back link`, and takes
no view of the team log after its first entry.

- `Create` is entry 1 with a zero `prev`, at epoch 1, and lists at most 100 computers (`full`), each once, one wrap each. Its
  signer is listed in it as an admin, with the keys the team log has for it (`creator`), and was once
  a confirmed owner's computer there. A signer the reader does not yet see as one holds the log.
  An owner's computer that has since been removed or demoted passes too, or its older folders would not open on a
  new computer. So a taken `Create` does not say that the folder is the team's now: before a
  computer joins one it has not held, the caller asks two things. Every
  computer and kit the folder lists is one the team has, with the keys the team log has for it. And
  the entry that listed this computer, the last to list it anew or again just as it was, was sent under
  the access key the team log has for a confirmed computer of an owner of now, or this is itself an
  owner's, whose own yes it then is. One the folder removed may still hold its key, so nothing is
  sealed there until a `NewEpoch` follows the removal. An id alone proves nothing: an admin can
  list keys of its own under the id of any computer. So a folder that lists a partner, who is on no
  team log, takes no new computer yet: sharing with a partner is not built, and brings a rule of its
  own. A partner instead pins the entry's hash
  (`pinned`).
- `not an admin`: only an admin writes control entries, and the recovery key only a `Grant` or a
  `NewEpoch` (`recovery key`). A folder that lists a recovery key keeps one, and every folder
  has an admin with no end date from its `Create` on (`last admin`), as the relay asks of its list. The relay
  asks one thing more: that admin is not one the team has removed. So before the team removes the
  only one, another is granted with no end date. After the removal only an admin with an end date can
  still do that, until that date, and nobody where there is none. A new kit is granted before the old is revoked.
- A right in a `Create` or a `Grant` is one a computer holds (`right`), never a removal, and a
  recovery key has no end date, as the relay asks too, and no other's is past 9007199254740991, the
  last the relay holds. No two
  computers of a folder share an id or a key, a revoked one's included (`listed`).
- The state keeps an end date and does not judge whether it has passed, since a log has no clock a reader can trust.
  Only the relay does, by refusing the requests of a computer past its date.
- A folder lists at most 400 computers that are not revoked (`full`), and 8 more that a recovery key
  grants or that are one, so a `NewEpoch` fits one entry. A recovery key that an admin
  makes an ordinary computer takes a computer's place, or is refused (`full`). Any other `Grant`
  to a computer listed and not revoked takes no new place and is never `full`.
- A `Revoke` names a computer listed and not revoked (`unknown computer`), and leaves it removed
  up to this entry, with no end date.
- A `Grant` to a listed computer replaces its right and has no wrap. To a new or revoked one it has
  one. A computer's keys never change under its id (`listed`).
- A `NewEpoch` wraps to every computer not revoked. One of those that the team has let go, a
  computer it removed or a kit it replaced, gets no wrap from a writer who reads the team log: a
  second wrap to a listed computer the team has not let go takes its place, and where there is none
  the writer writes no `NewEpoch`.
- A batch of changes is taken from a computer with `Write` or `Admin` (`not a writer`), in an entry
  that computer sent (`author`), under the log's epoch, with an empty clear part.

A computer rebuilds a log's keys from its seed and the log's control entries, in order from entry 1
(`position`). File entries may be left out; neighbouring entries are held to the hash chain, and the
caller checks the whole chain as entries arrive. A key from a clear wrap that opens with its wrap key, or from a back link,
is a candidate only if the entry it came with is an operation, sealed under the wrapped key or, for a
link, under the key that opens the link, so a writer's junk
adds at most two an entry, one from a wrap and one from its link. The log is then verified forward: a candidate counts only once it opens
an entry's `SignedOp` and that operation is taken, and from then no other key is tried for its
epoch. A `NewEpoch` whose back link does not open to the key of the epoch before is skipped. `apply`
holds no key and does not check this, so a caller checks the link itself and does not give `apply` such
an entry: else the state is an epoch ahead of the keys, and no later `NewEpoch` fits both. A log that
does not start with the entry its reader pinned is refused (`pinned`), and so is a folder log read
against the team log of another organisation, or one whose id is the organisation's, as only a
team log's is (`position`), before any key is tried. Any other whose first entry opens under no candidate was not given to the computer.

## The receipt of a wipe

A computer that is removed from a team deletes the copies it received and posts one receipt of
what it did. The receipt is its own report, not proof. It is written as above, with its fields in
declaration order, and a relay sees it only sealed under the last log key the computer held.

```text
Receipt       device (16) | log (16) | removal_seq (u64) | accepted_ms (option of u64)
              | deleted (u32) | left (u32) | waiting (u32) | at_ms (u64) | signature (3374)
```

`accepted_ms` is when the person first said yes to the deletion, and none where nobody did. The
domain of its signature is `brain receipt v1`, and it covers every field but itself: the message is
the receipt's encoding without its last 3374 bytes, so a receipt cannot be moved to another
computer, log or removal, or have a count changed.

The vectors are built by the same separate program. The device is `51`, the log `33`, the removal
at seq 9, 3 files deleted, 2 left, 1 waiting, at 123456 ms, with the fake signature of the section
above. `receipt` was accepted at 1000 ms and `receipt.unaccepted` never was.

```text
receipt.length = 0d73
receipt.start = 515151515151515151515151515151513333333333333333333333333333333300000000000000090100000000000003e8000000030000000200000001000000
receipt.sha256 = c88433888d90029c3ac48fe91c712bd84e7547e63f20ef4a759aea1f1d69e7f1
receipt.unaccepted.length = 0d6b
receipt.unaccepted.start = 5151515151515151515151515151515133333333333333333333333333333333000000000000000900000000030000000200000001000000000001e240018181
receipt.unaccepted.sha256 = 67228e87a98aae8a60c3c3031c6d27a222f3913194dfe082631f3abef45e3ddd
```

A signed receipt is built by `vector-tools/gen_signed_vectors.py` (run `python3 -I
gen_signed_vectors.py`), which writes the layout above again from this file, derives the identity
keys of the device seed and organisation of the section on identity signatures, signs with OpenSSL
4.1 and has OpenSSL verify each half before it prints. It signs ML-DSA-65 deterministically, which
the crate does not, so a test verifies the signature made elsewhere and compares only the Ed25519
half of one made here. The receipt is the one above that was accepted at 1000 ms.
`receipt.body` is what is signed and `receipt.signed` is the receipt with that signature.

```text
receipt.body = 515151515151515151515151515151513333333333333333333333333333333300000000000000090100000000000003e8000000030000000200000001000000000001e240
receipt.signature = 017e4ac4bdffb792ddcc1748c428e0843cacd5cb202816f7accb6073bc1896224fcb68142f6977e77002cd4b7b824fd43f9161d529131c6986e708cc83ef3a100129ec315dc8b3be8af8c8dbacfc91289eee4c3cedb49d7707a3a16a17943e02fe4ff5b0b87ad7b46d2227e7c200b8cb37f6cbfccf1074bf2243f5fe25ec38a721b9b8ab3e99b39567af25bcac94a991fc51f6a99bf37265d92979727c32f83e79326ca7a52dd6430365b2b36e0cd43ee4a98687b16f2cc91dab4cd8ac5ae03ecfd843e9dff58e49c6e43765029d6cbd6e251908678168641b513c30b775b0d7c49e734e6ee506f9d08b45e4900c9201f33bac98d83508f089ffd0f5f7a922c20f6d76c22187b28ecc4451d8cf9bb94c298aaaa6e852fae6fc38eb6170465a2a47ecf9d1af8d015b8d7d72025fc4714cab66e2e8ba7fbea1456c3fa9a6409c3829be3a8911a4f04a267933b0488b268453f71bcf6313096c455a9ec0935dd23eb37e7b8fb5412de69b3b4a1e860598689bc38e2983c9d080a2634c40a368e1bcdc6777b7ee0e93f0896ec1a9f14f7151dfd29956d756c5ecfb6619722fa13210540f4de524c9e7071905dd8f1c60a878409df8781ee7643b4814f542edc9a6c5922cb8720c8b9207b84b0dac30ebf6c9ba6882bae8e3b5f234cf1df23fd4a5855b58ddc08b406c1cdd83615b03fe37ddd704c9b8f0f79434d3844b94b328f72ae060c85562f607dd9834b68a57d68198d421a2bd70c0fb238a5b4a070dbbddb6647d5db413582a701d1e460c24ee6b1a1625fa3bbe9d71505c3d185443bb2ce8d9c07e66ae8d2f55f6a0d28818e9670f70a33013e4fc81ec2afd92f026d6878e8d9d3714b240885486d21682385921cdd250c356367fd5f6fda406f7e299fe871fa37af8327229859edb46bcd7c8e5582a6d75fff45aee2c989db35cc46b70b58804cdc5eb31d9aac88baeabbb17860f808d934a01a512b7ad1aed753eb81c2f2040e7a2052b50c8114f88a6dc20602804dd29548231c30f381f952e673d5f3d94142fb13943fe02ff92db6aa5a17f62fbb6a25f50183f1cb3d7399bf7d5d04852cbf9717148d846a6a5fc02f3c0f6bcbc2c641afe7979c0720f25e2f017fa261c9b6ed8c0d5ded38243e6514f488cdc9aeacb98272197c4dfeae6eb4f9507e00c46473abeefded2032bb4c2ca3dad66add0c30a67a259122e31d3456ea640cc6c686ce98042db2cf9c10abca523804299672e6287748c7c9fabbd2e9180ae503f2acbfc53404bf3b1e29023b59b0e779185b28ea84c0887cbfec3adabeaf006ca7e19aed347941746b64412dbd0d770d54186cf34f2c03fa2d03f6b6fe78f90b792d2ce2f1077a5f99f3e5bea736553bb5ddbcd50ac8d5bcfd7f8eb83bb9ba1569bf7dda5150e6c14d01c2f561cb54aba44d34502e6184b931131da7d3eb2fc29acf144b86fb1e5f1d9b3840e17c2400a230bc137a4c5c939c3a631952d2688ac37cbb9fb25d9d4ebd33af6f9df4f3d29800f081aada7b5c944b38a4e438752fbd097913c492af89ebee4d79bfe5df37abe110c74f4ebeaca140354a99b7e46fa980f925cc8ecf24f7eb691d4ef5dbbacec8660787e03dc7788545128683b384f69ce7cfbfbb2f5ed54f84fa4013be006d0c3353f363835221b31ad2132bfd3ff588face35d840c85d3ebf3f9e2c01c2d90841fade2b4ee66755fa96c2562331ca8d3fc9f253e8c4e03df62c6a68ef945086a27eaac9e68183c06d79353195e45ce1a211e4c3f721567c40df63b2fdadaab8d9fed1a42cb512c0b4faab8c282d0e5a59c7d925de26ee87ddaa6a2f415f1dfbd6a396f9ef03d4305bb306c14ad774f919e4c5b457e6f4b132e056112776f6e2cc0183467910478e06120f202e119cf8947c579e31775cfe19cce19ea4ac3708d343dbd24c00a8b3d8765ad2455ca4b8c2cb20b4cd63b8a6d90144f4ea94918b3e3c04b36d6c4a230b0a7481df2a7c9bf741103b024a7b70919aec00770d072ef8ca3987d43030e75cd2656ce767cc53ae4734e011770a95113750197f065226996e4a67f151ca6f436e0f3b1ea638495e4f74da794f5e47f7b67b29f3a0b4a91d166f1299081109b90fda6fa38921b066ccc755205eb4c429151e4a52173112ff792df28b8f0e098f6f20fc708d6a69fa88a625a6f802e73226cc7f2af20c45475f9a30f54c7e73348d0a794d1b5aeb1a41bec0aa300126a7b69427a7c8884b7e90a7f4bd7d98108c866fd365a558853f2a741ae137d3ff29fca00b6ca5c390c9b9e5b38c6bd59a6eae2f9e798a754803d45c3beb992ca0ebf86a28548cf2018af244854e511561c819609e7230bc6c44830683e7975ecbaff7ec1b6b2fc3e577588c4b368d5422c62319b409c9ffc0b82aa77fc1c3db3cb0eb9f616d5a6ababda91f2ffc41ed0f7e0d9925fdabc5221a08b9c55e0585567b723dd9bf018e3f55f00af15afda98eb155ec289018b3c18224504d7498ec81930a32cad128e415a6b8cfacb58d68f4c293a576f06b4670910bb1f7b7803ac2c401c7321e895b2f3464c9c11a98c281be384cedaa6ee98386068705213c4096459cbcfd57fee56680dd8bf8bf00cec58041a65c17c06d0ac1c96b8aeff1ed13e8a0276b2d8052c4d1d2fb9380025d524ed660257367779cc6b810ea74049a9316e94a62b77123abc5c239c831f79ec25db822920f5cf941b62983c5b88623bef34869f64583d26cefa8233f3701791b5a6da2d24705dc8e955e83d2a62921577ffbe5e71768d5138e1ea247bc26980841376be0329df03d78f84d418e5fc5798a6b6a5aa6abd4414e926de2f1ec69fdfd20d9f246bbce5082e91d1ab113a180380ac5de2238b887a4a3c3d4c54ab29ccbaae1d3fa6115d1eb2b4f0a8db3d200974a2ace3faed23fc33eb400707161e8ae22626b088362b2013029ade0c010b9672951f79f185f3011ee0e79a9511109f8e84c1bda6a8c481db24266fe5238899669ad30b389e69fdd2df02829f82059929ce6d8f315f5aab7ceb965b2fcc42b32ce0360b569eb663e1b5537cf79e2c6dda8c10ffc8adf2b0a9b6602ad374bd810f2e71c9328011a117e83c3a215192ad9a124830f03a852b14c1072184c877afc1441c07c74dc537bce87a4c2242886dca5fdb104e50a22a985b207733fba57de2fc16c05bf00be9f240e5e3165a335fd285adcea643be00e5ea8e40f6746b7a341c66eaffabd6b80c8e3f26002c37240dc6461763b67f273cd3f75fc9ac225cb0837478ebdf7070c6eca1fc08a86ccf872f910730290f2fc3f05389e8f372f71ff25f7accf5a1d9fced99d4b44ddbc50fa48432d060a3f974292003b3f660f7f313c1c89fa5ca7560d6bece7338785d610c087426384dec415a919123260df97ab34187926330e2129c460480183a0596aa91c8c903f8cb528039b296cc83fd0604613baa995b179e8e0cb18b67e16112444dad97e7cc110969e56390936a82d4a76c665692e27e159be3b0feae2dc7ca7f388efc6afcfc7f9194b6a03eccb04d2c546ee9ba77b277634333d12a9e50092c5b2bdffa87f074dae76a8b2c739778401f270e2b7db9cdf0022252e4b43eac4e6b586d486204417cde0a0afba64bd8d30fdaee3d9920300cf2254aa5f19731c572ec70c411a8f5bc41dac61e752ed77255c15f6b86b21c71001deb5fa78c6bf23ce4bd09f5e35b81912cc4268df0a9b0b6affafe9586e6d2077d75d1f9bc4214074e1871acbc5e56a65f1df1b9089c937cebef6ff3dd080d442effb067f23e062aef32e47a9514ba807cb3888b3bb3ee4b2cb52181527c1be20f82bcdc441aa1cfb5cba132a8b33f7cdad6406d7edf466fcfc83ceacbfbd9ec1c1db6b2fe24809d3b5c2042c7db93af662c73d80b82e8d43f5db624f9b4d10bc1dab375a4fb9aa87ff421a55fd0f92c56bcb266ac2901761cee5f2a93c4b5fa75b329fbd2cfdfc9d3af75086add463f3d9335dfa0fc1fa7e9bd75a411bcf6bb83398587bc355da64646c4be2c33cc482c0eef53e5baa2ac4adb234a177ac060de4eecd7db0938d30025bcb3cd2bb1bda9c4cc1ad28a3bbb327510710893fe177b7d061e03201d322925fc91b41741ff5e6789fbdb14fbba7045e4eb1f41cda8ca75fb0b73e20bd3d395f10685d7dc92adc6fbb2ad44302e306cd0f4877ef920260acd8f90c87056766299110632f57e03e244fd9aadb4620fc62e26dfbd6b309f82887888651f5f7c757fff6b69aa91cd9562e4e00529d95f458a0c0b151ca70e29ea656f873e7ceb24dab7c606d09713f29ac592437664e6bb6851242e27994ac92d1d3a0a564a53c6348f0d4ab0e3b87828ab86c2aabd4819cf6b7a3206a73fa0411fc6259f454e3af1feb02e1d09bc76dd2a8c10dff6fb2ff1c5c7792bead43b5cfce2243470fdf822d338d9fb75f34cc011812c6548fcc91ca4db312f0d4e57d42e381fc1370b56cae0945ea3676fa4fe42a3b4715db8dfb2fe07b5897999e34701a747056222f45a4c7fd6ab1d14479741bfa1dd1eca79ced6eb76bd36c5dc1322e98d6b42b86a64c33c77b7373d96683c51ccf4b6a47d0698f2ae91064b74c3c2fda3107646aedfbf23b9ac67efe533ca0a6e9b6fa1b0f42183bd4d1f3c86c20445a6ffb3b49182362083dda1b498e22b99fff3d937b81b292c4a88c41e30427fbbc01a4b4c69869ac1f14a516e96c8cbe2f1f6fc3441516d7e88dcfe19225f818bbce5ebf1000000000000000000050b131d252e
receipt.signed.length = 0d73
receipt.signed.start = 515151515151515151515151515151513333333333333333333333333333333300000000000000090100000000000003e8000000030000000200000001000000
receipt.signed.sha256 = 117ea9106ed204326554c47a6951d8780c0e6897d5add655c2ed9a0bb45919a4
```

## The recovery kit

```text
kit body = version (1 byte, value 1) | seed (32) | organisation (16) | genesis hash (32)
           | relay address (string) | ticket (string)
kit bytes = kit body | first 4 bytes of SHA-256(framed("brain kit v1", kit body))
```

`string` is a u32 length and UTF-8 bytes, and `framed(domain, body)` is one byte of the domain's
length, the domain and the body.

The text is the kit in base32 (RFC 4648, upper case, no padding) in groups of four with dashes
between, the last group possibly shorter. Reading it removes whitespace and dashes, reads lower case
as upper case and 0, 1 and 8 as O, I and B, since none of the three is in the alphabet, and refuses
any other character, nonzero trailing bits, another version, a check that does not hold, an empty
relay address and any byte left over. L is in the alphabet, so it is never read as I. A dash is
U+002D, U+2010 to U+2015 or U+2212, since an editor rewrites one as another. The check finds a typing
mistake; it is no defence against a kit someone else made.

The vector is built by `vector-tools/gen_kit_vector.py`. The kit's seed is `device_seed`, its
organisation `22`, its genesis hash `61`, its relay `https://relay.example` and its ticket
`dGlja2V0.c2lnbmF0dXJl`. The text is written as the hex of its ASCII spelling.

```text
kit = 414541512d454159452d415544412d4f43414a2d424946512d5944494f2d423449422d434551542d43514b522d4d4659592d44454e422d574841352d445950532d414952432d454952432d454952432d454952432d454952432d454952432d454954422d4d4651572d43594c422d4d4651572d43594c422d4d4651572d43594c422d4d4651572d43594c422d4d4651572d43594c422d4d4651572d43594c422d4d4541412d414141562d4e4232482d493444542d484958532d363454462d4e5251582d534c54462d504251572d3234444d2d4d5541412d414141562d4d5244572d593254422d474a4c442d414c54442d474a57472d3459544e2d495959472d4957434b2d4e5245492d3344595a
```

## Joining

A new computer joins by two codes, one typed on each side. Every message passes through the relay.
The challenge, the reveal and the welcome are sealed, and the relay reads none of them. The request,
which is a commitment and a key, and the joiner's proof of `done` are not sealed. The joiner holds
the invite, so it knows the hash of the inviter's identity. In order:

1. The joiner sends its commitment and a one use X-Wing public key, the *joiner's reply key*.
2. The approver seals to the joiner's reply key a challenge it signs: its identity, a one use
   X-Wing public key of its own (the *approver's reply key*) and its number.
3. The joiner checks the challenge, seals its reveal to the approver's reply key and shows the
   approve code.
4. The approver opens the reveal, checks it against the commitment and the request's key, and shows
   the finish code. It can work out both codes from here, so the finish code is on the owner's
   computer before the approve code is typed. Either side can work out both: a code is compared, it
   is no secret from the other side.
5. The approver takes the approve code from the person, adds the computer to the team, unconfirmed,
   and seals the welcome to the joiner's wrap key.
6. The joiner takes the finish code, checks the welcome, keeps the team log head the welcome names
   and sends its proof. Where the relay was not reached it can try again, and it does not send a
   proof the relay already holds. A request whose proof is in is finished: the relay still gives it
   to the joiner past its end, for as long as it holds it, and the joiner does not judge its time.
7. The approver checks the proof, confirms the computer and shares folders with it.

Where two or more owners each have a confirmed computer, step 5 waits for a second yes. The approver
holds the request, for 24 hours from the challenge at most, and proposes the computer instead of
adding it. Once a second owner has approved, it sends the welcome and goes on from step 6. Where
the computer is by then neither listed nor proposed, because the proposal was withdrawn or lapsed or
the computer was taken back, the approver ends the request where the relay allows it.

Where the reply to the welcome is lost and the relay holds a welcome, the join goes on.

The approver takes back a computer whose join fails before it is confirmed: it withdraws the
proposal, or removes the unconfirmed computer, which changes the team's key. A computer the team
has confirmed stays. Where the approver cannot take it back, or cannot tell, it names the computer.
Where the approval fails once the approve code has matched, or the computer is taken back, the
approver also ends the request where the relay allows it, so the joiner is told. An approver that is
stopped on the way leaves the computer listed as unconfirmed.

A confirmed computer is put on each folder the approver holds and administers where an owner listed
another confirmed computer of the same person: with no more than that one has there, with its end
date, and with an admin right only for an owner. Where no owner listed one, as for someone who was an owner a moment ago and whose
computers only have the admin right owners are given, the new computer gets nothing until an owner
lists it. An owner's computer is made an admin by the next owner pass.

Each sealed message is a wrap (above) of the message's encoding, of kind 1 (challenge), 2 (reveal)
or 3 (welcome), for the organisation, the log the request is on and epoch 0.

Three messages of a join are signed by an identity: the inviter's challenge under
`brain challenge v1`, the inviter's welcome under `brain welcome v1`, and the joiner's proof that it
typed the finish code under `brain done v1`. Each domain is used for nothing else.

A number is 32 bytes. Below, `framed(domain, body)` is one byte of the domain's length, the domain
and the body, `string` is a u32 length and UTF-8 bytes, and `Device` is as in the control
operations.

### The commitment and the codes

The joiner commits before it has seen the approver's number:

```text
commitment  = SHA-256(framed("brain join commit v1",
                  Device | joiner's reply key (1216) | old name (option of string) | joiner's number (32)))
code body   = organisation (16) | Device | joiner's reply key (1216) | joiner's number (32) | approver's number (32)
approve     = SHA-256(framed("brain join approve v1", code body)), first 5 bytes
finish      = SHA-256(framed("brain join finish v1", code body)), first 5 bytes
```

The approver gets the codes of a request only from a reveal whose commitment is the request's and
whose `Device.access` is the opener's key (`Reveal::check`). The joiner gets its own the same way,
from its own reveal and request and the challenge's number. It lists the committed `Device` as it
is: the name is inside both codes, so a computer name already in the team is not changed by the
approver.

A code is its 5 bytes in base32 (RFC 4648, upper case, no padding): 8 characters, shown as two
groups of four with a dash between. Its one normalised spelling is the 8 characters. What a person
types matches with whitespace and dashes removed, lower case read as upper case, and 0, 1 and 8
read as O, I and B, since none of the three is in the alphabet. L is in it, so it is never read as
I. A dash is U+002D, U+2010 to U+2015 or U+2212, since an editor rewrites one as another. The
approve code is shown by the joiner and typed on the approver; the finish code goes the other way.
A wrong approve code ends the request.

The approver keeps one secret for a request, a fresh 32 byte *join seed*, which is no computer's
device seed and shares no label with one. Both of its keys are HKDF-SHA256 with the join seed as
input and the organisation as salt. Its reply key is the X-Wing seed under the info
`brain/v1/join/reply`, and its number is under `brain/v1/join/number`, the log (16) and the request
number (u64). Beside the seed the approver keeps the request's commitment, so an approval resumed
after a restart checks the reveal against what it first saw and makes the codes again, and the id
of the computer it is adding, so it can take that one back.

### The challenge

```text
signed     = organisation (16) | log (16) | request (u64) | commitment (32) | joiner's reply key (1216)
             | inviter (1984) | approver's reply key (1216) | approver's number (32)
Challenge  = inviter (1984) | approver's reply key (1216) | approver's number (32) | signature (3374)
```

The signature is under `brain challenge v1` over `signed`. The joiner takes the challenge only if
`SHA-256(inviter)` is the invite's inviter hash and the signature holds over its own organisation,
log, request number, commitment and reply key. The relay therefore cannot open a challenge made for
one request and seal it again to another computer: the other computer's commitment and reply key
are not in the signature. A joiner that refuses a challenge reveals nothing.

### The reveal

```text
Reveal = Device | old name (option of string) | joiner's number (32)
```

It is sealed to the approver's reply key and is not signed. What ties it to the request is the
commitment, sent before the approver's number existed, and the typed codes. That the joiner holds
the identity it names is proven by its `done`.

A reveal comes from whoever holds a ticket, so reading one refuses a `Device.computer` that is not
as the team spells a computer name (lower case letters, digits and single dashes inside, at most
30) and an old name that is not a person's name: 1 to 60 characters, with a letter or number, no
space at either end, no control or format character but the two joiners, no line end, variation
selector, combining grapheme joiner, Hangul or Khitan filler, Khmer inherent vowel, code point reserved
as ignorable, blank braille pattern or null notehead, and no joiner at an end or beside an ASCII
character, a space or another joiner, except that one after the Malayalam virama (U+0D4D) may end
a word. A joiner between two other letters and a long run of combining marks are not refused.

### The proof of `done`

```text
done message = organisation (16) | log (16) | request (u64) | approver's number (32) | finish code (string, normalised)
```

The proof is the joiner's identity signature (3374 bytes) under `brain done v1` over the done message. Checking a
proof needs the joiner's identity and the approver's number, which only the two ends hold, so
nobody else can test guesses at the code.

### The welcome

The welcome says where the team log stands when the inviter has added the joiner, and for whom: the
SHA-256 of the joiner's identity (`IdentityPublic::hash`: the 1984 bytes of its encoding, with
no request number or length in front) and the request number beside it, so a welcome cannot be
replayed to another joiner or for another request. The inviter signs its encoding under
`brain welcome v1`. The signed welcome is the welcome and then the signature. Sealing it to the
joiner is the wrap of kind 3 above.

```text
Welcome       team_seq (u64) | team_hash (32) | joiner (32) | request (u64)
SignedWelcome welcome | signature (3374)
```

The vectors are built by `vector-tools/gen_signed_vectors.py`, as the signed receipt is. The
welcome is at seq 12, with `61` as the team hash and `71` as the joiner, for request 4, signed by
the identity of the section on identity signatures. `welcome` is what is signed.

```text
welcome = 000000000000000c616161616161616161616161616161616161616161616161616161616161616171717171717171717171717171717171717171717171717171717171717171710000000000000004
welcome.signature = 01910c3e61d453f0c0ced0feece65de198f17da24bc34297b7da4f3df412ac9c87ce09bc5a7e15525e1b3fb5bfffc9f449f46c3a1a9e0c25a53ce8bf6ba9ef9f05875c1c93aa30c17024523faf27338de388b275b425e9a6ebcb89cb0977f797f3e4196bceb3149dcddc57844caf18383cf1b8890efcc6cc68f9781eabffca47ab8ed22c14cc642973bffba06a22d01f3dec63c0f0679e88398f8c329c6c893a1af35dae9cbb975834719ea54c900ae8582bdd9c4a337f932bd4258fbc4bcd28a6623f32de021705ba0e9d3bb1b23b1cca7d785d11b6a985fcba1875196f13fc1e83ddcf172700ebfbd7505be8ea0194fe92505fc03b3f2744411b3a919aa94303cb10416819cd7fd6240354fa15b1cef2115eeeb4157291f39d23182f6069d51f7390636f756dafe66320d5dcc22f4e93ff5c7ad625d87a0d5fc093d73d3d75bf106aae54ab227c21cfbc34bad4b0899cc42bb3cd71081716e11f23ab27a27100b7cbea396c1b51b7de35fc79df53e32e9bba768c69f65ce0ac599c5dd357a2d85a1bbdeeb1e8ea2076ea161f0a72371a3c9e2b47c98c6385b0bf50743bf87acb19cd8d981e720b2811ef1be3bdc82a23d58a621bf3545f47b7a5ed88b9678675aaf99d52fce71966b14f0c4a8a48e852a2040b4a255486a69fe99911ad1fe2a56f85c42b03180806333d806161e9f0de888b4ecb6237387f2b3ebf2806c9740d94c093125379dd4ea678e09ff90d3d70b43f05303f676918fa327e9be3f35c4ab194af610b1b7ef6dfeaf651ad12526c5a972df364fe4c72073897d3b1d8b5a78fc0620e16bc57f00b6a04a99dd2ca57adbabf58da2c749e00d4bd9f65e2992a5562acb4fb6f9a88866c3c8eac7456aa7a658998b75e1ae00378d0c5bed5780529ec7b3ebf7bdf64120a8b5bae79dca8b5b394041d7d97d9dbc8eb7bb56988606cd67be9ec0e51bbb2cf50a923660ec4127e42585dcb2281732985318f1e395d9dcbe5c703e7f59f9518a628f0a1c6d08ff3c8aaa6b3acb32b458901596720256e5677475654a351cfa020053adc3607d158940165a756f07693e61e8f060907a3efc81a25cb1ea71281aa44b732fbd6d30aa6f5879e6a14b1f25f6455df8b16551439b98678f5a30b430c292d36a30ba441474a93987e19cfe7fd739e71b74bcb39f5fd180f8b1578bc652f9b08cd9b8a5ce1c805fe9f7b1e9705e59438b22a9675557d25e0cce39c974ca48071afb7e75c0fb59f354add6da78f12a626c6dd9d2d9264cfa1b684483433824538816cd9e17ead002ce69eaa3b8f26155cf2c580f419b6e615beeda441528fe071c84668e2f0f31a8da702557c3f38964ce06c1562468675267d6b8efc69a352dd4f0370d04aaa2441461f623a196f98c54e70a41d4e14f453a5c71a9a673be9b8a4eb5605a7ab1f426e75b704503bb7b705e767b62fe08da63c221938f445658151ca5ecff1fb1c095f1db9076fd0306e907d1e951c3ee4f5f155b190f7cb93860872aeeab10ce1a59fc961a9d3f67cce3b8733d77b9682c3d6223ee54718ecc6079e629fb2952336c80e3c77563a6c2a4d606e874b04293bb983d84ecb23739282fc170b1b1b3b4baf0b1aabced53a180e2cb14ed28512742c1a2b8a9f42bde694982390bff3441fa04bb46a3e242c15c80d6e266c8f11dd6336547c54378369ca3eaca039dbaf4f960cf2260da6303d693c5ccd5c33d896737e6e6494b5fb16dc40cc1074a5e3590490609c65e3f6cd99eff863b0226e234855019c7c37993772c1c40625380615014357f078704e68f1c4413da2a82ffb691368920125f4e70bd850a74171225278a2cf1a7698286fef15396b00a8fe1d5d75b8912e10de33d560f68c4880a4662665e5e0de2cac90c5ac902c47b0bd83329f954425bdd39a4be32ba364c9e52fd106137267d1929cf9d623cc5ea2d6058d05a06d29e24c6926af1289f6c2260e67e01aaf5df9e560b3cdcf5099ff545b82e561c981fa90d1e79c9c43d373e50d7f2dd5049508418054e6faea0ab3d544d325c800dcb8194118dc1c071fe151cf6b16a46aa8dbaeb4d5026099b6207d22dd06a32f2235ffb0a74f7501c5ec661f4d1c6c6a1f4b6845ec44042927d3fa46fc41cf0c84368281c9dd156104596d4889eddb1bec181c0674f1abe0cf94ecf0db0b792fe21250258231c66ef9af0a97d6f04a8629c377bcaba9dc8940edd4af9f56953414ea4f53a65a594dc5be7bb74f8c6e03de5ad6f1ed1888c2c8d8584035aadcbae60e5efe4bdc5e6ba1f5185c4ad3da7283aea703ca41cfd2f1e3dea19ad3b437d79422fa3fad445c9a7dd7164f3d9c3d6bd62daad25aa0f43769c993dddef9b170734d149155eaea878435b55d6f8494ab894dad061e30ab9dd27b30d8e66c37ef9f63a07840b405ba1045b68ec7c36628a924d2c8bcdbb8d65af34599ce8e24bf3b3091cd748f266d069f3fb3b187f0e16507fcda8c9ff5111d83d85f7e41dff15bf7aa8cfce2c43b65b6168a9485fdf8d6b58977b34ddbf90934d27fbc233fa09fd45aa58f2d363140dee97e16f1622b95fb3fe5d141e6761e7b6b637bb17e1d5d9fff4516c637bfaf6ffab111784e3d1a1715781279c56470bd11c1818bac7af473be7ba70ff75a9f9b107ec0cf377be69c81c5a9687537450980b38fb97f914d31f7f97b31c79f3fb915528ed03b940c76bb5bf3c0ea12fc9f8c3797378785bef2c88d75c5d68a6ee7ffc5a5e1259be9098f740dbf944eec3a35e88b5063f1dcbc865cda2a6dabe79661d06f13976816c32bea0b4a9446746f9302ce5b41eba93c943ae8c49cf1b38ecaad71cd2eca45e86af85832412a4547aeb8d91d6d6f9b8cc11f0cc25e8acce1ea047b7e388a8f4aedd3b651f5349f3c0d1a6fe73afab3e1f0cab27a28037891baf9a8853a170f7e35afcacfe524d3d060ed7a752f2802617ade621d21733d846d00ad491a932e125e988c8ddf51dae82c82aa7f7672e16b3ddb8012597fd084bed7ae32604621380a0505148f764eec416f5850a8a2b11bc7cda123ead4fc7bd6b5343a8e7b431c1c8cf64033b03ff23a80689a666dcb3b07934150d94ded756d07cc5a520e0ec32611c434a1e7c3e18d61821136c94b595f173df3836201c10c62c11f0acc5711041b7baa79e1f4460be69d7ee8a1f7fefc84416802d5a76ed7b748226299354dc1423c6231d9162fa970f8289db46ab06288d7d247b56071cc12ed183df86a5226e4b64a8781a279f7b03abe27187d145d6f5483de0b5ffaccd6bd34695c3c98324a3529d23410793085423c6f265393862fb4188d2f1a7e1905fa44a4ac34d56a259bd005c06428f5b51791ff8b7989fa2a2b90737232c286ba29f210872d2d8c8f03087513306e81dbb146aa18f65236d56e223a0394ae50106290942fbcbb491443d5e1ba6b877b1e225ecd0453d3602a1a3ea3b141c07677358312ecc7a25c8a640a503a9ec0715303464a1edeef2aaa8686f4cc94762c0d1e8f8e2dc979e66ee7bd516d0fa8510146966906cc6c0c678d263623b30f2e090e042fc66416ef5f2ae65d63c8a2d429b8a02171fe14649b61376d03c73aabf7578418b71c006669ea0952ad484224ed3ad856a2015b76afcfb9a1297b2f834ed38e703b9f8a51300c1a4ad05f56e1dfe9594a3c191d3c0a5a14ebb992cd6c8a8cd4af7c4eee9ed25a6f58c0a787ceeaf0690566c3f633d947af72cba5d6f5c28ef85abf537fc6147120658fc721571b033a08382778b9376a069a2154d8db5b1b1c117d62cfe30f8a02445f9acd95bd9ce3d16d15b0dfe10cd502bc8891321e255a855ea426b119e0d4ac8fe3feddcda13bfc93eb136495fc7f413289e980809be34ba90235c8c78460bbf5aaa34e242f75dc27dc19d0c0d79a8eac87eb400d0f4f36badd14d51d9e89ec980922d82c24eac6c739c19105cc72fcb712c3137f1940b1b5e1537b21c0bb4152abe9373ce0ad43c8a053e8f6fa85ca9c8ff117aad58f13ea17f916f3ab1e0adc14018c5c9b919ff28fdc344c5ed537795d6bef8048e02c5daf291a437da6c3c54772dc7c2c547a873286484befba57fbf8928092d73a3bb5c2c4dbeea78093ec4d85184cee860e7992b3201bf0dfdd75f32c0b85260318d55ad2ee2fb62b7e41aa651a523a74638046c308a2f49a8c9cdad37f93d71ba2fb3032232dec95298f0a3a09d2bd72d3eb9c6035c3e8a2fb3bb394311bc8a58237977d6e2e29c655c56757c4f554e2ceeec241d5ee0d7c62c06f70d79eb144f6024ebba5d45d625203f2d0556d0ceb707316e48469770950ee581b01a43e8abdd55a7635b3b0ec1a17f172cf668f3ad4bc7601c48f80a1853ebd79b222b22aca1d478e36005b661762fe07c8673babdfc9e6e457a055a8594d211b81d66abaa8fc252471f3bc10a40683b333450c57f652e0d4542dfdf8a7c6acfdafd8a8528abbdbdc259ab742165b3f7bc4eef26e6697bcec09a66a32c1acab7819cb3a7ca2999468ebdb0eb4f725769d9bb1f03768ed6d0dd8185654363ae382f99b711dc9d00f416af87503db699deeed60861a46b7dc9179025ddaa4f77ba08949571c967e44996c23bd69df68e734121fd0adebbc94ffa7ad190a8f3248e3fa7526e341f48771abddea12870b446c5cd2bc831d63a4b3f2c66b18addde7262e32c46d758486c1d1d606218299a8b8d730495061a4b3bfc12f36465b5f6fa5f4000000000000000000000000000000000004080f161e26
signed_welcome.length = 0d7e
signed_welcome.start = 000000000000000c6161616161616161616161616161616161616161616161616161616161616161717171717171717171717171717171717171717171717171
signed_welcome.sha256 = 5b12e3e840664be24b24a8235e122a87651a61c51e863919dec7b82c94b02aaa
```

### Join vectors

The vectors are built by `vector-tools/gen_join_vectors.py`. The organisation is `22`, the log `33`,
the request is 4, the joiner's number is `91`, the approver's join seed `a1`, whose reply key the
program derives, and the joiner's reply key `93`. The `Device` is id `51`, name `laptop`, identity
`52` then `53`, wrap `54` and access `55`, and the old name is `Ada`. The inviter is the identity of
the section on identity signatures. A code is written as the hex of its ASCII spelling.

```text
join.approver_number = d3715631109bcc90b3cdb1f35fd5420915b1e067b13ff74c7bd500d4b90fc51e
join.commitment = d60130e8cc9320c74def2e22b590a8e5e74261ee01d992d43817bf2d85abc9c7
join.commitment_unnamed = 67c8dd5d7a301589e6ff7e387116f41becfb19b88ecdebeb9508359d45597bdb
join.approve_code = 354c324f4f484457
join.finish_code = 454a504f37573651
reveal.length = 0ce2
reveal.start = 51515151515151515151515151515151000000066c6170746f705252525252525252525252525252525252525252525252525252525252525252535353535353
reveal.sha256 = 574af0aa6234f03e21cd751e544ce73a649ce61f63c4bd0824b785afddbfa632
reveal.unnamed.length = 0cdb
reveal.unnamed.start = 51515151515151515151515151515151000000066c6170746f705252525252525252525252525252525252525252525252525252525252525252535353535353
reveal.unnamed.sha256 = ed9f3bfa43bc0c191e88b82e0b3509192812310242006b8e2b0f0711f319e3f8
join.approver_reply.sha256 = e68a6c47c0aa9ac051bc40ce7addc39041281b7a8b47b7d1cd990062bec2c764
done = 22222222222222222222222222222222333333333333333333333333333333330000000000000004d3715631109bcc90b3cdb1f35fd5420915b1e067b13ff74c7bd500d4b90fc51e00000008454a504f37573651
done.signature = 017d98c71dd3267694a7e1533115b78269453d728d66100ed58bc85ef517df0e5acd5ddf8da89d1970998e80a5ab65095972884ff5a20f089f6b792c9effb32a0289d8013764eb5400c83b4d64edc45e91789bfbde4a01e3c615874f0ed0cf82cd7e8a0d750d2cbc118ebefd7a3e53d085b6da993e9594a72516e670436583494df3e42a25979ec40bbd9e5a30dccabdcc6330451186aeeb48bd30cbe83e922448dac55b815373a1ebba3cae52f6cc28a8ef134064254b5325fa91b47fb810ae7701b0b3ec59bfcc57341b903a68047f963e2a32c45e7d6b65e86e0a30c584a610cda16e9fa59d8930a39e9dec2503f271dfde1a26c4ffb68ba7f8d75a1419a6b2617ca984677a13ddc959343c23a36c6e0c62a3bc1f4aa4b3dee1341dc2025b076c9c46bc9d248f59c11404fdb72f3f61d6970e60acc2c2497d87afb6c2699c55174005a7fbf8f5b7462dc4897eb319ffef6739c475a59d3bf779a1abb4e85584fcee96660226daf22100491962e3253ea3b4d0efbf4e25cb3fc71f3fb393c61ec751dc9bef9950a8c0fa78c3bd775ca1c018b4307c824fa83c5a4b20a5d0743da9a343b54cb4f7392d368efe8e59113251dcf919d71a1e16bb344aed2caf6d35e83f82ffba3d7262bb5bd76f1bcc636130e5f181245e436e39a32bbdb797c25611f504b74026cea0d4ec913b3484d5722c2c69250fbbd87a0bbe2faa1ae72df7138f90a98e62f9a3a50952e77d0abb324a6d338b5355f8b38876c39ba5b77bd37d3d795e878db38581046b9d78036505a27b3c834303e1f341473fc0143ce375b829a96e85225c886cf226446cfdcd611c6720fc28f3ef446ece539d4772bac1b5be36ee80deb16a212f72be8274f9d3c4e8ea1e24c3b3d5e70c00aba16d9badbacf4b603c67664764d23418720086e7911f15f34f03b67046adb8752b1675c7357de15b16899b8a308e8f59de4fb4797596048b38c9fd01a55a67be6e255818ffa54e9fc0424af1ffa5247ddb8c6445a90e861f5c0ff05123d533fbd9bf1b8886d606fc3ec4dd60ce88e5d7eb4b3f2f9d25e578a35ace3d74404464be26072ef67e3834de8ee9ae2b3cc3e9e6af75fa6ac0b93285f109c22defc2e2eb480b9a7c3413e862a068132f23cc05f10d8b25e12f6f663532ee130310cae8f0763ed52d478eb5437b8a3e58ba91b71e53cc5569c3317ae35f59dbb918a5efb9354e36f1baa191d7a5b0d3c1eb93338345f843ef5b00f824aa0e9e590d9e24213790960e79c65f545450939d79a599c8388d85960c5faa36ec1ea0b5f7809132718b0c1df11c258db76e465e60a75853adfa13a3769a03c5f66178fbfa20970920bfd5dabba78897029b938e28bcbcfc981d63b3de09f50e2fd625800652c9ad225814f99301bb563a807e1b48234d83b800deb47563d19d9292bd1b2f2b8e4f2160486f2eef976f7ac852b807c0465a1f620a71fb2ec3e032de38981829185cfaeb74c3c7a3fd6aa1c6762396bb2472e1bfe0407dc62a7e81460430fb4f7d71d35fccb927618eb2b0a3ccb8304ededce6aeff454e50cdb8ac247f29ab71b2ec616e70dc9cd6faa6cc05a404fd3d02029fb505aa2a178b92d2c4e9a4c832e5d739f300a314c849e052f0f02614e9efbc365171008fe561727542e4d1fdb9423ddc3fab15dd7480c9da802405fc84fce5772a57c6f1a861fa6333ec58b38da25f644cee965a9492de668626ea4d37018c48f1595f0d3f5ab95dbb22d3b841a7382a763d3682907dbc4ac55563b43f5b0a574de6d840d2c5079dc8b8f8387120fad130c53684a711453ac0389aee83e12d5b7b1f676f37f12e0da1b2e65431f444b8d14ee137511eef53f32d06736c82e3af555342b7ae7ba574e5d28ae0b8e8c4e19b5f5ccc6d194032676359718b575d7840f887e51761f8300534dd11450b6d8628f2c76e32110ea3b9b438f5a2b817a17c8e4ea836cc2c05cca1b8dfd5ecbc1f8522f812972aaf2d780fc1cc19af1caa2d0e4c2cf6595603e9e143e8e297785e6659f01c0ea1b8a2d865d1a025d1d023098a1a58151abe1467329887a625267f8419003d3999f9e9c7d3bdd97058f5f82474933cc9bf6aad64d250e70666840ce71b4479e96dc512397374c8ea8f37e54bb2f809711ef67a655b9ebe5fea95fbf11b6e8460bd2a9c1f8aacae16882d6206fefcde28d4ef139ef391f0e70ac8c3ea8b7562ee508e4da681340d67091a4a4802392cb9d33951f6e4ad6ee04148f05801217dd98e1ea354978c2eaee3acec38c1df0156c843de26fa92e22f7c623c99193b2d58f48da0f7d30b3aab2ac3d862407f0953cdde69f775aeee4800349b2f07c7c8d73309f924826460155ea4a64d9faf6b6ba4e4b902e9a3afd4c915745270249ffb0c2722c7fed8598922055a59d2ac10fff1307244762b18e73b2f0aa3ebf95f00e78229d61c60d0622e90ae6c3578f99463b3ce344b43d63fdd36afca35318b68ef12f5c6e177cac87db0ae093740255737e2b472d46e5977b104872918a0d7b3176a684e5411f93c0ed3b5d5988383432877bb90cbe4777306fb46913ffc0f0f2d5188a5399d6ae112dc94c95ce671d9be0487cd19da54255f22291fa92d40abf0ee53b46f45cf1c0c0397233f9dcd5d007e1c7e605b151cd400c3d1eb6d6b9538100c05168d079cb88dcc9b5c5fd35da27012b6f5876dab0dbd702ad978bf13c1c0624be86d546163d9d7616d3a12b8864c3405068e12032bf98e7c422294a2eaea9b26e0b43db5de3f59e3cc588d5ad83853245374e422b4994310c44b83464e9daf36d6b65144d48f876f46dd1b32222ac9420cc68633062afbedf0d1a099d32b1cda5601ebbc06ff60f7b6e94ba2935c9e47563720540a248d84fd86adcfe6fe486ea3e8e4f7d24abe604fd26883f96770c10e27203954fedf60acfa8b9447138e5229369852d4b3faaf5a9701fbdf8352d754131e1cea3b76ffa3d09a880412f880882af6682540268a56ce4d62cfa0ca10ae9a8f37b404757269e97e6d70b549e9ec49661e799c4c94fc8a46e9e5871ecb9056e53cc19898cf5629dd6f9fdb6293ec0ac180c048d53849f3f8ad85c445ac9ba622fe8dd73339bae40a5fb3e31af159b093352d5cf7e94a066b8602a2e588818589101cdc87781efcb5a6d8339146d2912f82ed791297a50ac18e73c482d6eb88187a19a79f91208836d53d171493d7dae9eac4881208b5bc5968bf0435778d62acbe40028fa174f3812623d9cd0fcb2f3b0b3df9e40c8349d6db373974b5e9124a70f1f4e40183dbd6a2489b88d1b60aeab14c22c0d5dc0c99bad762a421ce864b6b8906c86d0b73817fdc9b5f9cbb492c0ab2b19b7384b6523f8365f8071b770eeea196f0abf7fd13c28893482344154c0c7f517a801108a0e40cb36d5e8ec8f650e2fe2aee187d8770b8510126d8af935fba8b9747c1b84e189806b9662b3d787489ec429077f245119aa2baec133b7ec3bfe2b169dba5cdec29ecd439642bba3a3f8cf267eb4f3f8dfe98b5b36ae9c8e508be5b7d29bb723def6d2fd7f280a2ff72fa856de338bce90cbad53efe1f6e6d4d6533ebec6d2e616c86ab52971b193a195b39452a976c8330cea272a3573217b7396f930d5d4ab6397e2f31d9acdebff587c2a7795e1dad4ea92569e7213c597ea15e9e862652545fd870b694ff40e30bafe4d5401b9517d341f206facec9564a85cbd89ab140baae272e3692ab0dfefbaa3648f58dde3ed53a5393d8c1e04b7dd99228ff45c1ee095fdccc2830e875d73b6a67e5cd6980efcb717b031177d914dd59b2dc55b3a130a22622bafcb04eb0d6d994c002bc29bd6a4b91caa7593c2f6e0a61eb5455eb11b68bdcbf2ac13d67a7a28a562683a38e4937d21a64cdca4ee748fb68a8eed762be4d692bc1ceef9bd918eaf227fa6a874b7759ee6272f7fc3ee54f45b6645f25bdea26d0d4367c3406ae1c020cdec63b2095abfc69c6d36eb7806d1f6e426b16ae7d343da4ab618a70e44c00b543840f6604ba916ed9e93acb606bc054b895a94d90301ddd87428cec2adafc95f364c6c2c773f8b36d673a4427958eedc7667445ce1a36ca08aa2b3c4b42e5d5f755ad5fac8e5e6257c890589312285a412eb23bd53893546586ff668310c7204460c2671218d7ff9655bebfdec3e8a42d49b29aa2e60765beb888069edef38b5a818f303aa6474518c776bb5d17e3203a4733e75d1fbc9986131f1e34039737a9ae81a1e9e25d6c37dc6ff2dcd6a56e602b4749293d952dbf3874e0450c824edb4cb30a42565ae05f4004b826b7e70b98448f218547af26f4692dcfe092004e5eae2ced0290ac0946fba6e0d5d7bf8b2df9a302fbb45653de7ac9e836823ceb526b37b07a42d3e4334e787544f112fa9fa946797e986d1bf0305b1458acebe679999729867d473dad8c2d44a1e4caebbf70d3ba8e622437e58d0ff02e881450ee9dbb95bc79fc1f5af43c8ab115c23c13002267cf8475189ac76b3191749b5b7679e04ae00773e27a65d372436d11862c128a7a045f06630c36f47b9abd41811fcc558312a4f105a27bcfcb500f728e974f20ef07480c0a2c24749717c36f10d00ea67564fde44dfa13de023be4b9f987fd8cb289eb8cfd90a41c6457b67f09351b603acf579b26ae43315667cc703b3f445157718cdef5f9fe1f2896a5c6d3282fcd0e252c7581eceff2f7262f384c74788adee2ec2b545c787aa5aab6ff000000000000000b11141d2730
challenge.signed.length = 11a8
challenge.signed.start = 22222222222222222222222222222222333333333333333333333333333333330000000000000004d60130e8cc9320c74def2e22b590a8e5e74261ee01d992d4
challenge.signed.sha256 = 70e581188b2daaf19b99c34d99b0148803c626819c4e0abbc4edb891a4e343b4
challenge.signature = 01ae2ca60af837076f118ded5922edfb1cd57364932fcb46bdc7feb6b0d9515dd41a3eaefa333a0ab213a2501eadb0f1d5b022fc131826e7a74483dccd4501ee007b85724afbcc92524afa272ea0630e2eb9ecec580d2300b43d975c92152304fce2d7bc0e23b758785785dd92dc56164afb1ba74da6af8f340445283b2ab55ef5a30574f4f4fb6cd16fbc1ed0d47a4492ff0db0c4be127d0941f2395f924db16b3fb0534f06b5fe945247129139d1ac8135ace3f76c673aa3d6d8e7c33fa3906a520d07eb1de9b820c8fdfb254d52a439d69f00ef47a9b61414f6e6528d156236f3121c6a5f0aa84009c43d34f9fe4bceecc9da9d0a5d4398cd046ef2f4e5933a47b0abe90d26538741cda1d7e6ed830ca7bb13022ea1885dc921c2094bd154112c367cc3ff7f7db208836b11f789257fd4bc68d77cf866813fba7f3c3088740a5382db874507351082c4cd73bac1571734577f108bf8ac1b98e007253284f3988b730264e43751ba3b34baed047478dcb381c561a8dc1120efe016b3203b9cf1c25c4eceac6801d5efb84a057193a362152eee1c551e5a236530e6c9780c5edb72c6d1169e328aaa7ad499d0be4d642bf584b1c2c0c06366872431d24ea95b2fc6074d36de56a1bcb24524fae9afe0568ad833c2a9fb629501822a5d13aa7e3af48f774020cb5e580392d61df40ca1bca08639a52e6fa67e3ebebc5199babc2d484381cb8d8f6873884f5004927e204622c4f26a5b1f467290ae7d1937b7937634cd77c6d8e4cddc50665cd1b99deaa75aadad15ec865e24aeac05e1686644ca2bc2c51ad641b4b975aa12d3d52cc240411d8ec50a204b0891489a5c3847e28cf45432dcc16d5914374d600a185a1b56e22fd52e9da4598ed1953bf58ac69dcb3e828fa65f15f33df58064dfe7b097d922f70fbad1148d8b5e44cc6f79e29353a2422657efa6c6c742fddc242ea64a55b6b6946d05af23e8ede697f932dbf0d93fac78a3e738bdbb2ac9c343f2b3e68ce66de0a4fc008156a958c7057673fd514a00c679376cb2afd2b0b0f37e299940884b35252b13ddc3141ce1a8958cdfb46e245151aba6510e6a44100d4eb438ec51107543ca74e50420b477907c9baa9853fbc82195f17daf26463081924b6a79d8d711d1cf45c94c58d97aa59138fa9cdd2cc46605e8dfb3408337a29f6655f56114d2804cdf3f927573d3a0ac30cfa562bdace0b1ef0bc6e86c1e0a2915cca118aeb0588b454e0388c48d5f6569ae8b854580b924692b8df64fe21f073687038c3b7d6cd5b34535a3d73d6d3dff807274b4d5e640c35d1b950b905513d2616fae4c5cf04ba183ae8c02b5f96550702cd38aed7ad9e7f432f028812676b400f30b0a88c63e5caf99b1f37adb97a9c6272af3e7e0cc9aee9c147c0f2cf9411e8c590805da3dca3ea7b3fe1c6f05f9e938b72b6d9d3f0c4af3e6d2ea0255dc3bd057e3334e7dadc9ebf47a0c0e7a886b2e9bc520e8ebe721f0604a7d1fb8b1f3811ef9593aaed8d307e6ab82319a84d06a561666841098a0d8adf01dda83996e272a7d6895fe7dba9b0cefdb0648cb72b0f1a6c9d4444db755d8b58d75126a634baae2c888c9d10ea43eaf9fb95be230bc60e94e99e816337a678e08c3ecfaf15a91346d2d22dfed782dfab7056c4dd4eec67ef8803f6fe05ad0fae8091c35b12f60965208bfeae20c82b3394127f714dfabe56847c545d2a61353c58a9396b0875c2d9abfcdeec3030208e48cdce08a761b492cfd5eaf1942cab825084baa2ce527dc31b7b84fdf3eae6b442a58eb27826dd489ee71f4ed000f2ec05e689ded048cc0c013e406705e52f1c5903ca7ecdba343fac13d21adb3283280b1f98318b03671f9677c3674ea7228ce77313fa99e2306068dc610263d4690fbae40b65910f173b26d65391bd100c79e914f8320aeee9e21d0793d84fa30362ab46c25dbc84f94311b33b0461ec5b4f95a86f02798f852585482f98418015da6b690286e2b08032ffa861833257540263da6b7ea9a2dbea1afc0998e55dd3f46640b012757a10a22a0cdf765c5b421d4543f110d76db6cf5af395de3f5754e428ca962146a4cbecd3f83e7f352cef809559d8b50b74a63e0d25d311b932b9bbd45bb434608c72f14cd5d74f0b48628b55792efc516a333d5a42ee8bd07ca4df50dbc838b314533b98000a2b680767ba83c042e75ee679d9491eb04d5c4a0d201b2a4ac9c61752bafbb26dad12f060471e5ca2a4413d4214dad8b19d4feeff2b9a7b167a43fda0c3be8f3d76c17526a250a7438270903d574730a2528ffce5476782e117b17813176e63d4bbaec14f19ddbf7e39663f456a23df81a471ab9f100326ccc036502777649b1b5a59b3b07e3561f629743ac81411142e6aa9cb136d8fc68e0a93e0f3cf9d71c293d0373d914fdc875b1c296a48e4ef6c8b54b27a4d82b3fdee26934fc99e846c9171462dda03560854c10c9d58110337a4a1568f4e24fad1e2638834bd792662baadb02cc088b0045f811d056f6915cc685ff903fdf6e92d9a8951f7952630956df888352d4f0588a1f4437cbbaf03a8cb945215a2aec51e32fdb3725d989208fc6425b4bf92ad68d9978b71f6805f41fd9a21cb17ac99313491d77b7b28b895b64d8a222eb294948fc38bdb65e78b1a9c566026275a8adb0d9254eee8aceec60d098f05101cad023995c673ac893f8cb4fdb4de62d0b3cd09a4c6d2b3f77ad797de588cc4b57b7f1181a5ef5e4b2dd18943165692cf86095bdf74b7e80ed3b51edd492e796885b61af5565de59c256e3bb7ee370ede20f9b73fc9cc80bc47f67ec8508265234f94d5d5ffa59f865a9ce2526a637bde24316e931409324e33fd37f03bc640e6056eaf16ed3ff012ecc8b6e02cc2c5d821defced5653c63dc178eed3837ffc03840e1a091465a090ec38a99aec4b4be46a65f0f8863e280c6302cfd0b4ea6a9a71fb13899c267993623bff9a6bea3ab0fb1c50a556a65b871950816c60d8c8cbc196f709e36346d3fdd0e09c7f74f85408f341d6e060aef3c857f95f9eec87779cf5965bd7bbbc648d41da51078390b98a23489f0f82123f1605a28a24083746ddf3f3a1a946abc0d044bf6b8f0f17971475d613cc73075db62bccdc5167e3ddbc6b0d4ae60df83eab3f8138b6a5e91e7ca177bc806b70f95cf93aaf07de8020d68f0ed7b6b7422ae67630a40a703dbe8506193a556e79d770dbad5d91e96f76eca3789037b824e54404f33862fc98b3e0f022d68411f1e10b00cec65a3245c2224a86dc57bfde6bd104974ae102bbefe4bd9b8d1a69467b5a0c0d44b9213793462542f1abf43d3dad39aca62b853b7b12058ef8486f5cf074297cdb41e36a4b58450276623e1f6deed2bac89448d05d016e6545fb01b92566859313bff1e7468f4df2bc5cc35adcbf4f5871c8b8297e36e14979c714e0046a929c33cf444b0e5f2f8d4561f9c9ae68a80242287edcc38af60b309a04f29b1348c21feb95cf10d0b8e9fe12889d360257c70bb7dba425b338c510a13ec74b290d0db75b57377c914912ca200a5717f28c6b439b02483a3e2081800ab1a320394876e9fe9fd29ca523226ee151d84ef1be5b984479bbc0571ddded8e1b7b5794ff6f0ca2fe86739dd605502cf818186b955f5ba2b91fb8d4ba2fecb17e069e721040efb5a1144fda58835e45b9e9d3c1d0956e94fbc7bcb67061c39c7350c5dd6c5f705662aa453f1732836028f1fa0bfecd8bc11305555cfd6ad1adab8ab7bbb6dd8f571bd548564a0eb6a39bfc78d3f1f93860595c7052f52414080a45b73fbdc3faa07cddbb3217101e8d86d66c14a1d9b7e2373351ef9fa5cdf8334ad2c0db81190176f8bc34c9142cf271592c1d0c7406f226e2283a43d5327f369169bf806e863c92d8a4442fe2350624dc4b2ed8aa936694ad39ff248be4a7574607d7011c16bc1c46e1a7fc465ebfeb66aa84353deec19fa3a49a722e82850f481a8a8e653c1d352c15e2421f780f9924977f209e25d2327e9f2b6eea295eaacf848dae1c8f74693a6a62a3baa7121c2d174f554640d2d9f4c5f56557b578543832bef9469c3912036c6d2068910a54fdc5e1d4575d3e93804128773915eaa32b6a2278bb105917369fef6178881bde90ec97a06c66e075e3bb1e507b0cb24519e79d1fec3da3538f51bb349ff9725b042ce15ab60c051dc61af9d346ae9c3798faeb62ee4272f4393d7019f8d76dcd36d74fa569fbb5a356e8e854236a608c876e0c659a736ad9aaf1809081f1efc182f1d2856f5c20cbc4c65003b05b52654c6e5765ba38048d724dfaed12d818005a98458f4fe9a62e83eef10bd9f62083a35b129644155d2fac4d382f4a782e7a220e70d476b10ccd756388e5375dc4bb18aa04579f8fc1d4720371a991b77dc22f1c9a269b22702860702abf77cd0e1ff6ce81f5c20639cfb653647f7c3847e62e9ca811fb70e0ef6edd99d733938ab332550fe265e65f4d087dd5a89c05df03061b97bf2e85a2f451355a7469cfc4347431a0e4ee995288ff209faa4bfceb5c3690c6bfa4639dc6fadd60c1774d3b35ba1512b89490ef2719d43a9c1740770f2408a7904b967f9aa04db0789eadd82ae4e23ec59f0a5eeed2c59b19d4bafcc6dc196f90a38d1dcc1a10d9d1ad6eb0a364ac0e4e8ea5aa8abcff824323f4d5a6577c4e7fb021b3e4d6ea5cbe0e729303e416c899dadb5b7bec1f30109181e376062a5b6bd00070c161f2c36
challenge.length = 19ce
challenge.start = 0c5edc33c750b18cd5873ab1773b56c1416ec67219e3e97833a8dab4d787eefb6a21df3ed028140fb3be5c3e38819c0366a33184792547042c92859c249b9888
challenge.sha256 = ead3c89810e73e04ae53ccc581513c4a4f459d82ebfa4757b36ea1febdfa2254
```
