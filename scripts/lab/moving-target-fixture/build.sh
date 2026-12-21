#!/bin/sh
set -eu
here=$(cd "$(dirname "$0")" && pwd -P)
root=$(cd "$here/../../.." && pwd -P)
sandbox="$root/build/moving-target"
out=${1:-"$sandbox/fixture-$(date +%Y%m%dT%H%M%S)-$$/PerryMovingTarget.app"}
case "$out" in
    *..*) echo "build.sh: refusing a path with '..': $out" >&2; exit 2 ;;
    "$sandbox"/*.app) ;;
    *) echo "build.sh: the fixture must be built to a .app under $sandbox, not $out" >&2; exit 2 ;;
esac
[ ! -e "$out" ] || { echo "build.sh: $out already exists; give it a fresh path" >&2; exit 2; }
mkdir -p "$out/Contents/MacOS"
cat > "$out/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.perry.moving-target</string>
<key>CFBundleName</key><string>PerryMovingTarget</string>
<key>CFBundleExecutable</key><string>PerryMovingTarget</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
</dict></plist>
PLIST
swiftc -O "$here/main.swift" -o "$out/Contents/MacOS/PerryMovingTarget"
codesign -s - "$out"
echo "$out"
