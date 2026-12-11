# ipumsfast

A faster, drop-in replacement for the IPUMS microdata readers in [ipumsr](https://github.com/ipums/ipumsr):
`read_ipums_micro()` and `read_ipums_micro_list()`, plus the chunked and yield readers. It reads fixed-width `.dat` and `.dat.gz` files in
parallel with a reader written in Rust, and returns the same tibbles as ipumsr: the same column types
and order, value labels and other variable attributes, and `NA`s.

This is a community package, not an official IPUMS one. See the
[IPUMS citation requirements](https://www.ipums.org/about/citation) for how to cite the data you read with it.

## Install

From r-universe (once r-universe is set up):

```r
install.packages("ipumsfast", repos = c("https://stevenguo42.r-universe.dev", "https://cloud.r-project.org"))
```

From CRAN (after release):

```r
install.packages("ipumsfast")
```

ipumsfast needs R 4.2 or later. That is the oldest R its Rust bindings ([extendr](https://extendr.rs/))
support; ipumsr itself still runs on R 4.1.

Building from source (for example `install.packages("r/ipumsfast", repos = NULL, type = "source")` in a
checkout of this repository) needs Rust 1.83 or later: `cargo` and `rustc`.

## Use

```r
library(ipumsfast)

ddi <- read_ipums_ddi("cps_00001.xml")
data <- read_ipums_micro(ddi)
records <- read_ipums_micro_list(ddi)   # hierarchical extracts
```

`library(ipumsfast)` also attaches ipumsr, and its `read_ipums_micro()`, `read_ipums_micro_list()`,
`read_ipums_micro_chunked()`, `read_ipums_micro_list_chunked()`, `read_ipums_micro_yield()` and
`read_ipums_micro_list_yield()` mask ipumsr's. Every other ipumsr function is ipumsr's own. Calls written as `ipumsr::read_ipums_micro()`, and
calls from inside other packages, still go to ipumsr's slower reader.

## What goes to ipumsr

These inputs are passed unchanged to ipumsr's own reader:

- `.csv` and `.csv.gz` data files. Where ipumsr's `read_ipums_micro_list()` refuses one before reading
  (a hierarchical extract given a `.csv` `data_file`), ours stops with the same error.
- DDIs whose file encoding is not single-byte (anything other than ISO-8859-1/latin1 or ASCII, for example UTF-8),
  with a warning

## Differences from ipumsr

- A read can't be interrupted with Esc or Ctrl-C while the file is being read.
- Running out of memory while the file is being read aborts the R session, as Rust does on a failed
  allocation. ipumsr gives an R error, which you can catch.
- A numeric field with junk after its digits (for example `1x62`) becomes `NA` with a warning. ipumsr
  silently keeps the leading digits (`1`). This only happens on corrupted data files.
- In `read_ipums_micro()` and `read_ipums_micro_list()`, a record type that isn't in the DDI gives one
  warning per distinct value. ipumsr warns once per line. The chunked and yield readers warn once per line,
  as ipumsr does.
- The yield readers decode text as the DDI declares. ipumsr's yield readers decode as UTF-8 (they pass a
  non-existent `ddi$encoding`), so non-ASCII Latin-1 text differs.
- An invalid `chunk_size` (0, negative, `NA`, not whole) gives the error "chunk_size must be a positive
  integer". ipumsr's chunked readers hang (0) or misbehave.
- A data file without a final newline: hipread's yield errors on the next call, ipumsfast reports done.
- An empty `.dat` data file: ipumsr errors ("Cannot read file"). ipumsfast reads it as ipumsr reads an empty
  `.dat.gz`: the chunked readers give one empty chunk, the yields one empty data frame and then `NULL`.
- After a read error (for example a line too short), a yield object reports `is_done()` and `yield()` raises
  the error again. ipumsr's yield goes on with the lines after the bad one.
- An invalid `n_max` (not a whole number, `NA`, not numeric) gives the error "n_max must be a positive
  integer". ipumsr's errors for these say something else, for example "invalid argument type".
- `n_max` must be an exact whole number. ipumsr also accepts numbers within rounding fuzz of one (for
  example `2.0000000001` reads 2 rows), where ipumsfast gives the error above. ipumsr errors for `n_max`
  above `.Machine$integer.max` (about 2.1 billion); ipumsfast reads up to that many lines.
- With `verbose = TRUE`, the message points to `ipums_conditions()`, but a bare `ipums_conditions()` call
  doesn't know about reads made by ipumsfast. Use `ipums_conditions(ddi)` instead.

## Speed of the streaming readers

With `chunk_size = 100000`, `read_ipums_micro_chunked()` takes 1.9 s against ipumsr's 3.4-3.5 s on a 1 GB
rectangular extract (1.8x faster), and 18 s against ipumsr's 36-37 s on a 10 GB one (2.0x faster). Peak memory is
0.66 GB on 1, 5 and 10 GB files; ipumsr's was 10.2 GB on the 10 GB file (15x more). See
[bench/RESULTS.md](https://github.com/StevenGuo42/ipumsfast/blob/main/bench/RESULTS.md).

## Citing

If ipumsfast helped your work, please cite it; `citation("ipumsfast")` gives the reference with your installed
version:

```bibtex
@Manual{ipumsfast,
  title = {{ipumsfast}: Fast Reader for {IPUMS} Microdata},
  author = {Hongrui Guo},
  year = {2026},
  url = {https://github.com/StevenGuo42/ipumsfast},
}
```

This doesn't replace citing the IPUMS data itself, as each extract's codebook asks (`ipums_conditions()`).
