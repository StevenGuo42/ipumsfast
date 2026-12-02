mod assemble;
mod field;
mod parse;
mod reader;
mod source;
mod spec;
mod stream;

pub use field::{decode_latin1, R_NA_INTEGER, R_NA_REAL};
pub use reader::{read, ColumnData, ReadError, ReadOutput, Table};
pub use spec::*;
pub use stream::{Batch, Batching, Stream};
