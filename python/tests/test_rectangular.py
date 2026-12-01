import numpy as np
import pandas as pd
import pytest
from conftest import RECT, TESTDATA, assert_same_frame, assert_same_outcome, fixture_paths, official
from ipumspy import readers

import ipumsfast

# dtype dicts from ipumspy tests/test_readers.py, verbatim; factories because ipumspy updates the dict it is given
CPS_00361_PANDAS_TYPES = {  # test_read_microdata_custom_dtype
    "YEAR": pd.Int64Dtype(),
    "SERIAL": pd.Int64Dtype(),
    "MONTH": pd.Int64Dtype(),
    "HWTFINL": np.float64,
    "CPSID": pd.Int64Dtype(),
    "ASECFLAG": pd.Int64Dtype(),
    "STATEFIP": pd.Int64Dtype(),
    "HRSERSUF": pd.StringDtype(),
    "PERNUM": pd.Int64Dtype(),
    "WTFINL": np.float64,
    "CPSIDP": pd.Int64Dtype(),
    "AGE": pd.Int64Dtype(),
}
CPS_00361_PANDAS_TYPES_EFFICIENT = {  # test_read_microdata_custom_dtype
    "YEAR": np.float64,
    "SERIAL": np.float64,
    "MONTH": np.float64,
    "HWTFINL": np.float64,
    "CPSID": np.float64,
    "ASECFLAG": np.float64,
    "STATEFIP": np.float64,
    "HRSERSUF": pd.StringDtype(storage="pyarrow"),
    "PERNUM": np.float64,
    "WTFINL": np.float64,
    "CPSIDP": np.float64,
    "AGE": np.float64,
}
ATUS_00034_PANDAS_TYPES = {  # test_read_microdata_doubles_pandas (its expected result, used here as input)
    "YEAR": pd.Int64Dtype(),
    "CASEID": pd.Int64Dtype(),
    "SERIAL": pd.Int64Dtype(),
    "STATEFIP": pd.Int64Dtype(),
    "PERNUM": pd.Int64Dtype(),
    "LINENO": pd.Int64Dtype(),
    "WT06": pd.Float64Dtype(),
    "AGE": pd.Int64Dtype(),
    "SEX": pd.Int64Dtype(),
    "ACTIVITY": pd.Int64Dtype(),
    "START": pd.StringDtype(),
    "STOP": pd.StringDtype(),
    "BLS_PCARE": pd.Int64Dtype(),
}
DTYPE_CASES = [
    pytest.param("cps_00361", lambda ddi: dict(CPS_00361_PANDAS_TYPES), id="custom_dtype-pandas_types"),
    pytest.param("cps_00361", lambda ddi: dict(CPS_00361_PANDAS_TYPES_EFFICIENT), id="custom_dtype-efficient"),
    pytest.param("atus_00034", lambda ddi: ddi.get_all_types(type_format="numpy_type"), id="doubles_numpy"),
    pytest.param("atus_00034", lambda ddi: None, id="doubles_pandas-default"),
    pytest.param("atus_00034", lambda ddi: dict(ATUS_00034_PANDAS_TYPES), id="doubles_pandas-as-dtype"),
    pytest.param(
        "atus_00034",
        lambda ddi: ddi.get_all_types(type_format="pandas_type", string_pyarrow=True),
        id="doubles_other",
    ),
    # ruling R9: user dtypes are cast from ipumspy's source (text, or floats after implied decimals)
    pytest.param("atus_00034", lambda ddi: ddi.get_all_types(type_format="python_type"), id="python_type-raises"),
    pytest.param("atus_00034", lambda ddi: with_types(ddi, SEX="category"), id="category-from-text"),
    pytest.param("cps_00006", lambda ddi: with_types(ddi, HWTSUPP=object), id="object-of-floats"),
    pytest.param("atus_00034", lambda ddi: with_types(ddi, STATEFIP=str), id="str-keeps-leading-zeros"),
]


def with_types(ddi, **overrides):
    return {**ddi.get_all_types(type_format="pandas_type"), **overrides}


def ddi_and_data(name, form="gz"):
    xml, data = fixture_paths(name, form)
    return readers.read_ipums_ddi(xml), data


@pytest.mark.parametrize("name", RECT)
@pytest.mark.parametrize("form", ["gz", "dat"])
def test_matches_ipumspy(name, form):
    ddi, data = ddi_and_data(name, form)
    expected = official(readers.read_microdata, ddi, data)
    assert_same_frame(ipumsfast.read_microdata(ddi, data), expected)


def test_subset_keeps_ddi_order():
    ddi, data = ddi_and_data("cps_00006")
    subset = ["WTSUPP", "AGE", "HWTSUPP", "YEAR"]
    actual = ipumsfast.read_microdata(ddi, data, subset=subset)
    assert list(actual.columns) == [d.name for d in ddi.data_description if d.name in subset]
    assert_same_frame(actual, official(readers.read_microdata, ddi, data, subset=subset))


@pytest.mark.parametrize("nrows", [0, 10])
def test_nrows(nrows):
    ddi, data = ddi_and_data("cps_00006")
    expected = official(readers.read_microdata, ddi, data, nrows=nrows)
    assert_same_frame(ipumsfast.read_microdata(ddi, data, nrows=nrows), expected)


@pytest.mark.parametrize("name, make_dtype", DTYPE_CASES)
def test_custom_dtype_matches_ipumspy(name, make_dtype):
    ddi, data = ddi_and_data(name)
    expected_dtype, actual_dtype = make_dtype(ddi), make_dtype(ddi)
    assert_same_outcome(
        lambda: ipumsfast.read_microdata(ddi, data, dtype=actual_dtype),
        lambda: readers.read_microdata(ddi, data, dtype=expected_dtype),
    )
    assert actual_dtype == expected_dtype  # ipumspy turns a user Int64 into Float64 in the caller's dict


def test_crlf_fixture_matches_ipumspy():
    ddi, data = ddi_and_data("cps_00157", "crlf")
    assert b"\r\n" in data.read_bytes()[:1000]
    assert_same_frame(ipumsfast.read_microdata(ddi, data), official(readers.read_microdata, ddi, data))


def test_hierarchical_ddi_raises_like_ipumspy():
    ddi, data = ddi_and_data("cps_00421")
    with pytest.raises(NotImplementedError) as expected:
        readers.read_microdata(ddi, data)
    with pytest.raises(NotImplementedError) as actual:
        ipumsfast.read_microdata(ddi, data)
    assert str(actual.value) == str(expected.value)


@pytest.mark.parametrize("filename", ["missing.dat", "missing.dat.gz"])
def test_missing_file_message_matches_ipumspy(tmp_path, filename):
    ddi, _ = ddi_and_data("cps_00006")
    with pytest.raises(Exception) as expected:
        readers.read_microdata(ddi, tmp_path / filename)
    with pytest.raises(Exception) as actual:
        ipumsfast.read_microdata(ddi, tmp_path / filename)
    assert type(actual.value) is type(expected.value) and str(actual.value) == str(expected.value)


def test_default_filename_and_gz_toggle_match_ipumspy(monkeypatch):
    ddi, _ = ddi_and_data("cps_00006")
    monkeypatch.chdir(TESTDATA)  # the DDI names cps_00006.dat; only cps_00006.dat.gz exists
    assert_same_frame(ipumsfast.read_microdata(ddi), official(readers.read_microdata, ddi))


def test_truncated_gz_raises(tmp_path):
    ddi, data = ddi_and_data("cps_00006")
    raw = data.read_bytes()
    truncated = tmp_path / "cps_00006.dat.gz"
    truncated.write_bytes(raw[: len(raw) // 2])
    with pytest.raises((OSError, ValueError)):
        ipumsfast.read_microdata(ddi, truncated)


def test_cps_00006_known_values():
    # _assert_cps_000006 from ipumspy tests/test_readers.py
    ddi, data = ddi_and_data("cps_00006")
    data = ipumsfast.read_microdata(ddi, data)
    assert len(data) == 7668
    assert len(data.columns) == 8
    assert (data["YEAR"].iloc[:5] == 1962).all()
    assert (data["HWTSUPP"].iloc[:5] == np.array([1475.59, 1475.59, 1475.59, 1597.61, 1706.65])).all()
    int64, f = pd.Int64Dtype(), float
    assert (data.dtypes.values == np.array([int64, int64, f, int64, int64, int64, f, int64])).all()

