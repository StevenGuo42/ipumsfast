# ipumsfast chunked and yield readers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fast, identical-result replacements for ipumspy's `read_microdata_chunked` and ipumsr's
`read_ipums_micro_chunked`, `read_ipums_micro_list_chunked`, `read_ipums_micro_yield` and
`read_ipums_micro_list_yield`, built on the existing Rust core.

**Architecture:**
- A new streaming entry point in the core (`Stream`) hands out batches of N lines on request. It reuses
  `parse_chunk` and `assemble` and keeps a bounded read-ahead.
- Python wraps it in a PyO3 class and drives it from a generator.
- R wraps it in an extendr external pointer and drives it from R loops that call ipumsr's callback
  objects, or from R6 yield objects.

**Tech Stack:** Rust (rayon, flate2/zlib-rs), PyO3 0.30 + maturin, pandas/pyarrow, extendr 0.9, R6, testthat.

**Spec:** `.superpowers/specs/2026-12-02-ipumsfast-chunked-readers-design.md`. It builds on
`.superpowers/specs/2026-12-01-ipumsfast-reader-design.md` and the finished `build/reader` branch,
including its final-review fixes: `ReadOptions.max_rows_all_lines`, `ReadOptions.missing_f64`, and R's
encoding-fallback warning in `ipumsr_reads()`.

**Out of scope:** having the core return its line count to Python. That would let the pandas < 3
empty-frame index class match ipumspy's (strict xfail in `test_hierarchical.py`). It is a full-reader
change; do it separately if wanted.

## Global Constraints

- **Earlier rules still hold.** Everything in the reader plan's Global Constraints
  (`.superpowers/plans/2026-12-01-ipumsfast-reader.md`) still holds, with the floors as shipped:
  - Python ≥ 3.11, pandas ≥ 2.2.3, numpy ≥ 2.0.0, pyarrow ≥ 23.0.0.
  - R ≥ 4.2.
  - Rust ≥ 1.83 for R, and 1.85 for the Python sdist.
- **Per-library options.** The per-library `ReadOptions` are built by the same code the full readers
  use. Extract the builders; don't copy them.
- **ipumsr.** `Depends: ipumsr`. Never use `ipumsr:::` or `assignInNamespace`. ipumsr's callback classes
  are exported; use them as `ipumsr::IpumsSideEffectCallback` and so on.
- **hipread is GPL** (C++ and R). Reproduce its behaviour; never copy its code.
- **Patching.** No patching at import time. `ipumsfast.patch()` also sets
  `ipumspy.readers.read_microdata_chunked`, and R masks only through attach order.
- **Fast path.** The fast path covers only `.dat` / `.dat.gz` paths in the single-byte encodings already
  accepted. Python warns `FallbackWarning` on every fallback. R warns on encoding fallback (`ipumsr_reads()`); CSV
  delegation stays silent.
- **Memory.** A stream holds at most the batch being built plus the bounded read-ahead: the same
  `2 × rayon threads` raw chunks of `chunk_bytes` that `read` uses. Nothing is ever allocated from the
  requested batch size `n`.
- **Closing.** Dropping or closing a stream joins its reader thread and closes the file before it
  returns.
- **Commits.** Commit at the end of each task, staging explicit paths only.

## Review Focus

1. **A huge chunk size** (`chunksize=10**9`, `chunk_size = 1e9`) on a small file. Expect memory to follow
   the rows actually read; no allocation sized from `n`. Tests: Task 1 and Task 5.
2. **Ctrl-C while a Python batch is being read.** Expect `KeyboardInterrupt` within about 1 s, and the
   stream closed afterwards. Test: Task 2.
3. **An R callback that throws mid-stream.** Expect the error to reach the user, `callback$finally()` to
   have run, and the file to be released. Test: Task 5.
4. **The process exits with a stream still open** (Python interpreter or R session). Expect a clean exit,
   with no hang on the reader thread. Tests: Task 2 and Task 6.
5. **Two streams over the same file at the same time.** Expect independent, correct sequences.
   Tests: Task 1 and Task 3.

---

### Task 1: Core streaming

**Files:**
- Create: `core/src/stream.rs`, `core/tests/stream.rs`
- Modify: `core/src/lib.rs` (re-export), `core/src/reader.rs` (extract the shared parallel
  parse-and-assemble step only if `Stream` needs it; `read`'s behaviour is unchanged)

**Interfaces:**
- Consumes: `Layout`, `ReadOptions`, `ReadOutput`, `ReadError`, `open_chunks`, `parse_chunk`, `assemble`
  as they exist after `build/reader`.
- Produces (re-exported from the crate root):
  ```rust
  pub enum Batching { Rows, Hipread }
  pub struct Batch { pub output: ReadOutput, pub lines: u64 }
  pub struct Stream { /* private */ }
  impl Stream {
      pub fn open(path: &Path, layout: Layout, opts: ReadOptions, batching: Batching) -> Result<Stream, ReadError>;
      pub fn next_batch(&mut self, n: u64) -> Result<Option<Batch>, ReadError>;
      pub fn is_done(&self) -> bool;
  }
  impl Drop for Stream { /* stop and join the reader thread, close the file */ }
  ```

**Semantics:**
- `open` validates the layout as `read` does (`check()` in reader.rs) and starts a reader thread. The thread sends
  line-aligned raw chunks over a bounded channel, the same bound `read` uses.
- Each batch is parsed in parallel and assembled with the existing code. A batch's `Int64OrFloat`
  columns are therefore decided from that batch alone, and its conversion-failure warnings use
  batch-local row numbers.
- `opts.cancel`, when set, makes `next_batch` return `ReadError::Cancelled`.
- **`Batching::Rows`** (pandas `read_fwf` chunks; Python only uses rectangular layouts):
  - A batch is the next `min(n, remaining)` records, counted as `read` counts them for `max_rows`. That
    includes the `max_rows_all_lines` option, and `opts.max_rows` caps the whole stream.
  - `Ok(None)` once no records remain; never an empty batch while records remain.
  - `lines` is the number of records in the batch.
- **`Batching::Hipread`** (R): `opts.max_rows` is ignored. hipread's chunk loop, as an algorithm the
  tests can't fully pin:
  ```
  next_batch(n):
    if done: return None
    slots = 0
    while slots < n:
      match next raw line:
        EndOfData           => done = true; break   // nothing left, or the empty rest after the final '\n'
        Blank ("" or "\r")  => slots += 1; in Shape::Long append an all-missing row; continue
        Line(l)             => unknown record type: push "Data has unknown record type '<v>'"; break
                               (the line is consumed, slots unchanged)
                               short for its record type: return Err(ShortLine)
                               else parse l into its table; slots += 1
    return Some(Batch { output, lines: slots })
  ```
  - A blank line followed by more data counts as a slot. In long shape it becomes a row of all-missing
    values, and conversion-warning row numbers count those rows.
  - The unknown-record-type warning comes before the batch's conversion warnings.
  - `is_done()` is true only after a batch has reached `EndOfData`. So a file whose line count is a
    multiple of `n` gives one extra empty batch, then `None`.

- [ ] **Step 1: Write the failing tests** in `core/tests/stream.rs`. Use small files written with
  `tempfile`, both plain and gzipped (the existing core tests have helpers for this), and
  `chunk_bytes` set to 16 so batches cross raw-chunk boundaries.
  - `rows_batches_concatenate_to_read`: for n in [1, 7, 1000], every batch has `min(n, left)` records,
    and the concatenated columns equal `read()`'s on the same file. It must cover a column that is
    `Int64` in one batch and `NullableFloat64` in another: write a "1.5" in line 3 and use n = 2.
  - `rows_max_rows_caps_stream`: `max_rows = 5`, n = 2 → batches of 2, 2, 1, then `None`.
  - `hipread_exact_multiple_gives_empty_batch`: 4 lines, n = 2 → `lines` 2, 2, 0. `is_done` is
    false, false, true. Then `None`.
  - `hipread_blank_line_is_a_slot`: lines `A`, blank, `B` with n = 3.
    - Long shape: one batch with `lines == 3` and 3 rows, the middle one all missing.
    - Tables shape: `lines == 3` and 2 rows.
  - `hipread_blank_slot_counts_in_warning_rows`: a blank line, then a line whose numeric field is
    `ab`. The batch warning names row 2, as `read` would format it.
  - `hipread_unknown_rectype_ends_batch`: hierarchical lines `H`, `P`, `X…`, `P`, n = 10.
    - Batch 1 has `lines == 2` and warnings `["Data has unknown record type 'X'"]`.
    - Batch 2 has the last `P` with `lines == 1`.
    - The warning repeats for a second `X` line in a later batch; there is no dedup across batches.
  - `huge_n_reads_whole_small_file`: `next_batch(u64::MAX)` returns every line in one batch for both
    batchings (Review Focus 1). The test passing without OOM is the check.
  - `two_streams_same_file_are_independent`: interleave `next_batch(3)` on two streams over one file.
    Each sequence equals a single stream's (Review Focus 5).
  - `drop_mid_file_releases_file`: open, take one batch of a multi-chunk file, drop. Then
    `std::fs::remove_file` succeeds (on Windows an open handle would fail it) and a fresh `open` works.
  - `cancel_returns_cancelled`: set `opts.cancel` to true before `next_batch` →
    `Err(ReadError::Cancelled)`.
- [ ] **Step 2:** `cargo test -p ipumsfast-core --test stream`. Expected: FAIL, because `Stream` is not
  defined.
- [ ] **Step 3: Implement** `core/src/stream.rs` to the semantics above.
  - Cutting a batch from raw lines happens on the calling thread; it is a cheap scan of
    record-type bytes.
  - The cut bytes are parsed in parallel with `parse_chunk` and joined with `assemble`.
  - How the cut bytes are held (copied or sliced) is your call, within the memory constraint.
- [ ] **Step 4:** `cargo test -p ipumsfast-core`. Expected: all pass, the existing tests included.
- [ ] **Step 5: Commit:**
  `git add core/src/stream.rs core/src/lib.rs core/src/reader.rs core/tests/stream.rs && git commit -m "core: streaming reader"`

### Task 2: Python `_core.Stream`

**Files:**
- Modify: `python/src/lib.rs`, `python/tests/test_core.py`

**Interfaces:**
- Consumes: `Stream`, `Batching::Rows` (Task 1).
- Produces:
  ```python
  _core.Stream(path, columns, rectype_field, record_types, shape, na_tokens, short_line, bad_value,
               trim_rectype, max_rows)      # same argument meanings as _core.read; Batching::Rows
  stream.next_batch(n: int) -> tuple[list[table], list[str], int] | None   # (tables, warnings, lines)
  stream.close() -> None                    # idempotent
  ```
  - Table payloads are exactly `_core.read`'s.
  - `next_batch` releases the GIL and handles Ctrl-C the way `read` does: worker thread, signal polling,
    `KeyboardInterrupt`. After a cancel or `close()`, the stream is closed, and `next_batch` raises
    `ValueError("stream is closed")`.
  - Extract the layout and `ReadOptions` building that `read()` does into helpers both use.

- [ ] **Step 1: Write the failing tests** in `python/tests/test_core.py`.
  - `test_stream_batches_concatenate_to_read`: on `cps_00006`, `next_batch(7)` until `None`. The
    per-column concatenation equals `_core.read`'s columns, and each batch's `lines` equals its row count.
  - `test_stream_close_is_idempotent`: `close()` twice, then `next_batch(1)` raises
    `ValueError("stream is closed")`.
  - `test_stream_ctrl_c` (Review Focus 2): reuse the existing Ctrl-C test's large-file generator and its
    `_thread.interrupt_main` timer. Call `next_batch(10**12)`. Assert `KeyboardInterrupt` within 1.0 s,
    then `next_batch(1)` raises `ValueError("stream is closed")`.
  - `test_exit_with_open_stream` (Review Focus 4): in a subprocess, open a stream, call
    `next_batch(10)`, and exit without closing. Assert return code 0 within 30 s.
- [ ] **Step 2:** `cd python && uv run maturin develop --release --uv && uv run pytest tests/test_core.py -q`.
  Expected: the new tests FAIL (`_core` has no `Stream`).
- [ ] **Step 3: Implement** the `#[pyclass] Stream` in `python/src/lib.rs`.
- [ ] **Step 4:** `uv run pytest tests -q`. Expected: all pass.
- [ ] **Step 5: Commit:**
  `git add python/src/lib.rs python/tests/test_core.py && git commit -m "python: core Stream binding"`

### Task 3: Python `read_microdata_chunked`

**Files:**
- Modify: `python/ipumsfast/__init__.py`
- Create: `python/tests/test_chunked.py`

**Interfaces:**
- Consumes: `_core.Stream` (Task 2), and the existing `_fallback`, `to_frame`, `kind_for`,
  `resolve_data_path` and `PY_NA_TOKENS`.
- Produces: `read_microdata_chunked(ddi, filename=None, encoding=None, subset=None, chunksize=None, dtype=None, **kwargs)`.
  - It is a generator function, so errors surface at the first `next()`, as ipumspy's do.
  - `_ORIG["read_microdata_chunked"]` is added, and `patch()` sets `readers.read_microdata_chunked`.
  - `__all__` gains the name.

**Behaviour** (each point is ipumspy's `readers.py` `_read_microdata` with `iterator=True`):
- **Fallbacks.** These go to `_ORIG["read_microdata_chunked"]` via `_fallback`, then `yield from` its
  result: a hierarchical DDI, CSV/parquet, a file object, any keyword argument other than `nrows`, and
  unsupported encodings. Each warns `FallbackWarning`, including the hierarchical case.
- **Columns** are built exactly as `read_microdata` builds them, including its user-dtype handling (the "ruling R9" comment there).
  Extract that code into a shared helper; don't copy it.
- **Types: a running decision.**
  - Without a user `dtype`, build one dict `{name: desc.pandas_type}` per call.
  - With one, use the caller's dict itself.
  - Per chunk, apply `read_microdata`'s `_fix_float_dtypes` port to that dict, updating it in place,
    then cast. Columns the dict marks `Float64` are cast to `Float64` even if the core returned
    `Int64` for this chunk.
  - Extract the per-frame casting at the end of `read_microdata` into a shared helper.
  - String columns stay Arrow-backed, the existing deviation.
- **Index.** Each chunk's index is what pandas `read_fwf(iterator=True, chunksize=…)` gives; you are
  expected to find a `RangeIndex` continuing across chunks.
- **`chunksize=None`.** Confirm what ipumspy yields on pandas 2.2.3 and 3.x, and reproduce it. One
  chunk with the whole file is expected.
- **Invalid `chunksize`** (0, -1, 1.5, "a"): raise what pandas raises, at the first `next()`.
- **`nrows`** with `chunksize` follows pandas: the total is capped at `nrows`.

- [ ] **Step 1: Write the failing tests** in `python/tests/test_chunked.py`. Reuse conftest's
  `ddi_and_data`, `official`, `assert_same_frame` and `assert_same_outcome`. Every test also runs under
  the autouse `chunk_bytes` parametrization.
  - `test_chunks_equal_ipumspy[RECT × gz/dat × chunksize]`, with chunksize in [1, 7, 1000, 10**9].
    Compare chunk by chunk with `assert_same_frame`. For 1 and 7, compare the first 50 chunks, then
    close both generators. For 1000 and 10**9, compare all chunks and the chunk count. The 10**9 case
    is Review Focus 1.
  - `test_chunksize_none_equals_ipumspy`, on `cps_00006`.
  - `test_nrows_with_chunks`: nrows in [1, 10, 2500] with chunksize 1000, on `cps_00006`.
  - `test_invalid_chunksize_matches`: chunksize in [0, -1, 1.5, "a"] → `assert_same_outcome` on the
    first `next()`.
  - `test_float_sticks_after_first_noninteger_chunk`:
    - Build a 6-line `.dat` in `tmp_path` from `cps_00006`'s first 6 lines. In line 3, overwrite the
      first numeric, no-decimal column of width ≥ 3 with a right-aligned `1.5`.
    - For chunksize 1 and 2, the per-chunk dtypes and values equal ipumspy's: chunks before line 3 are
      `Int64` and every chunk from line 3 on is `Float64`.
    - Repeat with a user `dtype` dict. A deep copy goes to each reader, and the two dicts are equal
      after both generators are exhausted.
  - `test_user_dtype_and_subset_per_chunk`: `cps_00006`, chunksize 1000, a subset of 3 columns, and a
    dtype dict with one `str`, one `Int64` and one `float64`. Equal to ipumspy chunk by chunk.
  - `test_fallbacks_warn_and_match[hierarchical, csv, file object, kwarg]`: each warns
    `FallbackWarning`, and its chunks equal ipumspy's. Use `cps_00421`, `cps_00006.csv.gz`, an open
    file, and `skiprows=1`, with chunksize 1000.
  - `test_patch_replaces_chunked`: after `patch()`, `readers.read_microdata_chunked is ipumsfast.read_microdata_chunked`,
    and a fallback still reaches the original (no recursion). Restore it afterwards, as the existing
    patch tests do.
  - `test_missing_file_raises_at_first_next`: calling doesn't raise; `next()` →
    `assert_same_outcome` with ipumspy.
  - `test_close_releases_file[close, del]`:
    - Copy `cps_00006.dat` into `tmp_path` and read with chunksize 10.
    - After one `next()`, either `gen.close()` it, or `del gen; gc.collect()`.
    - Then the path is not in `psutil.Process().open_files()`, and `os.remove(path)` succeeds.
  - `test_two_generators_interleaved` (Review Focus 5): two generators over one file, advanced
    alternately. Each equals its own ipumspy sequence.
- [ ] **Step 2:** `uv run pytest tests/test_chunked.py -q`. Expected: FAIL (no `read_microdata_chunked`).
- [ ] **Step 3: Implement** it in `python/ipumsfast/__init__.py`, closing the stream in a `finally:`
  inside the generator.
- [ ] **Step 4:** `uv run pytest tests -q`. Expected: all pass.
- [ ] **Step 5: Commit:**
  `git add python/ipumsfast/__init__.py python/tests/test_chunked.py && git commit -m "python: fast read_microdata_chunked"`

### Task 4: R stream binding and helpers

**Files:**
- Modify: `r/ipumsfast/src/rust/src/lib.rs`, `r/ipumsfast/R/read_micro.R` (move the layout-argument
  building out of `read_core`), `r/ipumsfast/R/extendr-wrappers.R` (regenerated),
  `r/ipumsfast/tests/testthat/test-core.R`, `r/ipumsfast/tests/testthat/helper-fixtures.R`
- Create: `r/ipumsfast/R/stream.R`

**Interfaces:**
- Consumes: `Stream`, `Batching::Hipread` (Task 1).
- Produces:
  - **Rust (extendr):**
    - `fwf_stream_open(path, names, starts, ends, kinds, decimals, rt_start, rt_end, rt_values, rt_columns, shape)`
      takes the same arguments as `fwf_read` minus `max_rows`, and returns an external pointer.
    - `fwf_stream_next(stream, n)` returns `NULL` or `list(tables, n, warnings, lines)`. `n` arrives as a
      double, so sizes above `.Machine$integer.max` work.
    - `fwf_stream_is_done(stream)` returns a logical.
    - `fwf_stream_close(stream)` returns `NULL` and is idempotent.
    - A closed stream errors with `"stream is closed"`.
    - R's `ReadOptions` come from a helper shared with `fwf_read`.
    - The pointer's finalizer drops the `Stream`.
  - **R (`R/stream.R`, internal):**
    - `stream_open(path, ddi, rt_info, shape)` returns a handle; `shape` is `"long"` or `"tables"`.
    - `stream_next(s, n)` returns `NULL` or `list(data =, lines =)`. `data` is a tibble for
      `"long"`, or a list of tibbles named by record-type value for `"tables"`, built exactly as
      `read_core` builds them. It emits the batch's warnings in core order.
    - `stream_is_done(s)` and `stream_close(s)`.
  - **Test helper** (`helper-fixtures.R`): `synthetic_dat(name, edit)` writes
    `edit(readLines(<fixture .dat>))` to a temp `.dat` and returns its path. Tasks 5 and 6 use it.
    - The argument building and tibble building that `read_core` does move into helpers that both
      `read_core` and `stream_open` use.

- [ ] **Step 1: Write the failing tests** in `test-core.R`.
  - `stream batches concatenate to read_core`:
    - On `cps_00159` in long shape, `stream_next(s, 7)` until `NULL`.
    - `dplyr::bind_rows` of the data, after dropping a possible final 0-row batch, is identical to
      `read_core`'s tibble.
    - Repeat in tables shape, comparing per record type.
  - `stream is_done and the extra empty batch`: `synthetic_dat("cps_00157", function(l) l[1:4])`, n = 2.
    `lines` is 2, 2, 0; `is_done` is FALSE, FALSE, TRUE; then `NULL`.
  - `closed stream errors`: `stream_close` twice is fine; `stream_next` afterwards errors
    `"stream is closed"`.
- [ ] **Step 2:** `Rscript -e "devtools::document('r/ipumsfast'); devtools::test('r/ipumsfast', filter = 'core')"`.
  Expected: the new tests FAIL.
- [ ] **Step 3: Implement** the bindings and `R/stream.R`.
- [ ] **Step 4:** `Rscript -e "devtools::test('r/ipumsfast')"`. Expected: all pass.
- [ ] **Step 5: Commit**
  ```bash
  git add r/ipumsfast/src/rust/src/lib.rs r/ipumsfast/R/stream.R r/ipumsfast/R/read_micro.R \
    r/ipumsfast/R/extendr-wrappers.R r/ipumsfast/tests/testthat/test-core.R \
    r/ipumsfast/tests/testthat/helper-fixtures.R
  git commit -m "r: core stream binding"
  ```

### Task 5: R chunked readers

**Files:**
- Create: `r/ipumsfast/R/micro_chunked.R`, `r/ipumsfast/tests/testthat/test-chunked.R`
- Modify: `r/ipumsfast/NAMESPACE`
  (via `devtools::document()`)

**Interfaces:**
- Consumes: `stream_open`, `stream_next`, `stream_is_done`, `stream_close` (Task 4), and the existing
  helpers (`check_valid_ddi`, `warn_if_lower_vars_ignored`, `custom_check_file_exists`,
  `ddi_filter_vars`, `get_rt_ddi`, `ddi_to_rtinfo`, `short_conditions_text`, `ipumsr_reads`).
- Produces (exported, with roxygen docs inheriting ipumsr's params):
  - `read_ipums_micro_chunked(ddi, callback, chunk_size = 10000, vars = NULL, data_file = NULL, verbose = TRUE, var_attrs = c("val_labels", "var_label", "var_desc"), lower_vars = FALSE)`
  - `read_ipums_micro_list_chunked(...)`, with the same arguments.
  - `chunked_loop(s, callback, chunk_size)`, internal and shared by both.

**Behaviour:**
- **Port step by step** ipumsr `R/micro_read_chunked.R` (`read_ipums_micro_chunked` and
  `read_ipums_micro_list_chunked`). The order of checks, messages, the function → `ipumsr::IpumsSideEffectCallback$new()`
  wrap and the `set_ipums_fields` arguments are as there, the same way `read_ipums_micro` was ported.
  - The list reader takes `rt_info` from `get_rt_ddi(ddi)`, not from the `vars`-filtered DDI.
  - On rectangular data the list reader does what ipumsr's does on `.dat` files.
- **Delegation.** When `ipumsr_reads(found, info)`, delegate to `ipumsr::read_ipums_micro_chunked` or
  `ipumsr::read_ipums_micro_list_chunked` unchanged. `ipumsr_reads()` already warns for the encoding reason.
- **The loop** reproduces the behaviour of hipread's chunked readers; don't copy their code:
  - `on.exit({ stream_close(s); callback$finally() }, add = TRUE)`.
  - Loop `while (continue && !stream_is_done(s))`: `b <- stream_next(s, chunk_size)`, then
    `callback$receive(b$data, pos)`, then `pos <- pos + b$lines`, starting from `pos = 1`.
  - `continue()` must return a length-1 logical. Otherwise error:
    `` "`continue()` must return a length 1 logical vector" ``.
  - Return `callback$result()`.
- **`chunk_size` (my call; hipread would hang or crash).** It must be a single whole number ≥ 1.
  Otherwise `stop("chunk_size must be a positive integer")`. Documented in the R README (Task 7).

- [ ] **Step 1: Write the failing tests** in `test-chunked.R`. The comparison helper runs a reader with
  a recording `ipumsr::IpumsListCallback$new(function(x, pos) list(x = x, pos = pos))`. It collects the
  result plus every warning and message in order, using `withCallingHandlers` with muffling. Ours and
  ipumsr's are then compared with `expect_identical`.
  - **All fixtures, both shapes.** For `chunked equals ipumsr` and `list chunked equals ipumsr`:
    - Cover all 12 fixtures × `gz`/`dat` × chunk_size in [1000, 1e6]. List readers use the 4
      hierarchical fixtures plus one rectangular one (`cps_00157`).
    - For chunk_size 1 and 7, use a side-effect callback returning `FALSE` once `pos > 50`. It
      records `(x, pos)` into an environment, and the records must be identical. This doubles as the
      early-stop test.
  - **Every callback type.** `IpumsDataFrameCallback`, `IpumsListCallback`, a plain function (side
    effect), and `IpumsBiglmCallback` (`skip_if_not_installed("biglm")`; model `AGE ~ SEX` on
    `cps_00157`) all give identical results to ipumsr's.
  - **Synthetic hipread edge cases.** Built with `synthetic_dat("cps_00159", …)`. Each compares the whole recorded
    `(x, pos)` sequence and the warnings for chunk_size 3 and 1000, in both long and list form:
    - a blank line after line 5;
    - a blank line right before a line whose numeric field is `ab`;
    - an unknown record type line (`X` + the rest of a P line) after line 8;
    - the first 6 lines only, with chunk_size 3 (the extra empty chunk).
  - **Callback error mid-stream** (Review Focus 3):
    - A callback that errors at its 3rd call.
    - The error message is identical to ipumsr's under the same callback.
    - A subclass of `IpumsListCallback` that records `finally()` shows it ran.
    - Then `file.remove()` on the copied data file returns TRUE.
  - **Huge chunk size** (Review Focus 1): `chunk_size = 1e9` on `cps_00157` gives the same recording as
    ipumsr's with `chunk_size = 1e6`.
  - **Invalid `chunk_size`.** 0, -1, NA, 1.5 and "a" each give
    `"chunk_size must be a positive integer"`.
  - **Bad `continue()`.** A callback whose `continue()` returns `NA_character_` gives the hipread
    message.
  - **CSV delegation.** `cps_00006.csv.gz` via `data_file` equals ipumsr's, with no warning.
- [ ] **Step 2:** `devtools::test('r/ipumsfast', filter = 'chunked')`. Expected: FAIL (the functions
  aren't defined).
- [ ] **Step 3: Implement** `R/micro_chunked.R`, then run `devtools::document()`.
- [ ] **Step 4:** `devtools::test('r/ipumsfast')`. Expected: all pass.
- [ ] **Step 5: Commit**
  ```bash
  git add r/ipumsfast/R/micro_chunked.R r/ipumsfast/NAMESPACE r/ipumsfast/man \
    r/ipumsfast/tests/testthat/test-chunked.R
  git commit -m "r: fast chunked readers"
  ```

### Task 6: R yield readers

**Files:**
- Create: `r/ipumsfast/R/micro_yield.R`, `r/ipumsfast/tests/testthat/test-yield.R`
- Modify: `r/ipumsfast/DESCRIPTION` (Imports gains `R6`), `r/ipumsfast/NAMESPACE`

**Interfaces:**
- Consumes: Task 4's stream helpers and `synthetic_dat`.
- Produces:
  - `read_ipums_micro_yield(ddi, vars = NULL, data_file = NULL, verbose = TRUE, var_attrs = c("val_labels", "var_label", "var_desc"), lower_vars = FALSE)`
    returns an `IpumsLongYield`.
  - `read_ipums_micro_list_yield(...)`, with the same arguments, returns an `IpumsListYield`.
  - Both objects have public `yield(n = 10000)`, `reset()`, `is_done()` and a `cur_pos` field.

**Behaviour:**
- **Port step by step** ipumsr `R/micro_read_yield.R`: the functions and both classes' `initialize`
  and `yield` bodies, including the CSV error and the list yield's `vars` handling.
  - Reproduce what the inherited hipread yield classes do: `n` validation (same messages), `NULL`
    when done, `cur_pos` arithmetic (it becomes `numeric(0)` after a `NULL`), and `reset()`
    (`cur_pos` back to 1, fresh stream).
  - `reset()` closes the old stream first.
  - The class vector is identical to ipumsr's. Whether that comes from inheriting hipread's
    generators or from defining same-named classes is your call; note it in the report.
- **Encoding (deliberate deviation).** Decode as the DDI declares; don't copy ipumsr's
  `ddi$encoding` slip.

- [ ] **Step 1: Write the failing tests** in `test-yield.R`. The step helper runs the same call sequence
  on ours and ipumsr's yield objects. After each call, `expect_identical` checks the returned value,
  `cur_pos`, `is_done()` and any warnings.
  - **Long and list yields, all fixtures.** All 12 fixtures for long; the hierarchical fixtures plus
    `cps_00157` for list. Both forms. The sequence is `yield(7)`, `yield(1000)`, `yield(1)`, then
    `yield(1e6)` until `NULL`, then one more `yield()`.
  - **Synthetic edge cases:** the Task 5 synthetic files with the same sequence.
  - **`reset` mid-file:** `yield(10)`, `reset()`, then the full sequence equals a fresh object's.
  - **Class vector:** `class(ours)` is identical to `class(ipumsr's)`, for both readers.
  - **Invalid `n`:** n in [-1, c(1, 2), "a"] gives the same error message as ipumsr's.
  - **List yield, `vars` without the record type:** the same error as ipumsr's at the first `yield()`.
  - **GC releases the file:** on a copied data file, `yield(10)`, `rm(y)`, `gc()`, then `file.remove()`
    returns TRUE.
  - **Session exit with an open yield** (Review Focus 4): `callr::r()` loads ipumsfast, creates a yield,
    calls `yield(10)`, and returns without closing. It completes within 60 s.
  - **Encoding deviation:**
    - Find a fixture string column with a byte above 127. If there is none, write a synthetic copy with
      `0xE9` in a character field.
    - Ours gives `"é"` for it, decoded as Latin-1.
    - Don't assert on ipumsr's value. Name the test after the documented deviation.
- [ ] **Step 2:** `devtools::test('r/ipumsfast', filter = 'yield')`. Expected: FAIL.
- [ ] **Step 3: Implement** `R/micro_yield.R`, then run `devtools::document()`.
- [ ] **Step 4:** `devtools::test('r/ipumsfast')`. Expected: all pass.
- [ ] **Step 5: Commit**
  ```bash
  git add r/ipumsfast/R/micro_yield.R r/ipumsfast/DESCRIPTION r/ipumsfast/NAMESPACE r/ipumsfast/man \
    r/ipumsfast/tests/testthat/test-yield.R
  git commit -m "r: fast yield readers"
  ```

### Task 7: Benchmark and docs

**Files:**
- Modify: `bench/bench.py`, `bench/bench.R`, `bench/RESULTS.md`, `README.md`, `python/README.md`,
  `r/ipumsfast/README.md`

- [ ] **Step 1: Add a `--chunked N` mode** to `bench.py` and `bench.R`.
  - Each streams the whole file and counts rows. Python iterates the generator. R uses
    `read_ipums_micro_chunked` with a function callback that adds `nrow(x)` to a counter.
  - Each prints time, peak memory (`peak_wset` as today) and the row count.
  - `--official` switches to ipumspy or ipumsr, as the existing flag does.
- [ ] **Step 2: Run, in fresh processes** (files from `bench/make_big.py`; delete them afterwards):
  - **Speed against the full read:** ours with N = 100000 on the 10 GB usa `.dat`, compared with that
    file's full-read time.
    - Python target: ≤ 2×.
    - R target: faster than ipumsr's chunked reader on 1 GB with the same N.
  - **Official chunked readers:** both on 1 GB, N = 100000.
  - **Memory:** ours on 1 GB and on 5 GB with N = 100000. Peak memory must be about equal (flat in
    file size).
  - **A miss is measured, not fixed.** Record it in RESULTS.md and report it.
- [ ] **Step 3: Update RESULTS.md** with a "Streaming readers" section: a table, the targets, and pass
  or miss.
- [ ] **Step 4: Update the docs.** In all three READMEs:
  - List the new functions as accelerated.
  - Python hierarchical chunked reads fall back to ipumspy.
  - Deviations:
    - The R yield readers decode as the DDI declares; ipumsr decodes UTF-8.
    - An invalid `chunk_size` errors instead of hanging.
  - Add the streaming benchmark numbers.
- [ ] **Step 5: Verify.**
  - `cargo test -p ipumsfast-core`
  - `cd python && uv run pytest tests -q`
  - `Rscript -e "devtools::test('r/ipumsfast')"`
  Expected: all green.
- [ ] **Step 6: Commit**
  ```bash
  git add bench/bench.py bench/bench.R bench/RESULTS.md README.md python/README.md r/ipumsfast/README.md
  git commit -m "bench and docs: streaming readers"
  ```
