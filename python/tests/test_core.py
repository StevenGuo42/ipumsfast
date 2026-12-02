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


def stream_args(path, columns=BASE, max_rows=None):
    return (str(path), columns, None, [], "tables", NA_TOKENS, "missing", "error", False, max_rows)


def test_stream_batches_concatenate_to_read():
    from conftest import fixture_paths

    _, data = fixture_paths("cps_00006", "dat")
    cols = [("A", 0, 4, "int64_or_float", 0), ("B", 4, 12, "int64_or_float", 0), ("C", 12, 20, "float64", 0), ("S", 20, 25, "str", 0)]
    tables, _ = _core.read(str(data), cols, None, [], "tables", NA_TOKENS, "missing", "error", False, None)
    expected = to_frame(tables[0], ["A", "B", "C", "S"], None)
    stream = _core.Stream(*stream_args(data, cols))
    frames = []
    while (b := stream.next_batch(7)) is not None:
        tabs, _, lines = b
        frame = to_frame(tabs[0], ["A", "B", "C", "S"], None)
        assert lines == len(frame)
        frames.append(frame)
    assert len(frames) > 1
    pd.testing.assert_frame_equal(pd.concat(frames, ignore_index=True), expected)


def test_stream_close_is_idempotent(tmp_path):
    stream = _core.Stream(*stream_args(write(tmp_path, "0001  1.0abc\n")))
    stream.close()
    stream.close()
    with pytest.raises(ValueError, match="stream is closed"):
        stream.next_batch(1)


def test_stream_ctrl_c(tmp_path):
    digits = bytes(48 + b % 10 for b in range(256))
    raw = os.urandom(1_000_000).translate(digits)
    member = gzip.compress(b"".join(raw[i : i + 100] + b"\n" for i in range(0, 999_900, 101)), 1)
    path = tmp_path / "big.dat.gz"
    try:
        with open(path, "wb") as f:
            for _ in range(600):
                f.write(member)
        stream = _core.Stream(*stream_args(path))
        fired = []
        timer = threading.Timer(0.3, lambda: (fired.append(time.perf_counter()), _thread.interrupt_main()))
        timer.start()
        try:
            with pytest.raises(KeyboardInterrupt):
                stream.next_batch(10**12)
        finally:
            timer.cancel()
            timer.join()
        assert time.perf_counter() - fired[0] < 1.0
        with pytest.raises(ValueError, match="stream is closed"):
            stream.next_batch(1)
    finally:
        path.unlink()


def big_file(tmp_path):
    digits = bytes(48 + b % 10 for b in range(256))
    raw = os.urandom(1_000_000).translate(digits)
    member = gzip.compress(b"".join(raw[i : i + 100] + b"\n" for i in range(0, 999_900, 101)), 1)
    path = tmp_path / "big.dat.gz"
    with open(path, "wb") as f:
        for _ in range(600):
            f.write(member)
    return path


def test_close_from_another_thread_during_next_batch(tmp_path):
    import psutil

    path = big_file(tmp_path)
    try:
        stream = _core.Stream(*stream_args(path))
        threading.Timer(0.3, stream.close).start()
        start = time.perf_counter()
        with pytest.raises((ValueError, KeyboardInterrupt)):
            stream.next_batch(10**12)
        assert time.perf_counter() - start < 2.0
        with pytest.raises(ValueError, match="stream is closed"):
            stream.next_batch(1)
        assert not [f for f in psutil.Process().open_files() if f.path.endswith("big.dat.gz")]
    finally:
        path.unlink()


def test_concurrent_next_batch_is_busy(tmp_path):
    path = big_file(tmp_path)
    try:
        stream = _core.Stream(*stream_args(path))
        t = threading.Thread(target=lambda: pytest.raises(ValueError, stream.next_batch, 10**12))
        t.start()
        time.sleep(0.3)
        try:
            with pytest.raises(RuntimeError, match="stream is busy"):
                stream.next_batch(1)
        finally:
            stream.close()
            t.join()
    finally:
        path.unlink()


def test_exit_with_open_stream(tmp_path):
    import subprocess
    import sys

    path = write(tmp_path, "0001  1.0abc\n" * 20000)  # many 4096-byte chunks: the reader blocks on a full channel
    code = (
        "from ipumsfast import _core\n"
        f"s = _core.Stream({str(path)!r}, {BASE!r}, None, [], 'tables', {NA_TOKENS!r}, 'missing', 'error', False, None)\n"
        "assert s.next_batch(10) is not None\n"
    )
    env = {**os.environ, "IPUMSFAST_CHUNK_BYTES": "4096"}
    assert subprocess.run([sys.executable, "-c", code], timeout=30, env=env).returncode == 0
