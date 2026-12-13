#!/usr/bin/env bash
# Download the Piper voices Jarvis ships with into <dest>/<lang>/ and copy
# espeak-ng-data from the espeak-rs-sys build output into <dest>/.
#
# usage: fetch-tts-voices.sh <dest> <cargo target profile dir, e.g. target/release>
#
# Voices (all from https://huggingface.co/rhasspy/piper-voices):
#   ru  ru_RU-denis-medium           dataset CC0
#   ua  uk_UA-ukrainian_tts-medium   dataset CC0 (3 speakers)
#   en  en_US-ryan-medium            dataset CC BY-NC-SA 4.0
set -euo pipefail

dest="$1"
profile_dir="$2"
base="https://huggingface.co/rhasspy/piper-voices/resolve/main"

voices=(
  "ru ru/ru_RU/denis/medium/ru_RU-denis-medium"
  "ua uk/uk_UA/ukrainian_tts/medium/uk_UA-ukrainian_tts-medium"
  "en en/en_US/ryan/medium/en_US-ryan-medium"
)

for v in "${voices[@]}"; do
  read -r lang path <<<"$v"
  name="$(basename "$path")"
  mkdir -p "$dest/$lang"
  for ext in onnx onnx.json; do
    file="$dest/$lang/$name.$ext"
    if [ ! -s "$file" ]; then
      echo "downloading $name.$ext"
      # download to a temp file so an interrupted transfer never looks complete
      curl -fsSL --retry 4 --retry-delay 5 -o "$file.part" "$base/$path.$ext" || { rm -f "$file.part"; exit 1; }
      mv "$file.part" "$file"
    fi
  done
  curl -fsSL --retry 4 -o "$dest/$lang/MODEL_CARD.txt" "$base/$(dirname "$path")/MODEL_CARD" || true
done

# espeak-ng-data is generated while building espeak-rs-sys
# (build/espeak-rs-sys-<hash>/out, or build/espeak-rs-sys/<hash>/out on newer Cargo)
data="$(find "$profile_dir/build" -maxdepth 6 -type d -path '*espeak-rs-sys*/out/share/espeak-ng-data' 2>/dev/null | head -n1 || true)"
if [ -z "$data" ]; then
  echo "espeak-ng-data not found under $profile_dir/build" >&2
  exit 1
fi
rm -rf "$dest/espeak-ng-data"
cp -r "$data" "$dest/espeak-ng-data"

du -sh "$dest"/*
