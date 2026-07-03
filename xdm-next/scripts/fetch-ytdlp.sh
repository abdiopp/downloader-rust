#!/usr/bin/env bash
# Fetch the standalone yt-dlp binary into the Tauri app's bundled binaries dir.
# XDM Next uses yt-dlp (+ ffmpeg) to download & mux videos from streaming sites.
set -euo pipefail

DEST_DIR="$(cd "$(dirname "$0")/.." && pwd)/desktop/src-tauri/binaries"
mkdir -p "$DEST_DIR"

BASE="https://github.com/yt-dlp/yt-dlp/releases/latest/download"
OS="$(uname -s)"

case "$OS" in
  Darwin) ASSET="yt-dlp_macos"; OUT="yt-dlp" ;;
  Linux)  ASSET="yt-dlp_linux"; OUT="yt-dlp" ;;
  MINGW*|MSYS*|CYGWIN*) ASSET="yt-dlp.exe"; OUT="yt-dlp.exe" ;;
  *) echo "Unsupported OS: $OS" >&2; exit 1 ;;
esac

echo "Downloading $ASSET -> $DEST_DIR/$OUT"
curl -fL --retry 3 -o "$DEST_DIR/$OUT" "$BASE/$ASSET"
chmod +x "$DEST_DIR/$OUT" 2>/dev/null || true
"$DEST_DIR/$OUT" --version && echo "yt-dlp ready."
