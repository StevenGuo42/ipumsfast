#' Read data from an IPUMS microdata extract in yields, fast
#'
#' Drop-in replacements for [ipumsr::read_ipums_micro_yield()] and
#' [ipumsr::read_ipums_micro_list_yield()], read by the same Rust reader as [read_ipums_micro()].
#' They take the same arguments and return objects of ipumsr's classes whose `yield(n = 10000)`,
#' `reset()`, `is_done()` and `cur_pos` give ipumsr's results, with one deliberate difference: string
#' data is decoded as the DDI's file encoding declares, where ipumsr's yield readers decode it as UTF-8.
#' The data file is closed when the object is garbage collected. CSV data, and DDIs whose file encoding
#' isn't single-byte, are handed to ipumsr unchanged, the encoding case with a warning.
#'
#' @inheritParams ipumsr::read_ipums_micro_yield
#' @return An `IpumsLongYield` object, or from `read_ipums_micro_list_yield()` an `IpumsListYield`
#'   object, as from ipumsr.
#' @examples
#' cps <- read_ipums_micro_yield(ipumsr::ipums_example("cps_00157.xml"), verbose = FALSE)
#' first <- cps$yield(n = 10)
#' nrow(first)
#' cps$cur_pos
#' cps$is_done()
#' @importFrom R6 R6Class
#' @export
read_ipums_micro_yield <- function(ddi,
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
    return(ipumsr::read_ipums_micro_yield(ddi, vars = {{ vars }}, data_file = data_file, verbose = verbose,
                                          var_attrs = var_attrs, lower_vars = lower_vars))
  }

  # from here on ported from ipumsr R/micro_read_yield.R (MPL-2.0) read_ipums_micro_yield and
  # IpumsLongYield's initialize(), step for step
  vars <- rlang::enquo(vars)

  if (!is.null(var_attrs)) {
    var_attrs <- match.arg(var_attrs, several.ok = TRUE)
  }

  ddi <- yield_start(ddi, info, file, found, verbose, lower_vars)
  ddi <- ddi_filter_vars(ddi, vars, "long", verbose)
  IpumsLongYield$new(found, ddi, ddi_to_rtinfo(ddi), var_attrs)
}

#' @rdname read_ipums_micro_yield
#' @export
read_ipums_micro_list_yield <- function(ddi,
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
    return(ipumsr::read_ipums_micro_list_yield(ddi, vars = {{ vars }}, data_file = data_file,
                                               verbose = verbose, var_attrs = var_attrs,
                                               lower_vars = lower_vars))
  }

  # from here on ported from ipumsr R/micro_read_yield.R (MPL-2.0) read_ipums_micro_list_yield and
  # IpumsListYield's initialize(), step for step
  vars <- rlang::enquo(vars)

  if (!is.null(var_attrs)) {
    var_attrs <- match.arg(var_attrs, several.ok = TRUE)
  }

  ddi <- yield_start(ddi, info, file, found, verbose, lower_vars)

  # rectype can be removed from ddi, so keep it for use later
  rt_ddi <- get_rt_ddi(ddi)
  ddi <- ddi_filter_vars(ddi, vars, "list", verbose)

  # from the vars-filtered ddi, as ipumsr does
  rt_info <- ddi_to_rtinfo(ddi)
  # from ipumsr's ddi_to_colspec(ddi, "list", verbose); the core reads rectangular data as one table P
  if (verbose && ddi$file_type == "rectangular") cat("Assuming data rectangularized to 'P' record type")
  IpumsListYield$new(found, ddi, rt_info, var_attrs, rt_ddi)
}

# The start of ipumsr's yield initialize(), on the DDI read as `info`, the data file asked for (`file`)
# and the one found there (or the error finding it); returns the DDI
yield_start <- function(ddi, info, file, found, verbose, lower_vars) {
  warn_if_lower_vars_ignored(ddi, lower_vars)

  if (grepl("\\.csv$|\\.csv\\.gz$", file)) {
    rlang::abort(paste0(
      "`read_ipums_micro_yield()` does not support .csv ",
      "files, only .dat (or .dat.gz) files"
    ))
  }

  if (inherits(found, "error")) {
    stop(found)
  }

  if (verbose) {
    message(short_conditions_text(info))
  }

  info
}

# hipread's yield classes (GPL: same names and behaviour, none of its code) over a core stream, so
# ours have ipumsr's class vector
HipYield <- R6::R6Class(
  "HipYield",
  cloneable = FALSE,
  private = list(stream = NULL, open = NULL),
  public = list(
    initialize = function(file, ddi, rt_info, shape) {
      private$open <- function() stream_open(file, ddi, rt_info, shape)
      private$stream <- private$open()
    },
    # NULL once the file is done
    yield = function(n = 10000) stream_next(private$stream, check_yield(n))$data,
    reset = function() {
      self$cur_pos <- 1
      stream_close(private$stream)
      private$stream <- private$open()
      invisible()
    },
    cur_pos = 1,
    is_done = function() stream_is_done(private$stream)
  )
)

HipLongYield <- R6::R6Class(
  "HipLongYield",
  inherit = HipYield,
  cloneable = FALSE,
  public = list(
    yield = function(n = 10000) {
      out <- super$yield(n)
      self$cur_pos <- self$cur_pos + nrow(out) # numeric(0) after the NULL, as in hipread
      out
    }
  )
)

HipListYield <- R6::R6Class(
  "HipListYield",
  inherit = HipYield,
  cloneable = FALSE,
  public = list(
    yield = function(n = 10000) {
      out <- super$yield(n)
      self$cur_pos <- self$cur_pos + sum(vapply(out, nrow, numeric(1)))
      out
    }
  )
)

# hipread's checks of yield()'s n. An n that isn't a whole number in integer range gets the error (after
# as.integer()'s warning, if any) that hipread gets from negating all.equal()'s description of the difference.
check_yield <- function(n) {
  if (length(n) > 1) stop("n must be length one")
  i <- as.integer(n)
  if (!isTRUE(all.equal(n, i))) stop("invalid argument type")
  if (n < 0) stop("n must be a positive integer")
  i
}

# ipumsr's classes, but initialize() takes the stream's file, ddi and rt_info its callers worked out
IpumsLongYield <- R6::R6Class(
  "IpumsLongYield",
  inherit = HipLongYield,
  cloneable = FALSE,
  private = list(ddi = NULL, var_attrs = NULL),
  public = list(
    initialize = function(file, ddi, rt_info, var_attrs) {
      super$initialize(file, ddi, rt_info, "long")
      private$ddi <- ddi
      private$var_attrs <- var_attrs
    },
    # ported from ipumsr, as the rest of this class
    yield = function(n = 10000) {
      out <- super$yield(n = n)
      if (is.null(out)) {
        return(out)
      }
      out <- ipumsr::set_ipums_var_attributes(out, private$ddi, private$var_attrs)
      out
    }
  )
)

IpumsListYield <- R6::R6Class(
  "IpumsListYield",
  inherit = HipListYield,
  cloneable = FALSE,
  private = list(ddi = NULL, var_attrs = NULL, rt_ddi = NULL),
  public = list(
    initialize = function(file, ddi, rt_info, var_attrs, rt_ddi) {
      super$initialize(file, ddi, rt_info, "tables")
      private$ddi <- ddi
      private$var_attrs <- var_attrs
      private$rt_ddi <- rt_ddi
    },
    yield = function(n = 10000) {
      out <- super$yield(n = n)
      if (is.null(out)) {
        return(out)
      }
      names(out) <- rectype_label_names(names(out), private$rt_ddi)
      for (rt in names(out)) {
        out[[rt]] <- ipumsr::set_ipums_var_attributes(
          out[[rt]],
          private$ddi,
          private$var_attrs
        )
      }
      out
    }
  )
)
