# Rscript bench.R <xml> <data> [--official]
a <- commandArgs(TRUE)
official <- "--official" %in% a
ddi <- ipumsr::read_ipums_ddi(a[1])
f <- if (official) ipumsr::read_ipums_micro else ipumsfast::read_ipums_micro
t <- system.time(df <- f(ddi, data_file = a[2], verbose = FALSE))
cat(sprintf("reader=%s rows=%d cols=%d elapsed_s=%.1f frame_gb=%.2f\n",
            if (official) "ipumsr" else "ipumsfast", nrow(df), ncol(df), t[["elapsed"]], as.numeric(object.size(df)) / 1e9))
print(t)
