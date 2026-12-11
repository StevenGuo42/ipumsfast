# Internals ported from ipumsr 0.10.0 (MPL-2.0) so messages match; ipumsr doesn't export them.

# Ported from ipumsr R/micro_read.R check_valid_ddi.
check_valid_ddi <- function(ddi, call = rlang::caller_env()) {
  is_ipums_ddi <- inherits(ddi, "ipums_ddi")
  is_xml <- is.character(ddi) && tools::file_ext(ddi) == "xml"

  if (!is_ipums_ddi && !is_xml) {
    rlang::abort(
      "Expected `ddi` to be an `ipums_ddi` object or the path to an .xml file.",
      call = call
    )
  }
}

# Ported from ipumsr R/micro_read.R warn_if_lower_vars_ignored.
warn_if_lower_vars_ignored <- function(ddi, lower_vars, call = rlang::caller_env()) {
  if (inherits(ddi, "ipums_ddi") && lower_vars) {
    rlang::warn(
      c(
        "Setting `lower_vars = FALSE` because `ddi` is an `ipums_ddi` object.",
        "i" = paste0(
          "To obtain an `ipums_ddi` with lowercase variables, set ",
          "`lower_vars = TRUE` in `read_ipums_ddi()`."
        )
      ),
      call = call
    )
  }
}

# Ported from ipumsr R/utils.R custom_check_file_exists (file_is_dir inlined).
custom_check_file_exists <- function(file, extra_ext = NULL, allow_dir = FALSE) {
  if (length(file) == 0) {
    rlang::abort("Expected a file path but got an empty value.")
  }
  if (length(file) != 1 && !is.null(extra_ext)) {
    rlang::abort("Bad file path argument.")
  }
  if (ipums_file_ext(file) == "" && !allow_dir) {
    rlang::abort(
      paste0("Expected file `", file, "` to be a file path, but got a directory.")
    )
  }

  # If a path is passed with a trailing "/", file.exists returns FALSE, so
  # this is a way to remove that trailing /
  file <- file.path(dirname(file), basename(file))

  if (!is.null(extra_ext)) {
    file <- c(file, vapply(extra_ext, function(ext) file_as_ext(file, ext), "", USE.NAMES = FALSE))
  }

  exists_check <- file.exists(file)

  if (!any(exists_check)) {
    file <- file[1]
    if (dirname(file) == ".") {
      rlang::abort(paste0(
        "Could not find file `", file.path(getwd(), basename(file)), "`."
      ))
    } else {
      rlang::abort(paste0("Could not find file `", file, "`"))
    }
  } else {
    file[exists_check][1]
  }
}

# Ported from ipumsr R/utils.R file_as_ext.
file_as_ext <- function(file, ext) {
  paste0(tools::file_path_sans_ext(file, compression = TRUE), ext)
}

# Ported from ipumsr R/utils.R ipums_file_ext: treat .gz as an incomplete file extension.
ipums_file_ext <- function(file) {
  ext <- tools::file_ext(file)

  if (ext != "") {
    ext <- paste0(".", ext)
  }

  if (ext == ".gz") {
    ext_part1 <- tools::file_ext(tools::file_path_sans_ext(file))
    if (ext_part1 != "") {
      ext <- paste0(".", ext_part1, ext)
    }
  }

  ext
}

# Ported from ipumsr R/micro_read_helpers.R ddi_filter_vars.
ddi_filter_vars <- function(ddi, vars, out_type, verbose) {
  if (rlang::quo_is_null(vars)) {
    return(ddi)
  }

  varnames <- ddi$var_info$var_name
  names(varnames) <- varnames
  selected_vars <- varnames[tidyselect::eval_select(vars, varnames)]

  if (length(selected_vars) == 0) {
    rlang::abort(
      "`vars` did not match any variables found in the provided file."
    )
  }

  if (ddi$file_type == "hierarchical" & out_type == "list") {
    key_vars <- unlist(ddi$rectypes_keyvars$keyvars, use.names = FALSE)
    missing_kv <- setdiff(key_vars, selected_vars)

    if (length(missing_kv) > 0) {
      if (verbose) {
        cat(paste0(
          "Adding cross rectype linking vars ('",
          paste(missing_kv, collapse = "', '"),
          "') to data.\n\n"
        ))
      }
      selected_vars <- c(selected_vars, missing_kv)
    }
  } else if (ddi$file_type == "hierarchical" & out_type == "long") {
    if (!ddi$rectype_idvar %in% selected_vars) {
      if (verbose) {
        cat(paste0(
          "Adding rectype id var '",
          ddi$rectype_idvar,
          "' to data.\n\n"
        ))
      }
      selected_vars <- c(selected_vars, ddi$rectype_idvar)
    }
  }

  ddi$var_info <- ddi$var_info[ddi$var_info$var_name %in% selected_vars, ]
  ddi
}

# Ported from ipumsr R/ipums_info.R short_conditions_text.
# shortcut: we can't set ipumsr's internal last_conditions_info, so a later bare
# ipums_conditions() won't know about this read; upgrade if ipumsr exports a setter.
short_conditions_text <- function(ddi) {
  paste0(
    "Use of data from ", ipumsr::ipums_file_info(ddi, "ipums_project"), " is subject ",
    "to conditions including that users should cite the data appropriately. ",
    "Use command `ipums_conditions()` for more details."
  )
}

# Ported from ipumsr R/micro_read_helpers.R get_rt_ddi.
get_rt_ddi <- function(ddi) {
  out <- ddi
  if (is.null(out$rectype_idvar)) {
    return(NULL)
  }

  out$var_info <- out$var_info[out$var_info$var_name == out$rectype_idvar, ]

  out
}

# Ported from ipumsr R/micro_read_helpers.R ddi_to_rtinfo; returns the record-type field as the
# core's 0-based start and exclusive end (-1, -1 for rectangular) instead of a hipread::hip_rt().
ddi_to_rtinfo <- function(ddi) {
  if (is.null(ddi) || ddi$file_type == "rectangular") {
    out <- c(-1L, -1L)
  } else if (ddi$file_type == "hierarchical") {
    rec_vinfo <- ddi$var_info[ddi$var_info$var_name == ddi$rectype_idvar, ]

    if (nrow(rec_vinfo) > 1) {
      rlang::abort("Cannot support multiple rectype id variables.")
    }
    # hipread::hip_rt()'s error when `vars` left the record type out of a list yield's ddi
    if (nrow(rec_vinfo) == 0) stop("argument is of length zero", call. = FALSE)

    out <- c(rec_vinfo$start - 1L, rec_vinfo$end)
  } else {
    rlang::abort(paste0("Unexpected file type: \"", ddi$file_type, "\""))
  }
  out
}

# Ported from ipumsr R/micro_read_helpers.R rectype_label_names.
rectype_label_names <- function(cur_names, ddi) {
  # If value labels for rectype are available use them to name data.frames
  rt_lbls <- ddi$var_info$val_labels[[
    which(ddi$var_info$var_name == ddi$rectype_idvar)
  ]]

  matched_lbls <- match(cur_names, rt_lbls$val)
  # If any don't match, don't rename for fear of making thing worse
  if (any(is.na(matched_lbls))) {
    return(cur_names)
  }

  rt_lbls <- rt_lbls$lbl[matched_lbls]
  # Clean up value labels a bit though:
  rt_lbls <- toupper(rt_lbls)
  rt_lbls <- fostr_replace_all(rt_lbls, " RECORD$", "")
  rt_lbls <- fostr_replace_all(rt_lbls, "[[:blank:]]", "_")

  rt_lbls
}

# Ported from ipumsr R/utils.R fostr_replace_all.
fostr_replace_all <- function(string, pattern, replacement) {
  gsub(pattern, replacement, string)
}

# Whether ipumsr reads this data rather than us: CSV data (`found` is the resolved data file, or
# the error from resolving it), or a DDI encoding that isn't single-byte, which warns (as Python does).
ipumsr_reads <- function(found, ddi) {
  single_byte <- c("iso-8859-1", "iso8859-1", "latin1", "latin-1", "us-ascii", "ascii")
  if (inherits(found, "error")) return(FALSE)
  if (ipums_file_ext(found) %in% c(".csv", ".csv.gz")) return(TRUE)
  if (isTRUE(tolower(ddi$file_encoding) %in% single_byte)) return(FALSE)
  warning("ipumsfast: encoding '", ddi$file_encoding, "' is not a supported single-byte encoding; ",
          "using ipumsr's reader instead (this can be slow for large files)", call. = FALSE)
  TRUE
}
