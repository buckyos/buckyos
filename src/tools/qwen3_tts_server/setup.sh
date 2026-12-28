#!/usr/bin/env bash
# Set up the Qwen3-TTS local server: a Python 3.12 venv with CPU torch and the
# pinned dependencies, plus local copies of the model weights. After this
# script finishes, running the server needs no network access.
#
# Usage: setup.sh [VENV_DIR] [MODELS_DIR]
#   VENV_DIR    default $HOME/.local/share/qwen3-tts/venv
#   MODELS_DIR  default $HOME/.local/share/qwen3-tts
# Environment:
#   QWEN_TTS_MODELS  space-separated HF repos to download
#                    (default "Qwen/Qwen3-TTS-12Hz-1.7B-Base"; add
#                    "Qwen/Qwen3-TTS-12Hz-0.6B-Base" for low-end machines)
#   UV               uv binary (default: uv on PATH, else ~/.local/bin/uv)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VENV_DIR="${1:-$HOME/.local/share/qwen3-tts/venv}"
MODELS_DIR="${2:-$HOME/.local/share/qwen3-tts}"
MODELS="${QWEN_TTS_MODELS:-Qwen/Qwen3-TTS-12Hz-1.7B-Base}"

UV="${UV:-$(command -v uv || true)}"
[ -n "$UV" ] || UV="$HOME/.local/bin/uv"
[ -x "$UV" ] || { echo "uv not found; install it from https://docs.astral.sh/uv/" >&2; exit 1; }

# Pinned snapshot revisions (so a re-run downloads the same weights).
revision_for() {
    case "$1" in
        Qwen/Qwen3-TTS-12Hz-1.7B-Base) echo fd4b254389122332181a7c3db7f27e918eec64e3 ;;
        Qwen/Qwen3-TTS-12Hz-0.6B-Base) echo 5d83992436eae1d760afd27aff78a71d676296fc ;;
        *) echo main ;;
    esac
}

echo "==> venv: $VENV_DIR (Python 3.12)"
"$UV" venv --python 3.12 --allow-existing "$VENV_DIR"
PY="$VENV_DIR/bin/python"

echo "==> installing pinned dependencies (CPU torch)"
# sync = exactly the lock, no dependency resolution (keeps gradio etc. out).
"$UV" pip sync --python "$PY" \
    --index-url https://pypi.org/simple \
    --extra-index-url https://download.pytorch.org/whl/cpu \
    --index-strategy unsafe-best-match \
    "$SCRIPT_DIR/requirements.txt"

"$PY" -I -B -c 'import sys; sys.path.insert(0, sys.argv[1]); import server; server.block_unused_qwen_tts_imports()
import torch, qwen_tts, fastapi, uvicorn, safetensors, multipart; print("import check ok: torch", torch.__version__)' "$SCRIPT_DIR" 2>/dev/null | tail -n 1

mkdir -p "$MODELS_DIR"
for repo in $MODELS; do
    dest="$MODELS_DIR/${repo##*/}"
    rev="$(revision_for "$repo")"
    echo "==> downloading $repo@$rev -> $dest"
    "$VENV_DIR/bin/hf" download "$repo" --revision "$rev" --local-dir "$dest" >/dev/null
    [ -f "$dest/speech_tokenizer/model.safetensors" ] || { echo "missing $dest/speech_tokenizer" >&2; exit 1; }
done

if [ ! -x /usr/bin/ffmpeg ] && ! command -v ffmpeg >/dev/null; then
    echo "note: ffmpeg not found; registration will only accept wav/flac/ogg/mp3 (install ffmpeg for m4a/webm)"
fi

first="${MODELS%% *}"
cat <<EOF

Done. Start the server with, e.g.:
  QWEN_TTS_API_KEY=<key> $PY $SCRIPT_DIR/server.py \\
      --model-path $MODELS_DIR/${first##*/} \\
      --voices-dir $MODELS_DIR/qwen3-tts-voices
EOF
