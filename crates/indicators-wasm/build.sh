#!/bin/sh
# Builds the browser package into ./pkg (or the folder given as the first argument).
# Needs: rustup target add wasm32-unknown-unknown
#        cargo install wasm-bindgen-cli --version 0.2.130 --locked
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here/pkg}
cd "$here/../.."
# The release profile strips the section that tells wasm-bindgen which WASM features are in use.
CARGO_PROFILE_RELEASE_STRIP=debuginfo cargo build --release --locked --target wasm32-unknown-unknown -p wickline-indicators-wasm
wasm-bindgen --target web --out-dir "$out" --out-name indicators \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/wickline_indicators_wasm.wasm"
ls -l "$out"
