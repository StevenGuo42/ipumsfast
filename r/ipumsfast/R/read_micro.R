#' Read data from an IPUMS microdata extract, fast
#'
#' A drop-in replacement for [ipumsr::read_ipums_micro()] that reads fixed-width
#' data with a multi-threaded Rust reader. It takes the same arguments and returns
#' the identical tibble: column types and order, value labels and other variable
#' attributes, and `NA`s. CSV data, and DDIs whose file encoding isn't single-byte,
#' are handed to `ipumsr::read_ipums_micro()` unchanged.
#'
#' @inheritParams ipumsr::read_ipums_micro
#' @return A [`tibble`][tibble::tbl_df-class], as from [ipumsr::read_ipums_micro()].
#' @export
read_ipums_micro <- function(ddi,
                             vars = NULL,
                             n_max = Inf,
                             data_file = NULL,
                             verbose = TRUE,
                             var_attrs = c("val_labels", "var_label", "var_desc"),
                             lower_vars = FALSE) {
  check_valid_ddi(ddi)
  info <- if (is.character(ddi)) ipumsr::read_ipums_ddi(ddi, lower_vars = lower_vars) else ddi
  file <- if (is.null(data_file)) file.path(info$file_path, info$file_name) else data_file
  found <- tryCatch(custom_check_file_exists(file, c(".dat.gz", ".csv", ".csv.gz")), error = identity)
  single_byte <- c("iso-8859-1", "iso8859-1", "latin1", "latin-1", "us-ascii", "ascii")
  if (!inherits(found, "error") &&
      (ipums_file_ext(found) %in% c(".csv", ".csv.gz") || !isTRUE(tolower(info$file_encoding) %in% single_byte))) {
    return(ipumsr::read_ipums_micro(ddi, vars = {{ vars }}, n_max = n_max, data_file = data_file,
                                    verbose = verbose, var_attrs = var_attrs, lower_vars = lower_vars))
  }

  # from here on ported from ipumsr R/micro_read.R read_ipums_micro (MPL-2.0), step for step
  warn_if_lower_vars_ignored(ddi, lower_vars)
  ddi <- info
  if (inherits(found, "error")) {
    rlang::abort(
      c(
        conditionMessage(found),
        "i" = paste0(
          "Use `data_file` to specify the path to the data file associated ",
          "with the provided `ddi`."
        )
      ),
      call = quote(custom_check_file_exists())
    )
  }

  if (verbose) {
    message(short_conditions_text(ddi))
  }

  vars <- rlang::enquo(vars)

  if (!is.null(var_attrs)) {
    var_attrs <- match.arg(var_attrs, several.ok = TRUE)
  }

  ddi <- ddi_filter_vars(ddi, vars, "long", verbose)
  out <- read_long(found, ddi, n_max)
  ipumsr::set_ipums_var_attributes(out, ddi, var_attrs)
}

# hipread_long()'s tibble, read by the Rust core. A function of its own so the core's result
# is unreachable once the tibble exists: ipumsr's attribute setting then copies each column
# with the original freed, not kept alive here.
read_long <- function(path, ddi, n_max) {
  if (!is.numeric(n_max) || length(n_max) != 1 || is.na(n_max) ||
      (is.finite(n_max) && n_max >= 0 && n_max != trunc(n_max))) {
    stop("n_max must be a positive integer")
  }
  max_rows <- if (n_max < 0 || is.infinite(n_max)) -1 else as.double(n_max)

  vi <- ddi$var_info
  kinds <- unname(c(integer = "int32", numeric = "float64", character = "str")[vi$var_type])
  decimals <- ifelse(kinds == "float64", vi$imp_decim, 0)
  cols <- seq_len(nrow(vi))
  rt_field <- c(-1L, -1L)
  rt_values <- character()
  rt_columns <- list()
  if (ddi$file_type == "hierarchical") {
    has <- lapply(vi$rectypes, as.character)
    rt_values <- unique(unlist(has))
    rt_columns <- lapply(rt_values, function(rt) which(vapply(has, function(h) rt %in% h, NA)))
    # hipread's long column order: the running union of each record type's columns
    cols <- Reduce(union, rt_columns, integer())
    rt_columns <- lapply(rt_columns, match, cols)
    rt <- vi[vi$var_name == ddi$rectype_idvar, ]
    rt_field <- c(rt$start - 1L, rt$end)
  } else if (ddi$file_type != "rectangular") {
    rlang::abort(paste0("Unexpected file type: \"", ddi$file_type, "\""))
  }

  names <- vi$var_name[cols]
  res <- fwf_read(
    enc2utf8(path.expand(path)), enc2utf8(names), as.integer(vi$start[cols] - 1L), as.integer(vi$end[cols]),
    kinds[cols], as.integer(decimals[cols]), as.integer(rt_field[1]), as.integer(rt_field[2]),
    enc2utf8(rt_values), rt_columns, "long", max_rows
  )
  for (w in res$warnings) warning(w, call. = FALSE)
  structure(res$tables[[1]], names = names, class = c("tbl_df", "tbl", "data.frame"),
            row.names = c(NA_integer_, -res$n[[1]]))
}
