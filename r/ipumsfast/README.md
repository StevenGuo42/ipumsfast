# ipumsfast

A faster, drop-in replacement for the IPUMS microdata readers in [ipumsr](https://github.com/ipums/ipumsr):
`read_ipums_micro()` and `read_ipums_micro_list()`. It reads fixed-width `.dat` and `.dat.gz` files in
parallel with a reader written in Rust, and returns the same tibbles as ipumsr: the same column types
and order, value labels and other variable attributes, and `NA`s.

This is a community package, not an official IPUMS one. See the
[IPUMS citation requirements](https://www.ipums.org/about/citation) for how to cite the data you read with it.

## Install

```r
install.packages("ipumsfast")
```

Building from source (for example `install.packages("r/ipumsfast", repos = NULL, type = "source")` in a
checkout of this repository) needs Rust: `cargo` and `rustc`.

## Use

```r
library(ipumsfast)

ddi <- read_ipums_ddi("cps_00001.xml")
data <- read_ipums_micro(ddi)
records <- read_ipums_micro_list(ddi)   # hierarchical extracts
```

`library(ipumsfast)` also attaches ipumsr, and its `read_ipums_micro()` and `read_ipums_micro_list()` mask
ipumsr's. Every other ipumsr function is ipumsr's own. Calls written as `ipumsr::read_ipums_micro()`, and
calls from inside other packages, still go to ipumsr's slower reader.

## What goes to ipumsr

These inputs are passed unchanged to ipumsr's own reader:

- `.csv` and `.csv.gz` data files (ipumsr's `read_ipums_micro_list()` can't read these and errors; so does ours)
- DDIs whose file encoding is not single-byte (anything other than ISO-8859-1/latin1 or ASCII, for example UTF-8)

## Differences from ipumsr

- A read can't be interrupted with Esc or Ctrl-C while the file is being read.
- A numeric field with junk after its digits (for example `1x62`) becomes `NA` with a warning. ipumsr
  silently keeps the leading digits (`1`). This only happens on corrupted data files.
- A record type that isn't in the DDI gives one warning per distinct value. ipumsr warns once per line.
- An invalid `n_max` (not a whole number, `NA`, not numeric) gives the error "n_max must be a positive
  integer". ipumsr's errors for these say something else, for example "invalid argument type".
- With `verbose = TRUE`, the message points to `ipums_conditions()`, but a bare `ipums_conditions()` call
  doesn't know about reads made by ipumsfast. Use `ipums_conditions(ddi)` instead.
