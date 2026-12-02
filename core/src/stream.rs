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
        Ok(Stream { layout, opts, batching, rx, reader: Some(reader), stop, buf: Arc::default(), pos: 0, left, done: false })
    }

    /// The next batch of `n` (see `Batching`), or `None` once the file is done.
    pub fn next_batch(&mut self, n: u64) -> Result<Option<Batch>, ReadError> {
        if cancelled(&self.opts) {
            return Err(ReadError::Cancelled);
        }
        if self.done {
            return Ok(None);
        }
        let (pieces, lines, warning) = self.cut(n.min(self.left))?;
        if self.batching == Batching::Rows {
            self.left -= lines;
            self.done |= self.left == 0;
            if lines == 0 && n > 0 {
                return Ok(None); // no records left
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
        let mut output = join(results.into_iter(), layout, opts)?;
        if let Some(w) = warning {
            output.warnings.insert(0, w);
        }
        Ok(Some(Batch { output, lines }))
    }

    /// True once a batch has reached the end of the file.
    pub fn is_done(&self) -> bool {
        self.done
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
        while taken < n {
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
