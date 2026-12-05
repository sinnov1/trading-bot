#!/bin/sh
# Daily demo run. Reads keys from ~/.trading-bot.env, which should contain:
#   export ETORO_API_KEY=...
#   export ETORO_USER_KEY=...
set -eu
cd "$(dirname "$0")/.."
. "$HOME/.trading-bot.env"
mkdir -p logs
{
  echo "=== $(date) ==="
  ./target/release/trading-bot run
} >> logs/run.log 2>&1
