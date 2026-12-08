#!/usr/bin/env bash
# Sirve el dashboard web de Gennie o compila el binario de desarrollo.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
if [[ $# -eq 0 ]]; then
  exec cargo run --locked
elif [[ $# -eq 1 && "$1" == '--build-only' ]]; then
  exec cargo build --locked
fi
echo 'Uso: ./scripts/dev.sh [--build-only]' >&2
exit 1
