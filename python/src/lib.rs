use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use ipumsfast_core::{BadValue, Batching, ReadOutput, ColumnData, ColumnSpec, Kind, Layout, ReadError, ReadOptions, RecordType, Shape, ShortLine};
use numpy::PyArray1;
use pyo3::exceptions::{PyKeyboardInterrupt, PyRuntimeError, PyValueError};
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
    let (layout, opts, cancel) =
        build(columns, rectype_field, record_types, shape, na_tokens, short_line, bad_value, trim_rectype, max_rows)?;
    let rectangular = layout.rectype_field.is_none();
    let out = run_cancellable(py, &cancel, move || ipumsfast_core::read(&path, &layout, &opts))?.map_err(core_err)?;
    convert(py, out, rectangular)
}

#[allow(clippy::too_many_arguments)]
fn build(
    columns: Vec<(String, usize, usize, String, u32)>,
    rectype_field: Option<(usize, usize)>,
    record_types: Vec<(String, Vec<usize>)>,
    shape: &str,
    na_tokens: Vec<String>,
    short_line: &str,
    bad_value: &str,
    trim_rectype: bool,
    max_rows: Option<u64>,
) -> PyResult<(Layout, ReadOptions, Arc<AtomicBool>)> {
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
    Ok((layout, opts, cancel))
}

/// Run `f` on a worker thread with the GIL released, polling for Ctrl-C; on Ctrl-C set `cancel`, join the
/// worker (it stops within a chunk), drop its result and raise.
fn run_cancellable<T: Send + 'static>(
    py: Python<'_>,
    cancel: &AtomicBool,
    f: impl FnOnce() -> T + Send + 'static,
) -> PyResult<T> {
    let (tx, mut rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = tx.send(f());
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
            // placeholder only: resume_unwind below always overrides it
            Err(mpsc::RecvTimeoutError::Disconnected) => break Err(PyKeyboardInterrupt::new_err("worker panicked")),
        }
    };
    // always join, so no reader thread outlives this call
    if let Err(panic) = py.detach(|| worker.join()) {
        std::panic::resume_unwind(panic);
    }
    // after a cancel `rx` may still hold the worker's result (e.g. a Stream): drop it without the GIL
    py.detach(move || drop(rx));
    received
}

fn core_err(e: ReadError) -> PyErr {
    match e {
        ReadError::Io(e) => e.into(), // OSError, or its subclass such as FileNotFoundError
        ReadError::Cancelled => PyKeyboardInterrupt::new_err(e.to_string()),
        e => PyValueError::new_err(e.to_string()),
    }
}

fn convert<'py>(py: Python<'py>, out: ReadOutput, rectangular: bool) -> PyResult<(Tables<'py>, Vec<String>)> {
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

enum State {
    Open(ipumsfast_core::Stream),
    Busy, // a next_batch holds the core stream on its worker thread
    Closed,
}

/// Streaming reader: `next_batch(n)` returns the next n records as `(tables, warnings, lines)`, `None` at the end.
#[pyclass]
struct Stream {
    state: Mutex<State>,
    cancel: Arc<AtomicBool>,
    rectangular: bool,
}

#[pymethods]
impl Stream {
    #[new]
    #[allow(clippy::too_many_arguments)]
    fn new(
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
    ) -> PyResult<Self> {
        let (layout, opts, cancel) =
            build(columns, rectype_field, record_types, shape, na_tokens, short_line, bad_value, trim_rectype, max_rows)?;
        let rectangular = layout.rectype_field.is_none();
        let stream = ipumsfast_core::Stream::open(&path, layout, opts, Batching::Rows).map_err(core_err)?;
        Ok(Stream { state: Mutex::new(State::Open(stream)), cancel, rectangular })
    }

    fn next_batch<'py>(&self, py: Python<'py>, n: u64) -> PyResult<Option<(Tables<'py>, Vec<String>, u64)>> {
        let prev = std::mem::replace(&mut *self.state.lock().unwrap(), State::Busy); // guard dropped here
        let mut stream = match prev {
            State::Open(s) => s,
            State::Busy => return Err(PyRuntimeError::new_err("stream is busy")),
            State::Closed => {
                *self.state.lock().unwrap() = State::Closed;
                return Err(PyValueError::new_err("stream is closed"));
            }
        };
        let (stream, result) = match run_cancellable(py, &self.cancel, move || {
            let r = stream.next_batch(n);
            (stream, r)
        }) {
            Ok(x) => x,
            Err(e) => {
                // Ctrl-C: run_cancellable already joined and dropped the stream
                *self.state.lock().unwrap() = State::Closed;
                return Err(e);
            }
        };
        let mut state = self.state.lock().unwrap();
        if matches!(*state, State::Closed) {
            // close() ran meanwhile: it could only mark and cancel; drop (join, close file) here, GIL released
            drop(state);
            py.detach(move || drop(stream));
            return Err(PyValueError::new_err("stream is closed"));
        }
        *state = State::Open(stream);
        drop(state);
        match result.map_err(core_err)? {
            None => Ok(None),
            Some(b) => {
                let (tables, warnings) = convert(py, b.output, self.rectangular)?;
                Ok(Some((tables, warnings, b.lines)))
            }
        }
    }

    /// Idempotent. While a `next_batch` is in flight it only marks the stream closed and cancels that batch (joining
    /// here could deadlock on the GIL); the batch then drops the stream before returning.
    fn close(&self, py: Python<'_>) {
        self.cancel.store(true, Relaxed);
        let old = std::mem::replace(&mut *self.state.lock().unwrap(), State::Closed);
        py.detach(move || drop(old));
    }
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
    m.add_class::<Stream>()?;
    m.add_function(wrap_pyfunction!(read, m)?)
}
