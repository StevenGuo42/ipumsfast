import contextlib
import copy
import gc
import gzip
import os
import shutil
from itertools import islice, zip_longest

import numpy as np
import pandas as pd
import psutil
import pytest
from conftest import RECT, TESTDATA, assert_same_frame, assert_same_outcome, ddi_and_data, official
from ipumspy import readers

import ipumsfast


def chunk_dict(gen, limit=None):
    """{i: chunk} for the first `limit` chunks (all if None), then close `gen`; assert_same_frame compares these
    chunk by chunk, and their count."""
    try:
        return dict(enumerate(islice(gen, limit)))
    finally:
        gen.close()


def assert_same_error(ours, theirs):
    """Both zero-argument calls raise the same exception type and message."""
    with pytest.raises(Exception) as expected:
        theirs()
    with pytest.raises(type(expected.value)) as actual:
        ours()
    assert str(actual.value) == str(expected.value)


@pytest.mark.parametrize("name", RECT)
@pytest.mark.parametrize("form", ["gz", "dat"])
@pytest.mark.parametrize("chunksize", [1, 7, 1000, 10**9])
def test_chunks_equal_ipumspy(name, form, chunksize):
    ddi, data = ddi_and_data(name, form)
    limit = 50 if chunksize < 1000 else None
    expected = official(lambda: chunk_dict(readers.read_microdata_chunked(ddi, data, chunksize=chunksize), limit))
    assert_same_frame(chunk_dict(ipumsfast.read_microdata_chunked(ddi, data, chunksize=chunksize), limit), expected)


def test_chunksize_none_equals_ipumspy():
    ddi, data = ddi_and_data("cps_00006")
    expected = chunk_dict(readers.read_microdata_chunked(ddi, data))
    assert len(expected) == 1  # pandas, 2.2 and 3: the whole file as one chunk
    assert_same_frame(chunk_dict(ipumsfast.read_microdata_chunked(ddi, data)), expected)


@pytest.mark.parametrize("nrows", [None, 0, 5])
def test_chunksize_none_is_one_full_read(monkeypatch, nrows):
    # read as read_microdata reads (parsing while reading), not as one stream batch holding the whole raw file
    monkeypatch.setattr(ipumsfast._core, "Stream", None)
    ddi, data = ddi_and_data("cps_00006")
    kwargs = {} if nrows is None else {"nrows": nrows}
    expected = {} if nrows == 0 else {0: ipumsfast.read_microdata(ddi, data, **kwargs)}  # nrows=0: no chunk
    assert_same_frame(chunk_dict(ipumsfast.read_microdata_chunked(ddi, data, **kwargs)), expected)


@pytest.mark.parametrize("nrows", [0, 1, 10, 2500])
def test_nrows_with_chunks(nrows):
    ddi, data = ddi_and_data("cps_00006")
    expected = chunk_dict(readers.read_microdata_chunked(ddi, data, chunksize=1000, nrows=nrows))
    assert_same_frame(chunk_dict(ipumsfast.read_microdata_chunked(ddi, data, chunksize=1000, nrows=nrows)), expected)


@pytest.mark.parametrize("kwargs", [{}, {"chunksize": 3}, {"chunksize": 3, "nrows": 0}])
@pytest.mark.parametrize("user_dtype", [False, True])
def test_empty_file_chunks(tmp_path, kwargs, user_dtype):
    # pandas yields its first chunk even when empty (none when nrows=0)
    ddi, _ = ddi_and_data("cps_00006")
    data = tmp_path / "empty.dat"
    data.write_bytes(b"")
    dtype = lambda: ddi.get_all_types(type_format="pandas_type") if user_dtype else None  # noqa: E731
    expected = chunk_dict(readers.read_microdata_chunked(ddi, data, dtype=dtype(), **kwargs))
    assert_same_frame(chunk_dict(ipumsfast.read_microdata_chunked(ddi, data, dtype=dtype(), **kwargs)), expected)


@pytest.mark.parametrize("chunksize", [7, 10])
def test_bad_value_names_file_line(tmp_path, chunksize):
    # a letter in a numeric column on line 25: ipumspy's (pandas') message names no line; ours names the file's
    # line, as read_microdata's does, not the line within the chunk
    ddi, gz = ddi_and_data("cps_00006")
    col = next(d for d in ddi.data_description if d.vartype in ("numeric", "integer") and not d.shift
               and d.end - d.start >= 2)
    lines = gzip.decompress(gz.read_bytes()).decode("latin-1").splitlines(keepends=True)[:40]
    lines[24] = lines[24][: col.start] + "ab".rjust(col.end - col.start) + lines[24][col.end :]
    data = tmp_path / "bad.dat"
    data.write_text("".join(lines), encoding="latin-1", newline="")
    with pytest.raises(ValueError, match=r" on line 25$") as full:
        ipumsfast.read_microdata(ddi, data)
    with pytest.raises(ValueError) as chunked:
        list(ipumsfast.read_microdata_chunked(ddi, data, chunksize=chunksize))
    assert str(chunked.value) == str(full.value)


@pytest.mark.parametrize("chunksize", [0, -1, 1.5, "a"])
def test_invalid_chunksize_matches(chunksize):
    ddi, data = ddi_and_data("cps_00006")
    ours = lambda: next(ipumsfast.read_microdata_chunked(ddi, data, chunksize=chunksize))  # noqa: E731
    theirs = lambda: next(readers.read_microdata_chunked(ddi, data, chunksize=chunksize))  # noqa: E731
    assert_same_outcome(ours, theirs)
    assert_same_error(ours, theirs)  # pandas' own message


@pytest.mark.parametrize("chunksize", [1, 2])
@pytest.mark.parametrize("user_dtype", [False, True])
def test_float_sticks_after_first_noninteger_chunk(tmp_path, chunksize, user_dtype):
    ddi, gz = ddi_and_data("cps_00006")
    col = next(d for d in ddi.data_description if d.vartype in ("numeric", "integer") and not d.shift
               and d.end - d.start >= 3)
    lines = gzip.decompress(gz.read_bytes()).decode("latin-1").splitlines(keepends=True)[:6]
    lines[2] = lines[2][: col.start] + "1.5".rjust(col.end - col.start) + lines[2][col.end :]
    data = tmp_path / "six.dat"
    data.write_text("".join(lines), encoding="latin-1", newline="")
    base = ddi.get_all_types(type_format="pandas_type") if user_dtype else None
    ours_dtype, theirs_dtype = copy.deepcopy(base), copy.deepcopy(base)
    expected = chunk_dict(readers.read_microdata_chunked(ddi, data, chunksize=chunksize, dtype=theirs_dtype))
    actual = chunk_dict(ipumsfast.read_microdata_chunked(ddi, data, chunksize=chunksize, dtype=ours_dtype))
    assert_same_frame(actual, expected)
    first_float = 2 // chunksize  # the chunk holding line 3
    assert [c[col.name].dtype for c in actual.values()] == (
        [pd.Int64Dtype()] * first_float + [pd.Float64Dtype()] * (len(actual) - first_float)
    )
    assert ours_dtype == theirs_dtype  # ipumspy turns the caller's Int64 into Float64, in place
    if user_dtype:
        assert ours_dtype[col.name] == pd.Float64Dtype()


def test_user_dtype_and_subset_per_chunk():
    ddi, data = ddi_and_data("cps_00006")
    subset = ["STATEFIP", "PERNUM", "INCTOT"]
    base = {"STATEFIP": str, "PERNUM": pd.Int64Dtype(), "INCTOT": np.float64}
    ours_dtype, theirs_dtype = copy.deepcopy(base), copy.deepcopy(base)
    expected = chunk_dict(readers.read_microdata_chunked(ddi, data, subset=subset, chunksize=1000, dtype=theirs_dtype))
    actual = chunk_dict(ipumsfast.read_microdata_chunked(ddi, data, subset=subset, chunksize=1000, dtype=ours_dtype))
    assert_same_frame(actual, expected)
    assert ours_dtype == theirs_dtype


@pytest.mark.parametrize("case", ["hierarchical", "csv", "file object", "kwarg"])
def test_fallbacks_warn_and_match(case):
    ddi, data = ddi_and_data("cps_00421" if case == "hierarchical" else "cps_00006", "dat")
    with contextlib.ExitStack() as files:

        def read(reader):  # fresh arguments per reader: each consumes its own file object
            filename = TESTDATA / "cps_00006.csv.gz" if case == "csv" else data
            if case == "file object":
                filename = files.enter_context(open(data))
            kwargs = {"skiprows": 1} if case == "kwarg" else {}
            return reader(ddi, filename, chunksize=1000, **kwargs)

        ours, theirs = read(ipumsfast.read_microdata_chunked), read(readers.read_microdata_chunked)
        with pytest.warns(ipumsfast.FallbackWarning):  # at the first next(), as everything in a generator
            assert_same_outcome(lambda: chunk_dict(ours), lambda: chunk_dict(theirs))


def test_patch_replaces_chunked(monkeypatch):
    for name in ("read_microdata", "read_hierarchical_microdata", "read_microdata_chunked"):
        monkeypatch.setattr(readers, name, getattr(readers, name))  # restored afterwards
    ipumsfast.patch()
    assert readers.read_microdata_chunked is ipumsfast.read_microdata_chunked
    ddi, _ = ddi_and_data("cps_00006")
    csv = TESTDATA / "cps_00006.csv.gz"
    with pytest.warns(ipumsfast.FallbackWarning):
        patched = chunk_dict(readers.read_microdata_chunked(ddi, csv, chunksize=1000))
    assert_same_frame(patched, chunk_dict(ipumsfast._ORIG["read_microdata_chunked"](ddi, csv, chunksize=1000)))


def test_missing_file_raises_at_first_next(tmp_path):
    ddi, _ = ddi_and_data("cps_00006")
    missing = tmp_path / "missing.dat"
    ours = ipumsfast.read_microdata_chunked(ddi, missing, chunksize=10)  # a generator: nothing runs yet
    theirs = readers.read_microdata_chunked(ddi, missing, chunksize=10)
    assert_same_outcome(lambda: next(ours), lambda: next(theirs))
    assert_same_error(
        lambda: next(ipumsfast.read_microdata_chunked(ddi, missing, chunksize=10)),
        lambda: next(readers.read_microdata_chunked(ddi, missing, chunksize=10)),
    )


def _open(path):
    return os.path.normcase(os.path.realpath(path)) in {
        os.path.normcase(os.path.realpath(f.path)) for f in psutil.Process().open_files()
    }


@pytest.mark.parametrize("how", ["close", "del"])
def test_close_releases_file(tmp_path, how, chunk_bytes):
    ddi, data = ddi_and_data("cps_00006", "dat")
    path = tmp_path / "cps_00006.dat"
    shutil.copy(data, path)
    gen = ipumsfast.read_microdata_chunked(ddi, path, chunksize=10)
    next(gen)
    if chunk_bytes:  # small raw chunks keep the file open mid-stream (default ones read this small file to its end)
        assert _open(path)
    if how == "close":
        gen.close()
    else:
        del gen
        gc.collect()
    assert not _open(path)
    os.remove(path)


def test_two_generators_interleaved():
    ddi, data = ddi_and_data("cps_00006")
    sizes = (1000, 700)  # different boundaries, so neither stream can borrow the other's position
    gens = [ipumsfast.read_microdata_chunked(ddi, data, chunksize=n) for n in sizes]
    pairs = list(zip_longest(*gens))  # next() on each in turn
    for i, n in enumerate(sizes):
        actual = dict(enumerate(p[i] for p in pairs if p[i] is not None))
        assert_same_frame(actual, chunk_dict(readers.read_microdata_chunked(ddi, data, chunksize=n)))
