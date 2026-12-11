READERS <- c("read_ipums_micro_yield", "read_ipums_micro_list_yield")

# record() of f(y), with yield object y's cur_pos and is_done() after it
step <- function(y, f) c(record(f(y)), list(cur_pos = y$cur_pos, done = y$is_done()))

# the steps of before(y), yield(7), yield(1000), yield(1), yield(1e6) until NULL, then yield()
yield_steps <- function(y, before) {
  out <- list(step(y, before))
  for (n in c(7, 1000, 1)) out <- c(out, list(step(y, function(y) y$yield(n))))
  repeat {
    out <- c(out, list(s <- step(y, function(y) y$yield(1e6))))
    if (is.null(s$value) || length(out) > 50) break
  }
  c(out, list(step(y, function(y) y$yield())))
}

# expects ipumsfast's `reader` on `...` to make an object of ipumsr's class, with ipumsr's output and
# conditions, whose yield_steps() equal ipumsr's; returns ipumsr's
same_yield <- function(reader, ..., before = function(y) NULL) {
  go <- function(pkg) {
    made <- record(y <- getExportedValue(pkg, reader)(...))
    made$value <- class(y)
    c(list(made), yield_steps(y, before))
  }
  theirs <- go("ipumsr")
  expect_identical(go("ipumsfast"), theirs)
  invisible(theirs)
}

for (reader in READERS) {
  fixtures <- if (reader == "read_ipums_micro_yield") c(RECT, HIER) else c(HIER, "cps_00157")
  for (name in fixtures) for (form in c("gz", "dat")) test_that(paste(reader, "equals ipumsr:", name, form), {
    f <- fx(name, form)
    same_yield(reader, ipumsr::read_ipums_ddi(f$xml), data_file = f$data)
  })
}

test_that("yield hipread edge cases equal ipumsr", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  edits <- c(EDITS, list(exact_multiple = function(l) l[1:7])) # yield(7) ends on the last line
  for (e in names(edits)) {
    f <- synthetic_dat("cps_00159", edits[[e]])
    for (reader in READERS) same_yield(reader, ddi, data_file = f, verbose = FALSE)
  }
})

test_that("yields of an empty .dat.gz equal ipumsr: one empty yield, then done", {
  f <- tempfile(fileext = ".dat.gz")
  close(gzfile(f, "wb")) # a gzip of no content
  for (name in c("cps_00159", "cps_00157")) {
    ddi <- ipumsr::read_ipums_ddi(fx(name)$xml)
    for (reader in READERS) {
      r <- same_yield(reader, ddi, data_file = f, verbose = FALSE)
      expect_identical(r[[3]][c("cur_pos", "done")], list(cur_pos = 1, done = TRUE)) # after yield(7)
    }
  }
})

test_that("after a read error a yield is done, and yield() raises again (deliberate deviation)", {
  # ipumsr's yield skips the bad line and goes on; ours stays failed, so this loop must end
  f <- synthetic_dat("cps_00159", function(l) {
    l[20] <- substr(l[20], 1, 5) # too short
    l
  })
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  for (reader in READERS) {
    y <- getExportedValue("ipumsfast", reader)(ddi, data_file = f, verbose = FALSE)
    i <- 0
    while (!y$is_done() && i < 10) {
      i <- i + 1
      tryCatch(y$yield(7), error = function(e) NULL)
    }
    expect_identical(i, 3) # lines 1-7, 8-14, then the error
    expect_true(y$is_done())
    expect_error(y$yield(7), "stream failed earlier: Line is too short for rectype.", fixed = TRUE)
    expect_true(y$is_done())
  }
})

test_that("yield reset() mid-file starts over", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  for (reader in READERS) {
    r <- same_yield(reader, ddi, verbose = FALSE, before = function(y) {
      y$yield(10)
      y$reset()
    })
    expect_identical(r[[2]]$cur_pos, 1)
    expect_identical(r[-(1:2)], same_yield(reader, ddi, verbose = FALSE)[-(1:2)])
    y <- getExportedValue("ipumsfast", reader)(ddi, verbose = FALSE)
    old <- y$.__enclos_env__$private$stream
    y$reset()
    expect_error(stream_is_done(old), "closed") # closed, not left for the garbage collector
  }
})

test_that("yield objects have ipumsr's class vector", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  for (reader in READERS) {
    expect_identical(class(getExportedValue("ipumsfast", reader)(ddi, verbose = FALSE)),
                     class(getExportedValue("ipumsr", reader)(ddi, verbose = FALSE)))
  }
})

test_that("yield vars and lower_vars equal ipumsr", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  r <- same_yield("read_ipums_micro_yield", ddi, vars = INCTOT)
  expect_match(r[[1]]$output, "Adding rectype id var", all = FALSE)
  r <- same_yield("read_ipums_micro_list_yield", ddi, vars = c(RECTYPE, INCTOT), lower_vars = TRUE)
  expect_match(r[[1]]$output, "Adding cross rectype linking vars", all = FALSE)
  expect_true("warning" %in% vapply(r[[1]]$conditions, `[`, "", 1))
  same_yield("read_ipums_micro_yield", fx("cps_00159")$xml, vars = year, lower_vars = TRUE, verbose = FALSE)
})

test_that("list yield with vars leaving out the record type errors as ipumsr's", {
  # at construction, where ipumsr's ddi_to_rtinfo() fails, not at the first yield()
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  go <- function(pkg) record(err(getExportedValue(pkg, "read_ipums_micro_list_yield")(ddi, vars = INCTOT)))
  theirs <- go("ipumsr")
  expect_identical(theirs$value, "argument is of length zero")
  expect_identical(go("ipumsfast"), theirs)
})

test_that("invalid yield n errors as ipumsr's", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00157")$xml)
  for (reader in READERS) {
    ours <- getExportedValue("ipumsfast", reader)(ddi, verbose = FALSE)
    theirs <- getExportedValue("ipumsr", reader)(ddi, verbose = FALSE)
    for (n in list(-1, -1e-9, c(1, 2), "a", 1.5, NA, NA_integer_, Inf, NULL, 0)) {
      expect_identical(run(err(ours$yield(n))), run(err(theirs$yield(n))))
      expect_identical(ours$cur_pos, theirs$cur_pos)
    }
  }
})

test_that("yield csv data and missing files error as ipumsr's", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00006")$xml)
  # an existing csv; a missing csv beside the .dat.gz ipumsr would find; a missing file
  for (file in c(file.path(td, "cps_00006.csv.gz"), file.path(td, "cps_00006.csv"), "nope.dat")) {
    for (reader in READERS) {
      go <- function(pkg) record(err(getExportedValue(pkg, reader)(ddi, data_file = file)))
      theirs <- go("ipumsr")
      expect_false(is.na(theirs$value))
      expect_identical(go("ipumsfast"), theirs)
    }
  }
})

test_that("garbage collecting a yield closes its data file", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00157")$xml)
  for (reader in READERS) {
    f <- tempfile(fileext = ".dat.gz")
    file.copy(fx("cps_00157")$data, f)
    y <- getExportedValue("ipumsfast", reader)(ddi, data_file = f, verbose = FALSE)
    y$yield(10)
    # Windows lets the file be removed while the core has it open, so also watch the stream itself
    collected <- FALSE
    reg.finalizer(y$.__enclos_env__$private$stream$ptr, function(p) collected <<- TRUE)
    rm(y)
    gc()
    expect_true(collected)
    expect_true(file.remove(f))
  }
})

test_that("a session exits with a yield left open", {
  path <- getNamespaceInfo("ipumsfast", "path")
  f <- fx("cps_00157")
  done <- callr::r(function(path, xml, data) {
    # load_all()'s namespace path is the source tree, which has src/; an installed package's hasn't
    if (dir.exists(file.path(path, "src"))) pkgload::load_all(path, compile = FALSE, quiet = TRUE)
    else library(ipumsfast)
    y <<- read_ipums_micro_yield(xml, data_file = data, verbose = FALSE)
    list(environmentName(environment(read_ipums_micro_yield)), nrow(y$yield(10)))
  }, args = list(path, f$xml, f$data), timeout = 60)
  expect_identical(done, list("ipumsfast", 10L))
})

test_that("yield decodes as the DDI declares (deliberate deviation: ipumsr's yield decodes UTF-8)", {
  # no fixture has a byte above 127, so put Latin-1 0xE9 in cps_00361's character HRSERSUF (columns 39-40)
  f <- synthetic_dat("cps_00361", function(l) {
    l[1] <- rawToChar(c(charToRaw(substr(l[1], 1, 38)), as.raw(c(0xe9, 0x41)), charToRaw(substring(l[1], 41))))
    l
  })
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00361")$xml)
  expect_identical(ddi$file_encoding, "ISO-8859-1")
  for (reader in READERS) {
    x <- getExportedValue("ipumsfast", reader)(ddi, data_file = f, verbose = FALSE)$yield(1)
    if (is.list(x) && !is.data.frame(x)) x <- x$P
    expect_identical(as.character(unclass(x$HRSERSUF)), "\u00e9A")
  }
})
