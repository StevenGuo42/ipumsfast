# ipumsfast chunked and yield readers — design

Follow-on to `2026-12-01-ipumsfast-reader-design.md` (called "the reader spec" below). Every rule there
still applies unless this document says otherwise. In particular: same results as the official
readers, opt-in only, no Rust needed by users, and the same per-library parsing rules.

## Why

ipumsfast replaces the official readers that load a whole file. The official libraries also have
readers that stream a file in pieces. ipumspy has one and ipumsr has four. They are for users whose
extract doesn't fit in memory, or who filter, count or fit a model as the file streams past.

The author doesn't use these readers. The point is completeness for other IPUMS users: anyone who
turns ipumsfast on (`ipumsfast.patch()` / `library(ipumsfast)`) should get the speed-up on every reader
that takes a `.dat` file, with identical results.

## Success looks like

- Each chunk equals the chunk the official reader would produce for the same call: same rows, values,
  types, index or row positions, and attributes.
- Memory stays at a few chunks' worth, however big the file is.
- Streaming a whole file is much faster than with the official reader. This matters most for Python,
  whose chunked reader uses the same slow pandas engine that froze the author's machine. For R the
  gain is smaller (ipumsr's chunked readers already use hipread's C++). Expect something like the
  3–4× measured on full reads.
- Stopping early releases the file and the memory.

*My call (target):*
- **Python:** streaming a whole file with 100,000-row chunks takes no more than 2× the time of the
  full-file fast read of the same file.
- **R:** streaming is faster than ipumsr's own chunked reader on the same file and chunk size.
  ipumsr's callback objects add labels to every chunk themselves, which we can't change. That costs
  about 5 ms per 100,000-row chunk, or roughly 8 s on the 10 GB benchmark file, so the 2× figure
  can't be guaranteed in R. The benchmark records both numbers.

## Goals

The five official streaming readers, with the official signatures and defaults:

- Python: `read_microdata_chunked(ddi, filename=None, encoding=None, subset=None, chunksize=None, dtype=None, **kwargs)`.
  `ipumsfast.patch()` now also replaces this function.
- R (all masked by `library(ipumsfast)`, as before):
  - `read_ipums_micro_chunked(ddi, callback, chunk_size = 10000, vars = NULL, data_file = NULL, verbose = TRUE, var_attrs = c("val_labels", "var_label", "var_desc"), lower_vars = FALSE)`
  - `read_ipums_micro_list_chunked(...)`, same arguments.
  - `read_ipums_micro_yield(ddi, vars = NULL, data_file = NULL, verbose = TRUE, var_attrs = ..., lower_vars = FALSE)`
  - `read_ipums_micro_list_yield(...)`, same arguments.

## Non-goals

- Anything the official readers don't do. No parallel callbacks, no progress bars, no polars output,
  no new arguments.
- A fast path for Python chunked reads of hierarchical files (see "Matching", below). These go to ipumspy.
- CSV, parquet, open file objects, unsupported keyword arguments and multi-byte encodings. These go to
  the official function, as in the reader spec. Python warns with `FallbackWarning`.
- Changing the full-file readers.

## Anti-goals

The reader spec's anti-goals, plus:
- A chunk that differs from the official chunk: different row boundaries, types or attributes.
- Memory that grows with file size. A streaming reader that buffers the whole file is a failure even
  if it is fast.
- A background reading thread or open file handle that outlives the stream. This happens if a Python
  loop breaks early, an R callback returns `FALSE`, or a yield object is dropped. On Windows a leaked
  handle also stops the user from deleting or replacing the file.

## How it gets made

It builds on the existing project: the Rust core, the PyO3 Python package and the extendr R package,
in the same repo. There are no new languages, and no new runtime dependencies beyond what ipumsr
already installs (R6; hipread if inheriting its classes, see below).

### Rust core: streaming

Add a streaming entry point next to `read`. It opens a file with the same layout and options, then
hands out batches of N lines on request until the file ends.
- **What counts as a line, and when a batch ends early,** is a per-library option, like the existing
  `ReadOptions`.
  - Python follows `pd.read_fwf`'s chunking, which skips blank lines by default. The builder confirms
    this.
  - R follows hipread's streaming rules (see "Matching the official readers").
- **Shared code:** it reuses the existing reading, line splitting, record-type filtering, field parsing
  and assembly. There must be no second parser.
- **Bounded read-ahead:** parsing stays parallel within a bounded window of read-ahead (a few raw
  blocks plus their parsed results), so memory does not depend on file size.
- **Stopping:** dropping the stream stops the reader thread and closes the file promptly.
- **Rewinding:** reopening (R's `reset()`) is a fresh stream.
- **Batch shape:** batches come in the same shapes as now. Long batches have one table. List batches
  have one table per record type, with the N lines counted across all record types. Original line
  numbers are kept so Python can build its index.

Window size, how batches are cut from parsed blocks, and the API shape are the builder's call.

### Python

- `read_microdata_chunked` is a generator function, as ipumspy's is. Errors such as a missing file
  surface at the first `next()`, not at the call, exactly as in ipumspy.
- The fast path handles the same cases as `read_microdata`. It accepts the same keyword arguments
  (only `nrows`) and the same user `dtype` handling (cast from ipumspy's own source, as in the
  reader's ruling R9).
- Anything else goes to the original `ipumspy.readers.read_microdata_chunked` with `FallbackWarning`:
  hierarchical DDIs, CSV, parquet, file objects, other keyword arguments and unsupported encodings.
- Closing the generator early (`break`, `del`, garbage collection) drops the core stream.

### R

- **Chunked readers:**
  - Mirror ipumsr's control flow. A plain function callback is wrapped in
    `ipumsr::IpumsSideEffectCallback$new()`. Call `callback$set_ipums_fields(...)` exactly as ipumsr
    does.
  - Then loop `callback$receive(data, pos)` while `callback$continue()`.
  - Use `on.exit(callback$finally())` and return `callback$result()`.
  - `data` and `pos` must equal what hipread hands the callback. That means the raw chunk before
    ipumsify; the callback object applies the attributes itself.
  - All of ipumsr's exported callback classes must work: side-effect, data frame, list, and biglm
    (biglm is in Suggests).
- **Yield readers:**
  - Return objects with the same public interface as ipumsr's `IpumsLongYield` / `IpumsListYield`:
    `yield(n = 10000)`, `reset()`, `is_done()`, and the `cur_pos` field.
  - Values at the end of the file match ipumsr's, whether that's `NULL` or an empty result; check
    hipread.
  - Each yielded chunk gets attributes as ipumsr's yield does.
  - *My call:* the class vector is identical to ipumsr's (`IpumsLongYield`, `HipLongYield`, `HipYield`,
    `R6`) so `inherits()` checks behave the same. Whether to get there by inheriting hipread's classes
    and overriding every method, or another way, is the builder's call.
- **Fallback:**
  - CSV with the chunked readers goes to ipumsr unchanged.
  - CSV with the yield readers also goes to ipumsr, which raises its own error.
  - Multi-byte encodings go to ipumsr, as in the reader spec.
- **Releasing resources:** the stream behind a yield object is released when the object is
  garbage-collected, through an extendr external-pointer finalizer.

## Matching the official readers

The reader spec's parsing rules apply per chunk. Known chunk-specific behaviour, from reading the
sources (ipumspy, ipumsr and hipread `main`, 2026-12-02):

**Python (ipumspy `readers.py`, `_read_microdata` with `iterator=True`)**
- **Types: a running decision that never goes back.** One `dtype` dict serves every chunk.
  - `_fix_float_dtypes` (`readers.py:34`) updates that dict in place. Once a column fails the
    `Int64` cast in some chunk, the column becomes `Float64` for that chunk and every later one.
  - Earlier chunks stay `Int64`. Do not apply the full reader's whole-file decision.
  - When the caller passes their own `dtype` dict, ipumspy updates the caller's dict the same way.
    Reproduce that too, as the reader spec reproduces ipumspy's in-place `subset` append.
- **Index.** Chunks come from `pd.read_fwf(..., iterator=True, chunksize=...)`. The builder must
  confirm against pandas (2.2.3 and 3.x) what each chunk's index is (expected: a `RangeIndex`
  continuing across chunks), and what `chunksize=None` yields (expected: one chunk holding the whole
  file).
- **`nrows`.** How `nrows` combines with `chunksize` follows pandas. The builder confirms.
- **Hierarchical files.** ipumspy's chunked reader treats them as rectangular. It reads every column's
  byte range from every line, whatever the record type, then converts. This produces misread values,
  or raises if a numeric conversion hits text. Falling back to ipumspy reproduces this exactly.

**R (ipumsr `micro_read_chunked.R`, `micro_read_yield.R`; hipread)**
- **Chunk boundaries follow hipread's streaming code, not its full reader.** This comes from reading
  `read_chunked.cpp`, `read_yield.cpp` and `yields.R` (behaviour only; hipread is GPL, so copy no
  code). Unlike the full readers:
  - Blank lines count towards `chunk_size` and `pos`.
  - A line with an unknown record type warns once per line and ends the chunk early, instead of being
    skipped.
  - When the line count is an exact multiple of `chunk_size`, the callback gets one extra empty chunk
    at the end.
  - Yield returns an empty result before it returns `NULL`. After the `NULL`, the long yield's
    `cur_pos` becomes `numeric(0)`.
  - Conversion warnings are issued per chunk, with row numbers counted within the chunk.
  The equality tests confirm each point. Blank and unknown-record-type lines need small synthetic
  fixtures, because the IPUMS fixtures have neither.
- **`pos`** is whatever hipread passes; the tests confirm it.
- **List readers on rectangular data.** Unlike `read_ipums_micro_list`, which stops with an error,
  `read_ipums_micro_list_chunked` and `read_ipums_micro_list_yield` accept a rectangular file. They
  print ipumsr's message and return `list(P = ...)`. Reproduce this.
- **`IpumsListYield` and `vars`.** It takes the record-type position from the `vars`-filtered DDI, so a
  `vars` selection that leaves out the record-type variable errors at the first `yield()`. Reproduce
  that error.
- **Errors and messages** (file checks, `verbose` conditions text, csv errors) match ipumsr, as in
  the reader spec.

**Deliberate deviation (my call, documented in the R README)**
- ipumsr's yield readers pass `encoding = ddi$encoding`, a field that doesn't exist (the DDI field is
  `file_encoding`). hipread therefore decodes as UTF-8, and Latin-1 bytes above 127 in string columns
  come out as mojibake.
- Our yield readers decode as the DDI declares, like every other reader.
- The builder checks whether any fixture has such bytes. If one does, the test documents the
  difference instead of expecting identity.
- This follows the reader spec's anti-goal: we don't reproduce silently wrong data.

## Testing

- **Chunk-by-chunk equality** with the official reader:
  - Every fixture, on both `.dat.gz` and `.dat`.
  - Chunk sizes 1, a small odd number such as 7, a mid size such as 1000, and one larger than the file.
  - Python uses `assert_frame_equal` per chunk, with the reader spec's string-storage deviation.
  - R uses `expect_identical` on every callback result and every `yield()`, including `pos` and
    `cur_pos`.
- **R callbacks:** every callback type. Early stop when a side-effect callback returns `FALSE`.
  `reset()` mid-file, then a full re-read. `is_done()` at the end.
- **Python fallbacks:** hierarchical, CSV, file object and other keyword arguments each warn and
  return ipumspy's chunks.
- **Release on early stop.** Break or close mid-file in Python; `rm()` + `gc()` of a yield object
  mid-file in R. Then the data file can be deleted or renamed (a direct check of the closed handle on
  Windows), and no reader thread is left running.
- **Bounded memory.** Stream a synthetic 1 GB file and a 5 GB file (the `bench/make_big.py` generator)
  with the same chunk size. Peak memory must be about the same for both, and far below the full
  read's.
- **Benchmark.** Extend `bench/` with a streaming case and record it in `bench/RESULTS.md` against the
  target above and against the official chunked readers on ~1 GB.

## Left to the builder

- Core streaming API shape, read-ahead window size and batch cutting.
- How Python and R hold the stream (PyO3 class / extendr external pointer).
- How the yield classes get the identical class vector.
- Whether biglm is installed in CI for the biglm callback test.

## Sequencing

Starts after the current `build/reader` branch is finished (final review, then merge or PR), on its
own branch from the result.
