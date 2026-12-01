import _thread
import gzip
import os
import threading
import time

import numpy as np
import pandas as pd
import pytest

from ipumsfast import _core
from ipumsfast._frames import to_frame

NA_TOKENS = ["", "NA"]  # ruling R3: PY_NA_TOKENS arrives with Task 6
BASE = [("ID", 0, 4, "int64_or_float", 0), ("WT", 4, 9, "float64", 2), ("NAME", 9, 12, "str", 0)]
NAMES = ["ID", "WT", "NAME"]


def read(path, columns=BASE, rectype_field=None, record_types=(), shape="tables", bad_value="error"):
    return _core.read(
        str(path), columns, rectype_field, list(record_types), shape,
        NA_TOKENS, "missing", bad_value, False, None,
    )


def write(tmp_path, text, name="data.dat"):
    path = tmp_path / name
    path.write_bytes(text.encode())
    return path


def test_rectangular_payloads_convert_to_ipumspy_dtypes(tmp_path):
    tables, warnings = read(write(tmp_path, "001212345 bc\n000300011   \n"))
    assert warnings == []
    df = to_frame(tables[0], NAMES)
    assert df.dtypes.tolist() == [pd.Int64Dtype(), np.dtype("float64"), pd.StringDtype("pyarrow")]
    assert df["ID"].tolist() == [12, 3] and df["WT"].tolist() == [123.45, 0.11]
    assert df["NAME"].iloc[0] == "bc" and df["NAME"].isna().iloc[1]  # blank -> NA via "" token
    assert isinstance(df.index, pd.RangeIndex)


def test_decimal_in_int_column_gives_nullable_float(tmp_path):
    tables, _ = read(write(tmp_path, "001212345 bc\n 1.500011   \n"))
    df = to_frame(tables[0], NAMES)
    assert df["ID"].dtype == pd.Float64Dtype()
    assert df["ID"].tolist() == [12.0, 1.5]


def test_hierarchical_row_numbers_become_index(tmp_path):
    columns = [
        ("RECTYPE", 0, 1, "str", 0),
        ("SERIAL", 1, 4, "int64_or_float", 0),
        ("HHWT", 4, 8, "float64", 1),
        ("AGE", 4, 6, "int64_or_float", 0),
    ]
    path = write(tmp_path, "H0011234\nP00142\nP00117\nH0029999\nP00265\n")
    tables, _ = read(path, columns, (0, 1), [("H", [0, 1, 2]), ("P", [0, 1, 3])])
    households = to_frame(tables[0], ["RECTYPE", "SERIAL", "HHWT"])
    people = to_frame(tables[1], ["RECTYPE", "SERIAL", "AGE"])
    assert households.index.tolist() == [0, 3]
    assert people.index.tolist() == [1, 2, 4] and people.index.dtype == np.dtype("int64")
    assert people["AGE"].tolist() == [42, 17, 65]


def test_bad_value_raises_value_error(tmp_path):
    with pytest.raises(ValueError, match="WT"):
        read(write(tmp_path, "001212345 bc\n0003x0011   \n"))


def test_missing_file_raises_oserror(tmp_path):
    with pytest.raises(OSError):
        read(tmp_path / "missing.dat")


def test_ctrl_c_interrupts_read(tmp_path):
    # ~300 MB on disk, 600 MB of 100-digit lines: gzip makes the read take seconds without
    # gigabytes of output, and repeating one compressed member keeps generation instant
    digits = bytes(48 + b % 10 for b in range(256))
    raw = os.urandom(1_000_000).translate(digits)
    member = gzip.compress(b"".join(raw[i : i + 100] + b"\n" for i in range(0, 999_900, 101)), 1)
    path = tmp_path / "big.dat.gz"
    try:
        with open(path, "wb") as f:
            for _ in range(600):
                f.write(member)
        start = time.perf_counter()
        read(path)
        full = time.perf_counter() - start
        # the interrupt fires at full/10; cancelling must then fit in 0.4 * full, i.e. >= 0.2 s
        # here for one 100 ms signal tick plus one in-flight chunk (~40 ms measured)
        assert full > 0.5, f"uninterrupted read took only {full:.2f}s; file too small to test Ctrl-C"

        fired = []
        timer = threading.Timer(full / 10, lambda: (fired.append(time.perf_counter()), _thread.interrupt_main()))
        start = time.perf_counter()
        timer.start()
        try:
            with pytest.raises(KeyboardInterrupt):
                read(path)
        finally:
            timer.cancel()
            timer.join()
        end = time.perf_counter()
        assert end - fired[0] < 1.0  # requirement: Ctrl-C stops the read within about a second
        assert end - start < 0.5 * full  # proof the read was cancelled, not run to completion
    finally:
        path.unlink()
