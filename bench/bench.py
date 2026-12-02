"""python bench.py <xml> <data> [--official]: time one full read in this (fresh) process."""
import sys, time, os, warnings

import psutil
from ipumspy import readers

xml, data = sys.argv[1], sys.argv[2]
official = "--official" in sys.argv
if not official:
    import ipumsfast
d = readers.read_ipums_ddi(xml)
hier = d.file_description.structure == "hierarchical"
t = time.perf_counter()
if official:
    res = (readers.read_hierarchical_microdata if hier else readers.read_microdata)(d, data)
else:
    res = (ipumsfast.read_hierarchical_microdata if hier else ipumsfast.read_microdata)(d, data)
wall = time.perf_counter() - t
frames = list(res.values()) if isinstance(res, dict) else [res]
mem = sum(f.memory_usage(deep=True).sum() for f in frames)
mi = psutil.Process().memory_info()
peak = mi.peak_wset if os.name == "nt" else mi.rss  # shortcut: non-Windows would want ru_maxrss
print(f"reader={'ipumspy' if official else 'ipumsfast'} rows={sum(len(f) for f in frames)} wall_s={wall:.1f} "
      f"peak_gb={peak/1e9:.2f} frame_gb={mem/1e9:.2f} ratio={peak/mem:.2f}")
