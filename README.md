# ipumsfast

Fast readers for IPUMS microdata extracts, for Python and R. They read the fixed-width data files
(`.dat` and `.dat.gz`) that come with an extract's DDI codebook (`.xml`) in parallel, with a reader
written in Rust, and return the same data frames as the official readers:
[ipumspy](https://github.com/ipums/ipumspy) in Python and [ipumsr](https://github.com/ipums/ipumsr) in R.

This is a community package, not an official IPUMS one. It is not made or supported by IPUMS.

- `python/`: the Python package ([README](python/README.md))
- `r/ipumsfast/`: the R package ([README](r/ipumsfast/README.md))
- `core/`: the Rust reader both use

## Install

Python 3.11 or later, from PyPI (after release):

```
pip install ipumsfast
```

R 4.2 or later. That is the oldest R the Rust bindings ([extendr](https://extendr.rs/)) support;
ipumsr itself still runs on R 4.1. From r-universe (once r-universe is set up):

```r
install.packages("ipumsfast", repos = c("https://stevenguo42.r-universe.dev", "https://cloud.r-project.org"))
```

or from CRAN (after release): `install.packages("ipumsfast")`.

The Python wheels and r-universe's binaries will need no Rust. Building from source needs Rust 1.83 or later
for R, and 1.85 or later for the Python sdist (pyo3 0.30).

## Use

Python: replace the import, or call `patch()` once so code that calls ipumspy's readers gets the fast ones.

```python
from ipumsfast import read_microdata, read_hierarchical_microdata
# or
import ipumsfast; ipumsfast.patch()
```

Code that did `from ipumspy.readers import read_microdata` before `patch()` keeps the old function.

R: attach ipumsfast. It attaches ipumsr, and its two readers mask ipumsr's.

```r
library(ipumsfast)
```

Nothing changes until you opt in this way: importing `ipumsfast` in Python does nothing by itself, and in R
calls written as `ipumsr::read_ipums_micro()` still go to ipumsr.

## What is faster, and what goes to the official reader

Faster:

- Python: `read_microdata()`, `read_hierarchical_microdata()` and `read_microdata_chunked()` (rectangular only)
- R: `read_ipums_micro()`, `read_ipums_micro_list()`, `read_ipums_micro_chunked()`, `read_ipums_micro_list_chunked()`,
  `read_ipums_micro_yield()` and `read_ipums_micro_list_yield()`

for rectangular and hierarchical extracts (Python's chunked reader: rectangular only), `.dat` and `.dat.gz`, in a single-byte encoding (ISO-8859-1 or
ASCII, which is what IPUMS extracts use).

Everything else is the official package's own code. These inputs to the fast functions are passed unchanged
to the official reader:

- csv files (and in Python, parquet files)
- a file encoding that isn't single-byte, for example UTF-8
- Python only: an open file object instead of a path, and any keyword argument other than `nrows`
  (Python warns with a `FallbackWarning` when it falls back; R warns for the encoding only)

Python's `read_microdata_chunked()` on a hierarchical DDI goes to ipumspy, with a `FallbackWarning`.

## Differences from the official readers

Values are the same. The test suites compare every result with the official reader's on IPUMS's own
example extracts. The deliberate differences:

Both:

- Running out of memory during a read aborts the whole process, as Rust does on a failed allocation. ipumspy
  raises a `MemoryError` and ipumsr an R error, which you can catch.

Python (ipumspy):

- String columns without a `dtype` you gave are Arrow-backed (`pd.StringDtype("pyarrow")`) instead of one
  Python object per cell, which is what makes ipumspy run out of memory on large files. The values are the same.
- A blank field in a column with implied decimals is `NaN`, where ipumspy gives 0 or raises.
- `read_microdata()` with a `subset` keeps a line whose selected fields are all blank, with those values
  missing. ipumspy drops the line (pandas' `read_fwf` treats it as blank).
- Blank lines inside a data file count toward `chunksize` and `nrows` in pandas but not in ipumsfast (IPUMS
  extracts have none). This also applies to `read_microdata(nrows=...)`.
- On pandas 2.2.3, `chunksize=None` with `nrows` makes ipumspy raise a pandas `TypeError`; ipumsfast returns one
  capped chunk (what pandas 3 does).
- `nrows=-1`, or a float `chunksize` <= -1.0, raises `OverflowError` where pandas yields nothing or odd chunks.

R (ipumsr):

- A read can't be interrupted with Esc or Ctrl-C.
- A numeric field with junk after its digits (for example `1x62`, only seen in corrupted files) is `NA`
  with a warning; ipumsr silently keeps the leading digits.
- In `read_ipums_micro()` and `read_ipums_micro_list()`, a record type that isn't in the DDI gives one warning
  per distinct value; ipumsr warns once per line. The chunked and yield readers warn once per line, as ipumsr does.
- The yield readers decode text as the DDI declares. ipumsr's yield readers decode as UTF-8 (they pass a
  non-existent `ddi$encoding`), so non-ASCII Latin-1 text differs.
- An invalid `chunk_size` (0, negative, `NA`, not whole) gives the error "chunk_size must be a positive
  integer"; ipumsr's chunked readers hang (0) or misbehave.
- A data file without a final newline: hipread's yield errors on the next call, ipumsfast reports done.
- An empty `.dat` data file: ipumsr errors ("Cannot read file"); ipumsfast reads it as ipumsr reads an empty
  `.dat.gz` (the chunked readers give one empty chunk, the yields one empty data frame and then `NULL`).
- After a read error (for example a line too short), a yield object is done and `yield()` raises the error
  again. ipumsr's goes on with the lines after the bad one.
- `n_max` must be a whole number, and the error for a bad one has different text. ipumsr also accepts numbers
  within rounding fuzz of a whole number, and errors above `.Machine$integer.max`.
- A bare `ipums_conditions()` call doesn't know about reads made by ipumsfast; use `ipums_conditions(ddi)`.

The package READMEs have the details.

## Speed

On a 24-core Windows machine with 96 GB of RAM ([details and how to reproduce](bench/RESULTS.md)):

| Extract | Python | R |
|---|---|---|
| ~10 GB rectangular `.dat` (164 million rows) | 10-14 s | 10 s |
| ~10 GB hierarchical `.dat` (226 million rows) | 17 s | 21 s |
| the same, as a 2.7 GB `.dat.gz` | 28 s | 31 s |

Peak memory stayed within 1.10 times the size of the finished data frame in Python (10 GB runs), and 1.40
times in R (1 GB run).

On a 1 GB rectangular extract (16 million rows):

| Reader | Time | Peak memory |
|---|---|---|
| ipumspy `read_microdata` | 61.6 s | 14.5 GB |
| ipumsfast, Python | 1.0 s | 1.6 GB |
| ipumsr `read_ipums_micro` | 3.4-4.2 s | 2.6 GB |
| ipumsfast, R | 1.2-1.5 s | 1.4 GB |

Streaming a whole 10 GB rectangular `.dat` in 100,000-row chunks takes 10.5-10.8 s in Python (a full read of
it: 12.5-13 s) and 18 s in R. On a 1 GB file, R's `read_ipums_micro_chunked` takes 1.9 s against ipumsr's 3.4 s.
Peak memory does not grow with the file: 0.56 GB (Python) and 0.66 GB (R) on 1, 5 and 10 GB files.

## Citing IPUMS

Data read with ipumsfast is still IPUMS data, under the IPUMS conditions of use stated in each extract's
codebook (`ipums_conditions()` in ipumsr, the codebook's `ipums_conditions` in ipumspy). Among them: no fees
may be charged for use or distribution of the data, cite IPUMS using the citation in the codebook (see the
[IPUMS citation requirements](https://www.ipums.org/about/citation)), and report publications that use the
data to the [IPUMS bibliography](https://bibliography.ipums.org/). The extracts in `testdata/` are IPUMS
examples from ipumspy and ipumsr, under the same conditions; see [NOTICE](NOTICE).

## R CMD check

`R CMD check --as-cran` on the release tarball (Windows, R 4.5.3, with `--no-manual` as no LaTeX was
installed) gives 0 errors, 0 warnings and 1 NOTE:

```
* checking CRAN incoming feasibility ... NOTE
Maintainer: 'Steven G <22915062+StevenGuo42@users.noreply.github.com>'

New submission
```

To build that tarball, from the repository root (the copy must be outside the repository):

```
Rscript r/ipumsfast/tools/prepare-release.R <dir>
R CMD build <dir>/ipumsfast
R CMD check --as-cran ipumsfast_0.1.0.tar.gz
```

The copy has `core/` inside it and every Rust crate vendored, so it builds offline. Under `R CMD check`,
the tests that need the IPUMS example extracts skip unless `IPUMSFAST_TESTDATA` points to `testdata/`,
because the extracts are too big to ship in the package.

## License

[Mozilla Public License 2.0](LICENSE), the license of ipumspy and ipumsr, parts of which ipumsfast ports.
The R package bundles Rust crates under their own licenses, listed in `r/ipumsfast/LICENSE.note`.
