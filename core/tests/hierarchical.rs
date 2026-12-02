use std::io::Write;

use ipumsfast_core::*;
use tempfile::NamedTempFile;

fn write_tmp(bytes: &[u8]) -> NamedTempFile {
    let mut f = NamedTempFile::new().unwrap();
    f.write_all(bytes).unwrap();
    f
}

fn col(name: &str, start: usize, end: usize, kind: Kind, decimals: u32) -> ColumnSpec {
    ColumnSpec { name: name.into(), start, end, kind, decimals }
}

/// RECTYPE (0,1) Str, SERIAL (1,4) Int64OrFloat, HHWT (4,8) Float64 d=1, AGE (4,6) Int32;
/// record types H = RECTYPE SERIAL HHWT and P = RECTYPE SERIAL AGE.
fn hier(shape: Shape) -> Layout {
    Layout {
        columns: vec![
            col("RECTYPE", 0, 1, Kind::Str, 0),
            col("SERIAL", 1, 4, Kind::Int64OrFloat, 0),
            col("HHWT", 4, 8, Kind::Float64, 1),
            col("AGE", 4, 6, Kind::Int32, 0),
        ],
        rectype_field: Some((0, 1)),
        record_types: vec![
            RecordType { value: b"H".to_vec(), columns: vec![0, 1, 2] },
            RecordType { value: b"P".to_vec(), columns: vec![0, 1, 3] },
        ],
        shape,
    }
}

/// Rectype field (0,2), one record type "H": RECTYPE (0,2) Str, SERIAL (2,5) Int64OrFloat.
fn padded() -> Layout {
    Layout {
        columns: vec![col("RECTYPE", 0, 2, Kind::Str, 0), col("SERIAL", 2, 5, Kind::Int64OrFloat, 0)],
        rectype_field: Some((0, 2)),
        record_types: vec![RecordType { value: b"H".to_vec(), columns: vec![0, 1] }],
        shape: Shape::Tables,
    }
}

const FILE: &[u8] = b"H0011234\nP00142\nP00117\nH0029999\nP00265\n";

fn read_bytes(bytes: &[u8], layout: &Layout, opts: &ReadOptions) -> Result<ReadOutput, ReadError> {
    let f = write_tmp(bytes);
    read(f.path(), layout, opts)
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

#[test]
fn tables_shape_splits_rows_by_record_type() {
    let out = read_bytes(FILE, &hier(Shape::Tables), &opts()).unwrap();
    assert!(out.warnings.is_empty());
    let [h, p] = &out.tables[..] else { panic!("{} tables", out.tables.len()) };
    assert_eq!(h.row_numbers, [0, 3]);
    assert_eq!(p.row_numbers, [1, 2, 4]);
    assert_eq!(h.columns.len(), 3);
    assert_eq!(strs(&h.columns[0]), (vec!["H".into(), "H".into()], vec![false, false]));
    assert_eq!(h.columns[1], ColumnData::Int64 { values: vec![1, 2], missing: vec![false; 2] });
    assert_eq!(f64s(&h.columns[2]), &[123.4, 999.9]);
    assert_eq!(p.columns.len(), 3);
    assert_eq!(p.columns[1], ColumnData::Int64 { values: vec![1, 1, 2], missing: vec![false; 3] });
    assert_eq!(p.columns[2], ColumnData::Int32(vec![42, 17, 65]));
}

#[test]
fn long_shape_fills_missing_where_column_not_in_record_type() {
    let out = read_bytes(FILE, &hier(Shape::Long), &opts()).unwrap();
    let [t] = &out.tables[..] else { panic!("{} tables", out.tables.len()) };
    assert_eq!(t.row_numbers, [0, 1, 2, 3, 4]);
    assert_eq!(t.columns.len(), 4);
    assert_eq!(strs(&t.columns[0]).0, ["H", "P", "P", "H", "P"]);
    assert_eq!(t.columns[1], ColumnData::Int64 { values: vec![1, 1, 1, 2, 2], missing: vec![false; 5] });
    assert_eq!(bits(f64s(&t.columns[2])), bits(&[123.4, R_NA_REAL, R_NA_REAL, 999.9, R_NA_REAL]));
    assert_eq!(t.columns[3], ColumnData::Int32(vec![R_NA_INTEGER, 42, 17, R_NA_INTEGER, 65]));
}

#[test]
fn long_shape_string_columns_are_missing_not_empty() {
    let mut layout = hier(Shape::Long);
    layout.columns.push(col("CITY", 4, 8, Kind::Str, 0));
    layout.record_types[0].columns.push(4);
    let out = read_bytes(b"H001    \nP00142\n", &layout, &opts()).unwrap();
    // H's blank CITY is "" (no NA tokens); P has no CITY, so it is missing
    assert_eq!(strs(&out.tables[0].columns[4]), (vec!["".into(), "".into()], vec![false, true]));
}

#[test]
fn unknown_record_type_skipped_and_warned_once() {
    let data = b"H0011234\nX01\nP00142\nX02\nP00117\n";
    // chunk 8: every line is its own chunk, so the once-per-value rule crosses chunks
    for chunk_bytes in [8, 1 << 20] {
        let o = ReadOptions { warn_unknown_rectype: true, chunk_bytes, ..ReadOptions::default() };
        let out = read_bytes(data, &hier(Shape::Tables), &o).unwrap();
        assert_eq!(out.warnings, ["Data has unknown record type 'X'"]);
        assert_eq!(out.tables[0].row_numbers, [0]);
        assert_eq!(out.tables[1].row_numbers, [2, 4]);
        assert_eq!(out.tables[1].columns[2], ColumnData::Int32(vec![42, 17]));
    }
    let quiet = read_bytes(data, &hier(Shape::Tables), &opts()).unwrap();
    assert!(quiet.warnings.is_empty());
    // a bad value's line number counts the unknown line too (ruling R1)
    let err = read_bytes(b"H0011234\nX01\nP001x1\n", &hier(Shape::Tables), &opts()).unwrap_err();
    assert_eq!(err.to_string(), "In variable 'AGE', could not convert 'x1' on line 3");
}

#[test]
fn trim_rectype_controls_padded_match() {
    let rows = |trim_rectype| {
        let o = ReadOptions { trim_rectype, ..opts() };
        read_bytes(b"H 001\n", &padded(), &o).unwrap().tables[0].row_numbers.clone()
    };
    assert_eq!(rows(true), [0]);
    assert_eq!(rows(false), Vec::<u64>::new());
}

#[test]
fn short_rectype_field_errors_when_short_line_error() {
    let data = b"H 001\nH\nH 002\n";
    let o = ReadOptions { short_line: ShortLine::Error, trim_rectype: true, ..opts() };
    let err = read_bytes(data, &padded(), &o).unwrap_err();
    assert!(matches!(err, ReadError::ShortRectype), "{err:?}");
    assert_eq!(err.to_string(), "rectype variable cannot be longer than line.");

    let o = ReadOptions { short_line: ShortLine::Missing, trim_rectype: true, ..opts() };
    let out = read_bytes(data, &padded(), &o).unwrap();
    assert_eq!(out.tables[0].row_numbers, [0, 2]);
    assert_eq!(out.tables[0].columns[1], ColumnData::Int64 { values: vec![1, 2], missing: vec![false; 2] });
}

#[test]
fn short_line_check_uses_record_types_own_columns() {
    let o = ReadOptions { short_line: ShortLine::Error, ..opts() };
    // P lines are 6 bytes: enough for AGE (4,6), short of HHWT's end 8
    for shape in [Shape::Tables, Shape::Long] {
        read_bytes(FILE, &hier(shape), &o).unwrap();
    }
    let err = read_bytes(b"P00142\nH001123\n", &hier(Shape::Tables), &o).unwrap_err();
    assert!(matches!(err, ReadError::ShortLine), "{err:?}");
}

#[test]
fn max_rows_counts_known_records_across_types() {
    let data = b"H0011234\nX01\nP00142\nP00117\nH0029999\nP00265\n";
    // chunk 8: one line per chunk, so the reader thread's count decides where reading stops
    for chunk_bytes in [8, 1 << 20] {
        let o = ReadOptions { max_rows: Some(3), chunk_bytes, ..ReadOptions::default() };
        let out = read_bytes(data, &hier(Shape::Tables), &o).unwrap();
        assert_eq!(out.tables[0].row_numbers, [0]);
        assert_eq!(out.tables[1].row_numbers, [2, 3]);
        assert_eq!(out.tables[1].columns[2], ColumnData::Int32(vec![42, 17]));
        let long = read_bytes(data, &hier(Shape::Long), &o).unwrap();
        assert_eq!(long.tables[0].row_numbers, [0, 2, 3]);
    }
}

#[test]
fn max_rows_all_lines_counts_every_non_blank_line() {
    // non-blank lines 0 H, 1 X, 2 P, 3 P, 4 H, 5 P; reading only P, H lines are of a record type not read
    let data = b"H0011234\nX01\n\nP00142\nP00117\nH0029999\nP00265\n";
    let mut p_only = hier(Shape::Tables);
    p_only.record_types.remove(0);
    // chunk 8: one line per chunk, so the reader thread's count decides where reading stops
    for chunk_bytes in [8, 1 << 20] {
        let o = |all| ReadOptions { max_rows: Some(3), max_rows_all_lines: all, chunk_bytes, ..ReadOptions::default() };
        let rows = |layout: &Layout, all| read_bytes(data, layout, &o(all)).unwrap().tables[0].row_numbers.clone();
        assert_eq!(rows(&p_only, true), [2]);
        assert_eq!(rows(&p_only, false), [2, 3, 5]);
        assert_eq!(rows(&hier(Shape::Long), true), [0, 2]);
        assert_eq!(rows(&hier(Shape::Long), false), [0, 2, 3]);
    }
}

/// `n` households: an H line then `i % 4` P lines. Every 400th P line has a bad AGE, every 50th
/// household is followed by an unknown "X" line, every 37th by blank lines.
fn gen_hier(n: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut p = 0;
    for i in 0..n {
        out.extend(format!("H{:03}{:04}\n", i % 1000, (i * 7) % 10000).bytes());
        for _ in 0..i % 4 {
            p += 1;
            let age = if p % 400 == 0 { "x1".to_string() } else { format!("{:2}", p % 100) };
            out.extend(format!("P{:03}{age}\n", i % 1000).bytes());
        }
        if i % 50 == 7 {
            out.extend_from_slice(b"X999\n");
        }
        if i % 37 == 0 {
            out.extend_from_slice(b"\n\r\n");
        }
    }
    out
}

#[test]
fn hier_tiny_chunks_match_one_chunk() {
    let mut data = gen_hier(3000);
    // the last P line upgrades SERIAL to float in P's table and in the long table, not in H's
    data.extend_from_slice(b"P1.542\n");
    let o = |chunk_bytes| ReadOptions {
        chunk_bytes,
        bad_value: BadValue::MissingWithWarning,
        warn_unknown_rectype: true,
        ..ReadOptions::default()
    };
    for shape in [Shape::Tables, Shape::Long] {
        let tiny = read_bytes(&data, &hier(shape), &o(64)).unwrap();
        let one = read_bytes(&data, &hier(shape), &o(1 << 20)).unwrap();
        assert_same(&tiny, &one);
        assert_eq!(one.warnings.len(), 2);
        assert_eq!(one.warnings[0], "Data has unknown record type 'X'");
        if shape == Shape::Tables {
            let [h, p] = &one.tables[..] else { panic!() };
            assert_eq!(h.row_numbers.len(), 3000);
            assert_eq!(p.row_numbers.len(), 4501);
            assert!(matches!(h.columns[1], ColumnData::Int64 { .. }), "{:?}", h.columns[1]);
            assert!(matches!(p.columns[1], ColumnData::NullableFloat64 { .. }), "{:?}", p.columns[1]);
            // failure rows are 1-based rows of P's table, offset across chunks
            assert_eq!(
                one.warnings[1],
                "In variable 'AGE', could not convert 11 values to integer; Values (and row numbers) of first 5 \
                 failures: 'x1' (400), 'x1' (800), 'x1' (1200), 'x1' (1600), 'x1' (2000)"
            );
        } else {
            let t = &one.tables[0];
            assert_eq!(t.row_numbers.len(), 7501);
            assert!(t.row_numbers.windows(2).all(|w| w[0] < w[1]));
            assert!(matches!(t.columns[1], ColumnData::NullableFloat64 { .. }), "{:?}", t.columns[1]);
        }
    }
}

#[test]
fn invalid_layout_is_an_error_not_a_panic() {
    let f = write_tmp(FILE);
    let check = |change: &dyn Fn(&mut Layout)| {
        let mut layout = hier(Shape::Tables);
        change(&mut layout);
        let err = read(f.path(), &layout, &opts()).unwrap_err();
        assert!(matches!(err, ReadError::Layout(_)), "{err:?}");
        assert!(err.to_string().starts_with("invalid layout: "), "{err}");
    };
    check(&|l| l.columns[2].start = 9);
    check(&|l| l.columns[2].decimals = 19);
    check(&|l| l.record_types[1].columns.push(4));
    check(&|l| l.rectype_field = Some((1, 0)));
    check(&|l| l.record_types.clear());
}
