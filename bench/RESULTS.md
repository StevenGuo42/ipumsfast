# Benchmark results

Machine: Intel Core Ultra 9 275HX, 24 cores / 24 threads, 102.5 GB RAM (96 GiB class), Windows 11, F: drive. Release builds.
Each run is a fresh process; peak = peak working set (`psutil` in Python, `ps::ps_memory_info()` in R). In the full-read tables, R peak memory was measured on the 1 GB file only and the 10 GB R rows give the frame size (`object.size`); the streaming section reports R peaks at 1, 5 and 10 GB.
Data: `bench/make_big.py` repeats the fixture (usa_00172 rectangular, 10 vars; cps_00421 hierarchical, 14 vars incl. 3 record types). `.dat.gz` written with gzip level 1 (2.66 GB).
The synthetic file is one fixture repeated, and the runs were probably on a warm page cache (the file had just been written or read), so times for a cold read from disk may be longer.

## ipumsfast, ~10 GB

| Input | File | Rows | Reader | Run 1 | Run 2 | Peak / frame |
|---|---|---|---|---|---|---|
| usa rect .dat | 9.99 GB | 163,929,663 | Python `read_microdata` | 13.7 s | 10.1 s | 14.70 / 14.43 GB = 1.02 |
| usa rect .dat | 9.99 GB | 163,929,663 | R `read_ipums_micro` | 9.8 s | 10.2 s | frame 9.84 GB |
| cps hier .dat | 10.0 GB | 226,298,426 | Python `read_hierarchical_microdata` (dict) | 16.5 s | 17.0 s | 21.03 / 19.09 GB = 1.10 |
| cps hier .dat.gz | 2.66 GB (10.0 GB decompressed) | 226,298,426 | Python `read_hierarchical_microdata` | 27.5 s | 28.5 s | 21.02-21.03 / 19.09 GB = 1.10 |
| cps hier .dat | 10.0 GB | 226,298,426 | R `read_ipums_micro` | 21.4 s | 20.5 s | frame 19.91 GB |
| cps hier .dat.gz | 2.66 GB | 226,298,426 | R `read_ipums_micro` | 30.7 s | 30.5 s | frame 19.91 GB |

Target (about 60 s, peak/frame <= 1.5): time met on every case (10-30 s); memory met where measured (Python ratio 1.02-1.10 here, R 1.40 on the 1 GB file below). gz costs roughly +11 s (single-threaded inflate).
Python frames are larger than R's (pandas int64/float64 vs. R int32/double).

## Official readers vs ipumsfast, ~1 GB (usa_00172 x 496, 1.00 GB, 16,396,272 rows)

| Reader | Time | Peak (peak working set) |
|---|---|---|
| ipumspy `read_microdata` | 61.6 s | 14.47 GB (ratio 10.0 to the 1.44 GB frame) |
| ipumsfast Python | 1.0 s | 1.59 GB (ratio 1.10) |
| ipumsr `read_ipums_micro` | 4.2 s; 3.4 s, 3.4 s in the memory runs | 2.60 GB (ratio 2.64 to the 0.98 GB frame) |
| ipumsfast R | 1.2 s; 1.5 s, 1.5 s in the memory runs | 1.38 GB (ratio 1.40 to the 0.98 GB frame) |

R peaks come from two fresh `Rscript bench/bench.R` runs per reader on a regenerated file (`make_big.py --gb 1`); both runs gave the same peak. They include the R process itself with ipumsr loaded.

Official readers were deliberately not run at 10 GB (ipumspy peaks at ~10x the frame and froze this machine; extrapolated ~10 min and ~145 GB).

## Streaming readers

Chunk size 100,000 rows, usa_00172 rectangular `.dat`, fresh process per run, release builds (Python: `maturin develop --release`; R: `R CMD INSTALL` with `DEBUG` unset, whose log shows `cargo build --release`). Python counts rows over the generator; R's callback adds `nrow(x)` to a counter. Two runs each, shown as a range.

| File | Reader | Time | Peak (peak working set) |
|---|---|---|---|
| 1 GB (16.4 M rows) | ipumsfast Python `read_microdata_chunked` | 1.3 s | 0.55-0.56 GB |
| 1 GB | ipumspy `read_microdata_chunked` | 40.7-40.9 s | 0.20 GB |
| 1 GB | ipumsfast R `read_ipums_micro_chunked` | 1.9 s | 0.66 GB |
| 1 GB | ipumsr `read_ipums_micro_chunked` | 3.4-3.5 s | 1.19 GB |
| 5 GB (82.0 M rows) | ipumsfast Python | 5.4 s | 0.57 GB |
| 5 GB | ipumsfast R | 9.1-9.3 s | 0.66 GB |
| 10 GB (163.9 M rows) | ipumsfast Python | 10.5-10.8 s | 0.56 GB |
| 10 GB | ipumsfast R | 18.2-18.4 s | 0.66-0.67 GB |
| 10 GB | ipumsfast Python full read `read_microdata` (same file) | 12.5-13.0 s | 14.70 GB |

Targets:

- Python, whole 10 GB file in 100,000-row chunks <= 2x the full read: **pass**, 10.5-10.8 s against 12.5-13.0 s (0.8-0.9x).
- R faster than ipumsr's chunked reader (1 GB, same N): **pass**, 1.9 s against 3.4-3.5 s (1.8x). R's streaming time is probably dominated by the per-chunk callback and its labelling, which we cannot change (not measured; the 10 GB R chunked run takes 18 s against 10 s for the full read).
- Memory flat in file size: **pass**, peak 0.55-0.57 GB (Python) and 0.66 GB (R) on 1, 5 and 10 GB.
  ipumspy's chunked reader peaks lower on 1 GB (0.20 GB) but takes 30x as long.

Reproduce (after `make_big.py --source usa_00172 --gb <1|5|10> --out bench/data/usa_big`):

```
python bench/bench.py bench/data/usa_big.xml bench/data/usa_big.dat --chunked 100000 [--official]
Rscript bench/bench.R bench/data/usa_big.xml bench/data/usa_big.dat --chunked 100000 [--official]
```

## Reproduce

Run each read in a fresh process, from the repository root, with `ipumsfast` installed in both languages
(`bench.R` also needs the `ps` package). `--official` times ipumspy / ipumsr instead.

usa rectangular, 10 GB `.dat`:

```
python bench/make_big.py --source usa_00172 --gb 10 --out bench/data/usa_big
python bench/bench.py bench/data/usa_big.xml bench/data/usa_big.dat
Rscript bench/bench.R bench/data/usa_big.xml bench/data/usa_big.dat
```

cps hierarchical, 10 GB `.dat` and `.dat.gz`:

```
python bench/make_big.py --source cps_00421 --gb 10 --out bench/data/cps_big --gz
python bench/bench.py bench/data/cps_big.xml bench/data/cps_big.dat
python bench/bench.py bench/data/cps_big.xml bench/data/cps_big.dat.gz
Rscript bench/bench.R bench/data/cps_big.xml bench/data/cps_big.dat
Rscript bench/bench.R bench/data/cps_big.xml bench/data/cps_big.dat.gz
```

The 1 GB comparison with the official readers:

```
python bench/make_big.py --source usa_00172 --gb 1 --out bench/data/usa_1gb
python bench/bench.py bench/data/usa_1gb.xml bench/data/usa_1gb.dat --official
python bench/bench.py bench/data/usa_1gb.xml bench/data/usa_1gb.dat
Rscript bench/bench.R bench/data/usa_1gb.xml bench/data/usa_1gb.dat --official
Rscript bench/bench.R bench/data/usa_1gb.xml bench/data/usa_1gb.dat
```
