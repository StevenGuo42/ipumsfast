# ipumsfast

[![PyPI](https://img.shields.io/pypi/v/ipumsfast)](https://pypi.org/project/ipumsfast/)
[![r-universe](https://stevenguo42.r-universe.dev/ipumsfast/badges/version)](https://stevenguo42.r-universe.dev/ipumsfast)
![Python ≥3.11](https://img.shields.io/badge/python-%E2%89%A53.11-blue)
![R ≥4.2](https://img.shields.io/badge/R-%E2%89%A54.2-blue)
[![Python](https://github.com/StevenGuo42/ipumsfast/actions/workflows/python.yml/badge.svg?branch=main)](https://github.com/StevenGuo42/ipumsfast/actions/workflows/python.yml)
[![R](https://github.com/StevenGuo42/ipumsfast/actions/workflows/r.yml/badge.svg?branch=main)](https://github.com/StevenGuo42/ipumsfast/actions/workflows/r.yml)
[![License: MPL 2.0](https://img.shields.io/badge/license-MPL%202.0-blue)](LICENSE)
![Badge](https://hitscounter.dev/api/hit?url=https%3A%2F%2Fgithub.com%2Fstevenguo42%2Fipumsfast&label=visitor&icon=github&color=%23198754&message=&style=flat&tz=UTC)

Fast readers for IPUMS microdata extracts, for Python and R. They read the fixed-width data files
(`.dat` and `.dat.gz`) that come with an extract's DDI codebook (`.xml`) in parallel, with a reader
written in Rust, and return the same data frames as the official readers:
[ipumspy](https://github.com/ipums/ipumspy) in Python and [ipumsr](https://github.com/ipums/ipumsr) in R.

This is a community package, not an official IPUMS one. It is not made or supported by IPUMS.

- `python/`: the Python package ([README](python/README.md))
- `r/ipumsfast/`: the R package ([README](r/ipumsfast/README.md))
- `core/`: the Rust reader both use

## Install

Python 3.11 or later, from PyPI:

```
pip install ipumsfast
```

R 4.2 or later. That is the oldest R the Rust bindings ([extendr](https://extendr.rs/)) support;
ipumsr itself still runs on R 4.1. From r-universe:

```r
install.packages("ipumsfast", repos = c("https://stevenguo42.r-universe.dev", "https://cloud.r-project.org"))
```

or from CRAN, once CRAN accepts it (it is under review): `install.packages("ipumsfast")`.

The Python wheels and r-universe's binaries need no Rust. Building from source needs Rust 1.83 or later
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

<details>
<summary><b>Differences from the official readers</b></summary>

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

</details>

## Speed

On a 24-core Windows machine with 96 GB of RAM ([details and how to reproduce](bench/RESULTS.md)):

| Extract | ipumspy | ipumsfast, Python | ipumsr | ipumsfast, R | ipumsfast R vs ipumsr |
|---|---|---|---|---|---|
| ~10 GB rectangular `.dat` (164 million rows) | too big | 10-16 s | 31 s | 10-12 s | **2.6x faster**, 2.1x less memory |
| ~10 GB hierarchical `.dat` (226 million rows) | too big | 17 s | 55-67 s | 21-22 s | **2.5-3.2x faster**, 1.6x less memory |
| the same, as a 2.7 GB `.dat.gz` | too big | 28 s | 72 s | 31-33 s | **2.2x faster**, 1.3x less memory |

"Too big": we couldn't test ipumspy, because files this big are too large for it.
The multiples compare runs made in the same sitting.

Peak memory stayed within 1.10 times the size of the finished data frame in Python and 1.36 times in R on the
10 GB runs. ipumsr's peaked at 1.7-2.7 times (26-44 GB).

On a 1 GB rectangular extract (16 million rows):

| Reader | Time | Peak memory | ipumsfast vs official |
|---|---|---|---|
| ipumspy `read_microdata` | 61.6 s | 14.5 GB | |
| ipumsfast, Python | 1.0 s | 1.6 GB | **62x faster**, 9.1x less memory |
| ipumsr `read_ipums_micro` | 3.4-4.2 s | 2.6 GB | |
| ipumsfast, R | 1.2-1.5 s | 1.4 GB | **2.3-3.5x faster**, 1.9x less memory |

Streaming a whole 10 GB rectangular `.dat` in 100,000-row chunks:

| Reader | Time | Peak memory | ipumsfast vs official |
|---|---|---|---|
| ipumspy `read_microdata_chunked` | 408-424 s | 0.21 GB | |
| ipumsfast, Python | 10-11 s | 0.56 GB | **40-42x faster**, 2.7x **more** memory |
| ipumsr `read_ipums_micro_chunked` | 36-37 s | 10.2 GB | |
| ipumsfast, R | 18 s | 0.66 GB | **2.0x faster**, 15x less memory |

A streaming reader never holds the whole file: it hands you one 100,000-row chunk (about 10 MB) at a time and
reads at most two 8 MB blocks per CPU core ahead (about 0.4 GB here), so its memory is the same for a 1, 5 or
10 GB file. That read-ahead keeps every core parsing, and is why it uses more memory than ipumspy's one-block-at-a-time
reader. Memory stays this low only if your code doesn't keep every chunk.

## Citing ipumsfast

If ipumsfast helped your work, please cite it (GitHub's "Cite this repository" button gives other formats;
in R, `citation("ipumsfast")`):

```bibtex
@Manual{ipumsfast,
  title = {{ipumsfast}: Fast Reader for {IPUMS} Microdata},
  author = {Hongrui Guo},
  year = {2026},
  url = {https://github.com/StevenGuo42/ipumsfast},
}
```

Citing ipumsfast doesn't replace citing the IPUMS data itself, below.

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
Maintainer: 'Hongrui Guo <steven.g.42@outlook.com>'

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
