# ipumsfast

A faster, drop-in replacement for the IPUMS fixed-width readers in [ipumspy](https://github.com/ipums/ipumspy):
`readers.read_microdata` and `readers.read_hierarchical_microdata`. It reads `.dat` and `.dat.gz` files in parallel.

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
from ipumsfast import read_microdata, read_hierarchical_microdata
```

or patch ipumspy, so code that calls `ipumspy.readers.read_microdata` gets the fast reader:

```python
import ipumsfast; ipumsfast.patch()
```

Importing `ipumsfast` alone changes nothing. `patch()` can be called more than once.
Code that did `from ipumspy.readers import read_microdata` before `patch()` keeps the old function.

## What falls back to ipumspy

These inputs are passed unchanged to ipumspy's own reader, with a `FallbackWarning`:

- `.csv` and `.parquet` files
- open file objects as `filename`
- any keyword argument other than `nrows`
- encodings that are not single-byte (for example UTF-8)

## Differences from ipumspy

- String columns without a `dtype` you gave are Arrow-backed (`pd.StringDtype("pyarrow")`).
- A blank field in a column with implied decimals is NaN, where ipumspy gives 0 or raises.
- UTF-8 and other multi-byte encodings fall back instead of being read by ipumsfast.
