#!/usr/bin/env bash
set -e
cd "$(dirname "$0")"

echo "======================================================"
echo "  RisuStand Remote Relay Launcher (macOS / Linux)"
echo "======================================================"

RISU_BIN=""
if [ -f "./risustand" ]; then
  RISU_BIN="./risustand"
elif [ -f "./target/release/risustand" ]; then
  RISU_BIN="./target/release/risustand"
elif [ -f "./target/debug/risustand" ]; then
  RISU_BIN="./target/debug/risustand"
fi

if [ -z "$RISU_BIN" ]; then
  echo "[ERROR] ./risustand binary was not found in $(pwd)"
  exit 1
fi
chmod +x "$RISU_BIN" 2>/dev/null || true

TS_IP=""
if command -v tailscale >/dev/null 2>&1; then
  TS_IP="$(tailscale ip -4 2>/dev/null | head -n 1 || true)"
fi
if [ -n "$TS_IP" ]; then
  echo "  Tailscale IP   : ${TS_IP}"
fi

"$RISU_BIN" serve "$@"
