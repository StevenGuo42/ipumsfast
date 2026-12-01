"""ipumspy Codebook -> core layout: column kinds, record types, encoding check, data path, pandas' NA tokens."""

from pathlib import Path

try:
    from pandas._libs.parsers import STR_NA_VALUES  # private, so guarded
except ImportError:  # pandas 2.2's set
    STR_NA_VALUES = {
        "", "#N/A", "#N/A N/A", "#NA", "-1.#IND", "-1.#QNAN", "-NaN", "-nan", "1.#IND", "1.#QNAN",
        "<NA>", "N/A", "NA", "NULL", "NaN", "None", "n/a", "nan", "null",
    }

PY_NA_TOKENS = sorted(STR_NA_VALUES)
SINGLE_BYTE_ENCODINGS = {"iso-8859-1", "iso8859-1", "latin1", "latin-1", "us-ascii", "ascii"}


def kind_for(desc):
    if desc.vartype in ("numeric", "integer"):
        return "float64" if desc.shift else "int64_or_float"
    return "str"


def rectype_descs(ddi, descs):
    """{record type: its vars in DDI order}, for the record types ipumspy builds a frame for."""
    # ported from ipumspy.readers._get_common_vars/_get_rectype_vars (MPL-2.0): a common var lists every
    # record type; a record type with no vars of its own beyond the common ones gets no frame
    rectypes = ddi.file_description.rectypes
    common = {d.name for d in descs if sorted(d.rectype.split(" ")) == sorted(rectypes)}
    return {
        rt: [d for d in descs if d.name in common or d.rectype == rt]
        for rt in rectypes
        if any(d.rectype == rt for d in descs)
    }


def encoding_supported(enc):
    return enc.lower() in SINGLE_BYTE_ENCODINGS


def resolve_data_path(ddi, filename):
    # ported from ipumspy.fileutils.data_opener (MPL-2.0): if missing, try adding or removing .gz
    data_file = Path(filename or ddi.file_description.filename)
    if data_file.exists():
        return data_file
    if data_file.suffix == ".gz":
        try_data_file = data_file.with_suffix("")
    else:
        try_data_file = data_file.with_suffix(data_file.suffix + ".gz")
    if not try_data_file.exists():
        raise OSError(f"File {data_file} does not exist")
    return try_data_file
