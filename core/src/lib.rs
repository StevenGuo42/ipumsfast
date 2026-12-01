mod assemble;
#[allow(dead_code)] // helpers are consumed by later tasks
mod field;
mod parse;
mod reader;
#[allow(dead_code)] // consumed by the reader task
mod source;
mod spec;

pub use field::{decode_latin1, R_NA_INTEGER, R_NA_REAL};
pub use spec::*;
