use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::sync_channel;

use rayon::iter::{ParallelBridge, ParallelIterator};

use crate::parse::{count_records, parse_chunk, ChunkResult};
use crate::source::open_chunks;
use crate::{assemble::assemble, Layout, ReadOptions};

#[derive(Debug, PartialEq)]
pub struct ReadOutput {
    pub tables: Vec<Table>,
    pub warnings: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub struct Table {
    /// 0-based index among non-blank lines; empty when rectangular
    pub row_numbers: Vec<u64>,
    /// table column order
    pub columns: Vec<ColumnData>,
}

#[derive(Debug, PartialEq)]
pub enum ColumnData {
    /// missing = R_NA_INTEGER
    Int32(Vec<i32>),
    Int64 { values: Vec<i64>, missing: Vec<bool> },
    NullableFloat64 { values: Vec<f64>, missing: Vec<bool> },
    /// missing = `ReadOptions::missing_f64`
    Float64(Vec<f64>),
    /// `offsets` has n+1 entries; `data` is UTF-8
    Str { offsets: Vec<i64>, data: Vec<u8>, missing: Vec<bool> },
}

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("Line is too short for rectype.")]
    ShortLine,
    #[error("rectype variable cannot be longer than line.")]
    ShortRectype,
    /// `line` is 1-based among the file's non-blank lines.
    #[error("In variable '{column}', could not convert '{value}' on line {line}")]
    BadValue { column: String, value: String, line: u64 },
    #[error("read cancelled")]
    Cancelled,
    /// `Stream::next_batch` after an earlier error, with that error's message
    #[error("stream failed earlier: {0}")]
    Failed(String),
    #[error("invalid layout: {0}")]
    Layout(String),
}

/// Read a fixed-width file: one thread reads line-aligned chunks, rayon parses them, and the
/// pieces are assembled in chunk order.
pub fn read(path: &Path, layout: &Layout, opts: &ReadOptions) -> Result<ReadOutput, ReadError> {
    check(layout)?;
    let cancelled = || opts.cancel.as_ref().is_some_and(|c| c.load(Relaxed));
    let mut chunks = open_chunks(path, opts.chunk_bytes, opts.cancel.clone())?.enumerate();
    // lowest chunk index that failed; chunks after it need not be parsed
    let first_err = AtomicUsize::new(usize::MAX);
    let (tx, rx) = sync_channel(2 * rayon::current_num_threads());

    let mut results: Vec<_> = std::thread::scope(|s| {
        let first_err = &first_err;
        s.spawn(move || {
            // records still wanted; counted here so each chunk is parsed only up to max_rows
            let mut left = opts.max_rows.unwrap_or(u64::MAX);
            while left > 0 && !cancelled() && first_err.load(Relaxed) == usize::MAX {
                let Some((idx, chunk)) = chunks.next() else { break };
                let limit = left;
                if let (Some(_), Ok(c)) = (opts.max_rows, &chunk) {
                    left = left.saturating_sub(count_records(c, layout, opts));
                }
                // a closed channel means the parse side is gone; just stop
                if tx.send((idx, chunk, limit)).is_err() {
                    break;
                }
            }
        });
        rx.into_iter()
            .par_bridge()
            .filter_map(|(idx, chunk, limit)| {
                if cancelled() || idx > first_err.load(Relaxed) {
                    return None; // drain without work so the reader thread never blocks forever
                }
                let r = chunk.map_err(ReadError::from).and_then(|c| parse_chunk(&c, layout, opts, limit));
                if r.is_err() {
                    first_err.fetch_min(idx, Relaxed);
                }
                Some((idx, r))
            })
            .collect()
    });
    if cancelled() {
        return Err(ReadError::Cancelled);
    }
    results.sort_unstable_by_key(|r| r.0);
    join(results.into_iter().map(|r| r.1), layout, opts)
}

/// Assemble chunk results given in file order, or return the first error, a `BadValue` line counted
/// from the first chunk.
pub(crate) fn join(
    results: impl Iterator<Item = Result<ChunkResult, ReadError>>,
    layout: &Layout,
    opts: &ReadOptions,
) -> Result<ReadOutput, ReadError> {
    let mut ok = Vec::with_capacity(results.size_hint().0);
    let mut lines = 0;
    for r in results {
        match r {
            Ok(c) => {
                lines += c.lines;
                ok.push(c);
            }
            Err(ReadError::BadValue { column, value, line }) => {
                return Err(ReadError::BadValue { column, value, line: line + lines });
            }
            Err(e) => return Err(e),
        }
    }
    if ok.is_empty() {
        ok.push(parse_chunk(b"", layout, opts, 0)?); // empty file: still one table of empty columns
    }
    Ok(assemble(ok, layout))
}

/// Ruling R7: a bad layout is an error here, not a panic in a rayon worker (which would cross
/// into Python or R and can kill the user's session).
pub(crate) fn check(layout: &Layout) -> Result<(), ReadError> {
    let bad = |m: String| Err(ReadError::Layout(m));
    if let Some(c) = layout.columns.iter().find(|c| c.start > c.end) {
        return bad(format!("column '{}' starts after its end", c.name));
    }
    if let Some(c) = layout.columns.iter().find(|c| c.decimals > 18) {
        return bad(format!("column '{}' has more than 18 implied decimals", c.name));
    }
    if layout.record_types.iter().flat_map(|r| &r.columns).any(|&c| c >= layout.columns.len()) {
        return bad("record type column index out of range".into());
    }
    match layout.rectype_field {
        Some((start, end)) if start > end => bad("rectype field starts after its end".into()),
        Some(_) if layout.record_types.is_empty() => bad("rectype field given without record types".into()),
        _ => Ok(()),
    }
}
