#!/usr/bin/env bash
# Compila el ejecutable de distribución de Gennie.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
exec cargo build --release --locked "$@"
