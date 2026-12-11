#' Read data from an IPUMS microdata extract by chunk, fast
#'
#' Drop-in replacements for [ipumsr::read_ipums_micro_chunked()] and
#' [ipumsr::read_ipums_micro_list_chunked()], read by the same Rust reader as [read_ipums_micro()].
#' They take the same arguments, hand ipumsr's callback objects the identical chunks and positions,
#' and return what the callback returns. CSV data, and DDIs whose file encoding isn't single-byte,
#' are handed to ipumsr unchanged, the encoding case with a warning. Unlike ipumsr, `chunk_size`
#' must be a whole number of at least 1.
#'
#' @inheritParams ipumsr::read_ipums_micro_chunked
#' @return Depends on the callback, as from [ipumsr::read_ipums_micro_chunked()].
#' @examples
#' # one row per 1,000-row chunk: where it starts and how many rows it has
#' read_ipums_micro_chunked(
#'   ipumsr::ipums_example("cps_00157.xml"),
#'   ipumsr::IpumsDataFrameCallback$new(function(x, pos) data.frame(pos = pos, rows = nrow(x))),
#'   chunk_size = 1000,
#'   verbose = FALSE
#' )
#' @export
read_ipums_micro_chunked <- function(ddi,
                                     callback,
                                     chunk_size = 10000,
                                     vars = NULL,
                                     data_file = NULL,
                                     verbose = TRUE,
                                     var_attrs = c("val_labels", "var_label", "var_desc"),
                                     lower_vars = FALSE) {
  check_valid_ddi(ddi)
  info <- if (is.character(ddi)) ipumsr::read_ipums_ddi(ddi, lower_vars = lower_vars) else ddi
  file <- if (is.null(data_file)) file.path(info$file_path, info$file_name) else data_file
  found <- tryCatch(custom_check_file_exists(file, c(".dat.gz", ".csv", ".csv.gz")), error = identity)
  if (ipumsr_reads(found, info)) {
    return(ipumsr::read_ipums_micro_chunked(ddi, callback, chunk_size, vars = {{ vars }}, data_file = data_file,
                                            verbose = verbose, var_attrs = var_attrs, lower_vars = lower_vars))
  }

  # from here on ported from ipumsr R/micro_read_chunked.R read_ipums_micro_chunked (MPL-2.0), step for step
  warn_if_lower_vars_ignored(ddi, lower_vars)
  ddi <- info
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

  if (is.function(callback)) {
    callback <- ipumsr::IpumsSideEffectCallback$new(callback)
  }

  ddi <- ddi_filter_vars(ddi, vars, "long", verbose)

  if (!is.null(callback$set_ipums_fields)) {
    callback$set_ipums_fields("long", ddi, var_attrs, ddi)
  }

  rt_info <- ddi_to_rtinfo(ddi)
  on.exit(callback$finally(), add = TRUE) # where hipread registers it: before chunk_size and opening the file
  check_chunk_size(chunk_size)
  s <- stream_open(found, ddi, rt_info, "long")
  chunked_loop(s, callback, chunk_size)
}

#' @rdname read_ipums_micro_chunked
#' @export
read_ipums_micro_list_chunked <- function(ddi,
                                          callback,
                                          chunk_size = 10000,
                                          vars = NULL,
                                          data_file = NULL,
                                          verbose = TRUE,
                                          var_attrs = c("val_labels", "var_label", "var_desc"),
                                          lower_vars = FALSE) {
  check_valid_ddi(ddi)
  info <- if (is.character(ddi)) ipumsr::read_ipums_ddi(ddi, lower_vars = lower_vars) else ddi
  file <- if (is.null(data_file)) file.path(info$file_path, info$file_name) else data_file
  found <- tryCatch(custom_check_file_exists(file, c(".dat.gz", ".csv", ".csv.gz")), error = identity)
  if (ipumsr_reads(found, info)) {
    return(ipumsr::read_ipums_micro_list_chunked(ddi, callback, chunk_size, vars = {{ vars }},
                                                 data_file = data_file, verbose = verbose,
                                                 var_attrs = var_attrs, lower_vars = lower_vars))
  }

  # from here on ported from ipumsr R/micro_read_chunked.R read_ipums_micro_list_chunked (MPL-2.0), step for step
  warn_if_lower_vars_ignored(ddi, lower_vars)
  ddi <- info
  if (inherits(found, "error")) {
    stop(found)
  }

  if (verbose) message(short_conditions_text(ddi))

  vars <- rlang::enquo(vars)
  if (!is.null(var_attrs)) var_attrs <- match.arg(var_attrs, several.ok = TRUE)
  if (is.function(callback)) callback <- ipumsr::IpumsSideEffectCallback$new(callback)

  # rectype can be removed from ddi, so keep it for use later
  rt_ddi <- get_rt_ddi(ddi)
  ddi <- ddi_filter_vars(ddi, vars, "list", verbose)

  if (!is.null(callback$set_ipums_fields)) {
    callback$set_ipums_fields("list", ddi, var_attrs, rt_ddi)
  }

  rt_info <- ddi_to_rtinfo(rt_ddi)
  # from ipumsr's ddi_to_colspec(ddi, "list", verbose); the core reads rectangular data as one table P
  if (verbose && ddi$file_type == "rectangular") cat("Assuming data rectangularized to 'P' record type")
  on.exit(callback$finally(), add = TRUE) # where hipread registers it: before chunk_size and opening the file
  check_chunk_size(chunk_size)
  s <- stream_open(found, ddi, rt_info, "tables")
  chunked_loop(s, callback, chunk_size)
}

# hipread would spin forever on 0 or crash on a non-number; checked where hipread gets chunk_size,
# after all of ipumsr's checks
check_chunk_size <- function(chunk_size) {
  if (!is.numeric(chunk_size) || length(chunk_size) != 1 || !is.finite(chunk_size) || chunk_size < 1 ||
      chunk_size != trunc(chunk_size)) {
    stop("chunk_size must be a positive integer", call. = FALSE)
  }
}

# hipread's chunked read loop: hands callback each chunk_size lines of stream s and the position of
# the chunk's first line while callback$continue(), then returns callback$result(); closes s (the
# caller runs callback$finally() after)
chunked_loop <- function(s, callback, chunk_size) {
  on.exit(stream_close(s), add = TRUE)
  more <- function() {
    x <- callback$continue()
    if (!is.logical(x) || length(x) != 1) {
      stop("`continue()` must return a length 1 logical vector", call. = FALSE)
    }
    isTRUE(x) # NA stops, as in hipread
  }
  pos <- 1
  while (more() && !stream_is_done(s)) {
    b <- stream_next(s, chunk_size)
    # an integer, as from hipread, while it fits
    callback$receive(b$data, if (pos <= .Machine$integer.max) as.integer(pos) else pos)
    pos <- pos + b$lines
  }
  callback$result()
}
