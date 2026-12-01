#!/usr/bin/env bash
# Compile des binaires pour plusieurs plateformes depuis Linux (nécessite Docker + "cargo install cross").
# Résultat dans ./dist
set -euo pipefail
cd "$(dirname "$0")/.."

TARGETS=(
  "x86_64-unknown-linux-musl"          # Linux 64 bits (PC, serveurs)
  "aarch64-unknown-linux-musl"         # Raspberry Pi 3/4/5 en OS 64 bits, serveurs ARM
  "armv7-unknown-linux-musleabihf"     # Raspberry Pi 2/3/4/5 en OS 32 bits
  "arm-unknown-linux-musleabihf"       # Raspberry Pi Zero / 1
  "i686-unknown-linux-musl"            # Linux 32 bits
  "x86_64-pc-windows-gnu"              # Windows 64 bits
)

command -v cross >/dev/null || { echo "Installe cross : cargo install cross --locked"; exit 1; }
mkdir -p dist
for t in "${TARGETS[@]}"; do
  echo "==> $t"
  cross build --release --target "$t"
  ext=""; [[ "$t" == *windows* ]] && ext=".exe"
  cp "target/$t/release/graphql-api$ext" "dist/graphql-api-$t$ext"
done
echo "Terminé : $(ls dist | wc -l) binaire(s) dans ./dist"
