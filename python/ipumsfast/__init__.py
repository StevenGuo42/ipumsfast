"""Fast drop-in replacements for ipumspy's fixed-width microdata readers."""

import pandas as pd
from ipumspy import readers
from pandas.api.types import pandas_dtype

from . import _core
from ._frames import to_frame
from ._layout import PY_NA_TOKENS, kind_for, resolve_data_path

__all__ = ["read_microdata"]

# captured at import so the fallbacks still reach ipumspy after patch() replaces these
_ORIG = {
    "read_microdata": readers.read_microdata,
    "read_hierarchical_microdata": readers.read_hierarchical_microdata,
}


def read_microdata(ddi, filename=None, encoding=None, subset=None, dtype=None, **kwargs):
    """`ipumspy.readers.read_microdata` for .dat/.dat.gz files, read in parallel.

    Same arguments and result, except that string columns without a user dtype are
    `pd.StringDtype("pyarrow")`.
    """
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
            df[col] = df[col].astype(t)
    return df
