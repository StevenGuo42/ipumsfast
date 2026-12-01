use std::collections::HashSet;

use crate::field::decode_latin1;
use crate::parse::{tables, to_float, ChunkResult, Failures};
use crate::{ColumnData, Layout, ReadOutput, Table};

/// Join chunk pieces (given in chunk order) one column at a time, dropping each column's pieces
/// once copied, so peak memory stays near the output size plus one column.
pub(crate) fn assemble(mut chunks: Vec<ChunkResult>, layout: &Layout) -> ReadOutput {
    let mut seen = HashSet::new();
    let mut warnings: Vec<String> = chunks
        .iter()
        .flat_map(|c| &c.unknown)
        .filter(|v| seen.insert(*v))
        .map(|v| format!("Data has unknown record type '{}'", decode_latin1(v)))
        .collect();
    let mut out = Vec::new();
    for (t, cols) in tables(layout).iter().enumerate() {
        // table rows and file lines before each chunk
        let (mut rows, mut lines) = (0, 0);
        let mut before = Vec::with_capacity(chunks.len());
        for c in &chunks {
            before.push((rows, lines));
            rows += c.tables[t].columns.first().map_or(0, |c| size(c).0) as u64;
            lines += c.lines;
        }

        let mut row_numbers = Vec::with_capacity(chunks.iter().map(|c| c.tables[t].row_numbers.len()).sum());
        for (c, &(_, lines)) in chunks.iter_mut().zip(&before) {
            row_numbers.extend(std::mem::take(&mut c.tables[t].row_numbers).into_iter().map(|r| r + lines));
        }

        let mut columns = Vec::with_capacity(cols.len());
        for (j, &ci) in cols.iter().enumerate() {
            let pieces = chunks.iter_mut().map(|c| std::mem::replace(&mut c.tables[t].columns[j], ColumnData::Int32(vec![])));
            let col = concat(pieces.collect());
            let fails = chunks.iter().zip(&before).map(|(c, &(rows, _))| (&c.failures[t][j], rows));
            warnings.extend(warning(&layout.columns[ci].name, &col, fails));
            columns.push(col);
        }
        out.push(Table { row_numbers, columns });
    }
    ReadOutput { tables: out, warnings }
}

fn concat(pieces: Vec<ColumnData>) -> ColumnData {
    let float = pieces.iter().any(|p| matches!(p, ColumnData::NullableFloat64 { .. }));
    let fix = |p| if float { to_float(p) } else { p };
    let (rows, bytes) = pieces.iter().map(size).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    let mut it = pieces.into_iter();
    let mut out = fix(it.next().expect("reader passes at least one chunk"));
    let (r, b) = size(&out);
    reserve(&mut out, rows - r, bytes - b); // exact, so appending never reallocates
    for p in it {
        append(&mut out, fix(p));
    }
    out
}

/// (rows, string bytes)
fn size(c: &ColumnData) -> (usize, usize) {
    match c {
        ColumnData::Int32(v) => (v.len(), 0),
        ColumnData::Float64(v) => (v.len(), 0),
        ColumnData::Int64 { values, .. } => (values.len(), 0),
        ColumnData::NullableFloat64 { values, .. } => (values.len(), 0),
        ColumnData::Str { data, missing, .. } => (missing.len(), data.len()),
    }
}

fn reserve(c: &mut ColumnData, rows: usize, bytes: usize) {
    match c {
        ColumnData::Int32(v) => v.reserve_exact(rows),
        ColumnData::Float64(v) => v.reserve_exact(rows),
        ColumnData::Int64 { values, missing } => {
            values.reserve_exact(rows);
            missing.reserve_exact(rows);
        }
        ColumnData::NullableFloat64 { values, missing } => {
            values.reserve_exact(rows);
            missing.reserve_exact(rows);
        }
        ColumnData::Str { offsets, data, missing } => {
            offsets.reserve_exact(rows);
            data.reserve_exact(bytes);
            missing.reserve_exact(rows);
        }
    }
}

fn append(out: &mut ColumnData, p: ColumnData) {
    use ColumnData::*;
    match (out, p) {
        (Int32(a), Int32(b)) => a.extend(b),
        (Float64(a), Float64(b)) => a.extend(b),
        (Int64 { values: a, missing: am }, Int64 { values: b, missing: bm }) => {
            a.extend(b);
            am.extend(bm);
        }
        (NullableFloat64 { values: a, missing: am }, NullableFloat64 { values: b, missing: bm }) => {
            a.extend(b);
            am.extend(bm);
        }
        (Str { offsets: ao, data: ad, missing: am }, Str { offsets: bo, data: bd, missing: bm }) => {
            let base = ad.len() as i64;
            ao.extend(bo[1..].iter().map(|o| o + base));
            ad.extend(bd);
            am.extend(bm);
        }
        _ => unreachable!("pieces of one column share a kind"),
    }
}

/// hipread's `describe_failures` text, or `None` when nothing failed. `fails` gives each chunk's
/// failures with the table rows before that chunk.
fn warning<'a>(name: &str, col: &ColumnData, fails: impl Iterator<Item = (&'a Failures, u64)>) -> Option<String> {
    let mut count = 0;
    let mut first = Vec::new();
    for (f, rows) in fails {
        count += f.count;
        first.extend(f.first.iter().take(5 - first.len()).map(|(v, r)| format!("'{v}' ({})", r + rows + 1)));
    }
    let ty = if matches!(col, ColumnData::Int32(_)) { "integer" } else { "double" };
    (count > 0).then(|| {
        format!(
            "In variable '{name}', could not convert {count} values to {ty}; Values (and row numbers) of first {} failures: {}",
            first.len(),
            first.join(", ")
        )
    })
}
