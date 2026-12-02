import io
import subprocess
import sys

import pytest
from conftest import TESTDATA, assert_same_frame, ddi_and_data
from ipumspy import readers

import ipumsfast


def test_csv_falls_back_with_warning():
    ddi, _ = ddi_and_data("cps_00006")
    csv = TESTDATA / "cps_00006.csv.gz"
    with pytest.warns(ipumsfast.FallbackWarning, match="using ipumspy's reader instead"):
        ours = ipumsfast.read_microdata(ddi, csv)
    assert_same_frame(ours, ipumsfast._ORIG["read_microdata"](ddi, csv))


def test_open_file_object_falls_back(monkeypatch):
    monkeypatch.setitem(ipumsfast._ORIG, "read_microdata", lambda *a, **k: "orig")
    ddi, data = ddi_and_data("cps_00006", "dat")
    with open(data) as f, pytest.warns(ipumsfast.FallbackWarning, match="file object"):
        assert ipumsfast.read_microdata(ddi, f) == "orig"


def test_unknown_kwarg_falls_back(monkeypatch):
    monkeypatch.setitem(ipumsfast._ORIG, "read_microdata", lambda *a, **k: k)
    ddi, data = ddi_and_data("cps_00006")
    with pytest.warns(ipumsfast.FallbackWarning, match="chunksize"):
        assert ipumsfast.read_microdata(ddi, data, chunksize=10) == {"chunksize": 10}


def test_utf8_ddi_falls_back(tmp_path):
    xml = (TESTDATA / "cps_00006.xml").read_text(encoding="utf-8").replace('charset="ISO-8859-1"', 'charset="UTF-8"')
    (tmp_path / "d.xml").write_text(xml, encoding="utf-8")
    ddi = readers.read_ipums_ddi(tmp_path / "d.xml")
    _, data = ddi_and_data("cps_00006")
    assert ddi.file_description.encoding.lower() == "utf-8"
    with pytest.warns(ipumsfast.FallbackWarning, match="encoding"):
        ours = ipumsfast.read_microdata(ddi, data, nrows=5)
    assert len(ours) == 5


def test_encoding_arg_falls_back_hierarchical(monkeypatch):
    calls = []
    monkeypatch.setitem(ipumsfast._ORIG, "read_hierarchical_microdata", lambda *a, **k: calls.append((a, k)) or "orig")
    ddi, data = ddi_and_data("cps_00421")
    sub = ["AGE"]
    with pytest.warns(ipumsfast.FallbackWarning, match="encoding"):
        assert ipumsfast.read_hierarchical_microdata(ddi, data, "utf-8", sub) == "orig"
    assert calls == [((ddi, data, "utf-8", sub, None, True), {})]
    assert sub == ["AGE"]  # not mutated before the original runs


def test_csv_and_kwarg_fall_back_hierarchical(monkeypatch):
    calls = []
    monkeypatch.setitem(ipumsfast._ORIG, "read_hierarchical_microdata", lambda *a, **k: calls.append(k) or "orig")
    ddi, data = ddi_and_data("cps_00421")
    with pytest.warns(ipumsfast.FallbackWarning, match="csv"):
        ipumsfast.read_hierarchical_microdata(ddi, "x.csv")
    with pytest.warns(ipumsfast.FallbackWarning, match="chunksize"):
        ipumsfast.read_hierarchical_microdata(ddi, data, chunksize=3)
    with open(data) as f, pytest.warns(ipumsfast.FallbackWarning, match="file object"):
        ipumsfast.read_hierarchical_microdata(ddi, f)
    assert calls == [{}, {"chunksize": 3}, {}]


def test_patch_replaces_ipumspy_readers_and_fallback_still_reaches_original(monkeypatch):
    monkeypatch.setattr(readers, "read_microdata", readers.read_microdata)
    monkeypatch.setattr(readers, "read_hierarchical_microdata", readers.read_hierarchical_microdata)
    monkeypatch.setattr(readers, "read_microdata_chunked", readers.read_microdata_chunked)
    ipumsfast.patch()
    ipumsfast.patch()  # idempotent
    assert readers.read_microdata is ipumsfast.read_microdata
    assert readers.read_hierarchical_microdata is ipumsfast.read_hierarchical_microdata
    ddi, _ = ddi_and_data("cps_00006")
    csv = TESTDATA / "cps_00006.csv.gz"
    with pytest.warns(ipumsfast.FallbackWarning):
        patched = readers.read_microdata(ddi, csv)
    assert_same_frame(patched, ipumsfast._ORIG["read_microdata"](ddi, csv))


def test_import_does_not_patch():
    out = subprocess.run(
        [sys.executable, "-c", "import ipumsfast, ipumspy.readers as r; print(r.read_microdata.__module__)"],
        capture_output=True, text=True, check=True,
    )
    assert out.stdout.strip() == "ipumspy.readers"
