#' Read data from an IPUMS microdata extract, fast
#'
#' A drop-in replacement for [ipumsr::read_ipums_micro()] that reads fixed-width
#' data with a multi-threaded Rust reader. It takes the same arguments and returns
#' the identical tibble: column types and order, value labels and other variable
#' attributes, and `NA`s. CSV data, and DDIs whose file encoding isn't single-byte,
#' are handed to `ipumsr::read_ipums_micro()` unchanged, the encoding case with a warning.
#'
#' @inheritParams ipumsr::read_ipums_micro
#' @return A tibble, as from [ipumsr::read_ipums_micro()].
#' @examples
#' cps <- read_ipums_micro(ipumsr::ipums_example("cps_00157.xml"), verbose = FALSE)
#' head(cps)
#' @importFrom ipumsr read_ipums_ddi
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
  if (ipumsr_reads(found, info)) {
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
  rt_info <- ddi_to_rtinfo(ddi)
  out <- read_core(found, ddi, rt_info, n_max, "long")
  ipumsr::set_ipums_var_attributes(out, ddi, var_attrs)
}

#' Read data from an IPUMS hierarchical microdata extract into a list, fast
#'
#' A drop-in replacement for [ipumsr::read_ipums_micro_list()], read by the same Rust reader as
#' [read_ipums_micro()]. It takes the same arguments and returns the identical list of tibbles,
#' one per record type. Rectangular data and `.csv` data files raise ipumsr's errors; DDIs whose
#' file encoding isn't single-byte are handed to `ipumsr::read_ipums_micro_list()` unchanged, with a warning.
#'
#' @inheritParams ipumsr::read_ipums_micro_list
#' @return A named list of tibbles, as from [ipumsr::read_ipums_micro_list()].
#' @examples
#' cps <- read_ipums_micro_list(ipumsr::ipums_example("cps_00159.xml"), verbose = FALSE)
#' names(cps)
#' @export
read_ipums_micro_list <- function(ddi,
                                  vars = NULL,
                                  n_max = Inf,
                                  data_file = NULL,
                                  verbose = TRUE,
                                  var_attrs = c("val_labels", "var_label", "var_desc"),
                                  lower_vars = FALSE) {
  check_valid_ddi(ddi)
  info <- if (is.character(ddi)) ipumsr::read_ipums_ddi(ddi, lower_vars = lower_vars) else ddi
  file <- if (is.null(data_file)) file.path(info$file_path, info$file_name) else data_file
  hier_csv <- ipums_file_ext(file) %in% c(".csv", ".csv.gz") & info$file_type == "hierarchical"
  found <- tryCatch(custom_check_file_exists(file, c(".dat.gz", ".csv", ".csv.gz")), error = identity)
  # ipumsr aborts on rectangular data and hierarchical .csv files before reading; we raise those below
  if (info$file_type != "rectangular" && !hier_csv && ipumsr_reads(found, info)) {
    return(ipumsr::read_ipums_micro_list(ddi, vars = {{ vars }}, n_max = n_max, data_file = data_file,
                                         verbose = verbose, var_attrs = var_attrs, lower_vars = lower_vars))
  }

  # from here on ported from ipumsr R/micro_read.R read_ipums_micro_list (MPL-2.0), step for step
  warn_if_lower_vars_ignored(ddi, lower_vars)
  ddi <- info

  # If the file type is rectangular, direct users to read_ipums_micro()
  if (ddi$file_type == "rectangular") {
    rlang::abort(
      c(
        "Data file must be hierarchical, not rectangular.",
        i = "For rectangular data, use `read_ipums_micro()`."
      )
    )
  }

  if (hier_csv) {
    rlang::abort("Hierarchical data cannot be read as csv.")
  }

  if (inherits(found, "error")) {
    stop(found)
  }

  if (verbose) {
    message(short_conditions_text(ddi))
  }

  vars <- rlang::enquo(vars)

  if (!is.null(var_attrs)) {
    var_attrs <- match.arg(var_attrs, several.ok = TRUE)
  }

  # rectype can be removed from ddi, so keep it for use later
  rt_ddi <- get_rt_ddi(ddi)
  ddi <- ddi_filter_vars(ddi, vars, "list", verbose)

  rt_info <- ddi_to_rtinfo(rt_ddi)

  out <- tryCatch(
    read_core(found, ddi, rt_info, n_max, "tables"),
    error = function(cond) {
      rlang::abort(
        c(
          conditionMessage(cond),
          i = paste0(
            "Try `read_ipums_micro()` to load this file as a single data frame."
          )
        ),
        call = quote(read_ipums_micro_list())
      )
    }
  )

  names(out) <- rectype_label_names(names(out), rt_ddi)

  for (rt in names(out)) {
    out[[rt]] <- ipumsr::set_ipums_var_attributes(out[[rt]], ddi, var_attrs)
  }

  out
}

# The Rust core's read of `path` with `ddi`'s columns and the record-type field `rt_info`:
# hipread_long()'s tibble for shape "long", or hipread_list()'s list of tibbles named by record
# type for "tables". A function of its own so the core's result is unreachable once the tibbles
# exist: ipumsr's attribute setting then copies each column with the original freed, not kept
# alive here.
read_core <- function(path, ddi, rt_info, n_max, shape) {
  if (!is.numeric(n_max) || length(n_max) != 1 || is.na(n_max) ||
      (is.finite(n_max) && n_max >= 0 && n_max != trunc(n_max))) {
    stop("n_max must be a positive integer")
  }
  max_rows <- if (n_max < 0 || is.infinite(n_max)) -1 else as.double(n_max)
  a <- core_args(path, ddi, rt_info)
  res <- fwf_read(a$path, a$names, a$starts, a$ends, a$kinds, a$decimals, a$rt_start, a$rt_end, a$rt_values,
                  a$rt_columns, shape, max_rows)
  core_tibbles(res, a, shape)
}

# fwf_read()'s and fwf_stream_open()'s arguments, bar shape and max_rows, to read `path` with
# `ddi`'s columns and the record-type field `rt_info`
core_args <- function(path, ddi, rt_info) {
  vi <- ddi$var_info
  kinds <- unname(c(integer = "int32", numeric = "float64", character = "str")[vi$var_type])
  decimals <- ifelse(kinds == "float64", vi$imp_decim, 0)
  cols <- seq_len(nrow(vi))
  rt_values <- character()
  rt_columns <- list()
  if (ddi$file_type == "hierarchical") {
    has <- lapply(vi$rectypes, as.character)
    rt_values <- unique(unlist(has))
    # each record type's columns in var_info order: hipread_list()'s tables
    rt_columns <- lapply(rt_values, function(rt) which(vapply(has, function(h) rt %in% h, NA)))
    # hipread's long column order: the running union of each record type's columns
    cols <- Reduce(union, rt_columns, integer())
    rt_columns <- lapply(rt_columns, match, cols)
  }

  list(
    path = enc2utf8(path.expand(path)), names = enc2utf8(vi$var_name[cols]),
    starts = as.integer(vi$start[cols] - 1L), ends = as.integer(vi$end[cols]), kinds = kinds[cols],
    decimals = as.integer(decimals[cols]), rt_start = as.integer(rt_info[1]), rt_end = as.integer(rt_info[2]),
    rt_values = enc2utf8(rt_values), rt_columns = rt_columns
  )
}

# The core's `res` (from fwf_read() or fwf_stream_next()) for the arguments `a` (from core_args())
# as read_core() returns it; raises res's warnings first
core_tibbles <- function(res, a, shape) {
  for (w in res$warnings) warning(w, call. = FALSE)
  tbl <- function(i, names) {
    structure(res$tables[[i]], names = names, class = c("tbl_df", "tbl", "data.frame"),
              row.names = c(NA_integer_, -res$n[[i]]))
  }
  if (shape == "long") {
    return(tbl(1, a$names))
  }
  if (a$rt_start < 0) {
    return(list(P = tbl(1, a$names))) # rectangular: one record type P, as ipumsr's ddi_to_colspec(ddi, "list")
  }
  out <- lapply(seq_along(a$rt_values), function(i) tbl(i, a$names[a$rt_columns[[i]]]))
  names(out) <- a$rt_values
  out
}
