td <- test_path("../../../../testdata")

test_that("a missing data file gives ipumsr's error", {
  ddi <- ipumsr::read_ipums_ddi(file.path(td, "cps_00157.xml"))
  for (missing in c(file.path(tempdir(), "nope.dat.gz"), "nope.dat.gz")) {
    theirs <- tryCatch(ipumsr::read_ipums_micro(ddi, data_file = missing, verbose = FALSE), error = conditionMessage)
    expect_match(theirs, "Could not find file")
    expect_error(ipumsfast::read_ipums_micro(ddi, data_file = missing, verbose = FALSE), theirs, fixed = TRUE)
  }
})

test_that("data_file = NULL resolves next to the DDI", {
  xml <- file.path(td, "cps_00159.xml")   # names cps_00159.dat; the .dat.gz is found
  expect_identical(ipumsfast::read_ipums_micro(xml, verbose = FALSE), ipumsr::read_ipums_micro(xml, verbose = FALSE))
})
