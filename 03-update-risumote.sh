#!/usr/bin/env sh
# RisuMote updater launcher (macOS / Linux). Stop the relay server before running.
cd "$(dirname "$0")" || exit 1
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
echo "======================================================"
echo "  RisuMote Updater"
echo "  * Stop the relay server window first."
echo "======================================================"
"$RISU_BIN" update --apply "$@"
