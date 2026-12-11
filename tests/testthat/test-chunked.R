READERS <- c("read_ipums_micro_chunked", "read_ipums_micro_list_chunked")

# a callback recording every chunk and its position
rec_cb <- function(env) ipumsr::IpumsListCallback$new(function(x, pos) list(x = x, pos = pos))

# an IpumsListCallback noting that finally() ran
Recorder <- R6::R6Class("Recorder", inherit = ipumsr::IpumsListCallback, public = list(
  finished = FALSE,
  finally = function() {
    self$finished <- TRUE
    super$finally()
  }
))

# a plain function (so a side-effect callback) recording each chunk into env; stops once pos > 50
stopper <- function(env) function(x, pos) {
  env$rec <- c(env$rec, list(list(x = x, pos = pos)))
  pos <= 50
}

# expects ipumsfast's `reader` to give ipumsr's record() on the same arguments, each run with the
# callback make_cb(env) for a fresh env, whose records are compared too; returns ipumsr's
same <- function(reader, ..., make_cb = rec_cb) {
  go <- function(pkg) {
    env <- new.env()
    r <- record(getExportedValue(pkg, reader)(..., callback = make_cb(env)))
    c(r, list(rec = env$rec))
  }
  theirs <- go("ipumsr")
  expect_identical(go("ipumsfast"), theirs)
  invisible(theirs)
}

for (reader in READERS) {
  fixtures <- if (reader == "read_ipums_micro_chunked") c(RECT, HIER) else c(HIER, "cps_00157")
  for (name in fixtures) for (form in c("gz", "dat")) test_that(paste(reader, "equals ipumsr:", name, form), {
    f <- fx(name, form)
    ddi <- ipumsr::read_ipums_ddi(f$xml)
    # meps_00045 has 596,000 lines: 100,000-line chunks still cross chunk boundaries, in 6 chunks not 600
    for (n in if (name == "meps_00045") c(1e5, 1e6) else c(1000, 1e6)) same(reader, ddi, chunk_size = n, data_file = f$data)
    for (n in c(1, 7)) {
      r <- same(reader, ddi, chunk_size = n, data_file = f$data, make_cb = stopper)
      expect_lt(length(r$rec), 60) # stopped early
    }
  })
}

test_that("every callback type equals ipumsr", {
  f <- fx("cps_00157")
  ddi <- ipumsr::read_ipums_ddi(f$xml)
  mn <- function(x) x[x$STATEFIP == 27, ]
  same("read_ipums_micro_chunked", ddi, chunk_size = 1000, verbose = FALSE,
       make_cb = function(env) ipumsr::IpumsDataFrameCallback$new(function(x, pos) mn(x)))
  same("read_ipums_micro_list_chunked", ddi, chunk_size = 1000, verbose = FALSE,
       make_cb = function(env) ipumsr::IpumsDataFrameCallback$new(function(x, pos) mn(x$P)))
  # IpumsListCallback and plain functions: the fixture tests above
  skip_if_not_installed("biglm")
  usa <- ipumsr::read_ipums_ddi(fx("usa_00172")$xml) # cps_00157 has no AGE or SEX
  model <- AGE ~ SEX
  r <- same("read_ipums_micro_chunked", usa, chunk_size = 1000, verbose = FALSE,
            make_cb = function(env) ipumsr::IpumsBiglmCallback$new(model))
  expect_s3_class(r$value, "biglm")
})

test_that("vars equal ipumsr", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  for (reader in READERS) {
    r <- same(reader, ddi, vars = INCTOT, chunk_size = 1000)
    expect_match(r$output, "Adding", all = FALSE)
  }
})

test_that("hipread edge cases equal ipumsr", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  for (e in names(EDITS)) {
    f <- synthetic_dat("cps_00159", function(l) EDITS[[e]](l[1:20])) # every edit is within the first 9 lines
    for (reader in READERS) for (n in if (e == "extra_empty_chunk") 3 else c(3, 1000)) {
      r <- same(reader, ddi, chunk_size = n, data_file = f, verbose = FALSE)
      if (e %in% c("blank_before_bad", "unknown_record_type")) expect_gt(length(r$conditions), 0)
      if (e == "unknown_record_type_and_bad" && n > 3) expect_gt(length(r$conditions), 1)
      if (e == "extra_empty_chunk") expect_length(r$value, 3)
    }
  }
})

test_that("an empty .dat.gz equals ipumsr: one empty chunk at pos 1", {
  f <- tempfile(fileext = ".dat.gz")
  close(gzfile(f, "wb")) # a gzip of no content
  for (name in c("cps_00159", "cps_00157")) {
    ddi <- ipumsr::read_ipums_ddi(fx(name)$xml)
    for (reader in READERS) {
      r <- same(reader, ddi, chunk_size = 10, data_file = f, verbose = FALSE)
      expect_length(r$value, 1)
      expect_identical(r$value[[1]]$pos, 1L)
    }
  }
})

test_that("finally() runs when the data file can't be opened or read", {
  f <- tempfile(fileext = ".dat.gz")
  writeBin(as.raw(c(0x1f, 0x8b, 1:30)), f) # a corrupt gzip: the first read fails
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00157")$xml)
  for (reader in READERS) {
    ours <- getExportedValue("ipumsfast", reader)
    cb <- Recorder$new(function(x, pos) pos)
    expect_error(ours(ddi, cb, data_file = f, verbose = FALSE))
    expect_true(cb$finished)
    cb <- Recorder$new(function(x, pos) pos)
    with_mocked_bindings(expect_error(ours(ddi, cb, data_file = f, verbose = FALSE), "cannot open"),
                         stream_open = function(...) stop("cannot open"))
    expect_true(cb$finished)
  }
})

test_that("a callback error closes the data file and runs finally()", {
  fails <- function() {
    calls <- 0
    function(x, pos) {
      calls <<- calls + 1
      if (calls == 3) stop("callback failed at ", pos)
      pos
    }
  }
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00157")$xml)
  for (reader in READERS) {
    f <- tempfile(fileext = ".dat.gz")
    file.copy(fx("cps_00157")$data, f)
    theirs <- err(getExportedValue("ipumsr", reader)(ddi, Recorder$new(fails()), chunk_size = 100,
                                                     data_file = f, verbose = FALSE))
    expect_identical(theirs, "callback failed at 201")
    cb <- Recorder$new(fails())
    expect_identical(err(getExportedValue("ipumsfast", reader)(ddi, cb, chunk_size = 100, data_file = f,
                                                               verbose = FALSE)), theirs)
    expect_true(cb$finished)
    expect_true(file.remove(f))
  }
})

test_that("a huge chunk_size reads the file in one chunk", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00157")$xml)
  for (reader in READERS) {
    theirs <- record(getExportedValue("ipumsr", reader)(ddi, rec_cb(), chunk_size = 1e6, verbose = FALSE))
    expect_length(theirs$value, 1)
    expect_identical(record(getExportedValue("ipumsfast", reader)(ddi, rec_cb(), chunk_size = 1e9, verbose = FALSE)),
                     theirs)
  }
})

test_that("chunk_size must be a positive integer, checked after ipumsr's checks", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00157")$xml)
  for (reader in READERS) {
    ours <- getExportedValue("ipumsfast", reader)
    for (n in list(0, -1, NA, 1.5, "a", Inf, c(1, 2))) {
      expect_identical(err(ours(ddi, rec_cb(), chunk_size = n, verbose = FALSE)),
                       "chunk_size must be a positive integer")
    }
    theirs <- err(getExportedValue("ipumsr", reader)(ddi, rec_cb(), chunk_size = 0, data_file = "nope.dat.gz"))
    expect_match(theirs, "Could not find file", fixed = TRUE)
    expect_identical(err(ours(ddi, rec_cb(), chunk_size = 0, data_file = "nope.dat.gz")), theirs)
  }
})

test_that("a bad continue() errors like hipread", {
  Bad <- R6::R6Class("Bad", inherit = ipumsr::IpumsListCallback, public = list(continue = function() NA_character_))
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00157")$xml)
  for (reader in READERS) {
    theirs <- err(getExportedValue("ipumsr", reader)(ddi, Bad$new(function(x, pos) x), verbose = FALSE))
    expect_identical(theirs, "`continue()` must return a length 1 logical vector")
    expect_identical(err(getExportedValue("ipumsfast", reader)(ddi, Bad$new(function(x, pos) x), verbose = FALSE)),
                     theirs)
  }
})

test_that("csv delegates to ipumsr", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00006")$xml)
  csv <- file.path(td, "cps_00006.csv.gz")
  r <- same("read_ipums_micro_chunked", ddi, chunk_size = 1000, vars = c(YEAR, INCTOT), data_file = csv)
  expect_false("warning" %in% vapply(r$conditions, `[`, "", 1))
  # ipumsr's list reader sets ipumsr callbacks up for a list of tables, but readr hands them a data frame
  theirs <- err(ipumsr::read_ipums_micro_list_chunked(ddi, rec_cb(), data_file = csv, verbose = FALSE))
  expect_match(theirs, "Join columns in `x` must be present", fixed = TRUE)
  expect_no_warning(ours <- err(ipumsfast::read_ipums_micro_list_chunked(ddi, rec_cb(), data_file = csv,
                                                                          verbose = FALSE)))
  expect_identical(ours, theirs)
})
