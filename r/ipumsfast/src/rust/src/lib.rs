use std::path::Path;

use extendr_api::prelude::*;
use ipumsfast_core::{
    BadValue, Batching, ColumnData, ColumnSpec, Kind, Layout, ReadOptions, ReadOutput, RecordType, Shape, ShortLine,
    Stream, R_NA_REAL,
};

type Res<T> = std::result::Result<T, String>;
/// `fwf_stream_open`'s stream, `None` once closed
type Handle = ExternalPtr<Option<Stream>>;
const CLOSED: &str = "stream is closed";

/// Read a fixed-width file with the Rust core. `starts` are 0-based, `ends` exclusive;
/// `rt_start = rt_end = -1` means rectangular; `rt_columns` holds 1-based column numbers;
/// `max_rows < 0` means no limit. Returns `list(tables, n, warnings)`.
/// @noRd
#[extendr]
#[allow(clippy::too_many_arguments)]
fn fwf_read(
    path: &str,
    names: Vec<String>,
    starts: Vec<i32>,
    ends: Vec<i32>,
    kinds: Vec<String>,
    decimals: Vec<i32>,
    rt_start: i32,
    rt_end: i32,
    rt_values: Vec<String>,
    rt_columns: List,
    shape: &str,
    max_rows: f64,
) -> Res<List> {
    let read = || -> Res<List> {
        let layout = layout(names, starts, ends, kinds, decimals, rt_start, rt_end, rt_values, rt_columns, shape)?;
        let opts = ReadOptions { max_rows: (max_rows >= 0.0).then_some(max_rows as u64), ..options() };
        // shortcut: R reads can't be interrupted (no R_CheckUserInterrupt while the core runs);
        // upgrade by reading on a worker thread and polling for interrupts here, as the Python binding does.
        let out = ipumsfast_core::read(Path::new(path), &layout, &opts).map_err(|e| e.to_string())?;
        let (tables, n, warnings) = convert(out)?;
        Ok(list!(tables = tables, n = n, warnings = warnings))
    };
    read().map_err(escape)
}

/// Open a hipread-style stream (`Batching::Hipread`) of the file; arguments as `fwf_read`'s but `max_rows`.
/// Returns an external pointer whose finalizer drops the stream.
/// @noRd
#[extendr]
#[allow(clippy::too_many_arguments)]
fn fwf_stream_open(
    path: &str,
    names: Vec<String>,
    starts: Vec<i32>,
    ends: Vec<i32>,
    kinds: Vec<String>,
    decimals: Vec<i32>,
    rt_start: i32,
    rt_end: i32,
    rt_values: Vec<String>,
    rt_columns: List,
    shape: &str,
) -> Res<Handle> {
    let open = || -> Res<Handle> {
        let layout = layout(names, starts, ends, kinds, decimals, rt_start, rt_end, rt_values, rt_columns, shape)?;
        let s = Stream::open(Path::new(path), layout, options(), Batching::Hipread).map_err(|e| e.to_string())?;
        Ok(ExternalPtr::new(Some(s)))
    };
    open().map_err(escape)
}

/// The stream's next `n` lines as `list(tables, n, warnings, lines)`: `fwf_read`'s value plus the
/// lines taken. `NULL` once the file is done. `n` is a double so it can exceed R's integers.
/// @noRd
#[extendr]
fn fwf_stream_next(stream: Robj, n: f64) -> Res<Robj> {
    let next = || -> Res<Robj> {
        if !(n >= 0.0 && n.is_finite()) {
            return Err("n must be a non-negative number".into()); // NaN too
        }
        let mut h = handle(stream)?.ok_or(CLOSED)?;
        // `as` clamps n to u64's range; as with fwf_read, a batch can't be interrupted
        let Some(b) = h.addr_mut().as_mut().ok_or(CLOSED)?.next_batch(n as u64).map_err(|e| e.to_string())? else {
            return Ok(().into());
        };
        let (tables, n, warnings) = convert(b.output)?;
        Ok(list!(tables = tables, n = n, warnings = warnings, lines = b.lines as f64).into())
    };
    next().map_err(escape)
}

/// True once a batch has reached the end of the file, or the stream has failed.
/// @noRd
#[extendr]
fn fwf_stream_is_done(stream: Robj) -> Res<bool> {
    let is_done = || -> Res<bool> { Ok(handle(stream)?.ok_or(CLOSED)?.addr().as_ref().ok_or(CLOSED)?.is_done()) };
    is_done().map_err(escape)
}

/// Drop the stream now, closing its file, rather than when the pointer is garbage collected. Idempotent.
/// @noRd
#[extendr]
fn fwf_stream_close(stream: Robj) -> Res<()> {
    if let Some(mut h) = handle(stream).map_err(escape)? {
        h.addr_mut().take(); // Stream's drop joins its reader thread
    }
    Ok(())
}

/// The handle behind `fwf_stream_open`'s pointer; `None` for a NULL address, a pointer restored
/// from a saved session and so never opened in this one.
fn handle(stream: Robj) -> Res<Option<Handle>> {
    match Handle::try_from(stream) {
        Err(extendr_api::Error::ExpectedExternalNonNullPtr(_)) => Ok(None),
        h => h.map(Some).map_err(|e| e.to_string()),
    }
}

/// R's read options: hipread's behaviour.
fn options() -> ReadOptions {
    ReadOptions {
        na_tokens: vec![],
        short_line: ShortLine::Error,
        bad_value: BadValue::MissingWithWarning,
        trim_rectype: false,
        warn_unknown_rectype: true,
        max_rows_all_lines: false, // hipread's n_max: records of the record types read
        missing_f64: R_NA_REAL,
        ..ReadOptions::default() // keeps IPUMSFAST_CHUNK_BYTES
    }
}

/// `out`'s tables as lists of R columns, their row counts, and its warnings.
fn convert(out: ReadOutput) -> Res<(List, Vec<i32>, Vec<String>)> {
    let mut n = Vec::with_capacity(out.tables.len());
    let mut tables = Vec::with_capacity(out.tables.len());
    for t in out.tables {
        let rows = t.columns.first().map_or(t.row_numbers.len(), len);
        n.push(i32::try_from(rows).map_err(|_| format!("{rows} rows is more than an R table can hold"))?);
        // each Rust column is dropped as soon as its R copy exists
        let cols = t.columns.into_iter().map(column).collect::<Res<Vec<_>>>()?;
        tables.push(List::from_values(cols));
    }
    // warnings quote raw field bytes; a NUL would make mkChar raise an R error (a longjmp through Rust)
    let warnings = out.warnings.iter().map(|w| w.replace('\0', "\\0")).collect();
    Ok((List::from_values(tables), n, warnings))
}

/// extendr passes an error message to Rf_error as a format string, via a CString that can't hold a NUL.
fn escape(e: String) -> String {
    e.replace('%', "%%").replace('\0', "\\0")
}

#[allow(clippy::too_many_arguments)]
fn layout(
    names: Vec<String>,
    starts: Vec<i32>,
    ends: Vec<i32>,
    kinds: Vec<String>,
    decimals: Vec<i32>,
    rt_start: i32,
    rt_end: i32,
    rt_values: Vec<String>,
    rt_columns: List,
    shape: &str,
) -> Res<Layout> {
    let k = names.len();
    if [starts.len(), ends.len(), kinds.len(), decimals.len()] != [k; 4] {
        return Err("names, starts, ends, kinds and decimals must have the same length".into());
    }
    if rt_values.len() != rt_columns.len() {
        return Err("rt_values and rt_columns must have the same length".into());
    }
    let index = |v: i32, what: &str| usize::try_from(v).map_err(|_| format!("{what} must not be NA or negative"));
    let mut columns = Vec::with_capacity(k);
    for ((((name, s), e), kind), d) in names.into_iter().zip(starts).zip(ends).zip(kinds).zip(decimals) {
        let kind = match kind.as_str() {
            "int32" => Kind::Int32,
            "float64" => Kind::Float64,
            "str" => Kind::Str,
            _ => return Err(format!("invalid kind: {kind:?}")),
        };
        let (start, end, decimals) = (index(s, "starts")?, index(e, "ends")?, index(d, "decimals")?);
        columns.push(ColumnSpec { name, start, end, kind, decimals: decimals as u32 }); // < 2^31
    }
    let rectype_field = match (rt_start, rt_end) {
        (-1, -1) => None,
        (s, e) => Some((index(s, "rt_start")?, index(e, "rt_end")?)),
    };
    let mut record_types = Vec::with_capacity(rt_values.len());
    for (value, cols) in rt_values.into_iter().zip(rt_columns.values()) {
        let cols = cols.as_integer_slice().ok_or("rt_columns must be a list of integer vectors")?;
        let columns = cols
            .iter()
            .map(|&c| usize::try_from(c).ok().and_then(|c| c.checked_sub(1)))
            .collect::<Option<_>>()
            .ok_or("rt_columns must hold 1-based column numbers")?;
        record_types.push(RecordType { value: value.into_bytes(), columns });
    }
    let shape = match shape {
        "tables" => Shape::Tables,
        "long" => Shape::Long,
        _ => return Err(format!("invalid shape: {shape:?}")),
    };
    Ok(Layout { columns, rectype_field, record_types, shape })
}

fn len(c: &ColumnData) -> usize {
    match c {
        ColumnData::Int32(v) => v.len(),
        ColumnData::Float64(v) => v.len(),
        ColumnData::Str { missing, .. }
        | ColumnData::Int64 { missing, .. }
        | ColumnData::NullableFloat64 { missing, .. } => missing.len(),
    }
}

/// Copy one column into a fresh R vector. NA bit patterns are already R's (i32::MIN, R_NA_REAL).
fn column(c: ColumnData) -> Res<Robj> {
    Ok(match c {
        ColumnData::Int32(v) => v.into(),
        ColumnData::Float64(v) => v.into(),
        ColumnData::Str { offsets, data, missing } => {
            // mkChar would raise an R error (a longjmp through Rust) on a nul
            if data.contains(&0) {
                return Err("a string field contains a nul byte".into());
            }
            let s = std::str::from_utf8(&data).map_err(|e| e.to_string())?;
            let at = |i: usize| offsets[i] as usize;
            (0..missing.len()).map(|i| (!missing[i]).then(|| &s[at(i)..at(i + 1)])).collect_robj()
        }
        ColumnData::Int64 { .. } | ColumnData::NullableFloat64 { .. } => {
            unreachable!("the R binding builds only int32, float64 and str columns")
        }
    })
}

extendr_module! {
    mod ipumsfast;
    fn fwf_read;
    fn fwf_stream_open;
    fn fwf_stream_next;
    fn fwf_stream_is_done;
    fn fwf_stream_close;
}
