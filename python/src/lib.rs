use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use ipumsfast_core::{BadValue, ColumnData, ColumnSpec, Kind, Layout, ReadError, ReadOptions, RecordType, Shape, ShortLine};
use numpy::PyArray1;
use pyo3::exceptions::{PyKeyboardInterrupt, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyTuple;

type Tables<'py> = Vec<(Option<Bound<'py, PyArray1<u64>>>, Vec<Bound<'py, PyTuple>>)>;

/// Read a fixed-width file with the GIL released; see `ipumsfast._frames` for the payloads.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
fn read<'py>(
    py: Python<'py>,
    path: PathBuf,
    columns: Vec<(String, usize, usize, String, u32)>,
    rectype_field: Option<(usize, usize)>,
    record_types: Vec<(String, Vec<usize>)>,
    shape: &str,
    na_tokens: Vec<String>,
    short_line: &str,
    bad_value: &str,
    trim_rectype: bool,
    max_rows: Option<u64>,
) -> PyResult<(Tables<'py>, Vec<String>)> {
    let columns = columns
        .into_iter()
        .map(|(name, start, end, kind, decimals)| {
            let kind = match kind.as_str() {
                "int32" => Kind::Int32,
                "int64_or_float" => Kind::Int64OrFloat,
                "float64" => Kind::Float64,
                "str" => Kind::Str,
                _ => return Err(invalid("kind", &kind)),
            };
            Ok(ColumnSpec { name, start, end, kind, decimals })
        })
        .collect::<PyResult<_>>()?;
    let layout = Layout {
        columns,
        rectype_field,
        record_types: record_types
            .into_iter()
            .map(|(value, columns)| RecordType { value: value.into_bytes(), columns })
            .collect(),
        shape: match shape {
            "tables" => Shape::Tables,
            "long" => Shape::Long,
            _ => return Err(invalid("shape", shape)),
        },
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let opts = ReadOptions {
        na_tokens: na_tokens.into_iter().map(String::into_bytes).collect(),
        short_line: match short_line {
            "missing" => ShortLine::Missing,
            "error" => ShortLine::Error,
            _ => return Err(invalid("short_line", short_line)),
        },
        bad_value: match bad_value {
            "error" => BadValue::Error,
            "missing_with_warning" => BadValue::MissingWithWarning,
            _ => return Err(invalid("bad_value", bad_value)),
        },
        trim_rectype,
        max_rows,
        max_rows_all_lines: true, // pandas' nrows: the first n non-blank lines, whatever their record type (ruling R16)
        missing_f64: f64::NAN,    // a quiet NaN; R's NA is a signalling one that numpy warns on (ruling R17)
        cancel: Some(cancel.clone()),
        ..ReadOptions::default() // keeps IPUMSFAST_CHUNK_BYTES
    };
    let rectangular = layout.rectype_field.is_none();

    let (tx, mut rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = tx.send(ipumsfast_core::read(&path, &layout, &opts));
    });
    let received = loop {
        // Receiver isn't Sync, so it moves into the GIL-free closure and back out
        let r;
        (r, rx) = py.detach(move || (rx.recv_timeout(Duration::from_millis(100)), rx));
        match r {
            Ok(r) => break Ok(r),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Err(e) = py.check_signals() {
                    cancel.store(true, Relaxed);
                    break Err(e);
                }
            }
            // the worker panicked; join below re-raises it
            Err(mpsc::RecvTimeoutError::Disconnected) => break Ok(Err(ReadError::Cancelled)),
        }
    };
    // always join, so no reader thread outlives this call (it stops within a chunk once cancelled)
    if let Err(panic) = py.detach(|| worker.join()) {
        std::panic::resume_unwind(panic);
    }
    let out = received?.map_err(|e| match e {
        ReadError::Io(e) => e.into(), // OSError, or its subclass such as FileNotFoundError
        ReadError::Cancelled => PyKeyboardInterrupt::new_err(e.to_string()),
        e => PyValueError::new_err(e.to_string()),
    })?;

    let tables = out
        .tables
        .into_iter()
        .map(|t| {
            let rows = (!rectangular).then(|| PyArray1::from_vec(py, t.row_numbers));
            let cols = t.columns.into_iter().map(|c| column(py, c)).collect::<PyResult<_>>()?;
            Ok((rows, cols))
        })
        .collect::<PyResult<_>>()?;
    Ok((tables, out.warnings))
}

fn invalid(what: &str, value: &str) -> PyErr {
    PyValueError::new_err(format!("invalid {what}: {value:?}"))
}

fn column(py: Python<'_>, c: ColumnData) -> PyResult<Bound<'_, PyTuple>> {
    match c {
        ColumnData::Int32(v) => ("int32", PyArray1::from_vec(py, v)).into_pyobject(py),
        ColumnData::Int64 { values, missing } => {
            ("int64", PyArray1::from_vec(py, values), PyArray1::from_vec(py, missing)).into_pyobject(py)
        }
        ColumnData::NullableFloat64 { values, missing } => {
            ("nullable_float64", PyArray1::from_vec(py, values), PyArray1::from_vec(py, missing)).into_pyobject(py)
        }
        ColumnData::Float64(v) => ("float64", PyArray1::from_vec(py, v)).into_pyobject(py),
        ColumnData::Str { offsets, data, missing } => {
            let null_count = missing.iter().filter(|&&m| m).count();
            // Arrow validity bitmap: LSB-first, 1 = valid; omitted when nothing is missing
            let bitmap = (null_count > 0).then(|| {
                let bits = missing.chunks(8);
                let bits = bits.map(|c| c.iter().rev().fold(0u8, |b, &m| (b << 1) | !m as u8));
                PyArray1::from_vec(py, bits.collect())
            });
            let (offsets, data) = (PyArray1::from_vec(py, offsets), PyArray1::from_vec(py, data));
            ("str", offsets, data, bitmap, null_count).into_pyobject(py)
        }
    }
}

#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(read, m)?)
}
