"""Fast drop-in replacements for ipumspy's fixed-width microdata readers."""

import io
import warnings
from pathlib import Path

import numpy as np
import pandas as pd
from ipumspy import readers
from pandas.api.types import pandas_dtype

from . import _core
from ._frames import row_index, to_frame
from ._layout import PY_NA_TOKENS, encoding_supported, kind_for, rectype_descs, resolve_data_path

__all__ = ["read_microdata", "read_hierarchical_microdata", "patch", "FallbackWarning"]

# captured at import so the fallbacks still reach ipumspy after patch() replaces these
_ORIG = {
    "read_microdata": readers.read_microdata,
    "read_hierarchical_microdata": readers.read_hierarchical_microdata,
}


class FallbackWarning(UserWarning):
    """The input is not supported by ipumsfast, so ipumspy's own reader was used."""


def patch():
    """Make `ipumspy.readers.read_microdata` and `read_hierarchical_microdata` these functions."""
    readers.read_microdata = read_microdata
    readers.read_hierarchical_microdata = read_hierarchical_microdata


def _fallback(name, args, ddi, filename, encoding, kwargs):
    """If the input is unsupported: warn and return ipumspy's result for `args`; else the sentinel None-tuple."""
    if isinstance(filename, io.IOBase):
        reason = "an open file object was passed"
    elif {".csv", ".parquet"} & set(Path(filename or ddi.file_description.filename).suffixes):
        reason = "csv and parquet files are not supported"
    elif set(kwargs) - {"nrows"}:
        reason = f"unsupported argument(s) {sorted(set(kwargs) - {'nrows'})}"
    elif not encoding_supported(encoding or ddi.file_description.encoding):
        reason = f"encoding {encoding or ddi.file_description.encoding!r} is not a supported single-byte encoding"
    else:
        return None
    warnings.warn(
        f"ipumsfast: {reason}; using ipumspy's reader instead (this can be slow for large files)",
        FallbackWarning, stacklevel=3,
    )
    return (_ORIG[name](*args, **kwargs),)


def read_microdata(ddi, filename=None, encoding=None, subset=None, dtype=None, **kwargs):
    """`ipumspy.readers.read_microdata` for .dat/.dat.gz files, read in parallel.

    Same arguments and result, except that string columns without a user dtype are
    `pd.StringDtype("pyarrow")`.
    """
    if fb := _fallback("read_microdata", (ddi, filename, encoding, subset, dtype), ddi, filename, encoding, kwargs):
        return fb[0]
    if ddi.file_description.structure == "hierarchical":
        return _ORIG["read_microdata"](ddi, filename, encoding, subset, dtype, **kwargs)
    descs = [d for d in ddi.data_description if subset is None or d.name in subset]
    # ruling R9: a user dtype is cast from what ipumspy casts from (text, or floats after implied
    # decimals); a user Int64 is ipumspy's int-else-float rule, which int64_or_float already is
    columns = []
    for d in descs:
        text = dtype is not None and not d.shift and dtype[d.name] != pd.Int64Dtype()
        columns.append((d.name, d.start, d.end, "str" if text else kind_for(d), d.shift or 0))
    tables, _ = _core.read(
        resolve_data_path(ddi, filename), columns, rectype_field=None, record_types=[], shape="tables",
        na_tokens=PY_NA_TOKENS, short_line="missing", bad_value="error", trim_rectype=True,
        max_rows=kwargs.get("nrows"),
    )
    df = to_frame(tables[0], [d.name for d in descs])

    if dtype is None:
        return df  # string columns stay Arrow-backed: the documented deviation
    # ported from ipumspy.readers._fix_float_dtypes (MPL-2.0); like it, updates the caller's dtype dict
    for col in df.columns:
        if dtype[col] == pd.Int64Dtype() and df[col].dtype != pd.Int64Dtype():
            if df[col].dtype == pd.Float64Dtype():  # the core read non-integer text (Float64 -> Int64 would truncate)
                dtype[col] = pd.Float64Dtype()
                continue
            try:  # floats after implied decimals, or text: pandas' checked cast, as in ipumspy
                df[col] = df[col].astype(pd.Int64Dtype())
            except (TypeError, ValueError):
                dtype[col] = pd.Float64Dtype()
    # per column, so columns already of the wanted dtype are never copied (pandas < 3 astype copies)
    for col, t in dtype.items():
        if df[col].dtype != pandas_dtype(t):
            df[col] = _cast(df[col], t)
    return df


def read_hierarchical_microdata(ddi, filename=None, encoding=None, subset=None, dtype=None, as_dict=True, **kwargs):
    """`ipumspy.readers.read_hierarchical_microdata` for .dat/.dat.gz files, read in parallel.

    Same arguments and result, except that string columns without a user dtype are
    `pd.StringDtype("pyarrow")`.
    """
    if fb := _fallback(
        "read_hierarchical_microdata", (ddi, filename, encoding, subset, dtype, as_dict), ddi, filename, encoding, kwargs
    ):
        return fb[0]
    fd = ddi.file_description
    if fd.structure == "rectangular":
        return _ORIG["read_hierarchical_microdata"](ddi, filename, encoding, subset, dtype, as_dict, **kwargs)
    if subset is not None:  # ported from ipumspy (MPL-2.0): the caller's list gains these, in place
        for var in (fd.rectype_idvar, fd.rectype_keyvar):
            if var not in subset:
                subset.append(var)
                warnings.warn(
                    f"{var} is required to read hierarchical microdata; this variable has been added to the `subset`."
                )
    rts = rectype_descs(ddi, [d for d in ddi.data_description if subset is None or d.name in subset])
    if not rts:  # only common vars: ipumspy reads nothing, and pd.concat([]) raises
        return {} if as_dict else pd.concat([])
    descs = list({d.name: d for ds in rts.values() for d in ds}.values())  # first appearance: pd.concat's order
    names = [d.name for d in descs]
    # with a user dtype ipumspy casts from text; an Int64 is tried on the core's ints (see the casts below)
    columns = []
    for d in descs:
        text = dtype is not None and not d.shift and dtype.get(d.name) != pd.Int64Dtype()
        columns.append((d.name, d.start, d.end, "str" if text else kind_for(d), d.shift or 0))
    idvar = next(d for d in ddi.data_description if d.name == fd.rectype_idvar)
    long = not as_dict and dtype is None
    tables, _ = _core.read(
        resolve_data_path(ddi, filename), columns, rectype_field=(idvar.start, idvar.end),
        record_types=[(rt, [names.index(d.name) for d in ds]) for rt, ds in rts.items()],
        shape="long" if long else "tables",
        na_tokens=PY_NA_TOKENS, short_line="missing", bad_value="error", trim_rectype=True,
        max_rows=kwargs.get("nrows"),
    )
    if long:
        rows, cols = tables[0]
        df = to_frame((None, cols), names)
        rows, rt, order = rows.view("int64"), df[fd.rectype_idvar], list(rts)
        # ipumspy concatenates its frames in record-type order, then sorts: pandas >= 3 keeps a RangeIndex only if
        # the rows are evenly spaced and each record type's rows are one block in that order
        df.index = pd.Index(rows)
        # one frame, or only empty ones: their filtered index, as row_index gives it.
        # shortcut: as in row_index, lines of record types not read (skipped or unknown) aren't counted, so on
        # pandas < 3 a file with lines but none of a record type read gets RangeIndex(0) where ipumspy has
        # Index([]); have the core count lines if needed
        if len(rts) == 1 or not len(rows):
            df.index = row_index(rows, len(rows))
        elif _blocks_in_order(rt.iloc[:1000], order):  # the prefix rules out the usual interleaved file cheaply
            taken = pd.RangeIndex(1 << 62).take(rows)
            if isinstance(taken, pd.RangeIndex) and _blocks_in_order(rt, order):
                df.index = taken
        return df
    total = sum(len(rows) for rows, _ in tables)  # the lines ipumspy filters each record type's rows from
    frames = {rt: to_frame(t, [d.name for d in ds], total) for (rt, ds), t in zip(rts.items(), tables, strict=True)}

    if dtype is not None:  # ported from ipumspy (MPL-2.0): per record type, cast from text; vars not in dtype stay text
        for df in frames.values():
            for col in df.columns:
                t = pandas_dtype(dtype.get(col, pd.StringDtype()))
                if df[col].dtype != t:
                    # floats go via their text: implied decimals ("1475.59"), or non-integer data under Int64 (raises)
                    src = df[col].astype(pd.StringDtype()) if df[col].dtype.kind == "f" else df[col]
                    df[col] = _cast(src, t)
    return frames if as_dict else pd.concat(frames.values()).sort_index()


def _cast(s, t):
    """`s.astype(t)` from ipumspy's text: pd.StringDtype() (python storage before pandas 3), which a category keeps."""
    if s.dtype == pd.StringDtype("pyarrow") and isinstance(pandas_dtype(t), pd.CategoricalDtype):
        s = s.astype(pd.StringDtype())
    return s.astype(t)


def _blocks_in_order(rectype, rts):
    """Whether each record type's rows are one block, blocks in `rts` order (or single rows in reverse order)."""
    # the codes the core matched, cast like the column (a numeric RECTYPE's "01" is 1, which str() can't give back)
    d = np.diff(pd.Index(pd.array(rts, dtype=pd.StringDtype()).astype(rectype.dtype)).get_indexer(rectype))
    return bool((d >= 0).all() or (d < 0).all())
