use std::collections::HashSet;

use crate::field::{apply_decimals, decode_latin1, is_na, parse_f64, parse_i32, parse_i64, trim, R_NA_INTEGER};
use crate::{BadValue, ColumnData, ColumnSpec, Kind, Layout, ReadError, ReadOptions, Shape, ShortLine, Table};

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
    /// non-blank lines seen, unknown record types included (line and row numbers count these)
    pub lines: u64,
    /// distinct unknown record types, first seen first; empty unless `opts.warn_unknown_rectype`
    pub unknown: Vec<Vec<u8>>,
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

/// The record-type field clipped to the line, trimmed if `opts.trim_rectype`.
pub(crate) fn rectype<'a>(line: &'a [u8], (start, end): (usize, usize), opts: &ReadOptions) -> &'a [u8] {
    let raw = &line[start.min(line.len())..end.min(line.len())];
    if opts.trim_rectype {
        trim(raw)
    } else {
        raw
    }
}

/// Index into `layout.record_types` of a line's record type (rectangular: 0), `None` if unknown.
/// `count_records` and `parse_chunk` both use this, so the reader's `max_rows` count can't drift.
pub(crate) fn record_type(line: &[u8], layout: &Layout, opts: &ReadOptions) -> Result<Option<usize>, ReadError> {
    let Some(field) = layout.rectype_field else { return Ok(Some(0)) };
    if line.len() < field.1 {
        return match opts.short_line {
            ShortLine::Error => Err(ReadError::ShortRectype),
            ShortLine::Missing => Ok(None),
        };
    }
    let rt = rectype(line, field, opts);
    Ok(layout.record_types.iter().position(|r| r.value == rt))
}

/// Lines of a chunk that count toward `max_rows`: every non-blank line if `opts.max_rows_all_lines`,
/// else the records `parse_chunk` keeps (non-blank lines of a known record type). Under the latter a
/// line that errors isn't counted; `parse_chunk` reports it if it comes before the limit.
pub(crate) fn count_records(chunk: &[u8], layout: &Layout, opts: &ReadOptions) -> u64 {
    let counts = |l: &&[u8]| opts.max_rows_all_lines || matches!(record_type(l, layout, opts), Ok(Some(_)));
    lines(chunk).filter(counts).count() as u64
}

/// Indexes into `layout.columns` for each output table.
pub(crate) fn tables(layout: &Layout) -> Vec<Vec<usize>> {
    match (layout.rectype_field, layout.shape) {
        (Some(_), Shape::Tables) => layout.record_types.iter().map(|r| r.columns.clone()).collect(),
        _ => vec![(0..layout.columns.len()).collect()],
    }
}

/// How lines of one record type (rectangular: of the whole file) are parsed.
struct Plan {
    /// output table
    table: usize,
    /// per column of that table: whether the record type has it (Long shape: else missing)
    has: Vec<bool>,
    /// largest end among the record type's columns, for the short-line check
    need: usize,
}

/// One `Plan` per record type, indexed like `record_type`'s result.
fn plans(layout: &Layout) -> Vec<Plan> {
    let all: Vec<usize> = (0..layout.columns.len()).collect();
    let types: Vec<&[usize]> = match layout.rectype_field {
        None => vec![&all],
        Some(_) => layout.record_types.iter().map(|r| &r.columns[..]).collect(),
    };
    let long = layout.shape == Shape::Long;
    let plan = |(i, cols): (usize, &[usize])| {
        let mut has = vec![!long; if long { layout.columns.len() } else { cols.len() }];
        if long {
            cols.iter().for_each(|&c| has[c] = true);
        }
        let need = cols.iter().map(|&c| layout.columns[c].end).max().unwrap_or(0);
        Plan { table: if long { 0 } else { i }, has, need }
    };
    types.into_iter().enumerate().map(plan).collect()
}

/// Parse a chunk up to `limit` lines counted as `count_records` counts them. A `BadValue` error's
/// `line` is chunk-local here; the reader adds the earlier chunks' lines.
pub(crate) fn parse_chunk(chunk: &[u8], layout: &Layout, opts: &ReadOptions, limit: u64) -> Result<ChunkResult, ReadError> {
    let tabs = tables(layout);
    let plans = plans(layout);
    let hier = layout.rectype_field.is_some();
    // exact capacity: pieces live until assembly, so Vec growth slack would add to peak memory
    let mut rows = vec![0; tabs.len()];
    let mut add = |rt: usize| rows[plans[rt].table] += 1;
    let known = lines(chunk).map(|l| record_type(l, layout, opts).ok().flatten());
    let n = limit.try_into().unwrap_or(usize::MAX);
    if opts.max_rows_all_lines {
        known.take(n).flatten().for_each(&mut add); // unknown lines count toward the limit too
    } else {
        known.flatten().take(n).for_each(&mut add);
    }
    let mut out: Vec<Table> = tabs
        .iter()
        .zip(&rows)
        .map(|(cols, &n)| Table {
            row_numbers: Vec::with_capacity(if hier { n } else { 0 }),
            columns: cols.iter().map(|&c| empty(&layout.columns[c], n)).collect(),
        })
        .collect();
    let mut failures: Vec<Vec<Failures>> = tabs.iter().map(|t| t.iter().map(|_| Failures::default()).collect()).collect();
    let mut done = vec![0; tabs.len()]; // rows so far per table
    let (mut kept, mut line_no) = (0, 0);
    let (mut seen, mut unknown) = (HashSet::new(), Vec::new());
    for line in lines(chunk) {
        if (if opts.max_rows_all_lines { line_no } else { kept }) == limit {
            break;
        }
        let i = line_no;
        line_no += 1;
        let Some(rt) = record_type(line, layout, opts)? else {
            if let (Some(field), true) = (layout.rectype_field, opts.warn_unknown_rectype) {
                let v = rectype(line, field, opts);
                if seen.insert(v) {
                    unknown.push(v.to_vec());
                }
            }
            continue;
        };
        let plan = &plans[rt];
        if opts.short_line == ShortLine::Error && line.len() < plan.need {
            return Err(ReadError::ShortLine);
        }
        let (t, table) = (plan.table, &mut out[plan.table]);
        let cols = tabs[t].iter().zip(&plan.has).zip(&mut table.columns).zip(&mut failures[t]);
        for (((&c, &has), col), fail) in cols {
            let spec = &layout.columns[c];
            push(col, fail, spec, if has { field(line, spec) } else { None }, opts, i, done[t])?;
        }
        if hier {
            table.row_numbers.push(i);
        }
        done[t] += 1;
        kept += 1;
    }
    for c in out.iter_mut().flat_map(|t| &mut t.columns) {
        if let ColumnData::Str { data, .. } = c {
            data.shrink_to_fit();
        }
    }
    Ok(ChunkResult { tables: out, failures, lines: line_no, unknown })
}

/// `n` all-missing rows of the one long (or rectangular) table: hipread's chunked readers give each
/// blank line one.
pub(crate) fn missing_rows(n: u64, layout: &Layout, opts: &ReadOptions) -> ChunkResult {
    let mut r = parse_chunk(b"", layout, opts, 0).expect("an empty chunk parses");
    let t = &mut r.tables[0];
    for (col, spec) in t.columns.iter_mut().zip(&layout.columns) {
        for _ in 0..n {
            push(col, &mut Failures::default(), spec, None, opts, 0, 0).expect("a missing field can't fail");
        }
    }
    if layout.rectype_field.is_some() {
        t.row_numbers.extend(0..n);
    }
    r.lines = n;
    r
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
            None => opts.missing_f64,
            Some((_, Some(x))) => apply_decimals(x, spec.decimals),
            Some((t, None)) => {
                bad(t, fail)?;
                opts.missing_f64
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
