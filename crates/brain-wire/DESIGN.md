# brain-wire: the bodies of the owner rules

What a computer and the relay exchange about who is an owner, and what the team object tells a
folder object. Neither side decrypts anything here. The entry, the request and the other bodies are
held by the tests of this crate.

Integers are big endian. A key (32), an id (16) and a signature (64) are written as they are. A list
is a u32 count and its items, a byte string a u32 length and its bytes, an option is 0, or 1 and the
value, and an enum is a tag byte and its fields. A reader refuses an unknown tag, a count larger than
the bytes left and any trailing byte.

```text
Owners         number (u64) | admins (list of keys) | recovery (key) | at_ms (u64)
               | kit_signature
TeamKeys       number (u64) | version (u64) | admins (list of keys) | recovery (key)
AccessState    version (u64) | epoch (u32) | keys (list of Listed) | number (u64)
Listed         key | Right | not_after (option of u64)
Right          0 Read | 1 Write | 2 Admin | 3 Recover | 4 Removed until_seq (u64) hash (32)
RecoveryState  release_ms (option of u64) | number (u64)
RecoveryAct    0 Started
Arrivals       list of (first (u64) | last (u64) | at_ms (u64)) | more (0 or 1)
```

`Owners` is the body of `POST /owners`. Its signature is Ed25519, by the access key the team log
lists as `Recover` when the request arrives, over the domain `brain owners v1` as a byte string, the
organisation's id and the other four fields as they are written. `number` is one above the last one
the team object took, and starts at 1.

`TeamKeys` is what the team object pushes to a folder object: the keys that are `Admin` and `Recover`
on the team log, with the `number` of the last `Owners` it took and the team log's access version.

The vectors are built by a separate program (Python, `vector-tools/gen_owners_vectors.py`, run as
`python3 -I gen_owners_vectors.py`), which signs with OpenSSL. The organisation is `22`, the owners
are `a1` and `a2`, the new recovery key is `c0`, `number` is 3, the access version 9, the epoch 7 and
the time 123456. The key that signs is the Ed25519 key of the seed `07` repeated 32 times.
`owners.message` is what it signs.

```text
owners.kit = ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c
owners.message = 0000000f627261696e206f776e65727320763122222222222222222222222222222222000000000000000300000002a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0000000000001e240
owners = 000000000000000300000002a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0000000000001e24093cc954d27bef87b2ce337224b44cf594c7ab4daf28fc5cb31df6740aaeec1d96c7274cc0311e0b9fc0cfcccac16e0e458d25649cc5dba3c2127c027ed2d5e0b
team_keys = 0000000000000003000000000000000900000002a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0
access_state = 00000000000000090000000700000001a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a102000000000000000003
recovery_state.none = 000000000000000003
recovery_state.waiting = 01000000000001e2400000000000000003
recovery_act.started = 00
```
