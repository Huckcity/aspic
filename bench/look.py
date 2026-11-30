#!/usr/bin/env python3
"""Show where a converted file differs visually: per-page diff and a
side-by-side PNG (original | converted | diff) of the worst page.
uv run --with numpy --with pillow bench/look.py ORIG CONVERTED [OUT.png] [--pages N] [--dpi D]"""
import sys, subprocess, tempfile, glob, os
import numpy as np
from PIL import Image

args = [a for a in sys.argv[1:] if not a.startswith("--")]
pages = 3
dpi = 60
for i, a in enumerate(sys.argv):
    if a == "--pages":
        pages = int(sys.argv[i + 1])
    if a == "--dpi":
        dpi = int(sys.argv[i + 1])
orig, conv = args[0], args[1]
out = args[2] if len(args) > 2 else "look.png"
tmp = tempfile.mkdtemp(dir=os.path.dirname(os.path.abspath(out)))
subprocess.run(["pdftoppm", "-r", str(dpi), "-l", str(pages), "-gray", orig, f"{tmp}/a"], capture_output=True)
subprocess.run(["pdftoppm", "-r", str(dpi), "-l", str(pages), "-gray", conv, f"{tmp}/b"], capture_output=True)
A = sorted(glob.glob(f"{tmp}/a*.pgm"))
B = sorted(glob.glob(f"{tmp}/b*.pgm"))
worst = (-1, 0)
for i, (x, y) in enumerate(zip(A, B)):
    a = np.array(Image.open(x)).astype(int)
    b = np.array(Image.open(y)).astype(int)
    if a.shape != b.shape:
        print(f"page {i+1}: size differs {a.shape} {b.shape}")
        continue
    d = (np.abs(a - b) > 40).mean() * 100
    print(f"page {i+1}: {d:.3f}%")
    if d > worst[0]:
        worst = (d, i)
i = worst[1]
a = np.array(Image.open(A[i]))
b = np.array(Image.open(B[i]))
if a.shape == b.shape:
    diff = 255 - (np.abs(a.astype(int) - b.astype(int)) > 40).astype(np.uint8) * 255
    img = np.concatenate([a, b, diff], axis=1)
    Image.fromarray(img).save(out)
    print("wrote", out, "page", i + 1)
for f in A + B:
    os.remove(f)
os.rmdir(tmp)
