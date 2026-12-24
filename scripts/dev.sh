#!/usr/bin/env bash
# Development mode: Vite dev server (hot reload on http://127.0.0.1:5173)
# with the Rust backend on http://127.0.0.1:5000. Vite proxies /api, /health,
# /favicon, /fonts and /opensearch.xml to the backend.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [ ! -d web/node_modules ]; then
  echo "==> Installing frontend dependencies"
  (cd web && npm install --no-audit --no-fund)
fi

DATA="${BEGARD_DATA:-$ROOT/data}"
mkdir -p "$DATA"
if [ ! -f "$DATA/docs.json" ]; then
  echo "No docs.json in $DATA — seeding the offline demo corpus."
  cargo run --manifest-path Cargo.toml -- seed-demo --data "$DATA"
fi

echo "==> Starting Vite dev server on http://127.0.0.1:5173"
(cd web && npm run dev -- --host 127.0.0.1 --port 5173) &
VITE_PID=$!
trap 'kill "$VITE_PID" 2>/dev/null || true' EXIT INT TERM

echo "==> Starting Begard backend on http://127.0.0.1:5000 (Ctrl-C stops both)"
cargo run --manifest-path Cargo.toml -- serve \
  --addr 127.0.0.1:5000 \
  --data "$DATA" \
  --sorter-agent \
  --search-agent \
  --finder-helper-agent \
  --ai-sort \
  --result-agent \
  "$@"
