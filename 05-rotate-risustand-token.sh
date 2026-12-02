#!/usr/bin/env bash
set -e
cd "$(dirname "$0")"

if [ ! -f "./risustand" ]; then
  echo "[ERROR] ./risustand not found in $(pwd)"
  exit 1
fi
chmod +x ./risustand 2>/dev/null || true

./risustand admin token "$@"
