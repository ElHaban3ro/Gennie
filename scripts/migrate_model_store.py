#!/usr/bin/env python3
"""Copia los modelos locales a una caché de usuario compartida, sin borrar el origen."""

import hashlib
import os
from pathlib import Path
import subprocess


HOME = Path.home()
SHARED = HOME / "Library/Application Support/AIModels"
GENNIE = HOME / "Library/Application Support/soc"
NEMOTRON = "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf"
NEMOTRON_SHA256 = "b94545b313b3223fda7b2857a52681da813935c2127643d1e9ff0c23d988089c"


def clone_missing(source: Path, target: Path) -> None:
    if source.is_symlink():
        if target.is_symlink() and os.readlink(target) == os.readlink(source):
            return
        if target.exists() or target.is_symlink():
            raise RuntimeError(f"Conflicto en destino: {target}")
        target.parent.mkdir(parents=True, exist_ok=True)
        target.symlink_to(os.readlink(source))
    elif source.is_dir():
        if not target.exists():
            target.parent.mkdir(parents=True, exist_ok=True)
            subprocess.run(["cp", "-cR", str(source), str(target)], check=True)
        else:
            if not target.is_dir():
                raise RuntimeError(f"Conflicto en destino: {target}")
            for child in source.iterdir():
                clone_missing(child, target / child.name)
    elif source.is_file():
        if target.exists():
            if target.stat().st_size != source.stat().st_size or sha256(target) != sha256(source):
                raise RuntimeError(f"Conflicto en destino: {target}")
            return
        target.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["cp", "-cp", str(source), str(target)], check=True)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def main() -> None:
    old_gguf = GENNIE / "models" / NEMOTRON
    new_gguf = SHARED / "gguf" / NEMOTRON
    if old_gguf.is_file():
        if sha256(old_gguf) != NEMOTRON_SHA256:
            raise RuntimeError("El Nemotron original no supera SHA-256")
        clone_missing(old_gguf, new_gguf)
        if sha256(new_gguf) != NEMOTRON_SHA256:
            raise RuntimeError("El Nemotron compartido no supera SHA-256")
        old_marker = old_gguf.with_suffix(".sha256")
        if old_marker.is_file():
            clone_missing(old_marker, new_gguf.with_suffix(".sha256"))
        print(f"Nemotron: {new_gguf}")

    tts_cache = GENNIE / "tts/hf"
    if tts_cache.is_dir():
        clone_missing(tts_cache, SHARED / "huggingface")

    print(f"Caché Hugging Face compartida: {SHARED / 'huggingface'}")


if __name__ == "__main__":
    main()
