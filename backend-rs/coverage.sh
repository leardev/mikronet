#!/bin/sh
# Runs the tests (arguments go to cargo test) and measures which lines of src/ they reach. Runs inside the Rust image:
# `build.sh coverage` and the CI job backend-tests start it.
# Writes target-coverage/: index.html (llvm-cov's report), lcov.info and badge.json (for the badge in the README).
set -e
LLVM_COV_VERSION=0.9.4
out=target-coverage
export PATH="$PWD/target/tools/bin:$PATH"
rustup component add llvm-tools
cargo install --quiet --locked --root target/tools --version "$LLVM_COV_VERSION" cargo-llvm-cov

cargo llvm-cov clean --workspace
cargo llvm-cov test --no-report "$@"
rm -rf "$out"
cargo llvm-cov report --html --output-dir "$out"
mv "$out"/html/* "$out" && rmdir "$out/html"
cargo llvm-cov report --lcov --output-path "$out/lcov.info"

# The `mod tests` at the end of many files always run in full. They count in llvm-cov's report, but not here.
awk -v badge="$out/badge.json" '
  /^SF:/ {
    file = substr($0, 4); end = line = 0; before = ""
    while ((getline text < file) > 0) {
      line++
      if (before ~ /^#\[cfg\(test\)\]/ && text ~ /^(pub(\([a-z]+\))? )?mod [a-z_]+ \{/) { end = line; break }
      before = text
    }
    close(file); sub(/.*\/src\//, "", file)
  }
  /^DA:/ {
    split(substr($0, 4), d, ",")
    if (end && d[1] + 0 >= end - 1) next
    lines++
    if (d[2] + 0 > 0) covered++; else missed[file]++
  }
  END {
    if (!lines) { print "No coverage data" > "/dev/stderr"; exit 1 }
    percent = int(covered * 100 / lines)
    color = percent >= 80 ? "brightgreen" : percent >= 70 ? "yellow" : "red"
    printf "{\"schemaVersion\":1,\"label\":\"backend coverage\",\"message\":\"%d%%\",\"color\":\"%s\"}\n", percent, color > badge
    for (f in missed) printf "%6d lines not reached in %s\n", missed[f], f | "sort -rn | head -n 15"
    close("sort -rn | head -n 15")
    printf "Backend coverage: %.1f%% (%d of %d lines)\n", int(covered * 1000 / lines) / 10, covered, lines
  }' "$out/lcov.info"
