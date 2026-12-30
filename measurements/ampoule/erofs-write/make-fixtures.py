"""Writes the two folders the timing runs on, the same bytes every time: `small` is 1,200 files of 20 KiB
(the shape of the grant-disk tests), `vendor` is 14,000 files of 2 to 42 KiB in folders of 50 (about the
vendored crates of a real workspace). Usage: make-fixtures.py OUT_DIR. Prints the folder's digest."""
import hashlib
import os
import random
import sys

out = sys.argv[1]
digest = hashlib.sha256()


def tree(name, count, size_of, seed):
    rng = random.Random(seed)
    root = os.path.join(out, name)
    for i in range(count):
        folder = os.path.join(root, f"d{i // 50:04d}")
        os.makedirs(folder, exist_ok=True)
        data = rng.randbytes(size_of(rng))
        path = os.path.join(folder, f"f{i:05d}.bin")
        if not os.path.exists(path):
            with open(path, "wb") as f:
                f.write(data)
        digest.update(f"{name}/{i}:{len(data)}:{hashlib.sha256(data).hexdigest()}\n".encode())


tree("small", 1200, lambda rng: 20 * 1024, seed=1)
tree("vendor", 14000, lambda rng: rng.randint(2 * 1024, 42 * 1024), seed=2)
print(digest.hexdigest())
