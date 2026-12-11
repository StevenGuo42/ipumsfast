use std::sync::{atomic::AtomicBool, Arc};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Int32,
    Int64OrFloat,
    Float64,
    Str,
}

#[derive(Clone, Debug)]
pub struct ColumnSpec {
    pub name: String,
    /// 0-based byte offset
    pub start: usize,
    /// exclusive
    pub end: usize,
    pub kind: Kind,
    pub decimals: u32,
}

#[derive(Clone, Debug)]
pub struct RecordType {
    pub value: Vec<u8>,
    /// indexes into `Layout.columns`, output order
    pub columns: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Tables,
    Long,
}

/// With `rectype_field == None` the file is rectangular: `record_types` is ignored and the
/// output is one table with all `columns` in order. With `Some((start, end))` (0-based,
/// exclusive end), `Shape::Tables` gives one table per record type (its `columns` order) and
/// `Shape::Long` gives one table with all `columns`, missing where a column isn't in that
/// line's record type.
#[derive(Clone, Debug)]
pub struct Layout {
    pub columns: Vec<ColumnSpec>,
    pub rectype_field: Option<(usize, usize)>,
    pub record_types: Vec<RecordType>,
    pub shape: Shape,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShortLine {
    Missing,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BadValue {
    Error,
    MissingWithWarning,
}

#[derive(Clone, Debug)]
pub struct ReadOptions {
    pub na_tokens: Vec<Vec<u8>>,
    pub short_line: ShortLine,
    pub bad_value: BadValue,
    pub trim_rectype: bool,
    pub warn_unknown_rectype: bool,
    pub max_rows: Option<u64>,
    /// `max_rows` counts every non-blank line, record types not read and unknown ones included (pandas'
    /// `nrows`); otherwise only the records kept (hipread's `n_max`)
    pub max_rows_all_lines: bool,
    /// written for a missing `Kind::Float64` cell
    pub missing_f64: f64,
    pub chunk_bytes: usize,
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for ReadOptions {
    fn default() -> Self {
        ReadOptions {
            na_tokens: vec![],
            short_line: ShortLine::Missing,
            bad_value: BadValue::Error,
            trim_rectype: false,
            warn_unknown_rectype: false,
            max_rows: None,
            max_rows_all_lines: false,
            missing_f64: crate::R_NA_REAL,
            chunk_bytes: std::env::var("IPUMSFAST_CHUNK_BYTES")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(8 * 1024 * 1024),
            cancel: None,
        }
    }
}
