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
ML-DSA key: 1984 bytes. Ed25519 is verified strictly, so a key of small order signs nothing. A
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
