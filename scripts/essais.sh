#!/usr/bin/env bash
# Essais de bout en bout : scripts/essais.sh [e2e|ui] [options de pytest]
# Demande root et une machine jetable : le banc crée des réseaux et des montages.
set -euo pipefail
cd "$(dirname "$0")/.."
suite=${1:-e2e}
[ $# -gt 0 ] && shift
exec python3 -m pytest -q -p no:cacheprovider "tests/$suite" "$@"
