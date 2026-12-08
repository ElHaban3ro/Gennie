#!/usr/bin/env bash
# Preparación explícita: no abre micrófono ni inicia Codex.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
live_env="$HOME/Library/Application Support/soc/live/.venv"
python3 -m venv "$live_env"
"$live_env/bin/python" -m pip install --only-binary=:all: -r "$root/apps/live/python/live-requirements.txt"
"$live_env/bin/python" -c 'import aiortc, av, numpy, sounddevice'
