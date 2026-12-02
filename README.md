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

- Python: `read_microdata()` and `read_hierarchical_microdata()`
- R: `read_ipums_micro()` and `read_ipums_micro_list()`

for rectangular and hierarchical extracts, `.dat` and `.dat.gz`, in a single-byte encoding (ISO-8859-1 or
ASCII, which is what IPUMS extracts use).

Everything else is the official package's own code. These inputs to the fast functions are passed unchanged
to the official reader:

- csv files (and in Python, parquet files)
- a file encoding that isn't single-byte, for example UTF-8
- Python only: an open file object instead of a path, and any keyword argument other than `nrows`
  (Python warns with a `FallbackWarning` when it falls back; R warns for the encoding only)

The chunked and yield readers (`read_microdata_chunked`, `read_ipums_micro_chunked` and the like) are not
replaced. They keep working through the official package.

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

R (ipumsr):

- A read can't be interrupted with Esc or Ctrl-C.
- A numeric field with junk after its digits (for example `1x62`, only seen in corrupted files) is `NA`
  with a warning; ipumsr silently keeps the leading digits.
- A record type that isn't in the DDI gives one warning per distinct value; ipumsr warns once per line.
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
