"""Builds the joining and recovery kit vectors of crates/brain-seal/DESIGN.md.

The layouts are written here from DESIGN.md, not taken from the crate. Hashes and HKDF are Python's
hashlib and hmac, base32 is Python's base64 module, and the signatures are made and verified by
OpenSSL as in gen_signed_vectors.py. Run as: python3 -I gen_join_vectors.py
"""
import base64
import hashlib
import hmac
import os
import struct
import subprocess
import sys
import tempfile

sys.path.append(os.path.dirname(os.path.abspath(__file__)))
from gen_signed_vectors import ORG, openssl, show, sign_identity  # noqa: E402

LOG = bytes.fromhex("33" * 16)
REQUEST = 4
JOINER_NUMBER = bytes.fromhex("91" * 32)
APPROVER_SEED = bytes.fromhex("a1" * 32)
JOINER_REPLY = bytes.fromhex("93" * 1216)
KIT_SEED = bytes(range(1, 33))


def framed(domain, body):
    return bytes([len(domain)]) + domain + body


def string(text):
    data = text.encode()
    return struct.pack(">I", len(data)) + data


def device():
    """id (16) | computer (string) | identity (1984) | wrap (1216) | access (32)."""
    return (b"\x51" * 16 + string("laptop") + b"\x52" * 32 + b"\x53" * 1952
            + b"\x54" * 1216 + b"\x55" * 32)


def approver_hkdf(info):
    prk = hmac.new(ORG, APPROVER_SEED, hashlib.sha256).digest()
    return hmac.new(prk, info + b"\x01", hashlib.sha256).digest()


def approver_number():
    return approver_hkdf(b"brain/v1/join/number" + LOG + struct.pack(">Q", REQUEST))


def approver_reply():
    """The X-Wing public key of the seed under `brain/v1/join/reply`: SHAKE256 of it to 96 bytes,
    ML-KEM-768 from the first 64 and X25519 from the last 32, both by OpenSSL."""
    expanded = hashlib.shake_256(approver_hkdf(b"brain/v1/join/reply")).digest(96)
    pkcs8_x25519 = bytes.fromhex("302e020100300506032b656e04220420")
    keys = b""
    with tempfile.TemporaryDirectory() as work:
        mlkem = os.path.join(work, "mlkem.pem")
        openssl("genpkey", "-algorithm", "ML-KEM-768", "-pkeyopt", f"hexseed:{expanded[:64].hex()}",
                "-out", mlkem)
        x25519 = os.path.join(work, "x.der")
        with open(x25519, "wb") as f:
            f.write(pkcs8_x25519 + expanded[64:])
        for key, form, size in ((mlkem, "PEM", 1184), (x25519, "DER", 32)):
            der = subprocess.run(
                ["openssl", "pkey", "-inform", form, "-in", key, "-pubout", "-outform", "DER"],
                check=True, capture_output=True,
            ).stdout
            keys += der[-size:]
    return keys


def commitment(old_name):
    old = b"\x00" if old_name is None else b"\x01" + string(old_name)
    body = device() + JOINER_REPLY + old + JOINER_NUMBER
    return hashlib.sha256(framed(b"brain join commit v1", body)).digest()


def code(domain):
    body = ORG + device() + JOINER_REPLY + JOINER_NUMBER + approver_number()
    five = hashlib.sha256(framed(domain, body)).digest()[:5]
    return base64.b32encode(five).decode()


def public_keys(work):
    keys = []
    for name, size in (("ed.pem", 32), ("ml.pem", 1952)):
        der = subprocess.run(
            ["openssl", "pkey", "-in", os.path.join(work, name), "-pubout", "-outform", "DER"],
            check=True, capture_output=True,
        ).stdout
        keys.append(der[-size:])
    return b"".join(keys)


def kit(relay, ticket):
    body = b"\x01" + KIT_SEED + ORG + bytes.fromhex("61" * 32) + string(relay) + string(ticket)
    check = hashlib.sha256(framed(b"brain kit v1", body)).digest()[:4]
    text = base64.b32encode(body + check).decode().rstrip("=")
    return "-".join(text[i:i + 4] for i in range(0, len(text), 4))


if __name__ == "__main__":
    print(f"join.approver_number = {approver_number().hex()}")
    print(f"join.commitment = {commitment('Ada').hex()}")
    print(f"join.commitment_unnamed = {commitment(None).hex()}")
    # Each code is written as the hex of its ASCII spelling, as every vector is hex.
    print(f"join.approve_code = {code(b'brain join approve v1').encode().hex()}")
    print(f"join.finish_code = {code(b'brain join finish v1').encode().hex()}")
    reveal = device() + b"\x01" + string("Ada") + JOINER_NUMBER
    show("reveal", reveal)
    show("reveal.unnamed", device() + b"\x00" + JOINER_NUMBER)
    print(f"join.approver_reply.sha256 = {hashlib.sha256(approver_reply()).hexdigest()}")

    with tempfile.TemporaryDirectory() as work:
        done = ORG + LOG + struct.pack(">Q", REQUEST) + approver_number() + string(code(b"brain join finish v1"))
        proof = sign_identity(work, b"brain done v1", done)
        inviter = public_keys(work)
        print(f"done = {done.hex()}")
        print(f"done.signature = {proof.hex()}")

        signed = (ORG + LOG + struct.pack(">Q", REQUEST) + commitment("Ada") + JOINER_REPLY
                  + inviter + approver_reply() + approver_number())
        signature = sign_identity(work, b"brain challenge v1", signed)
        show("challenge.signed", signed)
        print(f"challenge.signature = {signature.hex()}")
        show("challenge", inviter + approver_reply() + approver_number() + signature)

    text = kit("https://relay.example", "dGlja2V0.c2lnbmF0dXJl")
    print(f"kit = {text.encode().hex()}")
