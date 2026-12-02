"""Write a big synthetic extract by repeating a fixture's whole decompressed file (keeps households intact)."""
import argparse, gzip, shutil
from pathlib import Path

ap = argparse.ArgumentParser()
ap.add_argument("--source", required=True, help="fixture name in testdata/, e.g. usa_00172")
ap.add_argument("--gb", type=float, required=True)
ap.add_argument("--out", required=True, help="output stem; writes <out>.dat and <out>.xml")
ap.add_argument("--gz", action="store_true", help="also write <out>.dat.gz (compresslevel=1)")
a = ap.parse_args()

td = Path(__file__).resolve().parent.parent / "testdata"
with gzip.open(td / f"{a.source}.dat.gz", "rb") as f:
    unit = f.read()
assert unit.endswith(b"\n"), "fixture must end with a newline so the copies stay whole lines"
reps = max(1, round(a.gb * 1e9 / len(unit)))
out = Path(a.out)
out.parent.mkdir(parents=True, exist_ok=True)
shutil.copy(td / f"{a.source}.xml", out.with_suffix(".xml"))
gz = gzip.open(f"{out}.dat.gz", "wb", compresslevel=1) if a.gz else None
with open(f"{out}.dat", "wb") as f:
    for _ in range(reps):
        f.write(unit)
        if gz:
            gz.write(unit)
if gz:
    gz.close()
lines = reps * unit.count(b"\n")
print(f"{out}.dat: {reps} copies x {len(unit)} bytes = {reps * len(unit)} bytes, {lines} lines")
