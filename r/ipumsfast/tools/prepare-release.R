# Writes a self-contained copy of the R package for R CMD build, R CMD check --as-cran, r-universe and CRAN.
# Run from the repository root: Rscript r/ipumsfast/tools/prepare-release.R <dest>   (makes <dest>/ipumsfast)
# The copy gets core/ as src/rust/ipumsfast-core, a path dependency on it, and every other crate vendored in
# src/rust/vendor.tar.xz. <dest> must be outside the repository.
if (!file.exists("core/Cargo.toml") || !file.exists("r/ipumsfast/DESCRIPTION")) {
  stop("run from the repository root")
}
out <- commandArgs(TRUE)[1]
created <- dir.create(out, recursive = TRUE, showWarnings = FALSE) # normalizePath() needs it to exist
inside <- function(path, dir) startsWith(paste0(normalizePath(path, "/"), "/"), paste0(normalizePath(dir, "/"), "/"))
if (inside(out, ".")) {
  if (created) unlink(out, recursive = TRUE)
  stop("<dest> must be outside the repository")
}
dest <- file.path(out, "ipumsfast")
if (file.exists(dest)) stop(dest, " already exists")

copy_dir <- function(from, to) {
  files <- list.files(from, recursive = TRUE, all.files = TRUE)
  files <- files[!grepl("^(src/rust/)?target/", files)] # cargo build output
  dirs <- unique(file.path(to, dirname(files)))
  for (d in dirs) dir.create(d, recursive = TRUE, showWarnings = FALSE)
  stopifnot(all(file.copy(file.path(from, files), file.path(to, files))))
}
copy_dir("r/ipumsfast", dest)
copy_dir("core", file.path(dest, "src/rust/ipumsfast-core"))

cargo_toml <- file.path(dest, "src/rust/Cargo.toml")
toml <- readLines(cargo_toml)
in_repo <- 'ipumsfast-core = { path = "../../../../core" }'
stopifnot(sum(toml == in_repo) == 1)
writeLines(replace(toml, toml == in_repo, 'ipumsfast-core = { path = "ipumsfast-core" }'), cargo_toml)

# rextendr 0.5 renamed vendor_pkgs() to vendor_crates(); 0.4 dropped use_cran_defaults(), as its package
# template (tools/config.R, tools/msrv.R, configure, the vendor handling in Makevars) is already CRAN-ready
rextendr::vendor_crates(dest, clean = TRUE)
rextendr::write_license_note(dest)
