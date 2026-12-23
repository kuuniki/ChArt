#!/usr/bin/env bash
# Every fast check. Prints only what failed.
#   bash scripts/check.sh        everything
#   bash scripts/check.sh rust   only the server
#   bash scripts/check.sh web    only the app
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit
failed=0
run() {
  local name="$1" out
  shift
  if out="$("$@" 2>&1)"; then echo "ok      $name"; else
    echo "FAILED  $name"
    echo "$out" | grep -vE '^\s*(Compiling|Checking|Fresh)|\.\.\. ok$' | tail -40
    failed=1
  fi
}
if [ "${1:-rust}" = rust ]; then
  run 'rust format' cargo fmt --all --check
  run 'rust lints' cargo clippy --workspace --all-targets --locked -- -D warnings
  run 'rust tests' cargo test --workspace --locked
fi
if [ "${1:-web}" = web ]; then
  [ -d web/node_modules ] || run 'web packages' npm --prefix web ci
  run 'web types' npm --prefix web run typecheck
  run 'web tests' npm --prefix web test
  run 'web build' npm --prefix web run build
fi
exit "$failed"
