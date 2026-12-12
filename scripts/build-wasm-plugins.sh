#!/usr/bin/env bash
# Build the first-party WASM plugins and the runtime's test guests as
# components (`wasm32-wasip2`, profile `wasm-plugin`) and copy them where
# their manifests and tests expect them. The outputs are committed, so the
# app and the tests build without a wasm toolchain; rerun after changing a
# guest crate, the guest SDK (`crates/atomo-plugin`) or `wit/`.
#
#   scripts/build-wasm-plugins.sh            # build everything
#   scripts/build-wasm-plugins.sh archive    # one guest (by short name)
set -euo pipefail
cd "$(dirname "$0")/.."

# short name | cargo package | destination
GUESTS=(
  "archive|atomo-archive-guest|plugins/archive/backend/archive.wasm"
  "thumbnails-image|atomo-thumbnails-image-guest|plugins/thumbnails-image/backend/thumbnails_image.wasm"
  "misbehave|atomo-misbehave-guest|crates/atomo-runtime-wasm/tests/fixtures/misbehave.wasm"
  "mem-provider|atomo-mem-provider-guest|crates/atomo-runtime-wasm/tests/fixtures/mem-provider/backend/mem_provider.wasm"
  "net-provider|atomo-net-provider-guest|crates/atomo-runtime-wasm/tests/fixtures/net-provider/backend/net_provider.wasm"
)

rustup target list --installed | grep -q '^wasm32-wasip2$' || {
  echo "missing target: rustup target add wasm32-wasip2" >&2
  exit 1
}

# Fixed-width SIMD (Wasm 128-bit) is on by default in Wasmtime; decoders
# auto-vectorize with it.
export CARGO_TARGET_WASM32_WASIP2_RUSTFLAGS="${CARGO_TARGET_WASM32_WASIP2_RUSTFLAGS:-} -C target-feature=+simd128"

for g in "${GUESTS[@]}"; do
  IFS='|' read -r short package dest <<<"$g"
  if [ $# -gt 0 ] && [[ ! " $* " =~ " $short " ]]; then
    continue
  fi
  cargo build -q -p "$package" --target wasm32-wasip2 --profile wasm-plugin
  artifact="target/wasm32-wasip2/wasm-plugin/${package//-/_}.wasm"
  mkdir -p "$(dirname "$dest")"
  cp "$artifact" "$dest"
  printf '%-18s %8s bytes  %s\n' "$short" "$(wc -c <"$dest" | tr -d ' ')" "$dest"
done
