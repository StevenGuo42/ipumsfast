import gzip
from pathlib import Path

import pandas as pd
import pytest

TESTDATA = Path(__file__).resolve().parents[2] / "testdata"
RECT = ["atus_00034", "cps_00006", "cps_00361", "meps_00019", "usa_00172", "cps_00097", "cps_00157", "cps_00160"]
HIER = ["atus_00035", "cps_00421", "meps_00045", "cps_00159"]

_unzipped = {}  # session tmp dir, set by the fixture below; fixture_paths is a plain function


@pytest.fixture(scope="session", autouse=True)
def _unzip_dir(tmp_path_factory):
    _unzipped["dir"] = tmp_path_factory.mktemp("testdata")


@pytest.fixture(autouse=True, params=[None, "4096"], ids=["chunk-default", "chunk-4096"])
def chunk_bytes(request, monkeypatch):
    if request.param is None:
        monkeypatch.delenv("IPUMSFAST_CHUNK_BYTES", raising=False)
    else:
        monkeypatch.setenv("IPUMSFAST_CHUNK_BYTES", request.param)
    return request.param


def fixture_paths(name, form):
    """(xml, data) for a testdata fixture; form "gz" as shipped, "dat" gunzipped, "crlf" gunzipped with CRLF lines."""
    xml, gz = TESTDATA / f"{name}.xml", TESTDATA / f"{name}.dat.gz"
    if form == "gz":
        return xml, gz
    data = _unzipped["dir"] / form / f"{name}.dat"
    if not data.exists():
        raw = gzip.decompress(gz.read_bytes())
        data.parent.mkdir(exist_ok=True)
        data.write_bytes(raw.replace(b"\n", b"\r\n") if form == "crlf" else raw)
    return xml, data


def official(reader, *args, **kwargs):
    """The official reader's result; skip the test (showing its error) when it raises."""
    try:
        return reader(*args, **kwargs)
    except Exception as e:
        pytest.skip(f"official reader raises {type(e).__name__}: {e}")


def assert_same_frame(actual, expected):
    pd.testing.assert_index_equal(actual.columns, expected.columns, exact=True)
    pd.testing.assert_index_equal(actual.index, expected.index, exact=True)
    for name in expected.columns:
        a, e = actual[name], expected[name]
        if pd.api.types.is_string_dtype(e.dtype):
            # the documented deviation: string columns are always Arrow-backed
            assert a.dtype == pd.StringDtype("pyarrow"), f"{name}: {a.dtype!r}"
            pd.testing.assert_series_equal(a.astype(object), e.astype(object))
        else:
            pd.testing.assert_series_equal(a, e, check_exact=True)
