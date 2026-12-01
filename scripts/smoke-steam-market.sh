#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: smoke-steam-market.sh [--stattrak]

Check normal AK-47 | Cartel listings with the Rust Steam Market provider.
Pass --stattrak to check the StatTrak variant. The probe reads up to ten
public listing pages with a 30-second deadline. Cargo builds the example first.
EOF
}

case "$#:${1-}" in
  0:|1:--stattrak) ;;
  1:-h|1:--help) usage; exit 0 ;;
  *) usage >&2; exit 2 ;;
esac

repo_root="$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd -- "$repo_root"

# Use the production endpoint and request spacing even under a dev override.
unset STEAM_MARKET_BASE_URL STEAM_MARKET_MIN_REQUEST_INTERVAL_MS
MARKET_PROVIDER=steam exec cargo run --locked --example smoke_steam_market -- "$@"
