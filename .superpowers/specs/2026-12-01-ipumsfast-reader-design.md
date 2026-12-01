# Fast IPUMS microdata reader (Rust core, Python + R wrappers) — design

Date: 2026-12-01
Package name: **ipumsfast** (chosen by the author; same name on PyPI and CRAN). Repo: `F:\Code\ipumsfast`.

## Why

IPUMS users download extracts as a fixed-width data file (`.dat` or `.dat.gz`) plus a DDI codebook (`.xml`).
The official readers cannot cope with large extracts:

- **ipumspy** (Python) froze when loading a ~10GB extract on a 96GB machine.
  Cause (from reading the source): `readers.py:121` reads every column through `pandas.read_fwf` as
  `pd.StringDtype()`, i.e. one Python string object per cell, before converting to numbers.
  10GB of text becomes far more than 96GB of Python objects.
- **ipumsr** (R) took roughly 20–30 minutes on the same kind of file. It already uses a compiled C++
  reader (`hipread`), but single-threaded.

We want a reader whose hot path is written in Rust (parallel, memory-lean), exposed to Python and R
with **the same functions, arguments and results as the official libraries**, so IPUMS users can switch
with one line and get the same data, faster.

The audience is all IPUMS users, not only the author: it will be published (PyPI, CRAN/r-universe).

## Success looks like

- A ~10GB rectangular extract loads fully (all columns) into one data frame in **about a minute**
  on the author's machine (96GB RAM, Windows 11), in both Python and R.
  `.dat.gz` input may add the unavoidable single-threaded decompression time on top (~10–30s for 10GB).
- Peak memory stays close to the size of the final data frame: never hold a second full copy of the data.
  (Estimate: a 10GB file becomes ~25–40GB in memory, since narrow codes become 8-byte numbers.)
- Results are identical to what the official reader returns for the same call (see "Matching the official readers").
- Users install a prebuilt package — no Rust toolchain needed.

## Goals (v1)

1. **Python**: fast versions of `ipumspy.readers.read_microdata` and
   `ipumspy.readers.read_hierarchical_microdata`, same signatures and return values.
2. **R**: fast versions of `ipumsr::read_ipums_micro` and `ipumsr::read_ipums_micro_list`,
   same signatures and return values.
3. Both rectangular and hierarchical extracts (the author uses both).
4. Both `.dat` and `.dat.gz` input (the author is not sure which they have; both are common).
5. One-line opt-in, decided with the author:
   - Python: `import ipumsfast; ipumsfast.patch()` replaces `ipumspy.readers.read_microdata` and
     `ipumspy.readers.read_hierarchical_microdata` with the fast versions. Users can also call
     `from ipumsfast import read_microdata, read_hierarchical_microdata` directly.
   - R: `library(ipumsfast)` (after or instead of `library(ipumsr)`) masks `read_ipums_micro` and
     `read_ipums_micro_list` through normal R attach order. Calls written as `ipumsr::read_ipums_micro()`
     keep using the official function.

## Non-goals (v1)

- Chunked / yield readers (`read_microdata_chunked`, `read_ipums_micro_chunked`, `_list_chunked`,
  `_yield`, `_list_yield`). Agreed with the author to do these later. They keep working via the
  official package because we do not touch them.
- CSV and parquet input. When the fast function is given a `.csv`/`.csv.gz`/`.parquet` file, it calls
  the official function unchanged.
- DDI (codebook) parsing. Each wrapper uses its official library's DDI parser
  (`ipumspy.readers.read_ipums_ddi`, `ipumsr::read_ipums_ddi`). Rust never reads XML.
- IPUMS API client, NHGIS / shapefile readers, anything else in ipumspy/ipumsr.
- Progress bars, thread-count options (Rayon's `RAYON_NUM_THREADS` is enough), polars output,
  narrower integer types, an `unpatch()`.
- Contributing upstream to IPUMS (possible later; not designed for now).

## Anti-goals (would make this a failure even if it "works")

- **Silently different data** from the official reader. A fast reader that returns a different number
  is worse than a slow one.
- Patching or replacing anything without the user explicitly opting in (no import-time side effects,
  no `.pth` startup hooks, no `assignInNamespace` in R — the last is also against CRAN policy).
- Requiring users to have Rust installed.
- Breaking or pinning down users' existing ipumspy / ipumsr installs.

## Architecture

One repository, three parts:

```
core/     Rust crate: fixed-width parsing engine (no Python/R knowledge)
python/   Python package (PyO3 + maturin), depends on ipumspy
r/        R package (extendr / rextendr), depends on ipumsr
```

### Rust core

Input: data file path, encoding, an optional row limit, and a column layout produced by the wrapper:
for each column, name, byte start (0-based), byte end (exclusive), target kind (64-bit int, 32-bit int,
double, string), implied decimal places. For hierarchical files also the record-type field position
and, per record type, which columns to read.

Behaviour:
- `.dat`: memory-map or read in large blocks, split into blocks at line boundaries, parse blocks in
  parallel on all cores, write values straight into typed column buffers with a validity mask.
- `.dat.gz`: decompress as a stream (single-threaded, fastest available zlib backend) and feed
  line-aligned blocks to the parallel parser.
- Hierarchical: one pass over the file; read each line's record-type field and parse only that record
  type's columns. Keep each record's original 0-based line number (Python needs it for the index).
- Handle `\n` and `\r\n`; treat columns beyond the end of a short line as missing.
- Single-byte encodings only (ISO-8859-1, which every example DDI from both libraries declares, plus
  ASCII / Windows-1252). Byte offsets and character offsets are identical there, so Python (ipumspy counts
  characters) and R (hipread counts bytes) agree. *My call:* if the DDI declares a multi-byte encoding
  such as UTF-8, both wrappers fall back to the official reader with a warning. The two official readers
  disagree in that case and we have no test file to check against.
  `shortcut: multi-byte encodings fall back, add when a real UTF-8 extract shows up.`
- What counts as missing is a per-wrapper setting passed to the core (see "Matching the official readers").
- Return the buffers in a form the wrappers can hand to pandas / R without a second full copy.

The internal API, crate choices (e.g. rayon, memchr, flate2 with zlib-rs, memmap2), block size, and the
strategy for sizing output arrays up front vs. growing them are the builder's call, subject to the
memory constraint above.

### Python package

- Requires Python ≥ 3.11 and pandas ≥ 2.2.3 (same as current ipumspy); depends on `ipumspy` and `pyarrow`.
- `read_microdata(ddi, filename=None, encoding=None, subset=None, dtype=None, **kwargs)` and
  `read_hierarchical_microdata(ddi, filename=None, encoding=None, subset=None, dtype=None, as_dict=True, **kwargs)`
  take an ipumspy `Codebook` exactly like the originals.
- Falls back to the official ipumspy function (with a warning that it will be slow) when given anything
  the fast path does not handle: CSV/parquet files, an already-open file object instead of a path,
  `**kwargs` other than `nrows`, or a multi-byte file encoding.
- Numbers are handed to pandas without copying (e.g. numpy arrays wrapped in pandas nullable arrays);
  strings go through Arrow.

### R package

- Requires R ≥ 4.1 (same as ipumsr). `Depends: ipumsr`, so `library(ipumsfast)` attaches ipumsr
  first and our two functions mask its two.
- `read_ipums_micro(ddi, vars = NULL, n_max = Inf, data_file = NULL, verbose = TRUE, var_attrs = c("val_labels", "var_label", "var_desc"), lower_vars = FALSE)`
  and `read_ipums_micro_list(...)` with the same arguments.
- Uses exported ipumsr functions where they exist (`read_ipums_ddi`, `set_ipums_var_attributes`,
  `ipums_conditions`). Small internal ipumsr helpers it needs (variable filtering with tidyselect,
  rectype list naming, the conditions message) are re-implemented in our package. Do **not** use `ipumsr:::`
  (CRAN flags it).
- CSV input, or a multi-byte file encoding, calls `ipumsr::read_ipums_micro` /
  `ipumsr::read_ipums_micro_list` unchanged.

## Matching the official readers

The rule: for every supported call, our output must equal the official output. The tests in the
"Testing" section decide what equality means.
Known behaviour to reproduce, from reading the sources (ipumspy `main` and ipumsr `main` as of 2026-12-01):

**Python (ipumspy)**
- Column types: numeric DDI vars with no implied decimals → `Int64` (nullable). If the data in such a
  column is not all integers, ipumspy falls back to `Float64` (nullable) for that column. This is
  decided from the data (`readers.py:34`, `_fix_float_dtypes`). Numeric vars with implied decimals
  (`dcml > 0`) → `float64`, value = integer / 10^dcml. Character vars → string dtype.
- Note: ipumspy's intended "continuous and wider than 10 → float" rule never runs because of a bug
  (`ddi.py:136` uses `==` instead of `=`). Reproduce the *observed* result, i.e. the data-based fallback above.
- `read_fwf` trims whitespace, so blank fields become missing and strings are trimmed.
- Missing values: `read_fwf` also applies pandas' default NA tokens (`"NA"`, `"N/A"`, `"null"`, `"nan"`,
  `"<NA>"`, `"None"`, etc.), even in character columns. Reproduce pandas' default list exactly in the
  Python path, taken from the installed pandas at runtime if it is exposed, otherwise copied.
- `subset` keeps DDI order, not the order in the subset list. A user-supplied `dtype` is applied on top,
  as in each ipumspy path (rectangular and hierarchical handle it slightly differently; follow the source).
- `nrows` means the first N lines of the file. In the hierarchical reader those N lines are then
  split by record type, as ipumspy does.
- Data file resolution, as in `fileutils.data_opener`: default to the DDI's `fileName` (relative to the
  working directory); if the path doesn't exist, try adding or removing `.gz`.
- Rectangular result has a default `RangeIndex`.
- Hierarchical (`read_hierarchical_microdata`):
  - If `subset` is given, the record-type id var and key var are appended to the caller's list
    *in place*, with a warning. ipumspy does this, and reproducing it is one line.
  - For each record type in the DDI: columns = "common" vars (whose `rectype` attribute lists every
    record type) + vars whose `rectype` equals that record type, in DDI order. Record types with no
    vars of their own are skipped.
  - Rows are those whose record-type field equals that type. The index is the original 0-based line number.
  - Types are decided per record type, from that record type's rows only.
  - `as_dict=False`: all record-type frames concatenated and sorted back into original file order.
  - Reproduce which columns appear exactly, including quirks (e.g. a var tagged with some but not all
    record types appears in no frame).

**R (ipumsr / hipread)**
- Column types (decided by `read_ipums_ddi`, not by us): numeric + discrete + width < 10 → R integer;
  other numeric → double (divided by 10^implied decimals); character → character.
- The bar is `expect_identical` against ipumsr: same class, column order, attributes, and `NA` fill as the
  tibble hipread builds. Build the R object to match that, not just the values.
- `n_max` counts non-blank lines with a known record type, across all record types, before the list
  reader splits them (hipread's `read_full.cpp`). For IPUMS files that is the same as "lines".
- Data file resolution as in ipumsr: default to the DDI's `file_path` + `file_name`; same existence checks
  and error message.
- `read_ipums_micro` on hierarchical data: one tibble, one row per record in file order, vars that do not
  apply to a record type are `NA` in those rows; the record-type var is always included.
- `read_ipums_micro_list`: named list of tibbles, one per record type; key vars always added; list names
  relabelled from the record-type value labels (e.g. `HOUSEHOLD`, `PERSON`) as ipumsr does.
- Rectangular data passed to `read_ipums_micro_list` errors as in ipumsr.
- `vars` (tidyselect), `n_max`, `data_file`, `verbose`, `var_attrs`, `lower_vars` behave as in ipumsr,
  including its messages and errors.
- `hipread`'s handling of whitespace and blank fields (trimming, `NA`) must be matched; check it against
  hipread's output on the test files rather than assuming. Where ipumspy and hipread disagree (e.g. NA
  tokens), each wrapper follows its own official library. The core takes the rule as a parameter.

**Supported upstream versions (my call)**
- Lower bound: the current PyPI release of ipumspy and the current CRAN release of ipumsr at build time,
  declared as dependency minimums. No upper bound. CI runs the equality tests against the latest
  releases, so upstream changes to the internals we read (`desc.shift`, `desc.rectype`,
  `file_description.rectypes`, `rectype_idvar`/`rectype_keyvar`, ipumsr's `var_info` columns) show up as
  test failures.

**`patch()` limit (already discussed with the author)**
- Code that ran `from ipumspy.readers import read_microdata` before `patch()` keeps the old function.
  This is accepted. Document it in the README and don't try to rebind other references.

**Deliberate deviations (my calls, documented in each package's README)**
- Python string columns use Arrow-backed storage (`pd.StringDtype("pyarrow")`) instead of the default
  Python-object storage. One Python object per cell is what made ipumspy run out of memory.
  Values are the same; only the storage differs.
- A blank field in a column with implied decimals becomes missing (`NaN`). ipumspy either turns it into
  0 or raises, depending on the exception pandas throws. In practice IPUMS files rarely have such blanks.

## Testing

- **Equality tests** against the official readers on IPUMS's own example extracts, copied into our
  repo with attribution (both are MPL-2.0):
  - ipumspy `tests/fixtures/`: `cps_00006`, `cps_00361`, `cps_00421`, `atus_00034`, `atus_00035`,
    `meps_00019`, `meps_00045`, `usa_00172` (`.xml` + `.dat.gz`), covering rectangular and hierarchical.
  - ipumsr `inst/extdata/`: `cps_00097`, `cps_00157`, `cps_00160` (rectangular), `cps_00159` (hierarchical).
  - Hierarchical overall: `atus_00035`, `cps_00421`, `meps_00045`, `cps_00159`; the other eight are rectangular.
  - Python: `pandas.testing.assert_frame_equal` against ipumspy (string columns compared by value,
    given the deliberate storage deviation). R: `testthat::expect_identical` against ipumsr,
    attributes included.
  - Run each test on both the `.dat.gz` and an unzipped `.dat` copy.
- **Rust unit tests** for the parser edge cases: `\r\n`, short lines, blank fields, implied decimals,
  multi-byte encodings, block boundaries falling mid-file.
- **Benchmark**: a script that builds a ~10GB synthetic extract by repeating rows of a real fixture
  (rectangular and hierarchical), then times our reader vs. the official one and records peak memory.
  The ~1 minute target is checked with this on the author's machine.

## Packaging and release

- License: MPL-2.0, matching ipumspy and ipumsr (my call; we port their logic and copy their fixtures).
- Python: maturin, abi3 wheels for Python ≥ 3.11 built in GitHub Actions for Windows x64,
  macOS arm64 + x64, Linux x64 + aarch64.
- R: source package with Rust dependencies vendored, following CRAN's Rust policy and the extendr
  guidance. Publish to r-universe first for easy binaries, then CRAN.
- Actually publishing to PyPI / CRAN / r-universe is done by the author, not the builder.

## Left to the builder

- Rust internals: API between core and wrappers, crates, parallel strategy, buffer sizing.
- How the Python and R wrappers receive buffers without a second full copy.
- Repo tooling (CI layout, lint, formatting).

## Before first publish

- Confirm `ipumsfast` is still free on PyPI and CRAN. Make the README say plainly that this is a
  community package, not an official IPUMS one.
