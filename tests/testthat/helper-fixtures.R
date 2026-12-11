RECT <- c("atus_00034", "cps_00006", "cps_00361", "meps_00019", "usa_00172", "cps_00097", "cps_00157", "cps_00160")
HIER <- c("atus_00035", "cps_00421", "meps_00045", "cps_00159")
# the repository's testdata/; R CMD check runs from a copy elsewhere, so it needs IPUMSFAST_TESTDATA
td <- Sys.getenv("IPUMSFAST_TESTDATA", test_path("../../../../testdata"))
if (Sys.getenv("IPUMSFAST_TESTDATA") != "" && !dir.exists(td)) {
  stop("IPUMSFAST_TESTDATA is set but is not a directory: ", td) # not a silent skip of every fixture test
}

# paths to testdata/<name>.xml and its data: the .dat.gz, or a gunzipped .dat in tempdir()
fx <- function(name, form = "gz") {
  skip_if_not(dir.exists(td), "testdata/ not found (set IPUMSFAST_TESTDATA)")  # e.g. on CRAN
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

# ipumsr's result via run(), or skip() with its error
official <- function(..., reader = ipumsr::read_ipums_micro) {
  tryCatch(run(reader(...)), error = function(e) skip(paste("ipumsr errors:", conditionMessage(e))))
}

# the error message of expr, to compare with ipumsr's
err <- function(expr) tryCatch({ expr; NA_character_ }, error = conditionMessage)

# path to a temp .dat holding edit(lines of fixture `name`'s data), e.g. function(l) l[1:4]
synthetic_dat <- function(name, edit) {
  path <- tempfile(fileext = ".dat")
  con <- file(path, "wb") # "\n" line ends, as the fixtures have, on Windows too
  on.exit(close(con))
  writeLines(edit(readLines(fx(name)$data)), con, useBytes = TRUE)
  path
}

# expr's value and stdout, and every warning and message in order, muffled
record <- function(expr) {
  conds <- list()
  log <- function(type, restart) function(c) {
    conds[[length(conds) + 1]] <<- c(type, conditionMessage(c))
    invokeRestart(restart)
  }
  out <- capture.output(
    value <- withCallingHandlers(expr, warning = log("warning", "muffleWarning"),
                                 message = log("message", "muffleMessage"))
  )
  list(value = value, output = out, conditions = conds)
}

# edits of cps_00159's lines for synthetic_dat(): hipread's streaming edge cases
EDITS <- list(
  blank = function(l) append(l, "", after = 5),
  blank_before_bad = function(l) {
    substr(l[7], 11, 12) <- "ab" # PERNUM, numeric
    append(l, "", after = 6)
  },
  unknown_record_type = function(l) append(l, paste0("X", substring(l[2], 2)), after = 8),
  # one chunk with both warnings: their order
  unknown_record_type_and_bad = function(l) {
    substr(l[7], 11, 12) <- "ab" # PERNUM, numeric
    append(l, paste0("X", substring(l[2], 2)), after = 8)
  },
  extra_empty_chunk = function(l) l[1:6]
)
