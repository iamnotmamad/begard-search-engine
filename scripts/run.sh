#!/usr/bin/env bash
# Run the release Begard server with the common local setup.
# Extra arguments are forwarded to `begard serve` (e.g. --no-search-agent).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BIN="${BEGARD_BIN:-$ROOT/target/release/begard}"
if [ ! -x "$BIN" ]; then
  echo "Release binary not found at $BIN" >&2
  echo "Run scripts/build.sh first (or set BEGARD_BIN)." >&2
  exit 1
fi

ADDR="${BEGARD_ADDR:-127.0.0.1:${PORT:-5000}}"
DATA="${BEGARD_DATA:-$ROOT/data}"
mkdir -p "$DATA"

if [ ! -f "$DATA/docs.json" ]; then
  echo "No docs.json in $DATA — seeding the offline demo corpus."
  "$BIN" seed-demo --data "$DATA"
fi

if [ ! -f web/dist/app.js ]; then
  echo "warning: web/dist is missing — run scripts/build.sh to build the SPA." >&2
fi

exec "$BIN" serve \
  --addr "$ADDR" \
  --data "$DATA" \
  --sorter-agent \
  --search-agent \
  --finder-helper-agent \
  --ai-sort \
  --result-agent \
  "$@"
