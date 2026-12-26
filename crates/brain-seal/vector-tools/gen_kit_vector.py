"""Builds the recovery kit vector of crates/brain-seal/DESIGN.md.

The layout is written here from DESIGN.md, not taken from the crate. The hash is Python's hashlib and
base32 is Python's base64 module. Run as: python3 -I gen_kit_vector.py
"""
import base64
import hashlib
import struct

ORG = bytes.fromhex("22" * 16)
SEED = bytes(range(1, 33))
GENESIS = bytes.fromhex("61" * 32)


def framed(domain, body):
    return bytes([len(domain)]) + domain + body


def string(text):
    data = text.encode()
    return struct.pack(">I", len(data)) + data


def kit(relay, ticket):
    body = b"\x01" + SEED + ORG + GENESIS + string(relay) + string(ticket)
    check = hashlib.sha256(framed(b"brain kit v1", body)).digest()[:4]
    text = base64.b32encode(body + check).decode().rstrip("=")
    return "-".join(text[i:i + 4] for i in range(0, len(text), 4))


if __name__ == "__main__":
    text = kit("https://relay.example", "dGlja2V0.c2lnbmF0dXJl")
    print(f"kit = {text.encode().hex()}")
