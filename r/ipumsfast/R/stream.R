# Hipread-style streaming of `path` for the chunked and yield readers: read_core()'s arguments but
# n_max, with shape "long" or "tables". Each stream_next(s, n) reads the next n lines, blank ones
# included, into what read_core() would return for them.
stream_open <- function(path, ddi, rt_info, shape) {
  a <- core_args(path, ddi, rt_info)
  ptr <- fwf_stream_open(a$path, a$names, a$starts, a$ends, a$kinds, a$decimals, a$rt_start, a$rt_end,
                         a$rt_values, a$rt_columns, shape)
  list(ptr = ptr, args = a, shape = shape)
}

# list(data, lines) for the next n lines, NULL once the file is done; raises the batch's warnings
stream_next <- function(s, n) {
  res <- fwf_stream_next(s$ptr, as.double(n))
  if (is.null(res)) {
    return(NULL)
  }
  list(data = core_tibbles(res, s$args, s$shape), lines = res$lines)
}

stream_is_done <- function(s) fwf_stream_is_done(s$ptr)

# closes the file now rather than when the handle is garbage collected; idempotent
stream_close <- function(s) invisible(fwf_stream_close(s$ptr))
