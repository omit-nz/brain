"""Builds the payload, changes and signature vectors of crates/brain-seal/DESIGN.md.

The layouts are written here from DESIGN.md, not taken from the crate. Keys come from the device
seed by HKDF-SHA256 (Python's hmac and hashlib); Ed25519 and ML-DSA-65 are OpenSSL 4.1 or later,
and each signature is verified by OpenSSL before it is printed. ML-DSA is signed deterministically
here, which the crate's hedged signing does not do, so a test verifies this signature rather than
compares it. Run as: python3 -I gen_payload_vectors.py
"""
import hashlib
import hmac
import os
import struct
import subprocess
import tempfile

DEVICE_SEED = bytes(range(1, 33))
ORG = bytes.fromhex("22" * 16)
ED25519_PUBLIC = "0c5edc33c750b18cd5873ab1773b56c1416ec67219e3e97833a8dab4d787eefb"
PKCS8_ED25519 = bytes.fromhex("302e020100300506032b657004220420")
OP = b"brain op v1"
APPROVE = b"brain approve v1"
CHANGES = b"brain changes v1"


def u8(n):
    return bytes([n])


def u32(n):
    return struct.pack(">I", n)


def u64(n):
    return struct.pack(">Q", n)


def rep(byte, count):
    return bytes([byte]) * count


def string(data):
    data = data if isinstance(data, bytes) else data.encode()
    return u32(len(data)) + data


def lst(items):
    return u32(len(items)) + b"".join(items)


def option(value):
    return u8(0) if value is None else u8(1) + value


def hkdf32(info):
    prk = hmac.new(ORG, DEVICE_SEED, hashlib.sha256).digest()
    return hmac.new(prk, info + b"\x01", hashlib.sha256).digest()


def openssl(*args):
    subprocess.run(["openssl", *args], check=True, capture_output=True)


def pem_of_seed(work, name, algorithm, seed):
    path = os.path.join(work, name)
    if algorithm == "ED25519":
        with open(path + ".der", "wb") as f:
            f.write(PKCS8_ED25519 + seed)
        openssl("pkey", "-inform", "DER", "-in", path + ".der", "-out", path)
    else:
        openssl("genpkey", "-algorithm", algorithm, "-pkeyopt", f"hexseed:{seed.hex()}", "-out", path)
    return path


def sign_identity(work, domain, message):
    """The suite byte, the Ed25519 signature over len | domain | message, then ML-DSA-65."""
    ed_key = pem_of_seed(work, "ed.pem", "ED25519", hkdf32(b"brain/v1/identity/ed25519"))
    ml_key = pem_of_seed(work, "ml.pem", "ML-DSA-65", hkdf32(b"brain/v1/identity/ml-dsa"))
    public = subprocess.run(
        ["openssl", "pkey", "-in", ed_key, "-pubout", "-outform", "DER"], check=True, capture_output=True
    ).stdout[-32:]
    assert public.hex() == ED25519_PUBLIC, "the derived Ed25519 key is not the one DESIGN.md names"

    framed = os.path.join(work, "framed")
    plain = os.path.join(work, "message")
    with open(framed, "wb") as f:
        f.write(bytes([len(domain)]) + domain + message)
    with open(plain, "wb") as f:
        f.write(message)
    ed_sig, ml_sig = os.path.join(work, "ed.sig"), os.path.join(work, "ml.sig")
    openssl("pkeyutl", "-sign", "-rawin", "-inkey", ed_key, "-in", framed, "-out", ed_sig)
    openssl("pkeyutl", "-sign", "-rawin", "-inkey", ml_key, "-in", plain, "-out", ml_sig,
            "-pkeyopt", f"context-string:{domain.decode()}", "-pkeyopt", "deterministic:1")
    openssl("pkeyutl", "-verify", "-rawin", "-inkey", ed_key, "-in", framed, "-sigfile", ed_sig)
    openssl("pkeyutl", "-verify", "-rawin", "-inkey", ml_key, "-in", plain, "-sigfile", ml_sig,
            "-pkeyopt", f"context-string:{domain.decode()}")
    with open(ed_sig, "rb") as f:
        ed = f.read()
    with open(ml_sig, "rb") as f:
        ml = f.read()
    assert len(ed) == 64 and len(ml) == 3309
    return b"\x01" + ed + ml


# Position: org (16) | log (16) | seq (u64) | prev (32) | epoch (u32).
POSITION = ORG + rep(0x33, 16) + u64(5) + rep(0x44, 32) + u32(7)
# Clear: wraps (list of byte strings) | back (option of a byte string).
CLEAR = lst([string(rep(0x91, 8)), string(rep(0x92, 4))]) + option(string(rep(0x93, 6)))
PAYLOAD = CLEAR + string(rep(0xA1, 10))
FAKE = b"\x01" + rep(0x81, 64) + rep(0x82, 3309)
DEVICE = rep(0x51, 16)
# Op: 0 TeamOp, then TeamOp 2 NewEpoch epoch (u32) | void_from (option of u64).
OP_BYTES = u8(0) + u8(2) + u32(7) + option(None)
# The computer that approves, by its id.
APPROVER = rep(0x56, 16)


def put(file, base, blob, path):
    return u8(0) + rep(file, 16) + option(None if base is None else u64(base)) + rep(blob, 32) + string(path)


# Change: actor (0 Agent, 1 Unrecorded) | act; Act 0 Put, 1 Move, 2 Delete, 3 Canary.
CHANGES_BYTES = DEVICE + u64(123456) + lst([
    u8(0) + put(0xF1, 3, 0xB1, "a/b.md"),
    u8(1) + u8(1) + rep(0xF2, 16) + u64(4) + string("c.md"),
    u8(0) + u8(2) + rep(0xF3, 16) + u64(5),
    u8(1) + u8(3) + rep(0xF4, 16) + rep(0xB2, 32),
    u8(0) + put(0xF5, None, 0xB1, "new.md"),
])


def signed_op(signature, approvals=()):
    """Op | by | signature | approvals, a list of by (16) | signature."""
    return OP_BYTES + DEVICE + signature + lst([APPROVER + a for a in approvals])


def signed_changes(signature):
    return CHANGES_BYTES + signature


def show(name, blob):
    print(f"{name}.length = {len(blob):04x}")
    print(f"{name}.start = {blob[:64].hex()}")
    print(f"{name}.sha256 = {hashlib.sha256(blob).hexdigest()}")


if __name__ == "__main__":
    print(f"position = {POSITION.hex()}")
    show("signed_op.fake", signed_op(FAKE))
    show("signed_op.approved", signed_op(FAKE, [FAKE]))
    print(f"changes = {CHANGES_BYTES.hex()}")
    show("signed_changes.fake", signed_changes(FAKE))
    show("sealed.op", u8(0) + signed_op(FAKE))
    show("sealed.changes", u8(1) + signed_changes(FAKE))
    print(f"clear = {CLEAR.hex()}")
    print(f"payload = {PAYLOAD.hex()}")
    with tempfile.TemporaryDirectory() as work:
        # The signed message is Position | Clear | by | Op, and Position | Clear | Changes. An
        # approval signs the first of them, whose by is the signer's and not the approver's.
        op = POSITION + CLEAR + DEVICE + OP_BYTES
        print(f"signed_op.signature = {sign_identity(work, OP, op).hex()}")
        print(f"approval.signature = {sign_identity(work, APPROVE, op).hex()}")
        print(f"signed_changes.signature = {sign_identity(work, CHANGES, POSITION + CLEAR + CHANGES_BYTES).hex()}")
