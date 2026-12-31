#!/usr/bin/env bash
# Fetch and unpack the TinyASR model pack used by tinydict.
# Default pack: en-ru-uk (English, Russian, Ukrainian) + Silero VAD + tinypar.
# Pinned to HuggingFace repo TelegramMessenger/TinyASR, verified by SHA-256.
set -euo pipefail

DIR="${TINYASR_MODEL_DIR:-$HOME/.local/share/tinyasr/models}"
PACK="${1:-en-ru-uk}"
BASE="https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models"

# sha256 of the compressed (.gz) files
sha_for() {
  case "$1" in
    en-ru-uk.tzf.gz)    echo "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53" ;;
    silero_vad.onnx.gz) echo "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13" ;;
    tinypar.tpar.gz)    echo "cc84c450dd4e4fd84932e09f1e4154cced22ce2026a2e949d26ceeca072a4d50" ;;
    *) echo "" ;;
  esac
}

mkdir -p "$DIR"
cd "$DIR"

fetch() {
  local gz="$1" out="$2" want got
  want="$(sha_for "$gz")"
  if [ -f "$out" ]; then
    echo "ok      $out (already unpacked)"
    return
  fi
  if [ -z "$want" ]; then
    echo "no pinned checksum for $gz; run manually" >&2
    return 0
  fi
  echo "fetch   $gz"
  curl -fsSL --retry 3 -o "$gz" "$BASE/$gz"
  got="$(sha256sum "$gz" | cut -d' ' -f1)"
  if [ "$got" != "$want" ]; then
    echo "checksum mismatch for $gz: got $got, want $want" >&2
    rm -f "$gz"
    exit 1
  fi
  gzip -dc "$gz" > "$out"
  echo "ok      $out"
}

fetch "$PACK.tzf.gz" "$PACK.tzf"
fetch silero_vad.onnx.gz silero_vad.onnx
fetch tinypar.tpar.gz tinypar.tpar

echo "models in $DIR:"
ls -lh "$DIR"
