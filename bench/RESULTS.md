# Benchmark results

Machine: Intel Core Ultra 9 275HX, 24 cores / 24 threads, 102.5 GB RAM (96 GiB class), Windows 11, F: drive. Release builds.
Each run is a fresh process; peak = peak working set (`psutil` in Python, `ps::ps_memory_info()` in R); frame = size of the result (`memory_usage(deep=True)` in Python, `object.size` in R). The first 10 GB table gives R frame sizes only; R peaks at 10 GB are in the official-reader comparison below it.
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

## Official readers vs ipumsfast, ~10 GB

Same files as above, run 2026-12-03 on `main` (76ffb35) in one sitting, one reader after another, two fresh-process
runs each, while other programs held about 35 GB of the RAM.

| Input | Reader | Run 1 | Run 2 | Peak | Peak / frame |
|---|---|---|---|---|---|
| usa rect .dat | ipumsfast Python `read_microdata` | 15.7 s | 12.7 s | 14.70 GB | 1.02 |
| usa rect .dat | ipumspy `read_microdata` | not tested (too big) | | | |
| usa rect .dat | ipumsfast R `read_ipums_micro` | 12.1 s | 12.1 s | 12.36-12.45 GB | 1.26-1.27 |
| usa rect .dat | ipumsr `read_ipums_micro` | 31.4 s | 31.1 s | 26.44 GB | 2.69 |
| cps hier .dat | ipumsfast Python `read_hierarchical_microdata` | 17.5 s | 16.7 s | 21.03 GB | 1.10 |
| cps hier .dat | ipumsfast R `read_ipums_micro` | 22.0 s | 20.8 s | 26.53-27.07 GB | 1.33-1.36 |
| cps hier .dat | ipumsr `read_ipums_micro` | 54.9 s | 66.6 s | 42.72-43.95 GB | 2.14-2.21 |
| cps hier .dat.gz | ipumsfast Python `read_hierarchical_microdata` | 28.4 s | 28.3 s | 21.03 GB | 1.10 |
| cps hier .dat.gz | ipumsfast R `read_ipums_micro` | 32.0 s | 32.5 s | 26.56-26.57 GB | 1.33 |
| cps hier .dat.gz | ipumsr `read_ipums_micro` | 72.4 s | 71.8 s | 33.99 GB | 1.71 |

Multiples, official ÷ ipumsfast (run 1 against run 1 and run 2 against run 2, so a range is the two pairs):

| Comparison | Time | Peak memory |
|---|---|---|
| usa rect .dat, ipumsr vs ipumsfast R | 2.6x | 2.1x |
| cps hier .dat, ipumsr vs ipumsfast R | 2.5-3.2x | 1.6x |
| cps hier .dat.gz, ipumsr vs ipumsfast R | 2.2-2.3x | 1.3x |
| 1 GB usa rect .dat, ipumspy vs ipumsfast Python (section below) | 62x | 9.1x |
| 1 GB usa rect .dat, ipumsr vs ipumsfast R (section below) | 2.3-3.5x | 1.9x |
| 10 GB streaming, ipumspy vs ipumsfast Python (Streaming readers) | 40-42x | 0.37x (ipumsfast uses 2.7x more) |
| 10 GB streaming, ipumsr vs ipumsfast R (Streaming readers) | 2.0x | 15x |

ipumspy's full readers were not tested at 10 GB: the files are too big for them. ipumspy's streaming reader was
tested (see Streaming readers).

## Official readers vs ipumsfast, ~1 GB (usa_00172 x 496, 1.00 GB, 16,396,272 rows)

| Reader | Time | Peak (peak working set) |
|---|---|---|
| ipumspy `read_microdata` | 61.6 s | 14.47 GB (ratio 10.0 to the 1.44 GB frame) |
| ipumsfast Python | 1.0 s | 1.59 GB (ratio 1.10) |
| ipumsr `read_ipums_micro` | 4.2 s; 3.4 s, 3.4 s in the memory runs | 2.60 GB (ratio 2.64 to the 0.98 GB frame) |
| ipumsfast R | 1.2 s; 1.5 s, 1.5 s in the memory runs | 1.38 GB (ratio 1.40 to the 0.98 GB frame) |

R peaks come from two fresh `Rscript bench/bench.R` runs per reader on a regenerated file (`make_big.py --gb 1`); both runs gave the same peak. They include the R process itself with ipumsr loaded.

For the official readers at 10 GB, see the section above.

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
| 10 GB (163.9 M rows) | ipumsfast Python | 10.1-10.8 s | 0.56 GB |
| 10 GB | ipumspy `read_microdata_chunked` | 408.2-424.1 s | 0.21 GB |
| 10 GB | ipumsfast R | 18.1-18.4 s | 0.66-0.67 GB |
| 10 GB | ipumsr `read_ipums_micro_chunked` | 36.4-37.1 s | 10.19 GB |
| 10 GB | ipumsfast Python full read `read_microdata` (same file) | 12.5-15.7 s | 14.70 GB |

The 10 GB official rows come from the 2026-12-03 session above; the 10 GB ipumsfast ranges combine that session
(Python 10.1-10.3 s, R 18.1-18.3 s, full read 12.7-15.7 s) with an earlier one.

Targets:

- Python, whole 10 GB file in 100,000-row chunks <= 2x the full read: **pass**, 10.1-10.8 s against 12.5-15.7 s (0.6-0.9x).
- R faster than ipumsr's chunked reader (same N): **pass**, 1.9 s against 3.4-3.5 s on 1 GB (1.8x) and 18.1-18.3 s against 36.4-37.1 s on 10 GB (2.0x, same session). R's streaming time is probably dominated by the per-chunk callback and its labelling, which we cannot change (not measured; the 10 GB R chunked run takes 18 s against 10-12 s for the full read).
- Memory flat in file size: **pass**, peak 0.55-0.57 GB (Python) and 0.66 GB (R) on 1, 5 and 10 GB.
  ipumspy's chunked reader peaks lower (0.20-0.21 GB) but takes 31x (1 GB) to 40-42x (10 GB) as long.
  Why ours sits at ~0.56 GB: the core reads up to `2 x threads` raw blocks of 8 MiB ahead (48 x 8 MiB = 0.40 GB on
  24 threads, `core/src/stream.rs`), plus the current 100,000-row chunk and the Python or R process itself.
  ipumspy reads one block at a time on one core, hence the lower peak.
  ipumsr's chunked reader's peak grows with the file (1.19 GB on 1 GB, 10.19 GB on 10 GB); not investigated.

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

Add `--official` to the `Rscript` lines for ipumsr's times (the cps `.dat` read needs about 45 GB free). Do not run
`bench.py --official` on the 10 GB files without `--chunked`: ipumspy's full readers need far more RAM than the file.

The 1 GB comparison with the official readers:

```
python bench/make_big.py --source usa_00172 --gb 1 --out bench/data/usa_1gb
python bench/bench.py bench/data/usa_1gb.xml bench/data/usa_1gb.dat --official
python bench/bench.py bench/data/usa_1gb.xml bench/data/usa_1gb.dat
Rscript bench/bench.R bench/data/usa_1gb.xml bench/data/usa_1gb.dat --official
Rscript bench/bench.R bench/data/usa_1gb.xml bench/data/usa_1gb.dat
```
