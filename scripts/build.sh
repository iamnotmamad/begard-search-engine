#!/usr/bin/env bash
# Build Begard: React/TypeScript SPA (web) + Rust release binaries.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! command -v cargo >/dev/null 2>&1; then
  echo "error: cargo not found — install Rust from https://rustup.rs" >&2
  exit 1
fi
if ! command -v npm >/dev/null 2>&1; then
  echo "error: npm not found — install Node.js 20+" >&2
  exit 1
fi

echo "==> Building SPA (web)"
(
  cd web
  if [ -f package-lock.json ]; then
    npm ci --no-audit --no-fund || npm install --no-audit --no-fund
  else
    npm install --no-audit --no-fund
  fi
  npm run build
)

echo "==> Building Rust release binaries (begard, begard-tui, begard-bench)"
cargo build --release --manifest-path Cargo.toml

echo
echo "Build complete."
echo "  Server: target/release/begard"
echo "  TUI:    target/release/begard-tui"
echo "  Bench:  target/release/begard-bench"
echo "Run it with: scripts/run.sh"
