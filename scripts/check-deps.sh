#!/usr/bin/env bash
# The kernel, the protocol and the platform plugins never depend on Tauri, so
# they stay usable (and testable) without a webview.
set -euo pipefail
cd "$(dirname "$0")/.."
status=0
for crate in atomo-kernel atomo-protocol atomo-manifest atomo-when atomo-vfs atomo-fs-local atomo-fs-memory atomo-listing atomo-types atomo-os atomo-ops atomo-thumbnails atomo-preview atomo-exec atomo-auth atomo-runtime-wasm atomo-plugin; do
  if cargo tree -p "$crate" --edges normal --prefix none 2>/dev/null | grep -qE '^(tauri|wry|tao) '; then
    echo "✗ $crate depends on Tauri"
    status=1
  fi
done
[ $status -eq 0 ] && echo "✓ kernel and plugins are Tauri-free"
exit $status
