#!/usr/bin/env bash
set -euo pipefail
system=${1:?usage: fetch-resources.sh linux|windows <resources> [cache]}
resources=${2:?usage: fetch-resources.sh linux|windows <resources> [cache]}
cache=${3:-$HOME/.cache/perry-resources}
here=$(cd "$(dirname "$0")" && pwd)
pdfium_fetch=${PERRY_FETCH_PDFIUM:-$here/../../crates/perry-platform/live/fetch-pdfium.sh}
mkdir -p "$resources/pdfium" "$resources/CuaDriver/bin" "$cache"

library=$(bash "$pdfium_fetch" "$system" "$cache/pdfium-$system")
case $system in
linux) cp "$library/libpdfium.so" "$resources/pdfium/" ;;
windows) cp "$library/pdfium.dll" "$resources/pdfium/" ;;
esac

version=0.82.1
case $system in
linux)
    asset=cua-driver-rs-$version-linux-x86_64.tar.gz
    archive_sha=f1910b916961ae1838e0ad68b04476cc0e011d64d874dd52a9084f201a13ecac
    binaries=("cua-driver 31707c7036073d50bb5dd31d3b3a3f2067aabf6847d0befe695f6f7dc7faac9f")
    ;;
windows)
    asset=cua-driver-rs-$version-windows-x86_64.zip
    archive_sha=3c5741ef99ad6c07d98cb4771babe77e0eff175fd32af9660fe980117937d202
    binaries=("cua-driver.exe ce5be93497ad92237f498353d86e055f5b4ffe8e19e0f61d85c25346d644b743"
              "cua-driver-uia.exe 11c777d557762c85c91c1f5f4e701e9d491e0571dfd2ccfd1e2194e43c4b8aa3")
    ;;
*) echo "unknown system: $system" >&2; exit 2 ;;
esac
archive=$cache/$asset
if [ "$(sha256sum "$archive" 2>/dev/null | cut -d' ' -f1)" != "$archive_sha" ]; then
    curl -sSfL -o "$archive" "https://github.com/trycua/cua/releases/download/cua-driver-rs-v$version/$asset"
    actual=$(sha256sum "$archive" | cut -d' ' -f1)
    [ "$actual" = "$archive_sha" ] || { echo "cua-driver download has SHA-256 $actual, expected $archive_sha" >&2; rm -f "$archive"; exit 1; }
fi
unpacked=$(mktemp -d)
trap 'rm -rf "$unpacked"' EXIT
case $asset in
*.zip) unzip -q "$archive" -d "$unpacked" ;;
*) tar -xzf "$archive" -C "$unpacked" ;;
esac
for entry in "${binaries[@]}"; do
    name=${entry% *}
    sha=${entry#* }
    found=$(find "$unpacked" -type f -name "$name" | head -1)
    [ -n "$found" ] || { echo "$asset has no $name" >&2; exit 1; }
    actual=$(sha256sum "$found" | cut -d' ' -f1)
    [ "$actual" = "$sha" ] || { echo "$name has SHA-256 $actual, expected $sha" >&2; exit 1; }
    install -m 0755 "$found" "$resources/CuaDriver/bin/$name"
done
cat > "$resources/CuaDriver/capabilities.yaml" <<'YAML'
version: 3
expires_after: 8h
idle_timeout: 30m

allow:
  tools:
    - check_permissions
    - start_session
    - end_session
    - list_windows
    - get_window_state
    - click
    - right_click
    - double_click
    - scroll
    - type_text
    - press_key
    - hotkey
    - drag
    - set_value
    - run_steps

resources:
  desktop:
    display: true
YAML

rm -rf "$resources/LocalEngine"
echo "$resources"
