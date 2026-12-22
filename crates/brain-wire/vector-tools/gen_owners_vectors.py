"""Builds the vectors of crates/brain-wire/DESIGN.md from the layouts written there.

Nothing of the crate is used: integers big endian, a fixed size field as it is, a list a u32 count
and its items, an option 0 or 1 and the value, an enum a tag byte and its fields. The recovery
key is the Ed25519 key of the seed 07 repeated 32 times; OpenSSL signs with it and checks the
signature before it is printed. Run as: python3 -I gen_owners_vectors.py
"""
import os
import struct
import subprocess
import tempfile

PKCS8_ED25519 = bytes.fromhex("302e020100300506032b657004220420")
KIT_SEED = bytes([7]) * 32
ORG = bytes([0x22]) * 16
DOMAIN = b"brain owners v1"


def u8(n):
    return bytes([n])


def u32(n):
    return struct.pack(">I", n)


def u64(n):
    return struct.pack(">Q", n)


def rep(byte, count):
    return bytes([byte]) * count


def lst(items):
    return u32(len(items)) + b"".join(items)


def option(value):
    return u8(0) if value is None else u8(1) + value


def openssl(*args):
    return subprocess.run(["openssl", *args], check=True, capture_output=True).stdout


def sign(message):
    """The Ed25519 public key of KIT_SEED and its signature over message."""
    with tempfile.TemporaryDirectory() as work:
        der, key, text, sig = (os.path.join(work, n) for n in ("k.der", "k.pem", "m", "s"))
        with open(der, "wb") as f:
            f.write(PKCS8_ED25519 + KIT_SEED)
        with open(text, "wb") as f:
            f.write(message)
        openssl("pkey", "-inform", "DER", "-in", der, "-out", key)
        public = openssl("pkey", "-in", key, "-pubout", "-outform", "DER")[-32:]
        openssl("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", text, "-out", sig)
        openssl("pkeyutl", "-verify", "-rawin", "-inkey", key, "-in", text, "-sigfile", sig)
        with open(sig, "rb") as f:
            return public, f.read()


ADMINS = lst([rep(0xA1, 32), rep(0xA2, 32)])
RECOVERY = rep(0xC0, 32)
# number (u64) | admins (list of keys) | recovery (key) | at_ms (u64)
FIELDS = u64(3) + ADMINS + RECOVERY + u64(123456)
# The domain as a byte string | org (16) | the fields.
MESSAGE = u32(len(DOMAIN)) + DOMAIN + ORG + FIELDS

# Listed: key | Right (0 Read, 1 Write, 2 Admin, 3 Recover, 4 Removed) | not_after (option of u64).
LISTED = lst([rep(0xA1, 32) + u8(2) + option(None)])

if __name__ == "__main__":
    kit, signature = sign(MESSAGE)
    assert len(kit) == 32 and len(signature) == 64
    print(f"owners.kit = {kit.hex()}")
    print(f"owners.message = {MESSAGE.hex()}")
    print(f"owners = {(FIELDS + signature).hex()}")
    # number (u64) | version (u64) | admins | recovery
    print(f"team_keys = {(u64(3) + u64(9) + ADMINS + RECOVERY).hex()}")
    # version (u64) | epoch (u32) | keys | number (u64)
    print(f"access_state = {(u64(9) + u32(7) + LISTED + u64(3)).hex()}")
    # release_ms (option of u64) | number (u64)
    print(f"recovery_state.none = {(option(None) + u64(3)).hex()}")
    print(f"recovery_state.waiting = {(option(u64(123456)) + u64(3)).hex()}")
    # RecoveryAct: 0 Started
    print(f"recovery_act.started = {u8(0).hex()}")
