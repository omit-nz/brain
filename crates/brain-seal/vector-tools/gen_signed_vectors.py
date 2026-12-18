"""Builds the signed-receipt and signed-welcome vectors of crates/brain-seal/DESIGN.md, and the hash
of the identity that signs them.

The layouts are written here from DESIGN.md, not taken from the crate. Keys come from the device
seed by HKDF-SHA256 (Python's hmac and hashlib); Ed25519 and ML-DSA-65 are OpenSSL 4.1 or later,
and each signature is verified by OpenSSL before it is printed. ML-DSA is signed deterministically
here, which the crate's hedged signing does not do, so a test verifies this signature rather than
compare it. Run as: python3 -I gen_signed_vectors.py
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


def hkdf32(info):
    prk = hmac.new(ORG, DEVICE_SEED, hashlib.sha256).digest()
    return hmac.new(prk, info + b"\x01", hashlib.sha256).digest()


def openssl(*args):
    subprocess.run(["openssl", *args], check=True, capture_output=True)


def pem_of_seed(work, name, algorithm, seed):
    path = os.path.join(work, name)
    if algorithm == "ED25519":
        der = PKCS8_ED25519 + seed
        with open(path + ".der", "wb") as f:
            f.write(der)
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


def identity_hash(work):
    """The SHA-256 of an identity's 1984 bytes: its Ed25519 key, then its ML-DSA-65 key."""
    keys = []
    for name, size in (("ed.pem", 32), ("ml.pem", 1952)):
        der = subprocess.run(
            ["openssl", "pkey", "-in", os.path.join(work, name), "-pubout", "-outform", "DER"],
            check=True, capture_output=True,
        ).stdout
        keys.append(der[-size:])
    return hashlib.sha256(b"".join(keys)).hexdigest()


def receipt_body(accepted_ms):
    """device | log | removal_seq | accepted_ms (option) | deleted | left | waiting | at_ms."""
    option = b"\x00" if accepted_ms is None else b"\x01" + struct.pack(">Q", accepted_ms)
    return (bytes.fromhex("51" * 16) + bytes.fromhex("33" * 16) + struct.pack(">Q", 9) + option
            + struct.pack(">III", 3, 2, 1) + struct.pack(">Q", 123456))


def welcome():
    """team_seq (u64) | team_hash (32) | joiner (32) | request (u64)."""
    return (struct.pack(">Q", 12) + bytes.fromhex("61" * 32) + bytes.fromhex("71" * 32)
            + struct.pack(">Q", 4))


def show(name, blob):
    print(f"{name}.length = {len(blob):04x}")
    print(f"{name}.start = {blob[:64].hex()}")
    print(f"{name}.sha256 = {hashlib.sha256(blob).hexdigest()}")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        body = receipt_body(1000)
        signature = sign_identity(work, b"brain receipt v1", body)
        # Both keys are written to `work` by the signing above.
        print(f"identity.encoded.sha256 = {identity_hash(work)}")
        print(f"receipt.body = {body.hex()}")
        print(f"receipt.signature = {signature.hex()}")
        show("receipt.signed", body + signature)
        message = welcome()
        signature = sign_identity(work, b"brain welcome v1", message)
        print(f"welcome = {message.hex()}")
        print(f"welcome.signature = {signature.hex()}")
        show("signed_welcome", message + signature)
