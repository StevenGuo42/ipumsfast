use std::io;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use rayon::iter::{IntoParallelIterator, ParallelIterator};

use crate::field::decode_latin1;
use crate::parse::{missing_rows, parse_chunk, record_type, rectype};
use crate::reader::{check, join};
use crate::source::open_chunks;
use crate::{Layout, ReadError, ReadOptions, ReadOutput, Shape};

/// What `Stream::next_batch`'s `n` counts, and where a batch ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Batching {
    /// pandas `read_fwf` chunks: `n` records counted as `read` counts them for `max_rows`, which
    /// caps the whole stream
    Rows,
    /// hipread's chunked and yield readers: `n` lines, blank ones included (a missing row each in
    /// `Shape::Long`); a line of an unknown record type is dropped and ends the batch.
    /// `max_rows` is ignored.
    Hipread,
}

#[derive(Debug, PartialEq)]
pub struct Batch {
    /// row numbers and conversion-warning rows count from the batch's first line
    pub output: ReadOutput,
    /// records (`Rows`) or lines (`Hipread`) the batch took
    pub lines: u64,
}

/// A file read batch by batch: a reader thread reads raw chunks ahead into a bounded channel, and
/// each batch is cut from them on the calling thread, then parsed in parallel.
pub struct Stream {
    layout: Layout,
    opts: ReadOptions,
    batching: Batching,
    rx: Receiver<io::Result<Vec<u8>>>,
    reader: Option<JoinHandle<()>>,
    /// set on drop; also stops the reader inside a line longer than a chunk
    stop: Arc<AtomicBool>,
    /// current raw chunk and the start of its next line
    buf: Arc<Vec<u8>>,
    pos: usize,
    /// `Rows`: records still wanted under `max_rows`
    left: u64,
    done: bool,
    /// a batch's pieces end after about this many bytes, so even a batch inside one raw chunk
    /// parses in parallel
    split: usize,
    /// message of the error that failed the stream
    failed: Option<String>,
    /// lines earlier batches parsed, as `join` counts them, so a `BadValue`'s line counts from the
    /// file's start (in `Rows`, the file's non-blank lines)
    seen: u64,
}

/// Part of a batch, parsed on its own.
enum Piece {
    Bytes(Arc<Vec<u8>>, Range<usize>),
    /// rows for blank lines (`Hipread`, `Shape::Long`)
    Missing(u64),
}

impl Stream {
    pub fn open(path: &Path, layout: Layout, opts: ReadOptions, batching: Batching) -> Result<Stream, ReadError> {
        check(&layout)?;
        let stop = Arc::new(AtomicBool::new(false));
        let chunks = open_chunks(path, opts.chunk_bytes, Some(stop.clone()))?;
        let (tx, rx) = sync_channel(2 * rayon::current_num_threads());
        let reader = std::thread::spawn(move || {
            for c in chunks {
                // a closed channel means the stream is gone; just stop
                if tx.send(c).is_err() {
                    break;
                }
            }
        });
        let left = match batching {
            Batching::Rows => opts.max_rows.unwrap_or(u64::MAX),
            Batching::Hipread => u64::MAX,
        };
        let split = (opts.chunk_bytes / rayon::current_num_threads()).max(256 << 10);
        let (buf, pos, done, failed, seen) = (Arc::default(), 0, false, None, 0);
        Ok(Stream { layout, opts, batching, rx, reader: Some(reader), stop, buf, pos, left, done, split, failed, seen })
    }

    /// The next batch of `n` (see `Batching`), or `None` once the file is done. An empty file gives
    /// no batch at all in `Rows`, and one empty batch in `Hipread`, as hipread's readers do. After an
    /// error every later call fails too, rather than lose the lines that batch had taken.
    pub fn next_batch(&mut self, n: u64) -> Result<Option<Batch>, ReadError> {
        if let Some(e) = &self.failed {
            return Err(ReadError::Failed(e.clone()));
        }
        let r = self.batch(n);
        if let Err(e) = &r {
            self.failed = Some(e.to_string());
        }
        r
    }

    fn batch(&mut self, n: u64) -> Result<Option<Batch>, ReadError> {
        if cancelled(&self.opts) {
            return Err(ReadError::Cancelled);
        }
        if self.batching == Batching::Rows && self.buf.is_empty() && !self.done {
            // nothing read yet (chunks are never empty): find out now whether the file is empty
            match self.recv()? {
                Some(c) => self.buf = Arc::new(c),
                None => self.done = true,
            }
        }
        if self.done {
            return Ok(None);
        }
        let (pieces, lines, warning) = self.cut(n.min(self.left))?;
        if self.batching == Batching::Rows {
            self.left -= lines;
            self.done |= self.left == 0;
            if lines == 0 && n > 0 {
                // shortcut: lines after the last record aren't parsed, so a hierarchical file loses their
                // unknown-record-type warnings or ShortRectype error; Python streams only rectangular files
                return Ok(None);
            }
        }
        let (layout, opts) = (&self.layout, &self.opts);
        let results: Vec<_> = pieces
            .into_par_iter()
            .map(|p| match p {
                _ if cancelled(opts) => Err(ReadError::Cancelled),
                Piece::Bytes(b, r) => parse_chunk(&b[r], layout, opts, u64::MAX),
                Piece::Missing(k) => Ok(missing_rows(k, layout, opts)),
            })
            .collect();
        if cancelled(opts) {
            return Err(ReadError::Cancelled);
        }
        let seen: u64 = results.iter().flatten().map(|c| c.lines).sum();
        let mut output = match join(results.into_iter(), layout, opts) {
            Err(ReadError::BadValue { column, value, line }) => {
                return Err(ReadError::BadValue { column, value, line: line + self.seen });
            }
            r => r?,
        };
        self.seen += seen;
        if let Some(w) = warning {
            output.warnings.insert(0, w);
        }
        Ok(Some(Batch { output, lines }))
    }

    /// True once a batch has reached the end of the file, or the stream has failed (`next_batch`
    /// then keeps failing).
    pub fn is_done(&self) -> bool {
        self.done || self.failed.is_some()
    }

    /// The next raw chunk, `None` at the end of the file. Polls so a cancel isn't stuck behind a
    /// slow read.
    fn recv(&mut self) -> Result<Option<Vec<u8>>, ReadError> {
        loop {
            if cancelled(&self.opts) {
                return Err(ReadError::Cancelled);
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(c) => return Ok(Some(c?)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    // re-raise a reader panic, as `read` does, instead of ending the data early
                    if let Some(Err(panic)) = self.reader.take().map(JoinHandle::join) {
                        std::panic::resume_unwind(panic);
                    }
                    return Ok(None);
                }
            }
        }
    }

    /// Take the lines of a batch of `n`: the pieces to parse in order, the count taken, and hipread's
    /// unknown-record-type warning.
    fn cut(&mut self, n: u64) -> Result<(Vec<Piece>, u64, Option<String>), ReadError> {
        let hipread = self.batching == Batching::Hipread;
        let mut pieces = Vec::new();
        let bytes = |pieces: &mut Vec<Piece>, buf: &Arc<Vec<u8>>, r: Range<usize>| {
            if !r.is_empty() {
                pieces.push(Piece::Bytes(buf.clone(), r));
            }
        };
        let mut from = self.pos; // start of the current piece in `buf`
        let (mut taken, mut warning) = (0, None);
        while taken < n && !self.done {
            if self.pos - from >= self.split {
                bytes(&mut pieces, &self.buf, from..self.pos);
                from = self.pos;
            }
            if self.pos == self.buf.len() {
                bytes(&mut pieces, &self.buf, from..self.pos);
                from = self.pos;
                let Some(c) = self.recv()? else {
                    self.done = true;
                    break;
                };
                (self.buf, self.pos, from) = (Arc::new(c), 0, 0);
            }
            let start = self.pos;
            let end = memchr::memchr(b'\n', &self.buf[start..]).map_or(self.buf.len(), |i| start + i);
            // only the file's last line can lack a '\n': the file ends with it, no empty batch after
            self.done |= end == self.buf.len();
            self.pos = (end + 1).min(self.buf.len());
            let line = &self.buf[start..end];
            if line.is_empty() || line == b"\r" {
                if hipread {
                    taken += 1;
                    if self.layout.shape == Shape::Long {
                        bytes(&mut pieces, &self.buf, from..start);
                        from = self.pos;
                        match pieces.last_mut() {
                            Some(Piece::Missing(k)) => *k += 1,
                            _ => pieces.push(Piece::Missing(1)),
                        }
                    }
                }
                continue;
            }
            let rt = record_type(line, &self.layout, &self.opts);
            if !hipread {
                // as `count_records` counts; a line that errors is left to `parse_chunk` to report
                taken += (self.opts.max_rows_all_lines || matches!(rt, Ok(Some(_)))) as u64;
            } else if rt?.is_some() {
                taken += 1;
            } else {
                bytes(&mut pieces, &self.buf, from..start);
                from = self.pos;
                if let (Some(field), true) = (self.layout.rectype_field, self.opts.warn_unknown_rectype) {
                    let v = decode_latin1(rectype(line, field, &self.opts));
                    warning = Some(format!("Data has unknown record type '{v}'"));
                }
                break;
            }
        }
        bytes(&mut pieces, &self.buf, from..self.pos);
        Ok((pieces, taken, warning))
    }
}

fn cancelled(opts: &ReadOptions) -> bool {
    opts.cancel.as_ref().is_some_and(|c| c.load(Relaxed))
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        // drop the receiver first, so a reader blocked on a full channel wakes with an error
        drop(std::mem::replace(&mut self.rx, sync_channel(0).1));
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::{BadValue, ColumnSpec, Kind, RecordType};

    /// RECTYPE (0,1) Str, SERIAL (1,4) Int64OrFloat, HHWT (4,8) Float64 d=1, AGE (4,6) Int32;
    /// record types H = RECTYPE SERIAL HHWT and P = RECTYPE SERIAL AGE.
    fn hier(shape: Shape) -> Layout {
        let col = |name: &str, start, end, kind, decimals| ColumnSpec { name: name.into(), start, end, kind, decimals };
        Layout {
            columns: vec![
                col("RECTYPE", 0, 1, Kind::Str, 0),
                col("SERIAL", 1, 4, Kind::Int64OrFloat, 0),
                col("HHWT", 4, 8, Kind::Float64, 1),
                col("AGE", 4, 6, Kind::Int32, 0),
            ],
            rectype_field: Some((0, 1)),
            record_types: vec![
                RecordType { value: b"H".to_vec(), columns: vec![0, 1, 2] },
                RecordType { value: b"P".to_vec(), columns: vec![0, 1, 3] },
            ],
            shape,
        }
    }

    /// One raw chunk; missing Float64 is -1 rather than NaN so `Batch`'s `PartialEq` works.
    fn open(path: &Path, shape: Shape, batching: Batching, bad_value: BadValue, split: usize) -> Stream {
        let opts = ReadOptions {
            chunk_bytes: 1 << 20,
            bad_value,
            warn_unknown_rectype: true,
            missing_f64: -1.0,
            ..ReadOptions::default()
        };
        let mut s = Stream::open(path, hier(shape), opts, batching).unwrap();
        s.split = split;
        s
    }

    /// Every batch, up to and including the first error.
    fn batches(mut s: Stream, n: u64) -> Vec<Result<Batch, String>> {
        let mut out = vec![];
        loop {
            match s.next_batch(n) {
                Ok(Some(b)) => out.push(Ok(b)),
                Ok(None) => return out,
                Err(e) => {
                    out.push(Err(e.to_string()));
                    return out;
                }
            }
        }
    }

    #[test]
    fn split_pieces_give_the_same_batches() {
        // blank and unknown-record-type lines, bad AGEs, and a float SERIAL at the end
        let mut data = Vec::new();
        for i in 0..200 {
            let age = if i % 30 == 7 { "x1" } else { "42" };
            data.extend(format!("H{:03}1234\nP{:03}{age}\n", i % 1000, i % 1000).bytes());
            if i % 13 == 0 {
                data.extend_from_slice(b"\nX99\n");
            }
        }
        data.extend_from_slice(b"P1.542\n");
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(&data).unwrap();

        let (bad, ok) = (BadValue::Error, BadValue::MissingWithWarning);
        for batching in [Batching::Rows, Batching::Hipread] {
            for shape in [Shape::Tables, Shape::Long] {
                for bad_value in [ok, bad] {
                    for n in [7, 1000] {
                        let whole = batches(open(f.path(), shape, batching, bad_value, usize::MAX), n);
                        let split = batches(open(f.path(), shape, batching, bad_value, 1), n);
                        assert_eq!(split, whole, "{batching:?} {shape:?} {bad_value:?} n {n}");
                    }
                }
            }
        }

        // the split does happen: two lines inside one raw chunk are two pieces
        let mut s = open(f.path(), Shape::Tables, Batching::Hipread, ok, 1);
        assert_eq!(s.cut(2).unwrap().0.len(), 2);
        let mut s = open(f.path(), Shape::Tables, Batching::Hipread, ok, usize::MAX);
        assert_eq!(s.cut(2).unwrap().0.len(), 1);
    }
}
