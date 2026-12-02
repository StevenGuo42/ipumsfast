use std::io::Write;
use std::sync::{atomic::AtomicBool, Arc};

use ipumsfast_core::*;
use tempfile::NamedTempFile;

fn write_tmp(bytes: &[u8]) -> NamedTempFile {
    let mut f = NamedTempFile::new().unwrap();
    f.write_all(bytes).unwrap();
    f
}

fn rect(cols: &[(&str, usize, usize, Kind, u32)]) -> Layout {
    Layout {
        columns: cols
            .iter()
            .map(|&(name, start, end, kind, decimals)| ColumnSpec { name: name.into(), start, end, kind, decimals })
            .collect(),
        rectype_field: None,
        record_types: vec![],
        shape: Shape::Tables,
    }
}

/// ID (0,4) Int64OrFloat, WT (4,9) Float64 d=2, AGE (9,11) Int32, NAME (11,14) Str.
fn base() -> Layout {
    rect(&[
        ("ID", 0, 4, Kind::Int64OrFloat, 0),
        ("WT", 4, 9, Kind::Float64, 2),
        ("AGE", 9, 11, Kind::Int32, 0),
        ("NAME", 11, 14, Kind::Str, 0),
    ])
}

fn read_base(bytes: &[u8], opts: &ReadOptions) -> Result<ReadOutput, ReadError> {
    let f = write_tmp(bytes);
    read(f.path(), &base(), opts)
}

fn opts() -> ReadOptions {
    ReadOptions { chunk_bytes: 1 << 20, ..ReadOptions::default() }
}

fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|x| x.to_bits()).collect()
}

/// `PartialEq` on `ReadOutput` fails on NaN (R_NA_REAL); compare floats by bit pattern instead.
fn assert_same(a: &ReadOutput, b: &ReadOutput) {
    assert_eq!(a.warnings, b.warnings);
    assert_eq!(a.tables.len(), b.tables.len());
    for (x, y) in a.tables.iter().zip(&b.tables) {
        assert_eq!(x.row_numbers, y.row_numbers);
        assert_eq!(x.columns.len(), y.columns.len());
        for (c, d) in x.columns.iter().zip(&y.columns) {
            match (c, d) {
                (ColumnData::Float64(p), ColumnData::Float64(q)) => assert_eq!(bits(p), bits(q)),
                (
                    ColumnData::NullableFloat64 { values: p, missing: pm },
                    ColumnData::NullableFloat64 { values: q, missing: qm },
                ) => {
                    assert_eq!(bits(p), bits(q));
                    assert_eq!(pm, qm);
                }
                _ => assert_eq!(c, d),
            }
        }
    }
}

fn strs(c: &ColumnData) -> (Vec<String>, Vec<bool>) {
    let ColumnData::Str { offsets, data, missing } = c else { panic!("not Str: {c:?}") };
    assert_eq!(offsets.len(), missing.len() + 1);
    let v = offsets
        .windows(2)
        .map(|w| String::from_utf8(data[w[0] as usize..w[1] as usize].to_vec()).unwrap())
        .collect();
    (v, missing.clone())
}

fn f64s(c: &ColumnData) -> &[f64] {
    let ColumnData::Float64(v) = c else { panic!("not Float64: {c:?}") };
    v
}

/// Row `i` of a generated file in the base layout (always 14 bytes, no newline).
fn gen_row(i: usize, bad_age_every: usize) -> Vec<u8> {
    let names: [&[u8]; 4] = [b"abc", b"x  ", b"   ", b"\xe9t\xe9"];
    let age = if bad_age_every > 0 && i % bad_age_every == bad_age_every - 1 {
        "x1".to_string()
    } else {
        format!("{:2}", i % 100)
    };
    let mut r = format!("{:04}{:05}{}", (i + 12) % 10000, (i * 7) % 100000, age).into_bytes();
    r.extend_from_slice(names[i % 4]);
    r
}

fn gen_file(n: usize, bad_age_every: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..n {
        out.extend(gen_row(i, bad_age_every));
        out.push(b'\n');
        if i % 37 == 0 {
            out.extend_from_slice(b"\n\r\n");
        }
    }
    out
}

#[test]
fn reads_rectangular_int_float_str_columns() {
    let out = read_base(b"00121234542 bc\n000300011 9x  \n", &opts()).unwrap();
    assert!(out.warnings.is_empty());
    assert_eq!(out.tables.len(), 1);
    let t = &out.tables[0];
    assert!(t.row_numbers.is_empty());
    assert_eq!(t.columns.len(), 4);
    assert_eq!(t.columns[0], ColumnData::Int64 { values: vec![12, 3], missing: vec![false, false] });
    assert_eq!(f64s(&t.columns[1]), &[123.45, 0.11]);
    assert_eq!(t.columns[2], ColumnData::Int32(vec![42, 9]));
    assert_eq!(strs(&t.columns[3]), (vec!["bc".into(), "x".into()], vec![false, false]));
}

#[test]
fn blank_and_cr_only_lines_are_skipped() {
    let with = read_base(b"00121234542 bc\n\n\r\n000300011 9x  \n", &opts()).unwrap();
    let without = read_base(b"00121234542 bc\n000300011 9x  \n", &opts()).unwrap();
    assert_eq!(f64s(&with.tables[0].columns[1]).len(), 2);
    assert_same(&with, &without);
}

#[test]
fn crlf_lines_parse_like_lf() {
    let crlf = read_base(b"00121234542 bc\r\n000300011 9x  \r\n", &opts()).unwrap();
    let lf = read_base(b"00121234542 bc\n000300011 9x  \n", &opts()).unwrap();
    assert_same(&crlf, &lf);
}

#[test]
fn tiny_chunks_give_same_result_as_one_chunk() {
    let data = gen_file(5000, 700);
    let o = |chunk_bytes| ReadOptions { chunk_bytes, bad_value: BadValue::MissingWithWarning, ..ReadOptions::default() };
    let tiny = read_base(&data, &o(64)).unwrap();
    let one = read_base(&data, &o(1 << 20)).unwrap();
    assert_same(&tiny, &one);
    assert_eq!(f64s(&one.tables[0].columns[1]).len(), 5000);
    assert_eq!(
        one.warnings,
        ["In variable 'AGE', could not convert 7 values to integer; Values (and row numbers) of first 5 failures: \
          'x1' (700), 'x1' (1400), 'x1' (2100), 'x1' (2800), 'x1' (3500)"]
    );
    // BadValue::Error across ~1000 chunks: the first failure by file order wins, line counted file-wide
    let err = read_base(&data, &ReadOptions { chunk_bytes: 64, ..ReadOptions::default() }).unwrap_err();
    assert_eq!(err.to_string(), "In variable 'AGE', could not convert 'x1' on line 700");
}

#[test]
fn int64_or_float_upgrades_whole_column() {
    let mut data = gen_file(4999, 0);
    data.extend_from_slice(b"01.51234542 bc\n");
    let out = read_base(&data, &ReadOptions { chunk_bytes: 64, ..ReadOptions::default() }).unwrap();
    let ColumnData::NullableFloat64 { values, missing } = &out.tables[0].columns[0] else {
        panic!("{:?}", out.tables[0].columns[0])
    };
    assert_eq!(values.len(), 5000);
    assert_eq!(values[0], 12.0);
    assert_eq!(values[1], 13.0);
    assert_eq!(values[4999], 1.5);
    assert!(missing.iter().all(|m| !m));
}

#[test]
fn na_tokens_make_values_missing_in_every_kind() {
    let o = ReadOptions { na_tokens: vec![b"".to_vec(), b"NA".to_vec()], ..opts() };
    let out = read_base(b"  NA   NANA NA\n001212345 2   \n", &o).unwrap();
    let c = &out.tables[0].columns;
    assert_eq!(c[0], ColumnData::Int64 { values: vec![0, 12], missing: vec![true, false] });
    assert_eq!(bits(f64s(&c[1])), bits(&[R_NA_REAL, 123.45]));
    assert_eq!(c[2], ColumnData::Int32(vec![R_NA_INTEGER, 2]));
    assert_eq!(strs(&c[3]), (vec!["".into(), "".into()], vec![true, true]));
}

#[test]
fn blank_string_is_empty_not_missing_without_tokens() {
    let out = read_base(b"00121234542 bc\n000300011     \n", &opts()).unwrap();
    let c = &out.tables[0].columns;
    assert_eq!(c[2], ColumnData::Int32(vec![42, R_NA_INTEGER]));
    assert_eq!(strs(&c[3]), (vec!["bc".into(), "".into()], vec![false, false]));
}

#[test]
fn short_line_missing_clips_like_python_slicing() {
    let o = ReadOptions { short_line: ShortLine::Missing, ..opts() };
    let out = read_base(b"00121\n", &o).unwrap();
    let c = &out.tables[0].columns;
    assert_eq!(c[0], ColumnData::Int64 { values: vec![12], missing: vec![false] });
    assert_eq!(f64s(&c[1]), &[0.01]);
    assert_eq!(c[2], ColumnData::Int32(vec![R_NA_INTEGER]));
    assert_eq!(strs(&c[3]), (vec!["".into()], vec![true]));
}

#[test]
fn short_line_error_uses_hipread_message() {
    let o = ReadOptions { short_line: ShortLine::Error, ..opts() };
    let err = read_base(b"00121234542 bc\n00121\n", &o).unwrap_err();
    assert!(matches!(err, ReadError::ShortLine), "{err:?}");
    assert_eq!(err.to_string(), "Line is too short for rectype.");
}

#[test]
fn bad_value_error_names_column_and_line() {
    let o = ReadOptions { bad_value: BadValue::Error, ..opts() };
    // the blank line does not count toward line numbers (ruling R1)
    let err = read_base(b"00121234542 bc\n\n000300011x1x  \n", &o).unwrap_err();
    let ReadError::BadValue { column, value, line } = &err else { panic!("{err:?}") };
    assert_eq!((column.as_str(), value.as_str(), *line), ("AGE", "x1", 2));
    assert_eq!(err.to_string(), "In variable 'AGE', could not convert 'x1' on line 2");
}

#[test]
fn bad_value_missing_warns_in_hipread_format() {
    let o = ReadOptions { bad_value: BadValue::MissingWithWarning, ..opts() };
    let out = read_base(b"00121234542 bc\n000300011x1x  \n", &o).unwrap();
    assert_eq!(out.tables[0].columns[2], ColumnData::Int32(vec![42, R_NA_INTEGER]));
    assert_eq!(
        out.warnings,
        ["In variable 'AGE', could not convert 1 values to integer; Values (and row numbers) of first 1 failures: 'x1' (2)"]
    );
}

#[test]
fn max_rows_counts_kept_records() {
    let data = gen_file(100, 0);
    let o = ReadOptions { max_rows: Some(7), chunk_bytes: 64, ..ReadOptions::default() };
    let out = read_base(&data, &o).unwrap();
    let first7: Vec<u8> = (0..7).flat_map(|i| [gen_row(i, 0), b"\n".to_vec()].concat()).collect();
    let expected = read_base(&first7, &opts()).unwrap();
    assert_eq!(f64s(&out.tables[0].columns[1]).len(), 7);
    assert_same(&out, &expected);
}

#[test]
fn max_rows_ignores_lines_after_the_limit() {
    // the 8th row would upgrade ID to float and fail AGE; neither may happen with max_rows 7
    let mut data: Vec<u8> = (0..7).flat_map(|i| [gen_row(i, 0), b"\n".to_vec()].concat()).collect();
    data.extend_from_slice(b"01.500011x1x  \n");
    let o = ReadOptions { max_rows: Some(7), bad_value: BadValue::Error, ..opts() };
    let out = read_base(&data, &o).unwrap();
    assert!(matches!(out.tables[0].columns[0], ColumnData::Int64 { .. }));
    assert_eq!(f64s(&out.tables[0].columns[1]).len(), 7);
}

#[test]
fn cancel_flag_stops_read() {
    let o = ReadOptions { cancel: Some(Arc::new(AtomicBool::new(true))), ..opts() };
    let err = read_base(&gen_file(100, 0), &o).unwrap_err();
    assert!(matches!(err, ReadError::Cancelled), "{err:?}");
}

#[test]
fn megabytes_without_a_newline_read_as_one_line() {
    let mut data = b"0012".to_vec();
    data.resize(4 << 20, b'x');
    let o = ReadOptions { chunk_bytes: 4096, ..ReadOptions::default() };
    let out = read(write_tmp(&data).path(), &rect(&[("ID", 0, 4, Kind::Int64OrFloat, 0)]), &o).unwrap();
    assert_eq!(out.tables[0].columns, [ColumnData::Int64 { values: vec![12], missing: vec![false] }]);
}

#[test]
fn latin1_strings_decode_to_utf8() {
    let out = read_base(b"00121234542\xe9t\xe9\n", &opts()).unwrap();
    assert_eq!(strs(&out.tables[0].columns[3]), (vec!["été".into()], vec![false]));
}
