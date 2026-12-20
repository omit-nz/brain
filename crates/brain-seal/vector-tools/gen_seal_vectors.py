"""Builds the sealed-value vectors of crates/brain-seal/DESIGN.md from the layouts written there.

Its own XChaCha20-Poly1305 (checked against draft-irtf-cfrg-xchacha-03 A.3.1) and its own HKDF
from hmac and hashlib. Nothing of the crate is used. Run as: python3 -I gen_seal_vectors.py
"""
import hashlib
import hmac
import struct

M32 = 0xFFFFFFFF


def rotl(x, n):
    return ((x << n) & M32) | (x >> (32 - n))


def quarter(s, a, b, c, d):
    s[a] = (s[a] + s[b]) & M32; s[d] = rotl(s[d] ^ s[a], 16)
    s[c] = (s[c] + s[d]) & M32; s[b] = rotl(s[b] ^ s[c], 12)
    s[a] = (s[a] + s[b]) & M32; s[d] = rotl(s[d] ^ s[a], 8)
    s[c] = (s[c] + s[d]) & M32; s[b] = rotl(s[b] ^ s[c], 7)


def rounds(s):
    w = list(s)
    for _ in range(10):
        quarter(w, 0, 4, 8, 12); quarter(w, 1, 5, 9, 13); quarter(w, 2, 6, 10, 14); quarter(w, 3, 7, 11, 15)
        quarter(w, 0, 5, 10, 15); quarter(w, 1, 6, 11, 12); quarter(w, 2, 7, 8, 13); quarter(w, 3, 4, 9, 14)
    return w


CONST = [0x61707865, 0x3320646E, 0x79622D32, 0x6B206574]


def hchacha20(key, nonce16):
    s = CONST + list(struct.unpack("<8I", key)) + list(struct.unpack("<4I", nonce16))
    w = rounds(s)
    return struct.pack("<8I", *(w[0:4] + w[12:16]))


def chacha_block(key, counter, nonce12):
    s = CONST + list(struct.unpack("<8I", key)) + [counter] + list(struct.unpack("<3I", nonce12))
    w = rounds(s)
    return struct.pack("<16I", *((w[i] + s[i]) & M32 for i in range(16)))


def poly1305(key32, msg):
    r = int.from_bytes(key32[:16], "little") & 0x0FFFFFFC0FFFFFFC0FFFFFFC0FFFFFFF
    s = int.from_bytes(key32[16:], "little")
    p = (1 << 130) - 5
    acc = 0
    for i in range(0, len(msg), 16):
        block = msg[i:i + 16]
        acc = ((acc + int.from_bytes(block + b"\x01", "little")) * r) % p
    return ((acc + s) & ((1 << 128) - 1)).to_bytes(16, "little")


def xchacha_seal(key, nonce24, aad, plain):
    sub = hchacha20(key, nonce24[:16])
    n12 = b"\0\0\0\0" + nonce24[16:]
    otk = chacha_block(sub, 0, n12)[:32]
    ct = b""
    for i in range(0, len(plain), 64):
        ks = chacha_block(sub, 1 + i // 64, n12)
        ct += bytes(a ^ b for a, b in zip(plain[i:i + 64], ks))
    pad16 = lambda x: b"\0" * (-len(x) % 16)
    mac = poly1305(otk, aad + pad16(aad) + ct + pad16(ct) + struct.pack("<QQ", len(aad), len(ct)))
    return ct + mac


# draft-irtf-cfrg-xchacha-03, appendix A.3.1.
_plain = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it."
_aad = bytes.fromhex("50515253c0c1c2c3c4c5c6c7")
_key = bytes(range(0x80, 0xA0))
_nonce = bytes(range(0x40, 0x58))
_expected = ("bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb"
             "731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452"
             "2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9"
             "21f9664c97637da9768812f615c68b13b52ec0875924c1c7987947deafd8780a"
             "cf49")
assert xchacha_seal(_key, _nonce, _aad, _plain).hex() == _expected, "XChaCha20-Poly1305 does not match the CFRG vector"


def hkdf(salt, ikm, info, length):
    prk = hmac.new(salt, ikm, hashlib.sha256).digest()
    out, t, i = b"", b"", 1
    while len(out) < length:
        t = hmac.new(prk, t + info + bytes([i]), hashlib.sha256).digest()
        out += t
        i += 1
    return out[:length]


def padded_len(n):
    n = max(n, 4096)
    e = n.bit_length() - 1
    s = e.bit_length()  # floor(log2 e) + 1
    m = 1 << (e - s)
    return -(-n // m) * m


def pad(plain):
    out = struct.pack(">I", len(plain)) + plain
    return out + b"\0" * (padded_len(len(out)) - len(out))


SUITE = b"\x01"
epoch_key = bytes.fromhex("11" * 32)
old_epoch_key = bytes.fromhex("77" * 32)
org = bytes.fromhex("22" * 16)
log = bytes.fromhex("33" * 16)
epoch = bytes.fromhex("00000007")
from_epoch = bytes.fromhex("00000006")
file_id = bytes.fromhex("44" * 16)
file_nonce = bytes.fromhex("55" * 32)
nonce = bytes.fromhex("66" * 24)
plain = bytes.fromhex("61206e6f746520696e20612073686172656420666f6c646572")
header = bytes.fromhex("616e20656e74727920686561646572")
assert plain == b"a note in a shared folder" and header == b"an entry header"


def derive(salt, label, context):
    """The 56 bytes of key and nonce, then the commitment."""
    okm = hkdf(salt, epoch_key, label + SUITE + context, 56)
    commitment = hkdf(salt, epoch_key, b"brain/v1/commit" + label + SUITE + context, 32)
    return okm[:32], okm[32:], commitment


def file_blob():
    ctx = org + log + epoch + file_id
    key, aead_nonce, commitment = derive(file_nonce, b"brain/v1/file", ctx)
    aad = SUITE + file_nonce + ctx
    return SUITE + file_nonce + commitment + xchacha_seal(key, aead_nonce, aad, pad(plain))


def payload_blob():
    key, _, commitment = derive(nonce, b"brain/v1/meta", header)
    aad = SUITE + nonce + header
    return SUITE + nonce + commitment + xchacha_seal(key, nonce, aad, pad(plain))


def back_blob():
    ctx = org + log + epoch + from_epoch
    key, _, commitment = derive(nonce, b"brain/v1/back", ctx)
    aad = SUITE + ctx
    return SUITE + from_epoch + nonce + commitment + xchacha_seal(key, nonce, aad, old_epoch_key)


def show(name, blob, prefix_len):
    print(f"{name}.length = {len(blob):04x}")
    print(f"{name}.start = {blob[:prefix_len].hex()}")
    print(f"{name}.tag = {blob[-16:].hex()}")
    print(f"{name}.sha256 = {hashlib.sha256(blob).hexdigest()}")
    print()


if __name__ == "__main__":
    show("file", file_blob(), 1 + 32 + 32)
    show("payload", payload_blob(), 1 + 24 + 32)
    show("back", back_blob(), 1 + 4 + 24 + 32)
