import dataclasses
import functools

import numpy as np
import pandas as pd
import pytest
from conftest import HIER, assert_same_frame, assert_same_outcome, ddi_and_data, official
from ipumspy import readers

import ipumsfast

# dtype factories (ipumspy would update a dict it is given, so each side gets its own)
DTYPE_CASES = [
    pytest.param("cps_00421", lambda ddi: ddi.get_all_types(type_format="pandas_type"), id="pandas_type"),
    pytest.param("cps_00421", lambda ddi: ddi.get_all_types(type_format="numpy_type"), id="numpy_type"),
    # ipumspy casts an implied-decimal var from the text of its floats here: "1475.59", not 1475.59
    pytest.param(
        "cps_00421",
        lambda ddi: {**ddi.get_all_types(type_format="pandas_type"), "HWTFINL": object},
        id="object-on-shift-column",
    ),
    # categories keep the string storage of the text ipumspy casts from (python before pandas 3)
    pytest.param(
        "cps_00421", lambda ddi: {**ddi.get_all_types(type_format="pandas_type"), "SEX": "category"}, id="category"
    ),
    # WT06 has non-integer data: the hierarchical path has no Float64 fallback, so Int64 raises
    pytest.param("atus_00035", lambda ddi: ddi.get_all_types(type_format="pandas_type"), id="int64-on-floats-raises"),
]


@functools.cache  # the official reader is slow (meps_00045 ~12 s) and doesn't depend on the chunk size
def expected_for(name, form, as_dict):
    ddi, data = ddi_and_data(name, form)
    return official(readers.read_hierarchical_microdata, ddi, data, as_dict=as_dict)


@pytest.mark.parametrize("name", HIER)
@pytest.mark.parametrize("form", ["gz", "dat"])
@pytest.mark.parametrize("as_dict", [True, False])
def test_matches_ipumspy(name, form, as_dict):
    ddi, data = ddi_and_data(name, form)
    expected = expected_for(name, form, as_dict)
    assert_same_frame(ipumsfast.read_hierarchical_microdata(ddi, data, as_dict=as_dict), expected)


@pytest.mark.parametrize("as_dict", [True, False])
def test_subset_is_extended_in_place_with_warnings(as_dict):
    ddi, data = ddi_and_data("cps_00421")
    ours, theirs = ["AGE"], ["AGE"]
    with pytest.warns(UserWarning) as ours_warned:
        actual = ipumsfast.read_hierarchical_microdata(ddi, data, subset=ours, as_dict=as_dict)
    with pytest.warns(UserWarning) as theirs_warned:
        expected = readers.read_hierarchical_microdata(ddi, data, subset=theirs, as_dict=as_dict)
    assert ours == theirs == ["AGE", "RECTYPE", "SERIAL"]
    assert [(w.category, str(w.message)) for w in ours_warned] == [(w.category, str(w.message)) for w in theirs_warned]
    assert [str(w.message) for w in ours_warned] == [
        "RECTYPE is required to read hierarchical microdata; this variable has been added to the `subset`.",
        "SERIAL is required to read hierarchical microdata; this variable has been added to the `subset`.",
    ]
    assert_same_frame(actual, expected)  # H has no vars of its own left, so only P is read


@pytest.mark.filterwarnings("ignore:SERIAL is required")
@pytest.mark.parametrize("as_dict", [True, False])
def test_no_record_type_left_matches_ipumspy(as_dict):
    ddi, data = ddi_and_data("cps_00421")  # only common vars: {} as a dict, pd.concat([]) raises as a frame
    assert_same_outcome(
        lambda: ipumsfast.read_hierarchical_microdata(ddi, data, subset=["RECTYPE", "YEAR"], as_dict=as_dict),
        lambda: readers.read_hierarchical_microdata(ddi, data, subset=["RECTYPE", "YEAR"], as_dict=as_dict),
    )


# small nrows hit pandas >= 3 keeping a RangeIndex: cps_00421 starts H H P P P (one block at 2, out of order
# at 3); atus_00035 starts 1 2 3 3, single rows in reverse of its record-type order 5 4 3 2 1 (up to 3)
@pytest.mark.parametrize("name", ["cps_00421", "atus_00035"])
@pytest.mark.parametrize("nrows", [0, 1, 2, 3, 4, 10])
@pytest.mark.parametrize("as_dict", [True, False])
def test_nrows(name, nrows, as_dict):
    ddi, data = ddi_and_data(name)
    expected = official(readers.read_hierarchical_microdata, ddi, data, as_dict=as_dict, nrows=nrows)
    assert_same_frame(ipumsfast.read_hierarchical_microdata(ddi, data, as_dict=as_dict, nrows=nrows), expected)


# nrows 1 reads one H line, so P is empty: the shortcut noted in row_index (no line count from the core)
NO_P_ROWS = pytest.mark.xfail(
    int(pd.__version__.split(".")[0]) < 3, strict=True,
    reason="shortcut: on pandas < 3 an empty P frame from lines read gets RangeIndex(0), ipumspy Index([])",
)


@pytest.mark.filterwarnings("ignore:.*is required to read hierarchical")
@pytest.mark.parametrize("form", ["gz", "dat"])
@pytest.mark.parametrize("nrows", [pytest.param(1, marks=NO_P_ROWS), 7, 10])
@pytest.mark.parametrize("as_dict", [True, False])
def test_nrows_counts_lines_of_record_types_not_read(form, nrows, as_dict):
    # nrows is pandas' first n non-blank lines: H lines count though only P is read (ruling R16)
    ddi, data = ddi_and_data("cps_00421", form)
    expected = official(readers.read_hierarchical_microdata, ddi, data, subset=["AGE"], as_dict=as_dict, nrows=nrows)
    actual = ipumsfast.read_hierarchical_microdata(ddi, data, subset=["AGE"], as_dict=as_dict, nrows=nrows)
    assert_same_frame(actual, expected)


def test_missing_float64_is_a_quiet_nan():
    # R's NA bit pattern is a signalling NaN, which numpy warns or raises on (ruling R17)
    ddi, data = ddi_and_data("cps_00421")
    col = ipumsfast.read_hierarchical_microdata(ddi, data, as_dict=False)["WTFINL"].to_numpy()
    assert col.dtype == np.float64
    missing = col[np.isnan(col)]
    assert len(missing) and (missing.view(np.uint64) == np.array([np.nan]).view(np.uint64)).all()
    with np.errstate(invalid="raise"):
        col * 2


@pytest.mark.parametrize("rectypes", [["01", "02", "01", "02"], ["01", "01", "02", "02"]], ids=["interleaved", "blocks"])
def test_zero_padded_numeric_record_types_match_ipumspy(tmp_path, rectypes):
    # no fixture has these: atus_00035's numeric RECTYPE made two digits, record types "01" and "02"
    ddi, _ = ddi_and_data("atus_00035")
    rt = next(d for d in ddi.data_description if d.name == "RECTYPE")
    var = functools.partial(dataclasses.replace, rt)
    ddi = dataclasses.replace(
        ddi,
        file_description=dataclasses.replace(ddi.file_description, rectypes=["01", "02"], rectype_keyvar="SERIAL"),
        data_description=[
            var(name="RECTYPE", rectype="01 02", start=0, end=2),
            var(name="SERIAL", rectype="01 02", start=2, end=4),
            var(name="A", rectype="01", start=4, end=5),
            var(name="B", rectype="02", start=4, end=6),
        ],
    )
    data = tmp_path / "zero_padded.dat"
    data.write_text("".join(f"{t}{i:02}{i}{i}\n" for i, t in enumerate(rectypes)))
    expected = readers.read_hierarchical_microdata(ddi, data, as_dict=False)
    assert_same_frame(ipumsfast.read_hierarchical_microdata(ddi, data, as_dict=False), expected)


@pytest.mark.parametrize("name, make_dtype", DTYPE_CASES)
@pytest.mark.parametrize("as_dict", [True, False])
def test_custom_dtype_matches_ipumspy(name, make_dtype, as_dict):
    ddi, data = ddi_and_data(name)
    expected_dtype, actual_dtype = make_dtype(ddi), make_dtype(ddi)
    assert_same_outcome(
        lambda: ipumsfast.read_hierarchical_microdata(ddi, data, dtype=actual_dtype, as_dict=as_dict),
        lambda: readers.read_hierarchical_microdata(ddi, data, dtype=expected_dtype, as_dict=as_dict),
    )
    assert actual_dtype == expected_dtype


def test_cps_00421_known_values():
    # from _assert_cps_00421_df / _assert_cps_00421_dict in ipumspy tests/test_readers.py (never called there;
    # its 1978.19857 is a typo for what ipumspy returns, 1978.1985)
    ddi, data = ddi_and_data("cps_00421")
    df = ipumsfast.read_hierarchical_microdata(ddi, data, as_dict=False)
    assert len(df) == 339278
    assert len(df.columns) == 14
    assert (df["YEAR"].iloc[:5] == 2022).all()
    assert list(df["RECTYPE"].iloc[:5]) == ["H", "H", "P", "P", "P"]
    assert list(df["PERNUM"].iloc[2:5]) == [1, 2, 3]
    assert df["PERNUM"].iloc[:2].isna().all()
    p = ipumsfast.read_hierarchical_microdata(ddi, data)["P"]
    assert len(p) == 201993 and len(p.columns) == 9
    assert (p["WTFINL"].iloc[:5] == np.array([1662.5757, 1978.1985, 1801.0842, 1243.6042, 2037.9611])).all()
    assert p["WTFINL"].dtype == np.float64 and p["AGE"].dtype == pd.Int64Dtype()


def test_rectangular_ddi_raises_like_ipumspy():
    ddi, data = ddi_and_data("cps_00006")
    with pytest.raises(NotImplementedError) as expected:
        readers.read_hierarchical_microdata(ddi, data)
    with pytest.raises(NotImplementedError) as actual:
        ipumsfast.read_hierarchical_microdata(ddi, data)
    assert str(actual.value) == str(expected.value)
