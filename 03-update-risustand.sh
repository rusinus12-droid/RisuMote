#!/usr/bin/env sh
# RisuStand updater launcher (macOS / Linux). Stop the relay server before running.
cd "$(dirname "$0")" || exit 1
if [ ! -f "./risustand" ]; then
  echo "[ERROR] ./risustand not found in $(pwd)"
  exit 1
fi
chmod +x ./risustand 2>/dev/null || true
echo "======================================================"
echo "  RisuStand Updater"
echo "  * Stop the relay server window first."
echo "======================================================"
./risustand update --apply "$@"
