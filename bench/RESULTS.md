# Benchmark results

Machine: Intel Core Ultra 9 275HX, 24 cores / 24 threads, 102.5 GB RAM (96 GiB class), Windows 11, F: drive. Release builds.
Each 10 GB run is a fresh process; peak = `psutil peak_wset`. R peak memory was not measured (frame size only, `object.size`).
Data: `bench/make_big.py` repeats the fixture (usa_00172 rectangular, 10 vars; cps_00421 hierarchical, 14 vars incl. 3 record types). `.dat.gz` written with gzip level 1 (2.66 GB).

## ipumsfast, ~10 GB

| Input | File | Rows | Reader | Run 1 | Run 2 | Peak / frame |
|---|---|---|---|---|---|---|
| usa rect .dat | 9.99 GB | 163,929,663 | Python `read_microdata` | 13.7 s | 10.1 s | 14.70 / 14.43 GB = 1.02 |
| usa rect .dat | 9.99 GB | 163,929,663 | R `read_ipums_micro` | 9.8 s | 10.2 s | frame 9.84 GB |
| cps hier .dat | 10.0 GB | 226,298,426 | Python `read_hierarchical_microdata` (dict) | 16.5 s | 17.0 s | 21.03 / 19.09 GB = 1.10 |
| cps hier .dat.gz | 2.66 GB (10.0 GB decompressed) | 226,298,426 | Python `read_hierarchical_microdata` | 27.5 s | 28.5 s | 21.02-21.03 / 19.09 GB = 1.10 |
| cps hier .dat | 10.0 GB | 226,298,426 | R `read_ipums_micro` | 21.4 s | 20.5 s | frame 19.91 GB |
| cps hier .dat.gz | 2.66 GB | 226,298,426 | R `read_ipums_micro` | 30.7 s | 30.5 s | frame 19.91 GB |

Target (about 60 s, peak/frame <= 1.5): met on every case (10-30 s, ratio 1.02-1.10). gz costs roughly +11 s (single-threaded inflate).
Python frames are larger than R's (pandas int64/float64 vs. R int32/double).

## Official readers vs ipumsfast, ~1 GB (usa_00172 x 496, 1.00 GB, 16,396,272 rows)

| Reader | Time | Peak RSS (Python) |
|---|---|---|
| ipumspy `read_microdata` | 61.6 s | 14.47 GB (ratio 10.0 to the 1.44 GB frame) |
| ipumsfast Python | 1.0 s | 1.59 GB (ratio 1.10) |
| ipumsr `read_ipums_micro` | 4.2 s | not measured |
| ipumsfast R | 1.2 s | not measured |

Official readers were deliberately not run at 10 GB (ipumspy peaks at ~10x the frame and froze this machine; extrapolated ~10 min and ~145 GB).
Reproduce: `python bench/make_big.py --source usa_00172 --gb 10 --out bench/data/usa_big`, then `python bench/bench.py bench/data/usa_big.xml bench/data/usa_big.dat [--official]` and `Rscript bench/bench.R <xml> <dat> [--official]`.
