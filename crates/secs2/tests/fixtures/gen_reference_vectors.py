"""Generate reference_vectors.txt: random SECS-II items encoded by an independent
open-source Python SECS-II implementation (the package imported below, version 0.3.0, LGPL).

Its encoder produces the bytes; this script writes the same item in secs2's SML dialect with
its own small printer. tests/reference_vectors.rs then checks, for every line, that secs2

  - encodes the parsed SML to exactly the reference bytes, and
  - decodes the reference bytes to exactly the parsed SML.

The Python package is only a test-time oracle; nothing from it is linked into secs2. The
committed fixture is what the Rust tests read, so Python is not needed to run them.

Usage: install the imported package (0.3.0) in a virtual environment, then
    python gen_reference_vectors.py > reference_vectors.txt
"""

import random
import struct

from secsgem.secs import variables as v

SEED = 20261202
COUNT = 1500

rng = random.Random(SEED)

INT_TYPES = {
    "I1": (v.I1, -(2**7), 2**7 - 1),
    "I2": (v.I2, -(2**15), 2**15 - 1),
    "I4": (v.I4, -(2**31), 2**31 - 1),
    "I8": (v.I8, -(2**63), 2**63 - 1),
    "U1": (v.U1, 0, 2**8 - 1),
    "U2": (v.U2, 0, 2**16 - 1),
    "U4": (v.U4, 0, 2**32 - 1),
    "U8": (v.U8, 0, 2**64 - 1),
}


def rand_int(lo, hi):
    # Favour the edges, where encoders go wrong.
    choice = rng.random()
    if choice < 0.15:
        return lo
    if choice < 0.30:
        return hi
    if choice < 0.40:
        return 0 if lo <= 0 else lo
    if choice < 0.50 and lo < 0:
        return -1
    return rng.randint(lo, hi)


def rand_f4():
    while True:
        bits = rng.getrandbits(32)
        (value,) = struct.unpack(">f", struct.pack(">I", bits))
        if value == value:  # skip NaN: SML has one NaN, the reference keeps payloads
            return value


def rand_f8():
    while True:
        choice = rng.random()
        if choice < 0.5:
            bits = rng.getrandbits(64)
            (value,) = struct.unpack(">d", struct.pack(">Q", bits))
        else:
            value = rng.uniform(-1e6, 1e6)
        if value == value:
            return value


def py_float(x):
    if x == float("inf"):
        return "inf"
    if x == float("-inf"):
        return "-inf"
    return repr(x)


def sml_string(data: bytes):
    out = []
    for b in data:
        if b == 0x22:
            out.append('\\"')
        elif b == 0x5C:
            out.append("\\\\")
        elif 0x20 <= b <= 0x7E:
            out.append(chr(b))
        else:
            out.append(f"\\x{b:02X}")
    return '"' + "".join(out) + '"'


def rand_count(big):
    if big and rng.random() < 0.5:
        return rng.choice([255, 256, 300, 4000, 16384, 20000])
    return rng.choice([0, 1, 1, 1, 2, 3, 5, 8])


def leaf(big=False):
    kind = rng.choice(["B", "BOOLEAN", "A", "J"] + list(INT_TYPES) + ["F4", "F8"])
    n = rand_count(big)
    if kind == "B":
        data = [rng.randint(0, 255) for _ in range(n)]
        encoded = v.Binary(bytes(data)).encode() if data else v.Binary([]).encode()
        sml = "<B" + "".join(f" 0x{b:02X}" for b in data) + ">"
    elif kind == "BOOLEAN":
        data = [rng.random() < 0.5 for _ in range(n)]
        encoded = v.Boolean(data).encode()
        sml = "<BOOLEAN" + "".join(" TRUE" if b else " FALSE" for b in data) + ">"
    elif kind in ("A", "J"):
        # Printable ASCII plus a few control characters.
        alphabet = [chr(c) for c in range(0x20, 0x7F)] + ["\t", "\r", "\n"]
        if kind == "J":
            # The reference maps J text through JIS X 0201, where 0x5C is the yen sign and
            # 0x7E an overline, so it refuses '\\' and '~'. secs2 keeps raw bytes.
            alphabet = [c for c in alphabet if c not in "\\~"]
        text = "".join(rng.choice(alphabet) for _ in range(n))
        cls = v.String if kind == "A" else v.JIS8
        encoded = cls(text).encode()
        sml = f"<{kind} {sml_string(text.encode('ascii'))}>"
    elif kind in INT_TYPES:
        cls, lo, hi = INT_TYPES[kind]
        data = [rand_int(lo, hi) for _ in range(n)]
        encoded = cls(data).encode()
        sml = f"<{kind}" + "".join(f" {x}" for x in data) + ">"
    else:
        cls = v.F4 if kind == "F4" else v.F8
        gen = rand_f4 if kind == "F4" else rand_f8
        data = [gen() for _ in range(n)]
        encoded = cls(data).encode()
        sml = f"<{kind}" + "".join(f" {py_float(x)}" for x in data) + ">"
    return encoded, sml


LIST_HEADER = v.Array(v.U1)  # format code 0: its header is a list header


def item(depth, big):
    if depth < 5 and rng.random() < 0.35:
        n = rng.choice([0, 1, 2, 3, 4, 6]) if not (big and rng.random() < 0.2) else 300
        children = [item(depth + 1, False) for _ in range(n)]
        encoded = LIST_HEADER.encode_item_header(n) + b"".join(c[0] for c in children)
        sml = f"<L [{n}]" + "".join(" " + c[1] for c in children) + ">"
        return encoded, sml
    return leaf(big)


SIZES = {"B": 1, "BOOLEAN": 1, "A": 1, "J": 1, "I1": 1, "I2": 2, "I4": 4, "I8": 8,
         "U1": 1, "U2": 2, "U4": 4, "U8": 8, "F4": 4, "F8": 8}


def boundary_items():
    """Items whose length sits on each side of the 1/2/3 length-byte boundaries."""
    for kind, size in SIZES.items():
        for target in (255, 256):
            if target % size == 0:
                yield fixed_leaf(kind, target // size)
    for kind in ("B", "U4", "F8"):
        for target in (65535, 65536):
            if target % SIZES[kind] == 0:
                yield fixed_leaf(kind, target // SIZES[kind])
    for n in (255, 256, 65535, 65536):
        children = [fixed_leaf("B", 0) for _ in range(n)]
        encoded = LIST_HEADER.encode_item_header(n) + b"".join(c[0] for c in children)
        yield encoded, f"<L [{n}]" + "".join(" " + c[1] for c in children) + ">"


def fixed_leaf(kind, n):
    global rand_count
    saved = rand_count
    rand_count = lambda big: n  # noqa: E731
    while True:
        encoded, sml = leaf()
        if sml.startswith(f"<{kind}") and (kind != "B" or not sml.startswith("<BOOLEAN")):
            rand_count = saved
            return encoded, sml


def main():
    print("# secs2 reference vectors from an independent Python SECS-II implementation, seed", SEED)
    print("# <hex of the reference encoding>\t<the same item in secs2 SML>")
    for i in range(COUNT):
        big = i % 50 == 0
        encoded, sml = item(0, big)
        print(f"{encoded.hex()}\t{sml}")
    for encoded, sml in boundary_items():
        print(f"{encoded.hex()}\t{sml}")


if __name__ == "__main__":
    main()
