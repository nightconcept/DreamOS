#!/usr/bin/env python3
"""Ed25519 signatures (RFC 8032, section 5.1), Python stdlib only.

  ed25519.py public <seed-file>           print the public key (64 hex digits)
  ed25519.py sign <seed-file> <file>      print the signature of <file> (128 hex digits)

A seed file holds the 32-byte secret seed as 64 hex digits. `just
kernel-release` signs shell.wasm with the Dream release key this way, so
that the supervisor accepts it (decision 0009). This follows the
reference code of RFC 8032, section 6; it is not constant time, which is
fine for signing a release on the host toolchain.
"""
import hashlib
import sys

P = 2**255 - 19
L = 2**252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, P - 2, P) % P
SQRT_M1 = pow(2, (P - 1) // 4, P)


def _sha512(data):
    return hashlib.sha512(data).digest()


def _add(a, b):
    x1, y1, z1, t1 = a
    x2, y2, z2, t2 = b
    pa = (y1 - x1) * (y2 - x2) % P
    pb = (y1 + x1) * (y2 + x2) % P
    pc = t1 * 2 * D * t2 % P
    pd = z1 * 2 * z2 % P
    e, f, g, h = pb - pa, pd - pc, pd + pc, pb + pa
    return (e * f % P, g * h % P, f * g % P, e * h % P)


def _mul(s, point):
    q = (0, 1, 1, 0)
    while s > 0:
        if s & 1:
            q = _add(q, point)
        point = _add(point, point)
        s >>= 1
    return q


def _recover_x(y, sign):
    if y >= P:
        return None
    x2 = (y * y - 1) * pow(D * y * y + 1, P - 2, P)
    if x2 == 0:
        return None if sign else 0
    x = pow(x2, (P + 3) // 8, P)
    if (x * x - x2) % P != 0:
        x = x * SQRT_M1 % P
    if (x * x - x2) % P != 0:
        return None
    if (x & 1) != sign:
        x = P - x
    return x


_GY = 4 * pow(5, P - 2, P) % P
_GX = _recover_x(_GY, 0)
G = (_GX, _GY, 1, _GX * _GY % P)


def _compress(point):
    x, y, z, _ = point
    zinv = pow(z, P - 2, P)
    x, y = x * zinv % P, y * zinv % P
    return int.to_bytes(y | ((x & 1) << 255), 32, "little")


def _expand(seed):
    h = _sha512(seed)
    a = int.from_bytes(h[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    return a, h[32:]


def public_key(seed):
    a, _ = _expand(seed)
    return _compress(_mul(a, G))


def sign(seed, message):
    a, prefix = _expand(seed)
    public = _compress(_mul(a, G))
    r = int.from_bytes(_sha512(prefix + message), "little") % L
    big_r = _compress(_mul(r, G))
    h = int.from_bytes(_sha512(big_r + public + message), "little") % L
    s = (r + h * a) % L
    return big_r + int.to_bytes(s, 32, "little")


def read_seed(path):
    with open(path, encoding="utf-8") as f:
        seed = bytes.fromhex(f.read().strip())
    if len(seed) != 32:
        raise SystemExit(f"{path}: a seed is 32 bytes (64 hex digits)")
    return seed


def main(argv):
    if len(argv) == 2 and argv[0] == "public":
        print(public_key(read_seed(argv[1])).hex())
        return 0
    if len(argv) == 3 and argv[0] == "sign":
        with open(argv[2], "rb") as f:
            message = f.read()
        print(sign(read_seed(argv[1]), message).hex())
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
