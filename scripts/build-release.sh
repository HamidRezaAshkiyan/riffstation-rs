#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

cd "$ROOT_DIR"
if [ ! -d "node_modules" ]; then
  npm install
fi

echo "Running frontend typecheck & build..."
npm run build

echo "Running Rust DSP & analysis test suite..."
(cd src-tauri && cargo test)

echo "Building native Riffstation-rs desktop bundles..."
npm run tauri:build "$@"
