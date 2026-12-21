#!/usr/bin/env bash
# Fetches the pinned pdfium build for the live PdfText tests and prints the folder that holds the library.
set -euo pipefail

system=${1:?usage: fetch-pdfium.sh windows|linux <folder>}
folder=${2:?usage: fetch-pdfium.sh windows|linux <folder>}
release=chromium%2F8125
case $system in
windows) asset=pdfium-win-x64.tgz sha=9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b library=bin ;;
linux) asset=pdfium-linux-x64.tgz sha=e1c3ce6e270cb5e0c20816b379ad9f2c1309972697c505f508de92bf5e7d6659 library=lib ;;
*) echo "unknown system: $system" >&2; exit 2 ;;
esac

if [ "$(cat "$folder/.sha256" 2>/dev/null)" != "$sha" ]; then
    rm -rf "$folder"
    mkdir -p "$folder"
    curl -sSfL -o "$folder/$asset" "https://github.com/bblanchon/pdfium-binaries/releases/download/$release/$asset"
    actual=$(sha256sum "$folder/$asset" | cut -d' ' -f1)
    if [ "$actual" != "$sha" ]; then
        echo "pdfium download has SHA-256 $actual, expected $sha" >&2
        rm -rf "$folder"
        exit 1
    fi
    tar -xzf "$folder/$asset" -C "$folder"
    rm "$folder/$asset"
    echo "$sha" > "$folder/.sha256"
fi
echo "$folder/$library"
