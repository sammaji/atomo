#!/usr/bin/env bash
# Build example.gdrive: the WASM provider (→ backend/gdrive.wasm) and the
# sandboxed frontend (→ frontend/index.js).
#
#   examples/gdrive/build.sh             # both halves
#   examples/gdrive/build.sh backend     # only the component
#   examples/gdrive/build.sh frontend    # only the bundle
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
what="${1:-all}"

if [ "$what" = all ] || [ "$what" = backend ]; then
  rustup target list --installed | grep -q '^wasm32-wasip2$' || {
    echo "missing target: rustup target add wasm32-wasip2" >&2
    exit 1
  }
  # The guest is its own workspace; its .cargo/config.toml shares the
  # repository's target directory.
  (cd "$here/guest" && cargo build -q --target wasm32-wasip2 --profile wasm-plugin)
  mkdir -p "$here/backend"
  cp "$repo/target/wasm32-wasip2/wasm-plugin/gdrive_guest.wasm" "$here/backend/gdrive.wasm"
  printf 'backend   %8s bytes  %s\n' "$(wc -c <"$here/backend/gdrive.wasm" | tr -d ' ')" "examples/gdrive/backend/gdrive.wasm"
fi

if [ "$what" = all ] || [ "$what" = frontend ]; then
  (cd "$here" && node "$repo/packages/sdk/build/bundle-sandbox.mjs" frontend-src/index.ts frontend/index.js)
  printf 'frontend  %8s bytes  %s\n' "$(wc -c <"$here/frontend/index.js" | tr -d ' ')" "examples/gdrive/frontend/index.js"
fi
