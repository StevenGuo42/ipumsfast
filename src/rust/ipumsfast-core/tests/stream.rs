use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

use flate2::{write::GzEncoder, Compression};
use ipumsfast_core::*;
use tempfile::NamedTempFile;

fn write_tmp(bytes: &[u8]) -> NamedTempFile {
    let mut f = NamedTempFile::new().unwrap();
    f.write_all(bytes).unwrap();
    f
}

/// The same data as a plain and a gzipped file.
fn files(bytes: &[u8]) -> [NamedTempFile; 2] {
    let mut e = GzEncoder::new(Vec::new(), Compression::default());
    e.write_all(bytes).unwrap();
    [write_tmp(bytes), write_tmp(&e.finish().unwrap())]
}

fn col(name: &str, start: usize, end: usize, kind: Kind, decimals: u32) -> ColumnSpec {
    ColumnSpec { name: name.into(), start, end, kind, decimals }
}

/// ID (0,4) Int64OrFloat, WT (4,9) Float64 d=2, AGE (9,11) Int32, NAME (11,14) Str.
fn rect(shape: Shape) -> Layout {
    Layout {
        columns: vec![
            col("ID", 0, 4, Kind::Int64OrFloat, 0),
            col("WT", 4, 9, Kind::Float64, 2),
            col("AGE", 9, 11, Kind::Int32, 0),
            col("NAME", 11, 14, Kind::Str, 0),
        ],
        rectype_field: None,
        record_types: vec![],
        shape,
    }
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

/// 16-byte chunks: about one line each, so batches cross raw-chunk boundaries.
fn opts() -> ReadOptions {
    ReadOptions { chunk_bytes: 16, ..ReadOptions::default() }
}

/// 20 rectangular records of 14 bytes, with 8 blank lines among them; record 3's ID is "01.5".
fn rect_file() -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..20 {
        let id = if i == 2 { "01.5".to_string() } else { format!("{i:04}") };
        out.extend(format!("{id}{:05}{:2}abc\n", i * 7, i).bytes());
        if i % 6 == 0 {
            out.extend_from_slice(b"\n\r\n");
        }
    }
    out
}

/// Every batch until `None`.
fn all(path: &Path, layout: Layout, opts: ReadOptions, batching: Batching, n: u64) -> Vec<Batch> {
    let mut s = Stream::open(path, layout, opts, batching).unwrap();
    std::iter::from_fn(|| s.next_batch(n).unwrap()).collect()
}

/// Cells as text, `None` when missing, so a batch's `Int64` compares equal to the whole file's
/// `NullableFloat64`.
fn cells(c: &ColumnData) -> Vec<Option<String>> {
    let num = |v: &[f64], m: &[bool]| v.iter().zip(m).map(|(x, &m)| (!m).then(|| format!("{x:?}"))).collect();
    match c {
        ColumnData::Int32(v) => v.iter().map(|&x| (x != R_NA_INTEGER).then(|| format!("{:?}", x as f64))).collect(),
        ColumnData::Int64 { values, missing } => num(&values.iter().map(|&x| x as f64).collect::<Vec<_>>(), missing),
        ColumnData::NullableFloat64 { values, missing } => num(values, missing),
        ColumnData::Float64(v) => v.iter().map(|x| (!x.is_nan()).then(|| format!("{x:?}"))).collect(),
        ColumnData::Str { offsets, data, missing } => offsets
            .windows(2)
            .zip(missing)
            .map(|(w, &m)| (!m).then(|| String::from_utf8(data[w[0] as usize..w[1] as usize].to_vec()).unwrap()))
            .collect(),
    }
}

fn nrows(t: &Table) -> u64 {
    cells(&t.columns[0]).len() as u64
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

#[test]
fn rows_batches_concatenate_to_read() {
    for f in files(&rect_file()) {
        let whole = read(f.path(), &rect(Shape::Tables), &opts()).unwrap();
        for n in [1, 2, 7, 1000] {
            let batches = all(f.path(), rect(Shape::Tables), opts(), Batching::Rows, n);
            let mut left = 20;
            for b in &batches {
                assert_eq!(b.lines, n.min(left));
                assert_eq!(nrows(&b.output.tables[0]), b.lines);
                left -= b.lines;
            }
            assert_eq!(left, 0);
            for j in 0..4 {
                let cat: Vec<_> = batches.iter().flat_map(|b| cells(&b.output.tables[0].columns[j])).collect();
                assert_eq!(cat, cells(&whole.tables[0].columns[j]), "n {n}, column {j}");
            }
            if n == 2 {
                // each batch decides Int64OrFloat alone: "01.5" is in the second
                assert!(matches!(batches[0].output.tables[0].columns[0], ColumnData::Int64 { .. }));
                assert!(matches!(batches[1].output.tables[0].columns[0], ColumnData::NullableFloat64 { .. }));
            }
        }
    }
}

#[test]
fn rows_max_rows_caps_stream() {
    for f in files(&rect_file()) {
        let o = ReadOptions { max_rows: Some(5), ..opts() };
        let mut s = Stream::open(f.path(), rect(Shape::Tables), o, Batching::Rows).unwrap();
        let mut lines = vec![];
        while let Some(b) = s.next_batch(2).unwrap() {
            assert_eq!(nrows(&b.output.tables[0]), b.lines);
            lines.push(b.lines);
        }
        assert_eq!(lines, [2, 2, 1]);
        assert!(s.next_batch(2).unwrap().is_none());
    }
}

#[test]
fn rows_count_records_as_read_max_rows_does() {
    // non-blank lines 0 H, 1 X, 2 P, 3 P, 4 H, 5 P; reading only P, H lines are of a record type not read
    let data = b"H0011234\nX01\n\nP00142\nP00117\nH0029999\nP00265\n";
    let mut p_only = hier(Shape::Tables);
    p_only.record_types.remove(0);
    let f = write_tmp(data);
    for (all_lines, records) in [(true, 6), (false, 3)] {
        for max_rows in [None, Some(3)] {
            let o = ReadOptions { max_rows, max_rows_all_lines: all_lines, ..opts() };
            let whole = read(f.path(), &p_only, &o).unwrap();
            for n in [1, 2] {
                let batches = all(f.path(), p_only.clone(), o.clone(), Batching::Rows, n);
                let total = max_rows.unwrap_or(u64::MAX).min(records);
                assert_eq!(batches.iter().map(|b| b.lines).sum::<u64>(), total);
                assert!(batches.iter().all(|b| b.lines == n || b.lines == total % n));
                for j in 0..3 {
                    let cat: Vec<_> = batches.iter().flat_map(|b| cells(&b.output.tables[0].columns[j])).collect();
                    assert_eq!(cat, cells(&whole.tables[0].columns[j]), "all {all_lines}, max {max_rows:?}, n {n}");
                }
            }
        }
    }
}

#[test]
fn hipread_exact_multiple_gives_empty_batch() {
    for f in files(b"00011234542 bc\n00021234542 bc\n00031234542 bc\n00041234542 bc\n") {
        let mut s = Stream::open(f.path(), rect(Shape::Long), opts(), Batching::Hipread).unwrap();
        let mut seen = vec![];
        while let Some(b) = s.next_batch(2).unwrap() {
            seen.push((b.lines, nrows(&b.output.tables[0]), s.is_done()));
        }
        assert_eq!(seen, [(2, 2, false), (2, 2, false), (0, 0, true)]);
        assert!(s.next_batch(2).unwrap().is_none());
    }
}

#[test]
fn hipread_blank_line_is_a_slot() {
    for f in files(b"H0011234\n\nP00142\n") {
        let first = |shape| {
            let mut s = Stream::open(f.path(), hier(shape), opts(), Batching::Hipread).unwrap();
            s.next_batch(3).unwrap().unwrap()
        };

        let b = first(Shape::Long);
        assert_eq!(b.lines, 3);
        let [t] = &b.output.tables[..] else { panic!("{} tables", b.output.tables.len()) };
        assert_eq!(nrows(t), 3);
        assert_eq!(t.row_numbers, [0, 1, 2]);
        assert!(t.columns.iter().all(|c| cells(c)[1].is_none()), "{t:?}");
        assert_eq!(cells(&t.columns[0]), [Some("H".into()), None, Some("P".into())]);
        assert_eq!(t.columns[3], ColumnData::Int32(vec![R_NA_INTEGER, R_NA_INTEGER, 42]));

        let b = first(Shape::Tables);
        assert_eq!(b.lines, 3);
        assert_eq!(b.output.tables.iter().map(nrows).collect::<Vec<_>>(), [1, 1]);
    }
}

#[test]
fn hipread_blank_slot_counts_in_warning_rows() {
    let o = ReadOptions { bad_value: BadValue::MissingWithWarning, ..opts() };
    let f = write_tmp(b"\n001212345ab bc\n");
    let mut s = Stream::open(f.path(), rect(Shape::Long), o.clone(), Batching::Hipread).unwrap();
    let b = s.next_batch(10).unwrap().unwrap();
    // `read` of the same file with the blank line filled in
    let full = read(write_tmp(b"001212345 1 bc\n001212345ab bc\n").path(), &rect(Shape::Long), &o).unwrap();
    assert_eq!(
        full.warnings,
        ["In variable 'AGE', could not convert 1 values to integer; Values (and row numbers) of first 1 failures: 'ab' (2)"]
    );
    assert_eq!(b.output.warnings, full.warnings);
}

#[test]
fn hipread_unknown_rectype_ends_batch() {
    let o = ReadOptions { warn_unknown_rectype: true, ..opts() };
    for f in files(b"H0011234\nP00142\nX01\nP00117\n") {
        let mut s = Stream::open(f.path(), hier(Shape::Tables), o.clone(), Batching::Hipread).unwrap();
        let b = s.next_batch(10).unwrap().unwrap();
        assert_eq!(b.lines, 2);
        assert_eq!(b.output.warnings, ["Data has unknown record type 'X'"]);
        assert_eq!(b.output.tables.iter().map(nrows).collect::<Vec<_>>(), [1, 1]);
        assert!(!s.is_done());
        let b = s.next_batch(10).unwrap().unwrap();
        assert_eq!(b.lines, 1);
        assert!(b.output.warnings.is_empty());
        assert_eq!(b.output.tables[1].columns[2], ColumnData::Int32(vec![17]));
        assert!(s.is_done());
        assert!(s.next_batch(10).unwrap().is_none());
    }

    // no dedup across batches; the unknown-record-type warning comes before conversion warnings
    let o = ReadOptions { bad_value: BadValue::MissingWithWarning, ..o };
    let f = write_tmp(b"H0011234\nP001x1\nX01\nP00117\nX02\nP00165\n");
    let batches = all(f.path(), hier(Shape::Tables), o, Batching::Hipread, 10);
    let got: Vec<_> = batches.iter().map(|b| (b.lines, b.output.warnings.clone())).collect();
    assert_eq!(
        got,
        [
            (
                2,
                vec![
                    "Data has unknown record type 'X'".to_string(),
                    "In variable 'AGE', could not convert 1 values to integer; Values (and row numbers) of first 1 \
                     failures: 'x1' (1)"
                        .to_string()
                ]
            ),
            (1, vec!["Data has unknown record type 'X'".to_string()]),
            (1, vec![]),
        ]
    );
}

#[test]
fn huge_n_reads_whole_small_file() {
    // 20 records and 8 blank lines; hipread counts the blank lines too
    for (batching, lines) in [(Batching::Rows, 20), (Batching::Hipread, 28)] {
        for f in files(&rect_file()) {
            let mut s = Stream::open(f.path(), rect(Shape::Tables), opts(), batching).unwrap();
            let b = s.next_batch(u64::MAX).unwrap().unwrap();
            assert_eq!((b.lines, nrows(&b.output.tables[0])), (lines, 20));
            assert!(s.is_done());
            assert!(s.next_batch(u64::MAX).unwrap().is_none());
        }
    }
}

#[test]
fn two_streams_same_file_are_independent() {
    let f = write_tmp(&rect_file());
    for batching in [Batching::Rows, Batching::Hipread] {
        let open = || Stream::open(f.path(), rect(Shape::Long), opts(), batching).unwrap();
        let single = all(f.path(), rect(Shape::Long), opts(), batching, 3);
        let (mut a, mut b) = (open(), open());
        for want in &single {
            for s in [&mut a, &mut b] {
                let got = s.next_batch(3).unwrap().unwrap();
                assert_eq!(got.lines, want.lines);
                assert_same(&got.output, &want.output);
            }
        }
        assert!(a.next_batch(3).unwrap().is_none());
        assert!(b.next_batch(3).unwrap().is_none());
    }
}

#[test]
fn drop_mid_file_releases_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.dat");
    // ~1000 chunks of 16 bytes: the reader thread is blocked on a full channel when the stream drops
    let data: Vec<u8> = (0..1000).flat_map(|i| format!("{i:04}12345 1abc\n").into_bytes()).collect();
    std::fs::write(&path, &data).unwrap();
    let mut s = Stream::open(&path, rect(Shape::Tables), opts(), Batching::Rows).unwrap();
    let first = s.next_batch(1).unwrap().unwrap();
    drop(s);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // no sharing: fails while any other handle is open (Rust opens files with FILE_SHARE_DELETE,
        // so remove_file alone would not notice one)
        std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    }
    std::fs::remove_file(&path).unwrap();

    std::fs::write(&path, &data).unwrap();
    let mut s = Stream::open(&path, rect(Shape::Tables), opts(), Batching::Rows).unwrap();
    assert_same(&s.next_batch(1).unwrap().unwrap().output, &first.output);
}

#[test]
fn cancel_returns_cancelled() {
    let f = write_tmp(&rect_file());
    for batching in [Batching::Rows, Batching::Hipread] {
        let cancel = Arc::new(AtomicBool::new(true));
        let o = ReadOptions { cancel: Some(cancel.clone()), ..opts() };
        let mut s = Stream::open(f.path(), rect(Shape::Tables), o, batching).unwrap();
        assert!(matches!(s.next_batch(2), Err(ReadError::Cancelled)));
        // the stream stays failed once cancelled
        cancel.store(false, Relaxed);
        assert!(matches!(s.next_batch(2), Err(ReadError::Failed(_))));
    }
}

#[test]
fn error_fails_the_stream() {
    let data: Vec<u8> = (0..1000).flat_map(|i| format!("{i:04}{:05} 1abc\n", i * 37).into_bytes()).collect();
    let mut e = GzEncoder::new(Vec::new(), Compression::default());
    e.write_all(&data).unwrap();
    let gz = e.finish().unwrap();
    let f = write_tmp(&gz[..gz.len() / 2]);
    for batching in [Batching::Rows, Batching::Hipread] {
        let mut s = Stream::open(f.path(), rect(Shape::Long), opts(), batching).unwrap();
        let err = loop {
            match s.next_batch(7) {
                Ok(Some(_)) => {}
                Ok(None) => panic!("a truncated gzip read as a whole file"),
                Err(e) => break e,
            }
        };
        assert!(matches!(err, ReadError::Io(_)), "{err:?}");
        for _ in 0..2 {
            let again = s.next_batch(7).unwrap_err();
            assert_eq!(again.to_string(), format!("stream failed earlier: {err}"));
        }
        assert!(s.is_done()); // a terminal failure: a loop until is_done() ends
        assert!(s.next_batch(7).is_err()); // and is_done() hides no error
    }
}

#[test]
fn rows_bad_value_names_file_line() {
    // a bad AGE on non-blank line 25, with blank lines before it
    let data: Vec<u8> = (0..30)
        .flat_map(|i| {
            let age = if i == 24 { "ab".to_string() } else { format!("{i:2}") };
            format!("{i:04}12345{age}abc\n{}", if i % 6 == 0 { "\n" } else { "" }).into_bytes()
        })
        .collect();
    for f in files(&data) {
        let whole = read(f.path(), &rect(Shape::Tables), &opts()).unwrap_err().to_string();
        assert_eq!(whole, "In variable 'AGE', could not convert 'ab' on line 25");
        for n in [1, 7, 10, 1000] {
            let mut s = Stream::open(f.path(), rect(Shape::Tables), opts(), Batching::Rows).unwrap();
            let err = loop {
                match s.next_batch(n) {
                    Ok(Some(_)) => {}
                    Ok(None) => panic!("no error"),
                    Err(e) => break e.to_string(),
                }
            };
            assert_eq!(err, whole, "n {n}");
        }
    }
}

#[test]
fn hipread_unterminated_last_line_ends_stream() {
    for f in files(b"00011234542 bc\n00021234542 bc") {
        let mut s = Stream::open(f.path(), rect(Shape::Long), opts(), Batching::Hipread).unwrap();
        let b = s.next_batch(2).unwrap().unwrap();
        assert_eq!((b.lines, nrows(&b.output.tables[0])), (2, 2));
        assert!(s.is_done());
        assert!(s.next_batch(2).unwrap().is_none());
    }
}

/// An empty file gives no batch in `Rows`, even for `n == 0`.
#[test]
fn rows_empty_file_gives_no_batch() {
    for f in files(b"") {
        for n in [0, 2] {
            let mut s = Stream::open(f.path(), rect(Shape::Long), opts(), Batching::Rows).unwrap();
            assert!(s.next_batch(n).unwrap().is_none());
            assert!(s.is_done());
        }
    }
}

/// In `Hipread` an empty file gives one empty batch, then is done: hipread's chunked readers hand
/// the callback one empty chunk, its yields one empty tibble.
#[test]
fn hipread_empty_file_gives_one_empty_batch() {
    for f in files(b"") {
        for shape in [Shape::Long, Shape::Tables] {
            let mut s = Stream::open(f.path(), hier(shape), opts(), Batching::Hipread).unwrap();
            assert!(!s.is_done());
            let b = s.next_batch(2).unwrap().unwrap();
            assert_eq!(b.lines, 0);
            assert_same(&b.output, &read(f.path(), &hier(shape), &opts()).unwrap()); // empty tables, `read`'s shape
            assert!(s.is_done());
            assert!(s.next_batch(2).unwrap().is_none());
        }
    }
}

#[test]
fn open_checks_layout() {
    let f = write_tmp(&rect_file());
    let mut layout = rect(Shape::Tables);
    layout.columns[1].decimals = 19;
    let err = Stream::open(f.path(), layout, opts(), Batching::Rows).err().unwrap();
    assert!(matches!(err, ReadError::Layout(_)), "{err:?}");
}
