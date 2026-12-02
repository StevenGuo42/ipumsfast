rect <- function(f, max_rows = -1) {
  fwf_read(f, c("ID", "WT", "AGE", "NAME"), c(0L, 4L, 9L, 10L), c(4L, 9L, 10L, 12L),
           c("int32", "float64", "int32", "str"), c(0L, 2L, 0L, 0L), -1L, -1L, character(), list(),
           "tables", max_rows)
}

test_that("fwf_read returns R types with R NA", {
  f <- withr::local_tempfile(lines = c("0012123450bc", "0003     9x "))
  out <- rect(f)
  t <- out$tables[[1]]
  expect_identical(t[[1]], c(12L, 3L)); expect_identical(t[[2]], c(123.45, NA_real_))
  expect_identical(t[[3]], c(0L, 9L)); expect_identical(t[[4]], c("bc", "x"))   # trimmed; a blank string would be ""
  expect_identical(out$n, 2L)
  expect_identical(out$warnings, character())
  expect_identical(rect(f, max_rows = 1)$n, 1L)
})

test_that("short line errors with hipread's message", {
  f <- withr::local_tempfile(lines = c("0012123450bc", "0003"))
  expect_error(rect(f), "Line is too short for rectype.", fixed = TRUE)
})

test_that("strings are UTF-8 with NA where missing; bad values warn", {
  f <- withr::local_tempfile()
  writeBin(c(charToRaw("H1\nP2"), as.raw(0xe9), charToRaw("x\nP  b\nPq  \n")), f)   # latin1 e-acute
  out <- fwf_read(f, c("RT", "N", "S"), c(0L, 1L, 2L), c(1L, 2L, 4L), c("str", "int32", "str"),
                  c(0L, 0L, 0L), 0L, 1L, c("H", "P"), list(1:2, c(1L, 3L, 2L)), "tables", -1)
  expect_identical(out$n, c(1L, 3L))
  expect_identical(out$tables[[1]], list("H", 1L))
  expect_identical(out$tables[[2]][[2]], c("éx", "b", ""))
  expect_identical(Encoding(out$tables[[2]][[2]][1]), "UTF-8")
  expect_identical(out$tables[[2]][[3]], c(2L, NA, NA))
  expect_match(out$warnings, "In variable 'N', could not convert 1 values to integer", fixed = TRUE)
  long <- fwf_read(f, c("RT", "N", "S"), c(0L, 1L, 2L), c(1L, 2L, 4L), c("str", "int32", "str"),
                   c(0L, 0L, 0L), 0L, 1L, c("H", "P"), list(1:2, 1:3), "long", -1)
  expect_identical(long$tables[[1]][[3]], c(NA, "éx", "b", ""))
})

test_that("NUL bytes from the file reach R warnings escaped", {
  f <- withr::local_tempfile()
  writeBin(c(charToRaw("0012123450bc\n00"), as.raw(0), charToRaw("3     9x \n")), f)
  out <- rect(f)
  expect_identical(out$tables[[1]][[1]], c(12L, NA))
  expect_match(out$warnings, "In variable 'ID', could not convert 1 values to integer; Values (and row numbers) of first 1 failures: '00\\03' (2)", fixed = TRUE)
  h <- withr::local_tempfile()
  writeBin(c(charToRaw("H1\n"), as.raw(0), charToRaw("1\n")), h)
  out <- fwf_read(h, c("RT", "N"), c(0L, 1L), c(1L, 2L), c("str", "int32"), c(0L, 0L), 0L, 1L, "H", list(1:2),
                  "tables", -1)
  expect_identical(out$tables[[1]], list("H", 1L))
  expect_identical(out$warnings, "Data has unknown record type '\\0'")
})

test_that("bad arguments are R errors, not crashes", {
  f <- withr::local_tempfile(lines = "0012123450bc")
  expect_error(fwf_read(f, "A", 0L, c(1L, 2L), "int32", 0L, -1L, -1L, character(), list(), "tables", -1),
               "same length")
  expect_error(fwf_read(f, "A", 0L, 1L, "int64", 0L, -1L, -1L, character(), list(), "tables", -1), "kind")
  expect_error(fwf_read(f, "A", NA_integer_, 1L, "int32", 0L, -1L, -1L, character(), list(), "tables", -1))
  expect_error(fwf_read(f, "A", 0L, 1L, "int32", 0L, 0L, 1L, "1", list(0L), "tables", -1))
  expect_error(fwf_read(f, "A", 0L, 1L, "int32", 0L, 0L, 1L, "1", list(), "tables", -1), "same length")
  expect_error(fwf_read(f, "A", 0L, 1L, "int32", 0L, 0L, 1L, "1", list(2L), "tables", -1), "out of range")
  expect_error(fwf_read(f, "A", 0L, 1L, "int32", 0L, -1L, -1L, character(), list(), "wide", -1), "shape")
  expect_error(fwf_read(f, "A%s%n", 2L, 1L, "int32", 0L, -1L, -1L, character(), list(), "tables", -1),
               "invalid layout: column 'A%s%n' starts after its end", fixed = TRUE)
  expect_error(fwf_read(file.path(tempdir(), "nope.dat"), "A", 0L, 1L, "int32", 0L, -1L, -1L, character(),
                        list(), "tables", -1))
})

# every batch of n lines from a stream of fixture f's data
stream_all <- function(f, ddi, shape, n) {
  s <- stream_open(f$data, ddi, ddi_to_rtinfo(ddi), shape)
  on.exit(stream_close(s))
  out <- list()
  while (!is.null(b <- stream_next(s, n))) out[[length(out) + 1]] <- b
  out
}

test_that("stream batches concatenate to read_core", {
  f <- fx("cps_00159")
  ddi <- ipumsr::read_ipums_ddi(f$xml)
  rt_info <- ddi_to_rtinfo(ddi)
  data <- function(batches) lapply(Filter(function(b) b$lines > 0, batches), `[[`, "data") # no final empty batch
  long <- data(stream_all(f, ddi, "long", 7))
  expect_identical(dplyr::bind_rows(long), read_core(f$data, ddi, rt_info, Inf, "long"))
  tables <- data(stream_all(f, ddi, "tables", 7))
  full <- read_core(f$data, ddi, rt_info, Inf, "tables")
  expect_identical(names(tables[[1]]), names(full))
  expect_identical(lapply(setNames(nm = names(full)), function(rt) dplyr::bind_rows(lapply(tables, `[[`, rt))),
                   full)
})

test_that("stream is_done and the extra empty batch", {
  f <- fx("cps_00157")
  ddi <- ipumsr::read_ipums_ddi(f$xml)
  s <- stream_open(synthetic_dat("cps_00157", function(l) l[1:4]), ddi, ddi_to_rtinfo(ddi), "long")
  on.exit(stream_close(s))
  lines <- done <- rows <- c()
  while (!is.null(b <- stream_next(s, 2))) {
    lines <- c(lines, b$lines); done <- c(done, stream_is_done(s)); rows <- c(rows, nrow(b$data))
  }
  expect_identical(lines, c(2, 2, 0))
  expect_identical(done, c(FALSE, FALSE, TRUE))
  expect_identical(rows, c(2L, 2L, 0L))
  expect_null(stream_next(s, 2))
})

test_that("rectangular data streams in tables shape as one table P", {
  f <- fx("cps_00157")
  ddi <- ipumsr::read_ipums_ddi(f$xml)
  b <- stream_all(f, ddi, "tables", 2^70) # above u64: one batch reaches the end of the file
  expect_identical(b[[1]]$data, list(P = read_core(f$data, ddi, ddi_to_rtinfo(ddi), Inf, "long")))
  expect_identical(vapply(b, `[[`, 0, "lines"), 7668)
})

test_that("closed stream errors", {
  f <- fx("cps_00157")
  ddi <- ipumsr::read_ipums_ddi(f$xml)
  s <- stream_open(f$data, ddi, ddi_to_rtinfo(ddi), "long")
  for (n in c(-1, NaN, Inf, NA)) expect_error(fwf_stream_next(s$ptr, n))
  stream_close(s)
  expect_null(stream_close(s))
  expect_identical(err(stream_next(s, 1)), "stream is closed")
  expect_identical(err(stream_is_done(s)), "stream is closed")
  restored <- unserialize(serialize(s$ptr, NULL)) # NULL address: never opened in this session
  expect_identical(err(fwf_stream_next(restored, 1)), "stream is closed")
  expect_null(fwf_stream_close(restored))
})
