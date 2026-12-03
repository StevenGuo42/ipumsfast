# Rscript bench.R <xml> <data> [--official] [--chunked N]
a <- commandArgs(TRUE)
official <- "--official" %in% a
ddi <- ipumsr::read_ipums_ddi(a[1])
if ("--chunked" %in% a) {
  n <- as.integer(a[match("--chunked", a) + 1])
  rows <- 0
  f <- if (official) ipumsr::read_ipums_micro_chunked else ipumsfast::read_ipums_micro_chunked
  t <- system.time(f(ddi, function(x, pos) rows <<- rows + nrow(x), chunk_size = n, data_file = a[2], verbose = FALSE))
  peak <- ps::ps_memory_info()[["peak_wset"]]
  cat(sprintf("reader=%s chunked=%d rows=%.0f elapsed_s=%.1f peak_gb=%.2f\n",
              if (official) "ipumsr" else "ipumsfast", n, rows, t[["elapsed"]], peak / 1e9))
  quit()
}
f <- if (official) ipumsr::read_ipums_micro else ipumsfast::read_ipums_micro
t <- system.time(df <- f(ddi, data_file = a[2], verbose = FALSE))
frame <- as.numeric(object.size(df))
peak <- ps::ps_memory_info()[["peak_wset"]]  # shortcut: Windows only (peak working set), as in bench.py
cat(sprintf("reader=%s rows=%d cols=%d elapsed_s=%.1f frame_gb=%.2f peak_gb=%.2f ratio=%.2f\n",
            if (official) "ipumsr" else "ipumsfast", nrow(df), ncol(df), t[["elapsed"]], frame / 1e9, peak / 1e9, peak / frame))
print(t)
