#!/usr/bin/env bash
set -e
cd "$(dirname "$0")"

echo "======================================================"
echo "  RisuStand Remote Relay Launcher (macOS / Linux)"
echo "======================================================"

if [ ! -f "./risustand" ]; then
  echo "[ERROR] ./risustand binary was not found in $(pwd)"
  exit 1
fi
chmod +x ./risustand 2>/dev/null || true

TS_IP=""
if command -v tailscale >/dev/null 2>&1; then
  TS_IP="$(tailscale ip -4 2>/dev/null | head -n 1 || true)"
fi
if [ -n "$TS_IP" ]; then
  echo "  Tailscale IP   : ${TS_IP}"
fi

./risustand serve "$@"
