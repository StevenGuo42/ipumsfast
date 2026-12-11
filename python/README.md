# ipumsfast

A faster, drop-in replacement for the IPUMS fixed-width readers in [ipumspy](https://github.com/ipums/ipumspy):
`readers.read_microdata`, `readers.read_hierarchical_microdata` and `readers.read_microdata_chunked`. It reads `.dat` and `.dat.gz` files in parallel.

This is a community package, not an official IPUMS one. See the
[IPUMS citation requirements](https://www.ipums.org/about/citation) for how to cite the data you read with it.

## Install

From PyPI (after release):

```
pip install ipumsfast
```

## Use

Either replace the import:

```python
from ipumsfast import read_microdata, read_hierarchical_microdata, read_microdata_chunked
```

or patch ipumspy, so code that calls `ipumspy.readers.read_microdata` gets the fast readers:

```python
import ipumsfast; ipumsfast.patch()
```

Importing `ipumsfast` alone changes nothing. `patch()` can be called more than once.
Code that did `from ipumspy.readers import read_microdata` before `patch()` keeps the old function.

## What falls back to ipumspy

These inputs are passed unchanged to ipumspy's own reader, with a `FallbackWarning`:

- `read_microdata_chunked` on a hierarchical DDI
- `.csv` and `.parquet` files
- open file objects as `filename`
- any keyword argument other than `nrows`
- encodings that are not single-byte (for example UTF-8)

## Differences from ipumspy

- String columns without a `dtype` you gave are Arrow-backed (`pd.StringDtype("pyarrow")`).
- A blank field in a column with implied decimals is NaN, where ipumspy gives 0 or raises.
- `read_microdata()` with a `subset` keeps a line whose selected fields are all blank, with those values
  missing. ipumspy drops the line, because pandas' `read_fwf` treats it as blank. For example, with
  `subset=["NAME"]` a line with a blank `NAME` is a row with `NAME` missing.
- Running out of memory during a read aborts the Python process, as Rust does on a failed allocation.
  ipumspy raises a `MemoryError`, which you can catch.
- UTF-8 and other multi-byte encodings fall back instead of being read by ipumsfast.
- Blank lines inside a data file count toward `chunksize` and `nrows` in pandas but not in ipumsfast (IPUMS
  extracts have none). This also applies to `read_microdata(nrows=...)`.
- On pandas 2.2.3, `read_microdata_chunked(chunksize=None, nrows=...)` makes ipumspy raise a pandas
  `TypeError`; ipumsfast returns one capped chunk (what pandas 3 does).
- `nrows=-1`, or a float `chunksize` <= -1.0, raises `OverflowError` where pandas yields nothing or odd chunks.

## Speed of `read_microdata_chunked`

Streaming a 10 GB rectangular `.dat` (164 million rows) in 100,000-row chunks takes 10.1-10.8 s, against
12.5-15.7 s for the full read and 408-424 s with ipumspy's chunked reader (40-42x faster). Peak memory is
0.56 GB on 1, 5 and 10 GB files: it reads a few 8 MB blocks ahead per CPU core and keeps only the current chunk,
which is 2.7x ipumspy's 0.21 GB. See [bench/RESULTS.md](https://github.com/StevenGuo42/ipumsfast/blob/main/bench/RESULTS.md).

## Citing

If ipumsfast helped your work, please cite it:

```bibtex
@Manual{ipumsfast,
  title = {{ipumsfast}: Fast Reader for {IPUMS} Microdata},
  author = {Hongrui Guo},
  year = {2026},
  url = {https://github.com/StevenGuo42/ipumsfast},
}
```

This doesn't replace citing the IPUMS data itself, as each extract's codebook asks (the codebook's
`ipums_conditions` in ipumspy).
