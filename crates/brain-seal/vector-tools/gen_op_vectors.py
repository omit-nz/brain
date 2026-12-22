"""Builds the control operation vectors of crates/brain-seal/DESIGN.md from the layouts written there.

One operation of every tag of Op, TeamOp, Proposable, Role, FolderOp and Held, so a tag that moves
fails a test. Nothing of the crate is used: integers big endian, a fixed size field as it is, a
string a u32 length and its bytes, a list a u32 count and its items, an option 0 or 1 and the
value, an enum a tag byte and its fields. Run as: python3 -I gen_op_vectors.py
"""
import hashlib
import struct


def u8(n):
    return bytes([n])


def u32(n):
    return struct.pack(">I", n)


def u64(n):
    return struct.pack(">Q", n)


def string(text):
    data = text.encode()
    return u32(len(data)) + data


def lst(items):
    return u32(len(items)) + b"".join(items)


def option(value):
    return u8(0) if value is None else u8(1) + value


def rep(byte, count):
    return bytes([byte]) * count


def device(ident, computer, key, wrap, access):
    """A Device: id (16), computer, identity (32 then 1952), wrap (1216), access (32)."""
    return (rep(ident, 16) + string(computer) + rep(key, 32) + rep(key + 1, 1952)
            + rep(wrap, 1216) + rep(access, 32))


HELD = {"read": u8(0), "write": u8(1), "admin": u8(2), "recover": u8(3)}


def removed(until_seq):
    return u8(4) + u64(until_seq)


def member(right, not_after):
    """A Member: device 61, desk, identity 62 then 63, wrap 64, access 65, a right, not_after."""
    return (rep(0x61, 16) + string("desk") + rep(0x62, 32) + rep(0x63, 1952) + rep(0x64, 1216)
            + rep(0x65, 32) + right + option(None if not_after is None else u64(not_after)))


LAPTOP = device(0x51, "laptop", 0x52, 0x54, 0x55)
RECOVERY = device(0x56, "recovery", 0x57, 0x59, 0x5A)
ADA = rep(0x71, 16)

# TeamOp tags: 0 Genesis, 1 Change, 2 NewEpoch, 3 Confirm, 4 Rules.
# Proposable tags: 0 AddDevice, 1 RemoveDevice, 2 SetRole, 3 ReplaceRecovery. Role: 0 Owner, 1 Member.
add_device = u8(0) + ADA + string("Bo") + LAPTOP
remove_device = u8(1) + rep(0x51, 16)
set_owner = u8(2) + ADA + u8(0)
set_member = u8(2) + ADA + u8(1)
replace_recovery = u8(3) + RECOVERY


def team(op):
    return u8(0) + op


def folder(op):
    return u8(1) + op


def new_epoch(epoch, void_from):
    """A NewEpoch of either log: the epoch, then an option of the first entry it voids."""
    return u32(epoch) + option(None if void_from is None else u64(void_from))


# FolderOp tags: 0 Create, 1 Grant, 2 Revoke, 3 NewEpoch. Held: 0 Read, 1 Write, 2 Admin,
# 3 Recover, 4 Removed.
OPS = {
    "op.role.owner": team(u8(1) + set_owner),
    "op.remove": team(u8(1) + remove_device),
    "op.genesis": team(u8(0) + ADA + string("Ada") + RECOVERY + LAPTOP),
    "op.folder": folder(u8(0) + string("notes") + lst([member(removed(9), 1000)])),
    "op.change": team(u8(1) + add_device),
    "op.recovery": team(u8(1) + replace_recovery),
    "op.role.member": team(u8(1) + set_member),
    "op.epoch.team": team(u8(2) + new_epoch(7, None)),
    "op.void.team": team(u8(2) + new_epoch(7, 4)),
    "op.confirm": team(u8(3) + rep(0x51, 16)),
    "op.rules": team(u8(4) + u32(1)),
    "op.grant.read": folder(u8(1) + member(HELD["read"], None)),
    "op.grant.write": folder(u8(1) + member(HELD["write"], None)),
    "op.grant.admin": folder(u8(1) + member(HELD["admin"], None)),
    "op.grant.recover": folder(u8(1) + member(HELD["recover"], None)),
    "op.revoke": folder(u8(2) + rep(0x61, 16)),
    "op.epoch.folder": folder(u8(3) + new_epoch(7, None)),
    "op.void.folder": folder(u8(3) + new_epoch(7, 4)),
}

# The long ones are written as a length, their first 64 bytes and their SHA-256 (op.genesis and
# op.folder), or as a length and their SHA-256 alone, which a tag deep inside them is held by.
WITH_START = {"op.genesis", "op.folder"}
WHOLE = {"op.role.owner", "op.remove", "op.role.member", "op.epoch.team", "op.void.team",
         "op.confirm", "op.rules", "op.revoke", "op.epoch.folder", "op.void.folder"}


def show(name, op):
    if name in WHOLE:
        print(f"{name} = {op.hex()}")
        return
    print(f"{name}.length = {len(op):04x}")
    if name in WITH_START:
        print(f"{name}.start = {op[:64].hex()}")
    print(f"{name}.sha256 = {hashlib.sha256(op).hexdigest()}")


if __name__ == "__main__":
    for name, op in OPS.items():
        show(name, op)
