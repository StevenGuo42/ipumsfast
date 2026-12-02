for (name in HIER) for (form in c("gz", "dat")) test_that(paste("list matches ipumsr:", name, form), {
  f <- fx(name, form)
  ddi <- ipumsr::read_ipums_ddi(f$xml)
  expected <- official(ddi, data_file = f$data, verbose = FALSE, reader = ipumsr::read_ipums_micro_list)
  expect_identical(run(ipumsfast::read_ipums_micro_list(ddi, data_file = f$data, verbose = FALSE)), expected)
})

test_that("list: chunk boundaries don't change results", {
  withr::local_envvar(IPUMSFAST_CHUNK_BYTES = "4096")
  for (name in c("cps_00421", "atus_00035")) for (form in c("gz", "dat")) {
    f <- fx(name, form)
    ddi <- ipumsr::read_ipums_ddi(f$xml)
    expect_identical(run(ipumsfast::read_ipums_micro_list(ddi, data_file = f$data, verbose = FALSE)),
                     official(ddi, data_file = f$data, verbose = FALSE, reader = ipumsr::read_ipums_micro_list))
  }
})

test_that("names are relabelled", {
  xml <- fx("cps_00159")$xml
  expect_identical(names(ipumsfast::read_ipums_micro_list(xml, verbose = FALSE)), c("HOUSEHOLD", "PERSON"))
  # without record-type labels the names stay the record-type values, as in ipumsr
  ddi <- ipumsr::read_ipums_ddi(xml)
  i <- which(ddi$var_info$var_name == "RECTYPE")
  ddi$var_info$val_labels[[i]] <- ddi$var_info$val_labels[[i]][0, ]
  x <- ipumsfast::read_ipums_micro_list(ddi, verbose = FALSE)
  expect_identical(names(x), c("H", "P"))
  expect_identical(x, ipumsr::read_ipums_micro_list(ddi, verbose = FALSE))
})

test_that("rectangular aborts like ipumsr", {
  for (xml in c(fx("cps_00157")$xml, file.path(td, "cps_00158.xml"))) {   # .dat.gz and .csv.gz data
    theirs <- err(ipumsr::read_ipums_micro_list(xml, verbose = FALSE))
    expect_match(theirs, "Data file must be hierarchical, not rectangular.", fixed = TRUE)
    expect_identical(err(ipumsfast::read_ipums_micro_list(xml, verbose = FALSE)), theirs)
  }
})

test_that("vars adds key vars like ipumsr", {
  xml <- fx("cps_00159")$xml   # cps_00159 has no AGE; INCTOT is P-only
  ours <- suppressMessages(capture.output(x <- ipumsfast::read_ipums_micro_list(xml, vars = INCTOT)))
  theirs <- suppressMessages(capture.output(y <- ipumsr::read_ipums_micro_list(xml, vars = INCTOT)))
  expect_match(theirs, "Adding cross rectype linking vars", all = FALSE)
  expect_identical(ours, theirs)
  expect_identical(x, y)
  expect_identical(lapply(x, names), list(HOUSEHOLD = "SERIAL", PERSON = c("SERIAL", "INCTOT")))
})

test_that("list n_max matches ipumsr", {
  ddi <- ipumsr::read_ipums_ddi(fx("meps_00045")$xml)
  for (n in c(0, 1, 7)) {
    expect_identical(ipumsfast::read_ipums_micro_list(ddi, n_max = n, data_file = fx("meps_00045")$data, verbose = FALSE),
                     ipumsr::read_ipums_micro_list(ddi, n_max = n, data_file = fx("meps_00045")$data, verbose = FALSE))
  }
  # read errors get ipumsr's hint (the first line differs from hipread's, see README)
  expect_error(ipumsfast::read_ipums_micro_list(fx("cps_00159")$xml, n_max = 2.5, verbose = FALSE),
               "Try `read_ipums_micro()` to load this file as a single data frame.", fixed = TRUE)
})

test_that("multiple rectype id variables abort like ipumsr", {
  ddi <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  ddi$var_info <- ddi$var_info[c(seq_len(nrow(ddi$var_info)), which(ddi$var_info$var_name == "RECTYPE")), ]
  for (r in list(c(ipumsr::read_ipums_micro, ipumsfast::read_ipums_micro),
                 c(ipumsr::read_ipums_micro_list, ipumsfast::read_ipums_micro_list))) {
    theirs <- err(r[[1]](ddi, verbose = FALSE))
    expect_identical(theirs, "Cannot support multiple rectype id variables.")
    expect_identical(err(r[[2]](ddi, verbose = FALSE)), theirs)
  }
})

test_that("csv delegates to ipumsr", {
  csv_xml <- fx("cps_00158")$xml   # its data is cps_00158.csv.gz
  expect_identical(ipumsfast::read_ipums_micro(csv_xml, verbose = FALSE),
                   ipumsr::read_ipums_micro(csv_xml, verbose = FALSE))
  # ipumsr's list reader aborts on a hierarchical .csv data_file (rectangular: see above); so do we
  hier <- ipumsr::read_ipums_ddi(fx("cps_00159")$xml)
  csv <- file.path(td, "cps_00158.csv.gz")
  theirs <- err(ipumsr::read_ipums_micro_list(hier, data_file = csv, verbose = FALSE))
  expect_identical(theirs, "Hierarchical data cannot be read as csv.")
  expect_identical(err(ipumsfast::read_ipums_micro_list(hier, data_file = csv, verbose = FALSE)), theirs)
  # where ipumsr does read: a .csv found in place of a non-csv data_file, or a multi-byte encoding
  dir <- withr::local_tempdir()
  file.copy(csv, file.path(dir, "x.csv.gz"))
  utf8 <- hier
  utf8$file_encoding <- "UTF-8"
  local_mocked_bindings(read_ipums_micro_list = function(ddi, vars = NULL, ...) {
    list(vars = rlang::as_label(rlang::enquo(vars)), rest = list(...))
  }, .package = "ipumsr")
  # only the encoding warns (NA: no warning)
  for (case in list(list(hier, file.path(dir, "x.dat"), NA), list(utf8, NULL, "encoding 'UTF-8' is not a supported"))) {
    expect_warning(
      ours <- ipumsfast::read_ipums_micro_list(case[[1]], vars = INCTOT, n_max = 3, data_file = case[[2]], verbose = FALSE),
      case[[3]], fixed = TRUE
    )
    expect_identical(
      ours,
      list(vars = "INCTOT", rest = list(n_max = 3, data_file = case[[2]], verbose = FALSE,
                                        var_attrs = c("val_labels", "var_label", "var_desc"), lower_vars = FALSE))
    )
  }
  # but not where ipumsr would abort first
  rect <- ipumsr::read_ipums_ddi(fx("cps_00157")$xml)
  rect$file_encoding <- "UTF-8"
  expect_error(ipumsfast::read_ipums_micro_list(rect, verbose = FALSE),
               "Data file must be hierarchical, not rectangular.", fixed = TRUE)
})
