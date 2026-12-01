# ipumsfast Reader Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rust fixed-width reader for IPUMS `.dat`/`.dat.gz` extracts, wrapped as drop-in fast versions of ipumspy's `read_microdata`/`read_hierarchical_microdata` and ipumsr's `read_ipums_micro`/`read_ipums_micro_list`, returning identical results.

**Architecture:** A Rust core (`core/`) reads the file in line-aligned chunks (one reader thread, decompressing `.gz` as a stream), parses chunks in parallel with rayon into typed column pieces, and joins them in file order. It knows nothing about DDI, pandas or R. The wrappers do the rest. The Python wrapper (`python/`, PyO3 + maturin) and R wrapper (`r/ipumsfast/`, extendr) each turn the official library's parsed codebook into a column layout plus a set of per-library rules (missing tokens, short-line handling, bad-value handling). They then build the exact data frame the official reader would return.

**Tech Stack:** Rust stable (1.97 installed), rayon, memchr, flate2 (`zlib-rs` backend), thiserror; PyO3 + rust-numpy + maturin, pandas, pyarrow, ipumspy, pytest, uv; R ≥ 4.1, extendr/rextendr, ipumsr, testthat, devtools.

**Spec:** `F:/Code/ipumsfast/.superpowers/specs/2026-12-01-ipumsfast-reader-design.md`. Read it before any task. Every "match the official reader" rule there applies.

**Upstream sources to read while implementing** (shallow clones; re-clone with `git clone --depth 1 https://github.com/ipums/<name>.git` if missing):
- ipumspy: `%TEMP%/ipumspy_src`. Readers are in `src/ipumspy/readers.py`, `ddi.py`, `fileutils.py`; tests in `tests/test_readers.py`.
- ipumsr: `%TEMP%/ipumsr_src`. Readers are in `R/micro_read.R`, `R/micro_read_helpers.R`, `R/utils.R`, `R/ipums_info.R`.
- hipread: `%TEMP%/hipread_src`. See `src/read_full.cpp`, `src/column.cpp`, `src/rtinfo.cpp`, `R/arg_checkers.R`. **hipread is GPL. Reproduce its behaviour; never copy its code.** ipumspy and ipumsr are MPL-2.0 like us: ported logic is fine with a one-line attribution comment.

## Global Constraints

- Package name `ipumsfast` on PyPI and CRAN. License MPL-2.0. The README states it is a community package, not an official IPUMS one.
- Python ≥ 3.11, pandas ≥ 2.2.3; runtime deps `ipumspy`, `pandas`, `pyarrow`, `numpy`. abi3 wheels (`abi3-py311`).
- R ≥ 4.1; `Depends: ipumsr`. Never use `ipumsr:::` or `assignInNamespace`.
- No patching at import time. Python patches only inside `ipumsfast.patch()`; R masks only through normal attach order.
- Fast path handles only `.dat` / `.dat.gz` files given as a path, in single-byte encodings. The accepted DDI charset values, lower-cased, are `iso-8859-1`, `iso8859-1`, `latin1`, `latin-1`, `us-ascii`, `ascii`. Every other case calls the official function, and Python warns with `FallbackWarning`.
- Bytes are decoded as ISO-8859-1 (byte `b` → code point `U+00b`) by hand, *not* via `encoding_rs`, which maps the label to Windows-1252.
- Data never exists twice in full: peak memory ≤ final output + one column + in-flight chunks.
- Output must equal the official reader's on every fixture (Tasks 6, 7, 10, 11 decide what "equal" means).
- Commits: the repo is new (Task 1 runs `git init`). Commit at the end of each task as written.

## Per-library rules (the core takes these as `ReadOptions`)

| Rule | Python (ipumspy / `read_fwf`) | R (ipumsr / hipread) |
|---|---|---|
| `na_tokens` (exact match after trim, any column) | pandas' default NA set (`pandas._libs.parsers.STR_NA_VALUES`; fallback literal below) | none (`[]`) |
| Blank numeric field | missing | missing |
| Blank string field | missing (because `""` is an NA token) | `""` |
| `short_line` (line ends before a field) | `Missing`: clip the slice to the line end, like Python slicing | `Error`: `"Line is too short for rectype."` (checked against the largest end among that record type's selected columns) |
| `bad_value` (unparseable number) | `Error` (after the int→float fallback) | `MissingWithWarning`, hipread's message format |
| `trim_rectype` | `true` (ipumspy compares the stripped string) | `false` (raw bytes) |
| `warn_unknown_rectype` | `false` | `true`: `"Data has unknown record type '<rt>'"`, once per distinct value (*my call*; hipread warns per line) |
| `max_rows` counts | non-blank lines with a known record type | same |

Shared rules: trim = strip ASCII `isspace` bytes (space, `\t`, `\n`, `\v`, `\f`, `\r`) from both ends. Split lines on `\n`; a trailing `\r` stays in the line (trim removes it from fields). Skip lines that are empty or exactly `\r`; they don't count toward rows or row numbers. Skip a UTF-8 BOM at file start. Implied decimals: `value / (10_i64.pow(d) as f64)`.

STR_NA_VALUES fallback literal (pandas 2.2): `{"", "#N/A", "#N/A N/A", "#NA", "-1.#IND", "-1.#QNAN", "-NaN", "-nan", "1.#IND", "1.#QNAN", "<NA>", "N/A", "NA", "NULL", "NaN", "None", "n/a", "nan", "null"}`.

## Review Focus

1. **Chunk boundaries on multi-GB files.** All fixtures are smaller than one 8 MiB chunk, so equality tests alone never cross a boundary. Expect the same output at any chunk size. Pinned by `tiny_chunks_give_same_result_as_one_chunk` (Task 3), `hier_tiny_chunks_match_one_chunk` (Task 4), and the Python/R equality suites running again with `IPUMSFAST_CHUNK_BYTES=4096` (Tasks 6, 7, 10).
2. **CRLF files** (a `.dat` that was re-saved on Windows). Expect values identical to the LF file. Pinned by `crlf_lines_parse_like_lf` (Task 3) and `test_crlf_fixture_matches_ipumspy` (Task 6).
3. **Truncated or corrupt `.dat.gz`** (an interrupted download). Expect a clear error and no partial data frame. Pinned by `truncated_gz_is_an_error` (Task 2) and `test_truncated_gz_raises` (Task 6).
4. **Ctrl-C during a minute-long read in Python.** Expect the read to stop within about a second with `KeyboardInterrupt`. Pinned by `cancel_flag_stops_read` (Task 3) plus the manual check in Task 8. *Shortcut: R reads are not interruptible (calling `R_CheckUserInterrupt` from Rust is unsafe); upgrade if users ask.*
5. **Wrong or missing data path.** Expect the official library's error message (ipumspy `OSError("File … does not exist")` after the `.gz` toggle; ipumsr "Could not find file …"). Pinned by `test_missing_file_message_matches_ipumspy` (Task 6) and `test-paths.R` (Task 10).

---

## File Structure

```
F:/Code/ipumsfast/
  Cargo.toml                    workspace: members core, python (R crate excluded)
  LICENSE                       MPL-2.0 text (copy of ipumspy's LICENSE)
  NOTICE                        attribution for testdata/ (from ipumspy and ipumsr, MPL-2.0)
  README.md                     overview, install, opt-in lines, deviations, community-package note
  .gitignore                    target/, .venv/, *.so, *.pyd, r/ipumsfast/src/rust/target, bench/data/
  testdata/                     12 fixture pairs (.xml + .dat.gz), shared by Python and R tests
  core/
    Cargo.toml                  crate ipumsfast-core
    src/lib.rs                  module decls + re-exports
    src/spec.rs                 Kind, ColumnSpec, RecordType, Shape, Layout, ReadOptions, ShortLine, BadValue
    src/field.rs                trim, NA tokens, number parsing, decimals, latin-1 decode, R NA constants
    src/source.rs               open .dat/.dat.gz, skip BOM, line-aligned chunk iterator
    src/parse.rs                one chunk -> ChunkResult (column pieces, row numbers, failures)
    src/assemble.rs             ordered ChunkResults -> ReadOutput (concat, int->float upgrade, warnings, truncation)
    src/reader.rs               read(): reader thread, rayon, ordering, max_rows early stop, cancel; ReadError
    tests/rectangular.rs        Task 3 tests
    tests/hierarchical.rs       Task 4 tests
  python/
    Cargo.toml                  crate ipumsfast-py (cdylib, module ipumsfast._core)
    pyproject.toml              maturin backend, deps, dev group
    src/lib.rs                  #[pymodule] _core: read(...)
    ipumsfast/__init__.py       read_microdata, read_hierarchical_microdata, patch, FallbackWarning
    ipumsfast/_layout.py        Codebook -> core layout; kinds; encoding check; data path resolution
    ipumsfast/_frames.py        core payloads -> pandas arrays / DataFrame
    tests/conftest.py           fixture discovery, unzip-to-.dat, assert_same_frame
    tests/test_core.py          Task 5
    tests/test_rectangular.py   Task 6
    tests/test_hierarchical.py  Task 7
    tests/test_fallback_patch.py Task 8
  r/ipumsfast/
    DESCRIPTION NAMESPACE LICENSE.note README.md
    R/read_micro.R              read_ipums_micro, read_ipums_micro_list
    R/helpers.R                 ported ipumsr helpers + layout building + tibble assembly
    R/extendr-wrappers.R        generated by rextendr
    src/rust/Cargo.toml         crate ipumsfast-r (staticlib), path dep ../../../../core
    src/rust/src/lib.rs         #[extendr] fwf_read(...)
    src/Makevars(.win).in, src/entrypoint.c   generated by rextendr
    tests/testthat/test-core.R  test-micro.R  test-list.R  test-paths.R
  bench/
    make_big.py  bench.py  bench.R  RESULTS.md
  .github/workflows/python.yml  r.yml
```

---

### Task 1: Workspace, core types, field parsing

**Files:**
- Create: `Cargo.toml`, `.gitignore`, `LICENSE`, `core/Cargo.toml`, `core/src/lib.rs`, `core/src/spec.rs`, `core/src/field.rs`
- Test: unit tests in `core/src/field.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Produces (`core/src/spec.rs`, re-exported from `ipumsfast_core`):

```rust
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind { Int32, Int64OrFloat, Float64, Str }
#[derive(Clone, Debug)]
pub struct ColumnSpec { pub name: String, pub start: usize /*0-based byte*/, pub end: usize /*exclusive*/, pub kind: Kind, pub decimals: u32 }
#[derive(Clone, Debug)]
pub struct RecordType { pub value: Vec<u8>, pub columns: Vec<usize> /*indexes into Layout.columns, output order*/ }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape { Tables, Long }
#[derive(Clone, Debug)]
pub struct Layout { pub columns: Vec<ColumnSpec>, pub rectype_field: Option<(usize, usize)> /*0-based start, exclusive end*/, pub record_types: Vec<RecordType>, pub shape: Shape }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShortLine { Missing, Error }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BadValue { Error, MissingWithWarning }
#[derive(Clone, Debug)]
pub struct ReadOptions {
    pub na_tokens: Vec<Vec<u8>>, pub short_line: ShortLine, pub bad_value: BadValue,
    pub trim_rectype: bool, pub warn_unknown_rectype: bool, pub max_rows: Option<u64>,
    pub chunk_bytes: usize, pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}
```
  `ReadOptions::default()`: `na_tokens: vec![]`, `short_line: Missing`, `bad_value: Error`, `trim_rectype: false`, `warn_unknown_rectype: false`, `max_rows: None`, `cancel: None`, `chunk_bytes`: the env var `IPUMSFAST_CHUNK_BYTES` if set and parseable, else `8 * 1024 * 1024`. Layout semantics: with `rectype_field == None` the file is rectangular, `record_types` is ignored, and the output is one table with all `columns` in order. With `Some`, `Shape::Tables` gives one table per record type (its `columns` order), and `Shape::Long` gives one table with all `columns` in `Layout.columns` order and missing where a column isn't in that line's record type.
- Produces (`core/src/field.rs`, `pub(crate)` unless noted): `trim(&[u8]) -> &[u8]`; `is_na(field: &[u8], tokens: &[Vec<u8>]) -> bool`; `parse_i32(&[u8]) -> Option<i32>`; `parse_i64(&[u8]) -> Option<i64>`; `parse_f64(&[u8]) -> Option<f64>`; `apply_decimals(v: f64, d: u32) -> f64`; `pub fn decode_latin1(&[u8]) -> String`; `pub const R_NA_REAL: f64` (bits `0x7FF00000000007A2`); `pub const R_NA_INTEGER: i32 = i32::MIN`.

- [ ] **Step 1: Init repo and workspace.** `git init` in `F:/Code/ipumsfast`. Root `Cargo.toml` is a workspace with `members = ["core", "python"]`, `exclude = ["r"]`, `resolver = "2"`. `core/Cargo.toml` deps: `rayon`, `memchr`, `flate2 = { version = "1", default-features = false, features = ["zlib-rs"] }`, `thiserror`; dev-dep `tempfile`. Copy `LICENSE` from `%TEMP%/ipumspy_src/LICENSE`. Add `.gitignore` per File Structure. Create `python/` with a placeholder crate (`python/Cargo.toml` with `[lib] path = "src/lib.rs"` and an empty `src/lib.rs`) so the workspace builds; Task 5 fills it in.

- [ ] **Step 2: Write the failing tests** in `core/src/field.rs`:

```rust
#[test] fn trims_isspace_both_ends() { assert_eq!(trim(b" \t12\r"), b"12"); assert_eq!(trim(b"   "), b""); }
#[test] fn na_token_match_is_exact() { let t = vec![b"NA".to_vec(), b"".to_vec()]; assert!(is_na(b"NA", &t)); assert!(is_na(b"", &t)); assert!(!is_na(b"NAN", &t)); }
#[test] fn parse_ints_accept_sign_and_leading_zeros() {
    assert_eq!(parse_i64(b"+0012"), Some(12)); assert_eq!(parse_i64(b"-5"), Some(-5)); assert_eq!(parse_i64(b"1.5"), None);
    assert_eq!(parse_i32(b"0042"), Some(42)); assert_eq!(parse_i32(b"99999999999"), None);
}
#[test] fn parse_f64_accepts_decimal_and_exponent() { assert_eq!(parse_f64(b"1.5"), Some(1.5)); assert_eq!(parse_f64(b"1e3"), Some(1000.0)); assert_eq!(parse_f64(b"abc"), None); }
#[test] fn implied_decimals_match_python_true_divide() { assert_eq!(apply_decimals(12345.0, 2), 123.45); assert_eq!(apply_decimals(166257570.0, 4), 16625.757); assert_eq!(apply_decimals(7.0, 0), 7.0); }
#[test] fn r_na_constants_have_r_bit_patterns() { assert_eq!(R_NA_REAL.to_bits(), 0x7FF00000000007A2); assert_eq!(R_NA_INTEGER, i32::MIN); }
#[test] fn latin1_maps_bytes_to_same_code_points() { assert_eq!(decode_latin1(b"caf\xe9"), "café"); assert_eq!(decode_latin1(b"\x80"), "\u{80}"); }
```

- [ ] **Step 3: Run** `cargo test -p ipumsfast-core`. Expected: FAIL (functions not defined).

- [ ] **Step 4: Implement** `spec.rs` (types above plus `Default for ReadOptions`), `field.rs` (functions above; `parse_*` use `std::str::from_utf8` then `str::parse`, returning `None` on any error), and `lib.rs` (`mod spec; mod field; mod source; mod parse; mod assemble; mod reader;` with empty stubs for the later modules; `pub use spec::*; pub use field::{decode_latin1, R_NA_REAL, R_NA_INTEGER};`).

- [ ] **Step 5: Run** `cargo test -p ipumsfast-core`. Expected: 7 passed.

- [ ] **Step 6: Commit** `git add -A && git commit -m "core: workspace, layout types, field parsing"`

---

### Task 2: Chunked file source (.dat / .dat.gz)

**Files:**
- Create: `core/src/source.rs` (unit tests inside)

**Interfaces:**
- Produces: `pub(crate) fn open_chunks(path: &Path, chunk_bytes: usize) -> io::Result<ChunkReader>`, where `ChunkReader: Iterator<Item = io::Result<Vec<u8>>>`. Gzip is detected by the magic bytes `1f 8b` (not the extension) and read with `flate2::read::MultiGzDecoder`. A UTF-8 BOM at file start is dropped. Every chunk except the last ends with `\n`. A chunk holds at least one whole line, even if the line is longer than `chunk_bytes`. Concatenating all chunks reproduces the file (minus the BOM).

- [ ] **Step 1: Write the failing tests** (helper `fn collect(path, n) -> Vec<Vec<u8>>`, files written with `tempfile`):

```rust
#[test] fn chunks_end_on_newlines_and_rejoin_to_file()   // 1000 lines "line{i:04}\n", chunk 100: all but last end with b'\n'; concat == original
#[test] fn gz_and_plain_give_same_chunks()                // same content gzipped -> identical concat
#[test] fn multi_member_gz_reads_all_members()            // two gzip members back to back -> both contents
#[test] fn utf8_bom_is_skipped()                          // b"\xEF\xBB\xBFab\n" -> b"ab\n"
#[test] fn truncated_gz_is_an_error()                     // gz bytes cut in half -> some item is Err
#[test] fn line_longer_than_chunk_is_kept_whole()         // 500-byte line, chunk 64 -> that line in one chunk
#[test] fn final_line_without_newline_is_kept()           // b"a\nb" -> concat == b"a\nb"
```

- [ ] **Step 2: Run** `cargo test -p ipumsfast-core source`. Expected: FAIL.

- [ ] **Step 3: Implement** `open_chunks` / `ChunkReader`. Read about `chunk_bytes` into a buffer, cut at the last `\n` (`memchr::memrchr`), and carry the remainder into the next chunk. If the buffer holds no `\n`, keep reading until one appears or EOF.

- [ ] **Step 4: Run** `cargo test -p ipumsfast-core source`. Expected: 7 passed.

- [ ] **Step 5: Commit** `git commit -am "core: line-aligned chunk source for .dat and .dat.gz"`

---

### Task 3: Rectangular read (parallel parse + assembly)

**Files:**
- Create: `core/src/parse.rs`, `core/src/assemble.rs`, `core/src/reader.rs`, `core/tests/rectangular.rs`

**Interfaces:**
- Consumes: Task 1 types and field functions; Task 2 `open_chunks`.
- Produces (re-exported from `ipumsfast_core`):

```rust
pub fn read(path: &Path, layout: &Layout, opts: &ReadOptions) -> Result<ReadOutput, ReadError>;
#[derive(Debug, PartialEq)] pub struct ReadOutput { pub tables: Vec<Table>, pub warnings: Vec<String> }
#[derive(Debug, PartialEq)] pub struct Table { pub row_numbers: Vec<u64> /*0-based index among non-blank lines; empty when rectangular*/, pub columns: Vec<ColumnData> /*table column order*/ }
#[derive(Debug, PartialEq)] pub enum ColumnData {
    Int32(Vec<i32>),                                        // missing = R_NA_INTEGER
    Int64 { values: Vec<i64>, missing: Vec<bool> },
    NullableFloat64 { values: Vec<f64>, missing: Vec<bool> },
    Float64(Vec<f64>),                                      // missing = R_NA_REAL
    Str { offsets: Vec<i64> /*len n+1*/, data: Vec<u8> /*UTF-8*/, missing: Vec<bool> },
}
#[derive(Debug, thiserror::Error)] pub enum ReadError {
    #[error("{0}")] Io(#[from] std::io::Error),
    #[error("Line is too short for rectype.")] ShortLine,
    #[error("rectype variable cannot be longer than line.")] ShortRectype,
    #[error("In variable '{column}', could not convert '{value}' on line {line}")] BadValue { column: String, value: String, line: u64 },
    #[error("read cancelled")] Cancelled,
}
```
  Kind → ColumnData: `Int32`→`Int32`; `Float64`→`Float64`; `Str`→`Str`; `Int64OrFloat`→`Int64`, or `NullableFloat64` if any value in the column fails `parse_i64`. NaN comparison in tests: compare `to_bits()` for `Float64` columns, or write a test helper.

- [ ] **Step 1: Write the failing tests** in `core/tests/rectangular.rs`. Helpers: `write_tmp(&[u8]) -> NamedTempFile`, and `rect(cols: &[(&str, usize, usize, Kind, u32)]) -> Layout`. Use this base layout: `ID (0,4) Int64OrFloat`, `WT (4,9) Float64 d=2`, `AGE (9,11) Int32`, `NAME (11,14) Str`.

```rust
#[test] fn reads_rectangular_int_float_str_columns()      // "00121234542 bc\n000300011 9x  \n" -> ID Int64[12,3], WT Float64[123.45,0.11], AGE Int32[42,9], NAME ["bc","x"]
#[test] fn blank_and_cr_only_lines_are_skipped()          // "\n\r\n" between rows -> 2 rows
#[test] fn crlf_lines_parse_like_lf()                     // same rows with \r\n -> ReadOutput equal to LF version
#[test] fn tiny_chunks_give_same_result_as_one_chunk()    // 5000 generated rows; chunk_bytes 64 vs 1<<20 -> equal
#[test] fn int64_or_float_upgrades_whole_column()         // "1.5" only in the last of 5000 rows, chunk 64 -> NullableFloat64, values[0] == 12.0
#[test] fn na_tokens_make_values_missing_in_every_kind()  // tokens ["", "NA"]: "  NA" in ID, blank NAME -> missing
#[test] fn blank_string_is_empty_not_missing_without_tokens() // tokens [] -> NAME "" with missing false; blank AGE -> R_NA_INTEGER
#[test] fn short_line_missing_clips_like_python_slicing() // line "00121" (5 bytes), short_line Missing -> WT from "1" = 0.01; AGE, NAME missing
#[test] fn short_line_error_uses_hipread_message()        // short_line Error -> Err(ShortLine), to_string() == "Line is too short for rectype."
#[test] fn bad_value_error_names_column_and_line()        // AGE "x1", bad_value Error -> Err(BadValue{column:"AGE", line:2, ..})
#[test] fn bad_value_missing_warns_in_hipread_format()    // MissingWithWarning -> AGE NA and warnings == ["In variable 'AGE', could not convert 1 values to integer; Values (and row numbers) of first 1 failures: 'x1' (2)"]
#[test] fn max_rows_counts_kept_records()                 // 100 rows + blanks, max_rows Some(7) -> 7 rows, first 7
#[test] fn cancel_flag_stops_read()                       // cancel set true before read -> Err(Cancelled)
#[test] fn latin1_strings_decode_to_utf8()                // NAME bytes "\xe9t\xe9" -> "été"
```

Warning format (hipread `describe_failures`): `In variable '<NAME>', could not convert <count> values to <integer|double>; Values (and row numbers) of first <k> failures: '<v1>' (<r1>), '<v2>' (<r2>)`. Here k ≤ 5, values are the trimmed raw text, and rows are 1-based rows of that output table. The type word is `integer` for `Int32` and `double` for `Float64`.

- [ ] **Step 2: Run** `cargo test -p ipumsfast-core --test rectangular`. Expected: FAIL.

- [ ] **Step 3: Implement.**
  - **`parse.rs`:** `parse_chunk(chunk: &[u8], layout, opts) -> Result<ChunkResult, ReadError>`. It holds the per-table column pieces, chunk-local row numbers, the count of non-blank lines, and per-column failures (count + first 5 `(value, local_row)`).
  - **`Int64OrFloat` fallback** (the order of operations matters):

    ```
    parse every row of the column with parse_i64 into an Int64 piece
    on the first value that fails parse_i64 (and is not NA):
        re-parse this column for this whole chunk with parse_f64 into a NullableFloat64 piece
        a value failing parse_f64 now follows opts.bad_value
    ```
  - **`assemble.rs`:** concatenate pieces in chunk order, one column at a time, dropping pieces as you go. If any piece of an `Int64OrFloat` column is `NullableFloat64`, convert the `Int64` pieces with `as f64` and emit `NullableFloat64`. Offset row numbers and failure rows by the prefix sums of earlier chunks. Merge failures into at most one warning per column (first 5 overall). Truncate to `max_rows`.
  - **`reader.rs`:** one thread runs `open_chunks` and sends `(idx, Vec<u8>)` over `std::sync::mpsc::sync_channel(2 * rayon::current_num_threads())`. The caller parses with `rayon` and stores results by `idx`.
    - Check `cancel` per chunk.
    - When `max_rows` is set, stop the reader once the ordered prefix of finished chunks holds ≥ `max_rows` records.
    - The first error by chunk order wins.

- [ ] **Step 4: Run** `cargo test -p ipumsfast-core`. Expected: all pass.

- [ ] **Step 5: Commit** `git commit -am "core: parallel rectangular read"`

---

### Task 4: Hierarchical read (record types, Tables and Long shapes)

**Files:**
- Modify: `core/src/parse.rs`, `core/src/assemble.rs`
- Create: `core/tests/hierarchical.rs`

**Interfaces:**
- Consumes: Task 3 `read`, `ReadOutput`, `Table`, `ColumnData`.
- Produces: no new public items. `read` now honours `rectype_field`, `record_types` and `shape`. With `rectype_field = Some`, `Table.row_numbers` holds the 0-based index of each row among non-blank lines, counting lines of unknown record types too, which keeps the Python index right.

- [ ] **Step 1: Write the failing tests.** Base fixture: rectype at `(0,1)`; record types `H` (columns `RECTYPE`, `SERIAL (1,4)`, `HHWT (4,8) Float64 d=1`) and `P` (columns `RECTYPE`, `SERIAL`, `AGE (4,6) Int32`). File: `H0011234\nP00142\nP00117\nH0029999\nP00265\n`.

```rust
#[test] fn tables_shape_splits_rows_by_record_type()     // H table 2 rows (HHWT [123.4, 999.9]), P table 3 rows (AGE [42,17,65]); row_numbers H [0,3], P [1,2,4]
#[test] fn long_shape_fills_missing_where_column_not_in_record_type() // 5 rows file order; HHWT NA (R_NA_REAL) on P rows; AGE R_NA_INTEGER on H rows
#[test] fn long_shape_string_columns_are_missing_not_empty()           // Str column absent from a record type -> missing true
#[test] fn unknown_record_type_skipped_and_warned_once()  // two "X..." lines, warn_unknown_rectype true -> warnings == ["Data has unknown record type 'X'"]; row_numbers still count them
#[test] fn trim_rectype_controls_padded_match()          // rectype field (0,2), line "H 001..." matches "H" only when trim_rectype true
#[test] fn short_rectype_field_errors_when_short_line_error() // line shorter than rectype end, ShortLine::Error -> Err(ShortRectype); Missing -> line treated as unknown
#[test] fn short_line_check_uses_record_types_own_columns() // P line long enough for P columns but shorter than H's -> Ok under Error policy
#[test] fn max_rows_counts_known_records_across_types()  // max_rows 3 -> H,P,P only
#[test] fn hier_tiny_chunks_match_one_chunk()             // 3000 generated households, chunk 64 vs 1<<20, both shapes -> equal
```

- [ ] **Step 2: Run** `cargo test -p ipumsfast-core --test hierarchical`. Expected: FAIL.

- [ ] **Step 3: Implement.** In `parse_chunk`, read the record-type field from the line, trimmed if `trim_rectype`, and match it against `record_types[*].value`. Parse only that type's columns. For `Long`, append missing to every other column for that row. The short-line check compares the line length with the max `end` over the matched record type's columns.

- [ ] **Step 4: Run** `cargo test -p ipumsfast-core`. Expected: all pass.

- [ ] **Step 5: Commit** `git commit -am "core: hierarchical record types, tables and long shapes"`

---

### Task 5: Python binding and pandas conversion

**Files:**
- Modify: `python/Cargo.toml`, `python/src/lib.rs`
- Create: `python/pyproject.toml`, `python/ipumsfast/__init__.py` (exports only `_core` for now), `python/ipumsfast/_frames.py`, `python/tests/test_core.py`

**Interfaces:**
- Consumes: `ipumsfast_core::{read, Layout, ReadOptions, ColumnData, ReadError, ...}`.
- Produces: `ipumsfast._core.read(path: str, columns: list[tuple[str, int, int, str, int]], rectype_field: tuple[int, int] | None, record_types: list[tuple[str, list[int]]], shape: str, na_tokens: list[str], short_line: str, bad_value: str, trim_rectype: bool, max_rows: int | None) -> tuple[list[tuple[numpy.ndarray | None, list[tuple]]], list[str]]`
  - Kind strings are `"int32" | "int64_or_float" | "float64" | "str"`; `shape` is `"tables" | "long"`; `short_line` is `"missing" | "error"`; `bad_value` is `"error" | "missing_with_warning"`.
  - Each table is `(row_numbers uint64 array or None when rectangular, columns)`.
  - Each column payload is one of `("int32", values)`, `("int64", values, mask)`, `("nullable_float64", values, mask)`, `("float64", values)`, or `("str", offsets_int64, data_uint8, validity_bitmap_uint8 | None, null_count)`.
  - All arrays are handed over with `numpy::PyArray1::from_vec`, which avoids a copy. The validity bitmap is Arrow little-endian bit order, with 1 meaning valid.
  - `ReadError::Io` maps to `OSError`; the others map to `ValueError` with the error's text.
  - The read runs on a separate `std::thread` with the GIL released. The calling thread loops: release the GIL and wait up to 100 ms on the result channel, then `py.check_signals()`. If that raises, it sets the cancel flag, joins the thread, and re-raises (`KeyboardInterrupt`).
- Produces: `ipumsfast._frames.to_array(payload) -> pandas ExtensionArray | numpy.ndarray`:
  - `int64` → `pd.arrays.IntegerArray(values, mask)`
  - `nullable_float64` → `pd.arrays.FloatingArray(values, mask)`
  - `float64` → numpy array as is
  - `str` → `pd.arrays.ArrowStringArray(pa.LargeStringArray.from_buffers(n, pa.py_buffer(offsets), pa.py_buffer(data), pa.py_buffer(bitmap) if bitmap is not None else None, null_count))`, giving dtype `pd.StringDtype("pyarrow")`.
  - `int32` → `ValueError`, since that kind is R-only.
- Produces: `ipumsfast._frames.to_frame(table, names: list[str]) -> pd.DataFrame`. The index is the default `RangeIndex` if `row_numbers` is None, else `pd.Index(row_numbers.astype("int64"))`.

- [ ] **Step 1: Set up the Python project.**
  - `python/Cargo.toml`: crate `ipumsfast-py`, `crate-type = ["cdylib"]`, `name = "_core"`; deps `pyo3 = { features = ["abi3-py311", "extension-module"] }`, `numpy`, `ipumsfast-core = { path = "../core" }`.
  - `pyproject.toml`: `build-backend = "maturin"`, `[tool.maturin] module-name = "ipumsfast._core"`, `python-source = "."`; `requires-python = ">=3.11"`; dependencies `ipumspy>=<current PyPI release, check with uv pip index versions ipumspy>`, `pandas>=2.2.3`, `pyarrow`, `numpy`; dev group `pytest`, `maturin`, `psutil`.
  - In `src/lib.rs` build options as `ReadOptions { ..ReadOptions::default() }` so `IPUMSFAST_CHUNK_BYTES` applies (and the same in Task 9).
  - Create the environment with `cd python && uv sync --group dev`.

- [ ] **Step 2: Write the failing tests** in `python/tests/test_core.py`. They write a tiny file with `tmp_path` and use the Task 3 base layout.

```python
def test_rectangular_payloads_convert_to_ipumspy_dtypes(tmp_path):
    # ID (0,4) int64_or_float, WT (4,9) float64 d=2, NAME (9,12) str; rows "001212345 bc", "000300011   "; na_tokens = PY_NA_TOKENS
    df = to_frame(tables[0], ["ID", "WT", "NAME"])
    assert df.dtypes.tolist() == [pd.Int64Dtype(), np.dtype("float64"), pd.StringDtype("pyarrow")]
    assert df["ID"].tolist() == [12, 3] and df["WT"].tolist() == [123.45, 0.11]
    assert df["NAME"].iloc[0] == "bc" and df["NAME"].isna().iloc[1]          # blank -> NA via "" token
    assert isinstance(df.index, pd.RangeIndex)

def test_decimal_in_int_column_gives_nullable_float(tmp_path): ...   # "1.5" in ID -> dtype pd.Float64Dtype()
def test_hierarchical_row_numbers_become_index(tmp_path): ...        # Task 4 fixture, tables shape -> P frame index [1, 2, 4]
def test_bad_value_raises_value_error(tmp_path): ...                 # "x" in WT -> ValueError containing "WT"
def test_missing_file_raises_oserror(tmp_path): ...
```

- [ ] **Step 3: Run** `cd python && uv run pytest tests/test_core.py -v`. Expected: FAIL (import error).

- [ ] **Step 4: Implement** `src/lib.rs` (argument conversion → `Layout`/`ReadOptions`; GIL-released threaded read with the signal loop above) and `_frames.py`.

- [ ] **Step 5: Build and run** `uv run maturin develop --release --uv && uv run pytest tests/test_core.py -v`. Expected: 5 passed.

- [ ] **Step 6: Commit** `git add -A && git commit -m "python: _core binding and pandas conversion"`

---

### Task 6: Python `read_microdata` (rectangular) + equality suite

**Files:**
- Create: `testdata/` (copy the 12 fixture pairs), `NOTICE`, `python/ipumsfast/_layout.py`, `python/tests/conftest.py`, `python/tests/test_rectangular.py`
- Modify: `python/ipumsfast/__init__.py`

**Interfaces:**
- Consumes: `_core.read`, `_frames.to_frame`.
- Produces (`_layout.py`):
  - `kind_for(desc) -> str`: `"str"` unless `desc.vartype in ("numeric", "integer")`; then `"float64"` if `desc.shift` (truthy), else `"int64_or_float"`.
  - `encoding_supported(enc: str) -> bool`, per Global Constraints.
  - `resolve_data_path(ddi, filename) -> Path`, ported from `ipumspy.fileutils.data_opener`'s existence logic: default `ddi.file_description.filename`; if missing, toggle `.gz`; else `OSError(f"File {data_file} does not exist")`.
  - `PY_NA_TOKENS: list[str]` from `pandas._libs.parsers.STR_NA_VALUES`, falling back to the literal set.
- Produces (`__init__.py`): `read_microdata(ddi, filename=None, encoding=None, subset=None, dtype=None, **kwargs) -> pd.DataFrame` with ipumspy's signature.
  - Hierarchical `ddi` → call the captured original (it raises `NotImplementedError` itself).
  - Fast-path kwargs: only `nrows`.
  - Columns: `ddi.data_description` filtered by `subset`, in DDI order.
  - User `dtype` (port the `.dat` branch of `ipumspy.readers._read_microdata`): if a column's user dtype is a string dtype (`str`, `"string"`, `pd.StringDtype(...)`, `object`) and `desc.shift` is falsy, read it with kind `"str"`. Otherwise read with the default kind. Then apply ipumspy's `_fix_float_dtypes` rule (user `Int64` on non-integer data → `Float64`) and `df.astype(dtype)`.
- Produces (`conftest.py`):
  - `RECT = ["atus_00034", "cps_00006", "cps_00361", "meps_00019", "usa_00172", "cps_00097", "cps_00157", "cps_00160"]` and `HIER = ["atus_00035", "cps_00421", "meps_00045", "cps_00159"]`.
  - `fixture_paths(name, form)`, where `form` is `"gz"`, or `"dat"` (gunzipped into a session tmp dir), or `"crlf"` (gunzipped with `\n` → `\r\n`). Returns `(xml, data)`.
  - `assert_same_frame(actual, expected)`:
    - Columns and index must be equal.
    - For each column whose expected dtype is string or object: assert the actual dtype is `pd.StringDtype("pyarrow")`, then compare `.astype(object)` with `assert_series_equal`.
    - Otherwise use `assert_series_equal` with exact dtype.
  - An autouse fixture parametrizes `IPUMSFAST_CHUNK_BYTES` over `[None, "4096"]` via `monkeypatch.setenv`.

- [ ] **Step 1: Copy fixtures.**
  - Copy `<name>.xml` and `<name>.dat.gz` for the 12 names: from `%TEMP%/ipumspy_src/tests/fixtures/` (atus_*, cps_00006/00361/00421, meps_*, usa_00172) and `%TEMP%/ipumsr_src/inst/extdata/` (cps_00097/00157/00159/00160) into `testdata/`.
  - Also copy the two CSV fixtures used by the fallback tests: `cps_00006.csv.gz` (ipumspy) and `cps_00158.xml` + `cps_00158.csv.gz` (ipumsr). Write `NOTICE` naming both sources, their MPL-2.0 license, and the IPUMS data-citation conditions.

- [ ] **Step 2: Write the failing tests** in `test_rectangular.py`:

```python
@pytest.mark.parametrize("name", RECT); @pytest.mark.parametrize("form", ["gz", "dat"])
def test_matches_ipumspy(name, form):
    xml, data = fixture_paths(name, form); ddi = readers.read_ipums_ddi(xml)
    assert_same_frame(ipumsfast.read_microdata(ddi, data), readers.read_microdata(ddi, data))
def test_subset_keeps_ddi_order():           # subset reversed list for cps_00006 -> same as ipumspy
def test_nrows():                            # nrows=10 -> same as ipumspy nrows=10
@pytest.mark.parametrize("case", DTYPE_CASES)  # every dtype dict used in ipumspy tests/test_readers.py: test_read_microdata_custom_dtype, test_read_microdata_doubles_numpy/_pandas/_other (port them verbatim)
def test_custom_dtype_matches_ipumspy(case):
def test_crlf_fixture_matches_ipumspy():     # cps_00157 "crlf" form vs ipumspy on same file
def test_hierarchical_ddi_raises_like_ipumspy(): # cps_00421 -> NotImplementedError, same message
def test_missing_file_message_matches_ipumspy(tmp_path):  # same exception type and str()
def test_truncated_gz_raises(tmp_path):      # first half of cps_00006.dat.gz -> OSError or ValueError; no frame returned
def test_cps_00006_known_values():           # 7668 rows, 8 cols, HWTSUPP[:5] == [1475.59, 1475.59, 1475.59, 1597.61, 1706.65] (from ipumspy tests)
```
If the official reader raises on a fixture/form, `pytest.skip` with its error text. Don't hide it.

- [ ] **Step 3: Run** `uv run pytest tests/test_rectangular.py -v`. Expected: FAIL.

- [ ] **Step 4: Implement** `_layout.py` and `read_microdata`. Capture the originals at import: `_ORIG = {"read_microdata": readers.read_microdata, "read_hierarchical_microdata": readers.read_hierarchical_microdata}`.

- [ ] **Step 5: Run** `uv run maturin develop --release --uv && uv run pytest tests -v`. Expected: all pass, or are skipped with an official-reader error.

- [ ] **Step 6: Commit** `git add -A && git commit -m "python: fast read_microdata with ipumspy equality suite"`

---

### Task 7: Python `read_hierarchical_microdata`

**Files:**
- Modify: `python/ipumsfast/__init__.py`, `python/ipumsfast/_layout.py`
- Create: `python/tests/test_hierarchical.py`

**Interfaces:**
- Consumes: Task 6 helpers.
- Produces: `read_hierarchical_microdata(ddi, filename=None, encoding=None, subset=None, dtype=None, as_dict=True, **kwargs) -> pd.DataFrame | dict[str, pd.DataFrame]` with ipumspy's signature.
  - Rectangular `ddi` → call the original (it raises).
  - `subset` given → append `rectype_idvar` and `rectype_keyvar` to the caller's list in place, each with ipumspy's exact `warnings.warn` text.
  - Record types: port `_get_common_vars` / `_get_rectype_vars` (MPL, keep an attribution comment). Skip record types whose vars equal the common vars. Each frame has columns in DDI order and index = row numbers.
  - Core options: rectype field = `rectype_idvar`'s `(start, end)`, `trim_rectype=True`, and the other Python rules.
  - `as_dict=True` → `shape="tables"`, `{rt: frame}` in `ddi.file_description.rectypes` order.
  - `as_dict=False` → `shape="long"` over the included record types only. Column order is the union in first-appearance order across frames in record-type order, matching `pd.concat`. Index = row numbers.
  - `dtype`: port the per-record-type logic from ipumspy (`dtype_rt`).

- [ ] **Step 1: Write the failing tests:**

```python
@pytest.mark.parametrize("name", HIER); @pytest.mark.parametrize("form", ["gz", "dat"]); @pytest.mark.parametrize("as_dict", [True, False])
def test_matches_ipumspy(name, form, as_dict):   # dict: same keys in same order, assert_same_frame per key; df: assert_same_frame
def test_subset_is_extended_in_place_with_warnings():  # cps_00421, subset=["AGE"] -> list now contains RECTYPE and the keyvar; two UserWarnings with ipumspy's text
def test_cps_00421_known_values():               # as_dict=False: 339278 rows, 14 cols; RECTYPE[:5] == ["H","H","P","P","P"]; PERNUM[2:5] == [1,2,3] (from ipumspy tests)
def test_rectangular_ddi_raises_like_ipumspy():
```

- [ ] **Step 2: Run** `uv run pytest tests/test_hierarchical.py -v`. Expected: FAIL.

- [ ] **Step 3: Implement** `read_hierarchical_microdata`.

- [ ] **Step 4: Run** `uv run pytest tests -v`. Expected: all pass.

- [ ] **Step 5: Commit** `git commit -am "python: fast read_hierarchical_microdata"`

---

### Task 8: Python fallbacks, `patch()`, interrupt check

**Files:**
- Modify: `python/ipumsfast/__init__.py`
- Create: `python/tests/test_fallback_patch.py`, `python/README.md`

**Interfaces:**
- Produces: `class FallbackWarning(UserWarning)` and `patch() -> None`, which sets `ipumspy.readers.read_microdata` and `ipumspy.readers.read_hierarchical_microdata` to ours.
  - Fallback reasons, each calling `_ORIG[...]` with the unchanged arguments:
    - file suffix `.csv`/`.parquet` (anywhere in `suffixes`, like ipumspy)
    - `filename` is an `io.IOBase`
    - any kwarg other than `nrows`
    - `not encoding_supported(encoding or ddi.file_description.encoding)`
  - Warning text: `f"ipumsfast: {reason}; using ipumspy's reader instead (this can be slow for large files)"`.

- [ ] **Step 1: Write the failing tests:**

```python
def test_csv_falls_back_with_warning(): ...          # testdata/cps_00006.csv.gz -> FallbackWarning, result equals ipumspy's (assert_frame_equal)
def test_open_file_object_falls_back(): ...
def test_unknown_kwarg_falls_back(): ...             # chunksize=10
def test_utf8_ddi_falls_back(): ...                  # copy cps_00006 DDI with charset rewritten to UTF-8
def test_patch_replaces_ipumspy_readers_and_fallback_still_reaches_original():
    ipumsfast.patch(); assert readers.read_microdata is ipumsfast.read_microdata
    # a csv call after patch must reach the captured original, not recurse
def test_import_does_not_patch():                    # run `python -c "import ipumsfast, ipumspy.readers as r; print(r.read_microdata.__module__)"` in a subprocess -> "ipumspy.readers"
```

- [ ] **Step 2: Run** `uv run pytest tests/test_fallback_patch.py -v`. Expected: FAIL.

- [ ] **Step 3: Implement** the fallback checks at the top of both readers, plus `patch()`. Write `python/README.md`: install, the two opt-in lines, the `from ipumspy.readers import read_microdata`-before-`patch()` limit, the deviations (Arrow strings, blank decimal → NaN, UTF-8 fallback), and the community-package note.

- [ ] **Step 4: Run** `uv run pytest tests -v`. Expected: all pass.

- [ ] **Step 5: Manual interrupt check.** Build a ~2 GB file with Task 12's `make_big.py` (or wait until Task 12 if that's not done yet), start `read_microdata` in a Python REPL, and press Ctrl-C. Expected: `KeyboardInterrupt` within about 1 s and the REPL stays usable.

- [ ] **Step 6: Commit** `git add -A && git commit -m "python: fallbacks, patch(), README"`

---

### Task 9: R toolchain and R binding

**Files:**
- Create: `r/ipumsfast/` via rextendr scaffolding, `r/ipumsfast/src/rust/src/lib.rs`, `r/ipumsfast/tests/testthat/test-core.R`

**Interfaces:**
- Consumes: `ipumsfast_core`.
- Produces (R, internal): `fwf_read(path, names, starts, ends, kinds, decimals, rt_start, rt_end, rt_values, rt_columns, shape, max_rows)`. Argument conventions:
  - `starts` are 0-based and `ends` exclusive.
  - `kinds` take values in `"int32" | "float64" | "str"`.
  - `rt_start = rt_end = -1` means rectangular.
  - `rt_columns` is a list of 1-based integer vectors.
  - `shape` is `"tables" | "long"`.
  - `max_rows = -1` means no limit.
  - R rules are fixed in the binding: `na_tokens = []`, `short_line = Error`, `bad_value = MissingWithWarning`, `trim_rectype = false`, `warn_unknown_rectype = true`.
  - Returns `list(tables = list(<list of R column vectors>, ...), n = <integer per table>, warnings = <character>)`.
  - Column conversions: `Int32` → integer (NA = `i32::MIN`, already R's NA); `Float64` → double (NA payload already R's); `Str` → character built with UTF-8 encoding (`NA_character_` where missing).
  - Copy each Rust column into a fresh R vector, then drop it before converting the next column.
  - Core errors become R errors with the error text.

- [ ] **Step 1: Install the toolchain (needs the user's approval; it installs software).** Install R ≥ 4.1 and the matching Rtools (Windows), then:
  - `rustup target add x86_64-pc-windows-gnu`
  - in R: `install.packages(c("ipumsr", "rextendr", "testthat", "devtools", "tibble", "callr"))`

  Verify with `Rscript -e "rextendr::rust_sitrep()"`. Expected: no errors reported.

- [ ] **Step 2: Scaffold.** Run `Rscript -e "usethis::create_package('r/ipumsfast', open = FALSE); setwd('r/ipumsfast'); rextendr::use_extendr()"`. Then in `src/rust/Cargo.toml` add `ipumsfast-core = { path = "../../../../core" }`, and set `DESCRIPTION`: `Depends: R (>= 4.1), ipumsr (>= <installed CRAN version, packageVersion("ipumsr")>)`, `License: MPL-2.0`, `Imports: rlang, tidyselect, tibble, dplyr, purrr`.

- [ ] **Step 3: Write the failing test** `test-core.R`:

```r
test_that("fwf_read returns R types with R NA", {
  f <- withr::local_tempfile(lines = c("0012123450bc", "0003     9x "))
  out <- fwf_read(f, c("ID","WT","AGE","NAME"), c(0L,4L,9L,10L), c(4L,9L,10L,12L),
                  c("int32","float64","int32","str"), c(0L,2L,0L,0L), -1L, -1L, character(), list(), "tables", -1)
  t <- out$tables[[1]]
  expect_identical(t[[1]], c(12L, 3L)); expect_identical(t[[2]], c(123.45, NA_real_))
  expect_identical(t[[3]], c(0L, 9L)); expect_identical(t[[4]], c("bc", "x"))   # trimmed; a blank string would be ""
})
test_that("short line errors with hipread's message", ...)   # expect_error(..., "Line is too short for rectype.", fixed = TRUE)
```

- [ ] **Step 4: Run** `Rscript -e "devtools::test('r/ipumsfast', filter = 'core')"`. Expected: FAIL.

- [ ] **Step 5: Implement** `src/rust/src/lib.rs` (`#[extendr] fn fwf_read`) and run `Rscript -e "rextendr::document('r/ipumsfast')"`.

- [ ] **Step 6: Run** the Step 4 command. Expected: pass.

- [ ] **Step 7: Commit** `git add -A && git commit -m "r: extendr binding to core"`

---

### Task 10: R `read_ipums_micro`

**Files:**
- Create: `r/ipumsfast/R/read_micro.R`, `r/ipumsfast/R/helpers.R`, `r/ipumsfast/tests/testthat/test-micro.R`, `r/ipumsfast/tests/testthat/test-paths.R`

**Interfaces:**
- Consumes: `fwf_read`; exported ipumsr functions `read_ipums_ddi`, `set_ipums_var_attributes`, `ipums_file_info`.
- Produces: exported `read_ipums_micro(ddi, vars = NULL, n_max = Inf, data_file = NULL, verbose = TRUE, var_attrs = c("val_labels", "var_label", "var_desc"), lower_vars = FALSE)`, following the body of `ipumsr::read_ipums_micro` step for step. In `helpers.R`, port the ipumsr internals with one attribution comment each:
  - `check_valid_ddi`, `warn_if_lower_vars_ignored`, `custom_check_file_exists`, `file_as_ext`, `ipums_file_ext`, and `ddi_filter_vars`, all with the same messages.
  - The conditions message, built from `ipums_file_info(ddi, "ipums_project")`. *Shortcut: we can't set ipumsr's internal `last_conditions_info`, so a later bare `ipums_conditions()` call won't know about our read; upgrade if ipumsr exports a setter.*
- Delegation: CSV, or an unsupported `ddi$file_encoding`, calls `ipumsr::read_ipums_micro(ddi, vars = {{ vars }}, n_max = n_max, data_file = data_file, verbose = verbose, var_attrs = var_attrs, lower_vars = lower_vars)` before any of our work.
- Layout from `ddi$var_info`:
  - `start - 1` / `end`; `var_type` `integer` → `int32`, `numeric` → `float64` with `imp_decim`, `character` → `str`.
  - Rectangular: rectype -1.
  - Hierarchical (long): record types are `unique()` of the flattened `var_info$rectypes` in order, compared as `as.character()`. Each type's columns are the `var_info` rows whose `rectypes` contain it. The long column order is the running `union()` of those per-type name vectors in that order (hipread's `get_var_names` behaviour).
- Output: `structure(cols, names = var_names, class = c("tbl_df", "tbl", "data.frame"), row.names = c(NA_integer_, -n))`. Raise core warnings with `warning(w, call. = FALSE)`, then `set_ipums_var_attributes(out, ddi, var_attrs)`.
- `n_max`: `Inf` or negative → -1. Otherwise it must be integerish ≥ 0, else `stop("n_max must be a positive integer")`.

- [ ] **Step 1: Write the failing tests:**

```r
fx <- function(name, form = "gz") ...   # path to testdata/<name>.xml and .dat.gz, or a gunzipped .dat in tempdir(); testdata is test_path("../../../../testdata")
for (name in c(RECT, HIER)) for (form in c("gz", "dat")) test_that(paste("matches ipumsr:", name, form), {
  ddi <- ipumsr::read_ipums_ddi(fx(name)$xml); dat <- fx(name, form)$data
  expect_identical(ipumsfast::read_ipums_micro(ddi, data_file = dat, verbose = FALSE),
                   ipumsr::read_ipums_micro(ddi, data_file = dat, verbose = FALSE))
})
test_that("vars and n_max match ipumsr", ...)                      # cps_00157 vars = c(YEAR, starts_with("AS")), n_max = 50; cps_00159 vars = AGE (RECTYPE added)
test_that("chunk boundaries don't change results", ...)            # withr::local_envvar(IPUMSFAST_CHUNK_BYTES = "4096") then repeat two fixtures
test_that("verbose prints the conditions message like ipumsr", ...)  # expect_message text equal to ipumsr's for cps_00157
test_that("masks ipumsr after library()", {                        # callr::r(function() { library(ipumsr); library(ipumsfast); environmentName(environment(read_ipums_micro)) }) == "ipumsfast"
})
```
`test-paths.R`: a missing data file gives the same error message as ipumsr (`expect_error` text equal to what `ipumsr::read_ipums_micro` produces for the same call); `data_file = NULL` resolves next to the DDI.

- [ ] **Step 2: Run** `Rscript -e "devtools::test('r/ipumsfast')"`. Expected: FAIL.

- [ ] **Step 3: Implement** `read_micro.R` and `helpers.R`. Add `export(read_ipums_micro)` via roxygen `@export`, then run `rextendr::document()`.

- [ ] **Step 4: Run** the Step 2 command. Expected: all pass. If the official reader errors on a fixture/form, `skip()` with its message.

- [ ] **Step 5: Commit** `git add -A && git commit -m "r: fast read_ipums_micro with ipumsr equality suite"`

---

### Task 11: R `read_ipums_micro_list`

**Files:**
- Modify: `r/ipumsfast/R/read_micro.R`, `r/ipumsfast/R/helpers.R`
- Create: `r/ipumsfast/tests/testthat/test-list.R`, `r/ipumsfast/README.md`

**Interfaces:**
- Produces: exported `read_ipums_micro_list(...)` with the same arguments as `read_ipums_micro`, following `ipumsr::read_ipums_micro_list` step for step:
  - Rectangular → `rlang::abort` with ipumsr's message.
  - `rt_ddi` is taken before `ddi_filter_vars(ddi, vars, "list", verbose)`, which adds key vars.
  - Each record type's columns come from the filtered `var_info`; `shape = "tables"`; the rectype field comes from `rt_ddi`.
  - List names come from the ported `rectype_label_names` (with `fostr_replace_all`). `set_ipums_var_attributes` is applied per element.
  - Delegation rules as in Task 10.

- [ ] **Step 1: Write the failing tests:**

```r
for (name in HIER) for (form in c("gz", "dat")) test_that(paste("list matches ipumsr:", name, form), {
  expect_identical(ipumsfast::read_ipums_micro_list(ddi, data_file = dat, verbose = FALSE),
                   ipumsr::read_ipums_micro_list(ddi, data_file = dat, verbose = FALSE))
})
test_that("names are relabelled", ...)            # cps_00159 -> c("HOUSEHOLD", "PERSON")
test_that("rectangular aborts like ipumsr", ...)  # same message as ipumsr for cps_00157
test_that("vars adds key vars like ipumsr", ...)  # vars = AGE on cps_00159 -> identical to ipumsr
test_that("csv delegates to ipumsr", ...)         # testdata/cps_00158.xml + .csv.gz via read_ipums_micro -> identical to ipumsr::read_ipums_micro
```

- [ ] **Step 2: Run** `Rscript -e "devtools::test('r/ipumsfast')"`. Expected: FAIL.

- [ ] **Step 3: Implement**, and write `r/ipumsfast/README.md` (install, `library(ipumsfast)` masking, `ipumsr::` calls unaffected, R reads not interruptible, community-package note).

- [ ] **Step 4: Run** the Step 2 command. Expected: all pass.

- [ ] **Step 5: Commit** `git add -A && git commit -m "r: fast read_ipums_micro_list, README"`

---

### Task 12: Benchmark on a ~10 GB extract

**Files:**
- Create: `bench/make_big.py`, `bench/bench.py`, `bench/bench.R`, `bench/RESULTS.md`

**Interfaces:**
- `python bench/make_big.py --source <fixture-name> --gb <float> --out bench/data/<name>_big`: writes `<out>.dat` (uncompressed, by repeating the fixture's decompressed lines; for hierarchical sources it repeats the whole file so households stay intact) and copies the DDI as `<out>.xml`. With `--gz` it also writes `<out>.dat.gz`.
- `python bench/bench.py <xml> <data> [--official]` prints wall time, peak RSS (`psutil.Process().memory_info().peak_wset` on Windows, `ru_maxrss` elsewhere), final `df.memory_usage(deep=True).sum()`, and the ratio peak / frame.
- `Rscript bench/bench.R <xml> <data> [--official]` prints `system.time` for `ipumsfast::read_ipums_micro`.

- [ ] **Step 1: Write the scripts**, plus a quick self-check: `make_big.py --source cps_00157 --gb 0.05`, then confirm `ipumsfast.read_microdata` row count == 50 MB / line length.
- [ ] **Step 2: Generate** `--source usa_00172 --gb 10` and `--source cps_00421 --gb 10 --gz`.
- [ ] **Step 3: Run** `bench.py` and `bench.R` on both. Expected: rectangular `.dat` loads in about 60 s or less on the author's machine (96 GB RAM), and peak/frame ≤ 1.5. Record the CPU, core count, times and memory in `RESULTS.md`, including any miss, with what was tried.
- [ ] **Step 4: Commit** `git add bench && git commit -m "bench: 10GB synthetic benchmark and results"` (`bench/data/` is gitignored).

---

### Task 13: CI, release preparation, top-level README

**Files:**
- Create: `.github/workflows/python.yml`, `.github/workflows/r.yml`, `README.md`, `r/ipumsfast/tools/` (vendoring via rextendr), `r/ipumsfast/LICENSE.note`

- [ ] **Step 1: `python.yml`.**
  - `PyO3/maturin-action` builds abi3 wheels for windows x64, macOS arm64 + x64, and linux x64 + aarch64 (manylinux), plus an sdist.
  - A test job installs the built wheel, then runs `cargo test -p ipumsfast-core` and `pytest python/tests` on ubuntu, windows and macOS, with Python 3.11 and 3.13 and the latest ipumspy.
  - The publish job runs only on tag `v*` and uses trusted publishing (the author configures PyPI).
- [ ] **Step 2: `r.yml`.** `r-lib/actions/setup-r` + `setup-r-dependencies` + `dtolnay/rust-toolchain` run `R CMD check` on ubuntu, windows and macOS. This runs against the vendored package from Step 3.
- [ ] **Step 3: R release vendoring.** `r/ipumsfast/tools/prepare-release.R` copies `core/` into `src/rust/ipumsfast-core/`, rewrites the path dependency to `ipumsfast-core = { path = "ipumsfast-core" }`, and runs `rextendr::vendor_pkgs()` and `rextendr::use_cran_defaults()`. Run it in a scratch copy of the package (never in the working tree). Then `R CMD build` + `R CMD check --as-cran` on the tarball. Expected: 0 errors, 0 warnings; record any NOTEs in the README.
- [ ] **Step 4: Top-level `README.md`.** Cover what it is (community package, not official IPUMS), install for both languages, the opt-in lines, what's accelerated and what falls back, the deviations, benchmark numbers from `bench/RESULTS.md`, the citation conditions, and the license.
- [ ] **Step 5: Verify locally:** `cargo test --workspace`, `cd python && uv run pytest`, and `Rscript -e "devtools::check('r/ipumsfast')"`. Expected: all green. Publishing to PyPI, r-universe and CRAN is the author's action and is not part of this plan. Before that first publish, the author confirms `ipumsfast` is still free on PyPI and CRAN.
- [ ] **Step 6: Commit** `git add -A && git commit -m "ci, release prep, README"`
