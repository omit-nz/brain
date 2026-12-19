"""Small-order u-coordinates of Curve25519 and a check that X25519 gives zeros on each."""
p = 2**255 - 19
A24 = 121665


def x25519(k, u):
    k = bytearray(k)
    k[0] &= 248; k[31] &= 127; k[31] |= 64
    k = int.from_bytes(k, "little")
    u = int.from_bytes(u, "little") & ((1 << 255) - 1)
    x1, x2, z2, x3, z3, swap = u, 1, 0, u, 1, 0
    for t in range(254, -1, -1):
        kt = (k >> t) & 1
        swap ^= kt
        if swap:
            x2, x3, z2, z3 = x3, x2, z3, z2
        swap = kt
        a = (x2 + z2) % p; aa = a * a % p
        b = (x2 - z2) % p; bb = b * b % p
        e = (aa - bb) % p
        c = (x3 + z3) % p; d = (x3 - z3) % p
        da = d * a % p; cb = c * b % p
        x3 = (da + cb) ** 2 % p
        z3 = x1 * (da - cb) ** 2 % p
        x2 = aa * bb % p
        z2 = e * (aa + A24 * e) % p
    if swap:
        x2, x3, z2, z3 = x3, x2, z3, z2
    return (x2 * pow(z2, p - 2, p) % p).to_bytes(32, "little")


order8 = [
    bytes.fromhex("e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800"),
    bytes.fromhex("5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157"),
]
enc = [(0).to_bytes(32, "little"), (1).to_bytes(32, "little")] + order8 + [(p - 1).to_bytes(32, "little"), p.to_bytes(32, "little"), (p + 1).to_bytes(32, "little")]
for e in enc:
    for top in (0, 0x80):
        v = bytearray(e); v[31] |= top
        for k in (bytes([7] * 32), bytes(range(32)), bytes([200] * 32)):
            assert x25519(k, bytes(v)) == bytes(32), (e.hex(), top)
print("all zero")
for e in enc:
    print(e.hex())
# a sanity control: the base point gives a nonzero output
base = x25519(bytes([7] * 32), (9).to_bytes(32, "little"))
assert base != bytes(32), "the base point gave zeros"
print(base.hex())
