"""Turn `_core.read` payloads into pandas arrays and frames without copying the column data."""

import pandas as pd
import pyarrow as pa


def to_array(payload):
    kind = payload[0]
    if kind == "int64":
        return pd.arrays.IntegerArray(payload[1], payload[2])
    if kind == "nullable_float64":
        return pd.arrays.FloatingArray(payload[1], payload[2])
    if kind == "float64":
        return payload[1]
    if kind == "str":
        _, offsets, data, bitmap, null_count = payload
        validity = None if bitmap is None else pa.py_buffer(bitmap)
        arr = pa.LargeStringArray.from_buffers(
            len(offsets) - 1, pa.py_buffer(offsets), pa.py_buffer(data), validity, null_count
        )
        return pd.arrays.ArrowStringArray(arr)
    raise ValueError(f"column kind {kind!r} is not supported in Python (int32 is R-only)")


def to_frame(table, names):
    row_numbers, columns = table
    # the index ipumspy's row filter gives: pandas' own take on a default RangeIndex (pandas >= 3 keeps a
    # RangeIndex where the rows are evenly spaced, e.g. none or one); any stop past the last row will do
    index = None if row_numbers is None else pd.RangeIndex(1 << 62).take(row_numbers.view("int64"))
    # copy=False: a dict input is otherwise copied and same-dtype numpy columns consolidated
    return pd.DataFrame(
        {name: to_array(c) for name, c in zip(names, columns, strict=True)}, index=index, copy=False
    )
