#!/usr/bin/env bash
set -e
cd "$(dirname "$0")"

RISU_BIN=""
if [ -f "./risustand" ]; then
  RISU_BIN="./risustand"
elif [ -f "./target/release/risustand" ]; then
  RISU_BIN="./target/release/risustand"
elif [ -f "./target/debug/risustand" ]; then
  RISU_BIN="./target/debug/risustand"
fi

if [ -z "$RISU_BIN" ]; then
  echo "[ERROR] ./risustand not found in $(pwd)"
  exit 1
fi
chmod +x "$RISU_BIN" 2>/dev/null || true

"$RISU_BIN" admin token "$@"
