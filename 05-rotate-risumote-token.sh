#!/usr/bin/env bash
set -e
cd "$(dirname "$0")"

RISU_BIN=""
if [ -f "./risumote" ]; then
  RISU_BIN="./risumote"
elif [ -f "./target/release/risumote" ]; then
  RISU_BIN="./target/release/risumote"
elif [ -f "./target/debug/risumote" ]; then
  RISU_BIN="./target/debug/risumote"
fi

if [ -z "$RISU_BIN" ]; then
  echo "[ERROR] ./risumote not found in $(pwd)"
  exit 1
fi
chmod +x "$RISU_BIN" 2>/dev/null || true

"$RISU_BIN" admin token "$@"
