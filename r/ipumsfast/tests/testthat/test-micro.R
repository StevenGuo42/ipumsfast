RECT <- c("atus_00034", "cps_00006", "cps_00361", "meps_00019", "usa_00172", "cps_00097", "cps_00157", "cps_00160")
HIER <- c("atus_00035", "cps_00421", "meps_00045", "cps_00159")
td <- test_path("../../../../testdata")

# paths to testdata/<name>.xml and its data: the .dat.gz, or a gunzipped .dat in tempdir()
fx <- function(name, form = "gz") {
  data <- file.path(td, paste0(name, ".dat.gz"))
  if (form == "dat") {
    dat <- file.path(tempdir(), paste0(name, ".dat"))
    if (!file.exists(dat)) {
      src <- gzfile(data, "rb"); dst <- file(dat, "wb")
      repeat { b <- readBin(src, "raw", 1e6); if (!length(b)) break; writeBin(b, dst) }
      close(src); close(dst)
    }
    data <- dat
  }
  list(xml = file.path(td, paste0(name, ".xml")), data = data)
}

# value plus warning texts, so warnings are compared too without leaking into the test output
run <- function(expr) {
  w <- character()
  value <- withCallingHandlers(expr, warning = function(c) {
    w <<- c(w, conditionMessage(c)); invokeRestart("muffleWarning")
  })
  list(value = value, warnings = w)
}

official <- function(...) {
  tryCatch(run(ipumsr::read_ipums_micro(...)), error = function(e) skip(paste("ipumsr errors:", conditionMessage(e))))
}

for (name in c(RECT, HIER)) for (form in c("gz", "dat")) test_that(paste("matches ipumsr:", name, form), {
  f <- fx(name, form)
  ddi <- ipumsr::read_ipums_ddi(f$xml)
  expected <- official(ddi, data_file = f$data, verbose = FALSE)
  expect_identical(run(ipumsfast::read_ipums_micro(ddi, data_file = f$data, verbose = FALSE)), expected)
})

test_that("vars and n_max match ipumsr", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00157")$xml)
  expect_identical(
    ipumsfast::read_ipums_micro(ddi, vars = c(YEAR, starts_with("AS")), n_max = 50, verbose = FALSE),
    ipumsr::read_ipums_micro(ddi, vars = c(YEAR, starts_with("AS")), n_max = 50, verbose = FALSE)
  )
  for (n in c(0, 1, 7)) {
    expect_identical(ipumsfast::read_ipums_micro(ddi, n_max = n, verbose = FALSE),
                     ipumsr::read_ipums_micro(ddi, n_max = n, verbose = FALSE))
  }
  # hierarchical: RECTYPE is added, with ipumsr's note (INCTOT: cps_00159 has no AGE)
  hier <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  ours <- suppressMessages(capture.output(x <- ipumsfast::read_ipums_micro(hier, vars = INCTOT, n_max = 9)))
  theirs <- suppressMessages(capture.output(y <- ipumsr::read_ipums_micro(hier, vars = INCTOT, n_max = 9)))
  expect_identical(ours, theirs)
  expect_identical(x, y)
  expect_identical(names(x), c("RECTYPE", "INCTOT"))
  expect_error(ipumsfast::read_ipums_micro(ddi, n_max = 2.5, verbose = FALSE), "n_max must be a positive integer")
  expect_error(ipumsfast::read_ipums_micro(ddi, n_max = NA, verbose = FALSE), "n_max must be a positive integer")
  expect_identical(ipumsfast::read_ipums_micro(ddi, n_max = -1, verbose = FALSE),
                   ipumsfast::read_ipums_micro(ddi, verbose = FALSE))
})

test_that("chunk boundaries don't change results", {
  withr::local_envvar(IPUMSFAST_CHUNK_BYTES = "4096")
  for (name in c("cps_00160", "cps_00421")) for (form in c("gz", "dat")) {
    f <- fx(name, form)
    ddi <- ipumsr::read_ipums_ddi(f$xml)
    expect_identical(run(ipumsfast::read_ipums_micro(ddi, data_file = f$data, verbose = FALSE)),
                     official(ddi, data_file = f$data, verbose = FALSE))
  }
})

test_that("bad values and unknown record types warn like ipumsr", {
  rect <- readLines(gzfile(fx("cps_00157")$data), n = 4)
  substr(rect[2], 10, 11) <- "x1"; substr(rect[3], 1, 4) <- "x962"   # MONTH (integer), YEAR (double)
  hier <- readLines(gzfile(fx("cps_00159")$data), n = 6)
  substr(hier[3], 1, 1) <- "Z"
  for (case in list(list(rect, "cps_00157"), list(hier, "cps_00159"))) {
    f <- withr::local_tempfile(lines = case[[1]], fileext = ".dat")
    ddi <- ipumsr::read_ipums_ddi(fx(case[[2]])$xml)
    expected <- official(ddi, data_file = f, verbose = FALSE)
    expect_gt(length(expected$warnings), 0)
    expect_identical(run(ipumsfast::read_ipums_micro(ddi, data_file = f, verbose = FALSE)), expected)
  }
})

test_that("verbose prints the conditions message like ipumsr", {
  xml <- fx("cps_00157")$xml
  theirs <- capture_messages(ipumsr::read_ipums_micro(xml))
  expect_length(theirs, 1)
  expect_identical(capture_messages(ipumsfast::read_ipums_micro(xml)), theirs)
})

test_that("ddi checks and lower_vars match ipumsr", {
  xml <- fx("cps_00157")$xml
  msg <- "Expected `ddi` to be an `ipums_ddi` object or the path to an .xml file."
  expect_error(ipumsfast::read_ipums_micro("cps_00157.txt"), msg, fixed = TRUE)
  expect_identical(ipumsfast::read_ipums_micro(xml, lower_vars = TRUE, verbose = FALSE),
                   ipumsr::read_ipums_micro(xml, lower_vars = TRUE, verbose = FALSE))
  ddi <- ipumsr::read_ipums_ddi(xml)
  expect_warning(ipumsfast::read_ipums_micro(ddi, lower_vars = TRUE, verbose = FALSE),
                 "Setting `lower_vars = FALSE` because `ddi` is an `ipums_ddi` object.", fixed = TRUE)
})

test_that("csv and multi-byte encodings go to ipumsr", {
  xml <- file.path(td, "cps_00158.xml")   # its data is cps_00158.csv.gz
  expect_identical(ipumsfast::read_ipums_micro(xml, vars = starts_with("AS"), verbose = FALSE),
                   ipumsr::read_ipums_micro(xml, vars = starts_with("AS"), verbose = FALSE))
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00157")$xml)
  ddi$file_encoding <- "UTF-8"
  local_mocked_bindings(read_ipums_micro = function(ddi, vars = NULL, ...) {
    list(vars = rlang::as_label(rlang::enquo(vars)), rest = list(...))
  }, .package = "ipumsr")
  expect_identical(ipumsfast::read_ipums_micro(ddi, vars = starts_with("AS"), n_max = 3, verbose = FALSE),
                   list(vars = 'starts_with("AS")',
                        rest = list(n_max = 3, data_file = NULL, verbose = FALSE,
                                    var_attrs = c("val_labels", "var_label", "var_desc"), lower_vars = FALSE)))
})

test_that("masks ipumsr's read_ipums_micro", {
  expect_true("package:ipumsr" %in% search())
  expect_identical(environmentName(environment(get("read_ipums_micro", envir = globalenv()))), "ipumsfast")
})

test_that("masks ipumsr after library() in a fresh session", {
  skip_if(length(find.package("ipumsfast", lib.loc = .libPaths(), quiet = TRUE)) == 0,
          "ipumsfast is not installed (load_all only); the in-process masking test covers the search order")
  expect_identical(callr::r(function() {
    library(ipumsr); library(ipumsfast); environmentName(environment(read_ipums_micro))
  }), "ipumsfast")
})
