#!/usr/bin/env bash
# Builds the app for the preview on Cloudflare into web/dist-preview. Installs Rust when it is missing.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
if ! command -v cargo > /dev/null; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
  # shellcheck source=/dev/null
  source "$HOME/.cargo/env"
fi
rustup show active-toolchain > /dev/null 2>&1 || rustup toolchain install
[ -d web/node_modules ] || npm --prefix web ci
cd web
node scripts/wasm.mjs
npx tsc --noEmit
VITE_MODE_DIRECT=1 npx vite build --outDir dist-preview --emptyOutDir
# Cloudflare compresses by itself.
find dist-preview \( -name '*.br' -o -name '*.gz' \) -delete
