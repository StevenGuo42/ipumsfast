use crate::field::{apply_decimals, decode_latin1, is_na, parse_f64, parse_i32, parse_i64, trim, R_NA_INTEGER, R_NA_REAL};
use crate::{BadValue, ColumnData, ColumnSpec, Kind, Layout, ReadError, ReadOptions, ShortLine, Table};

/// Parse failures of one column under `BadValue::MissingWithWarning`.
#[derive(Default)]
pub(crate) struct Failures {
    pub count: u64,
    /// first 5 as (trimmed text, chunk-local 0-based table row)
    pub first: Vec<(String, u64)>,
}

/// One chunk's share of the output; `assemble` joins these in chunk order.
pub(crate) struct ChunkResult {
    /// chunk-local piece of each output table
    pub tables: Vec<Table>,
    /// `[table][column]`
    pub failures: Vec<Vec<Failures>>,
    /// non-blank lines parsed
    pub lines: u64,
}

/// Lines without their `\n`, skipping blank ones (empty or exactly `\r`).
fn lines(chunk: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut start = 0;
    memchr::memchr_iter(b'\n', chunk)
        .chain(std::iter::once(chunk.len()))
        .map(move |end| {
            let line = &chunk[start..end];
            start = end + 1;
            line
        })
        .filter(|l| !l.is_empty() && *l != b"\r")
}

/// Records `parse_chunk` keeps from a chunk (rectangular: every non-blank line).
pub(crate) fn count_records(chunk: &[u8]) -> u64 {
    lines(chunk).count() as u64
}

/// Indexes into `layout.columns` for each output table (rectangular: one table, all columns).
pub(crate) fn tables(layout: &Layout) -> Vec<Vec<usize>> {
    vec![(0..layout.columns.len()).collect()]
}

/// Parse at most `limit` records of a chunk. A `BadValue` error's `line` is chunk-local here;
/// the reader adds the earlier chunks' lines.
pub(crate) fn parse_chunk(chunk: &[u8], layout: &Layout, opts: &ReadOptions, limit: u64) -> Result<ChunkResult, ReadError> {
    let specs: Vec<&ColumnSpec> = tables(layout)[0].iter().map(|&i| &layout.columns[i]).collect();
    let need = specs.iter().map(|s| s.end).max().unwrap_or(0);
    // exact capacity: pieces live until assembly, so Vec growth slack would add to peak memory
    let rows = count_records(chunk).min(limit) as usize;
    let mut cols: Vec<ColumnData> = specs.iter().map(|s| empty(s, rows)).collect();
    let mut failures: Vec<Failures> = specs.iter().map(|_| Failures::default()).collect();
    let mut n = 0;
    for line in lines(chunk) {
        if n == limit {
            break;
        }
        if opts.short_line == ShortLine::Error && line.len() < need {
            return Err(ReadError::ShortLine);
        }
        for ((spec, col), fail) in specs.iter().zip(&mut cols).zip(&mut failures) {
            push(col, fail, spec, field(line, spec), opts, n, n)?;
        }
        n += 1;
    }
    for c in &mut cols {
        if let ColumnData::Str { data, .. } = c {
            data.shrink_to_fit();
        }
    }
    Ok(ChunkResult { tables: vec![Table { row_numbers: vec![], columns: cols }], failures: vec![failures], lines: n })
}

fn empty(s: &ColumnSpec, rows: usize) -> ColumnData {
    match s.kind {
        Kind::Int32 => ColumnData::Int32(Vec::with_capacity(rows)),
        Kind::Int64OrFloat => ColumnData::Int64 { values: Vec::with_capacity(rows), missing: Vec::with_capacity(rows) },
        Kind::Float64 => ColumnData::Float64(Vec::with_capacity(rows)),
        Kind::Str => {
            let mut offsets = Vec::with_capacity(rows + 1);
            offsets.push(0);
            // trimmed ASCII text fits in the field width; data is shrunk after parsing
            ColumnData::Str { offsets, data: Vec::with_capacity(rows * s.end.saturating_sub(s.start)), missing: Vec::with_capacity(rows) }
        }
    }
}

/// `Int64` → `NullableFloat64` (`as f64`); other kinds unchanged.
pub(crate) fn to_float(c: ColumnData) -> ColumnData {
    match c {
        ColumnData::Int64 { values, missing } => {
            ColumnData::NullableFloat64 { values: values.into_iter().map(|v| v as f64).collect(), missing }
        }
        c => c,
    }
}

/// Trimmed field text; `None` when the field starts at or past the line end (ruling R2).
fn field<'a>(line: &'a [u8], s: &ColumnSpec) -> Option<&'a [u8]> {
    (s.start < line.len()).then(|| trim(&line[s.start..s.end.min(line.len())]))
}

/// Append one field to `col`. `line` is the chunk-local non-blank line, `row` the table row (0-based).
fn push(
    col: &mut ColumnData,
    fail: &mut Failures,
    spec: &ColumnSpec,
    field: Option<&[u8]>,
    opts: &ReadOptions,
    line: u64,
    row: u64,
) -> Result<(), ReadError> {
    let text = field.filter(|t| !is_na(t, &opts.na_tokens));
    let num = text.filter(|t| !t.is_empty()); // a blank number is missing; a blank string is ""
    let bad = |t: &[u8], fail: &mut Failures| {
        if opts.bad_value == BadValue::Error {
            return Err(ReadError::BadValue { column: spec.name.clone(), value: decode_latin1(t), line: line + 1 });
        }
        fail.count += 1;
        if fail.first.len() < 5 {
            fail.first.push((decode_latin1(t), row));
        }
        Ok(())
    };
    match col {
        ColumnData::Str { offsets, data, missing } => {
            if let Some(t) = text {
                if t.is_ascii() {
                    data.extend_from_slice(t);
                } else {
                    data.extend_from_slice(decode_latin1(t).as_bytes());
                }
            }
            offsets.push(data.len() as i64);
            missing.push(text.is_none());
        }
        ColumnData::Int32(v) => v.push(match num.map(|t| (t, parse_i32(t))) {
            None => R_NA_INTEGER,
            Some((_, Some(x))) => x,
            Some((t, None)) => {
                bad(t, fail)?;
                R_NA_INTEGER
            }
        }),
        ColumnData::Float64(v) => v.push(match num.map(|t| (t, parse_f64(t))) {
            None => R_NA_REAL,
            Some((_, Some(x))) => apply_decimals(x, spec.decimals),
            Some((t, None)) => {
                bad(t, fail)?;
                R_NA_REAL
            }
        }),
        ColumnData::Int64 { values, missing } => match num.map(parse_i64) {
            // first non-integer: this chunk's column turns float (assemble upgrades the others)
            Some(None) => {
                *col = to_float(std::mem::replace(col, ColumnData::Int32(vec![])));
                return push(col, fail, spec, field, opts, line, row);
            }
            x => {
                values.push(x.flatten().unwrap_or(0));
                missing.push(x.is_none());
            }
        },
        ColumnData::NullableFloat64 { values, missing } => {
            let x = match num.map(|t| (t, parse_f64(t))) {
                None => None,
                Some((_, x @ Some(_))) => x,
                Some((t, None)) => {
                    bad(t, fail)?;
                    None
                }
            };
            values.push(x.unwrap_or(0.0));
            missing.push(x.is_none());
        }
    }
    Ok(())
}
