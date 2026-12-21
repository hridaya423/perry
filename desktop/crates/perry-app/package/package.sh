#!/usr/bin/env bash
set -euo pipefail
usage="usage: package.sh linux|windows <release-dir> <out-dir> <cache-dir>"
system=${1:?$usage}
release=${2:?$usage}
out=${3:?$usage}
cache=${4:?$usage}
here=$(cd "$(dirname "$0")" && pwd)
app=$(dirname "$here")
desktop=$(cd "$app/../.." && pwd)
version=$(sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' "$app/tauri.conf.json" | head -1)
binaries=(perry perry-pdf-text perry-voice-helper perry-speech perry-mcp)
exe=
[ "$system" = windows ] && exe=.exe
description="An assistant that sees your screen and works in your apps"

# Fails the release unless the .deb brings the tray library and registers sign-in links.
check_deb() {
    local deb=$1 depends tree entry
    depends=$(dpkg-deb -f "$deb" Depends)
    case ", $depends," in *", libayatana-appindicator3-1,"*) ;; *)
        echo "package.sh: $deb does not depend on libayatana-appindicator3-1, so Perry would have no tray icon" >&2
        return 1 ;;
    esac
    case ", $depends," in *", libappindicator3-1,"*)
        echo "package.sh: $deb depends on libappindicator3-1, which Ubuntu 24.04 does not ship" >&2
        return 1 ;;
    esac
    tree=$(mktemp -d)
    dpkg-deb -x "$deb" "$tree"
    for entry in 'Exec=[^ ]*perry %u' 'Icon=perry' "Comment=$description" 'MimeType=x-scheme-handler/dev\.perry\.perry;' \
        'StartupWMClass=perry'; do
        if ! grep -qx "$entry" "$tree"/usr/share/applications/*.desktop; then
            echo "package.sh: the desktop entry in $deb has no line matching $entry" >&2
            rm -rf "$tree"
            return 1
        fi
    done
    rm -rf "$tree"
}

stage=$cache/stage-$system
rm -rf "$stage" "$out"
mkdir -p "$stage" "$out"
for name in "${binaries[@]}"; do
    install -m 0755 "$release/$name$exe" "$stage/$name$exe"
done
[ "$system" = linux ] && strip --strip-unneeded "${binaries[@]/#/$stage/}"
find "$release" -maxdepth 1 -type f \( -name '*.so' -o -name '*.so.*' -o -name '*.dll' \) -exec cp {} "$stage/" \;
PERRY_FETCH_PDFIUM=$desktop/crates/perry-platform/live/fetch-pdfium.sh \
    bash "$desktop/ui/lab/fetch-resources.sh" "$system" "$stage/resources" "$cache/downloads" > /dev/null
echo "== $system: staged $(du -sh "$stage" | cut -f1) in $stage"
ls -la "$stage" | sed 's/^/   /'

case $system in
linux)
    root=$cache/deb
    rm -rf "$root"
    mkdir -p "$root/DEBIAN" "$root/opt/perry" "$root/usr/bin" "$root/usr/share/applications" "$root/usr/share/icons/hicolor/512x512/apps"
    cp -a "$stage/." "$root/opt/perry/"
    ln -s /opt/perry/perry "$root/usr/bin/perry"
    cp "$app/icons/icon.png" "$root/usr/share/icons/hicolor/512x512/apps/perry.png"
    sed -e 's|{{name}}|Perry|' -e "s|{{comment}}|$description|" -e 's|{{exec}}|/opt/perry/perry|' \
        -e 's|{{icon}}|perry|' -e 's|{{categories}}|Utility;|' "$here/perry.desktop.hbs" > "$root/usr/share/applications/perry.desktop"
    cat > "$root/DEBIAN/control" <<EOF
Package: perry
Version: $version
Architecture: amd64
Maintainer: Perry
Installed-Size: $(du -sk "$root/opt" | cut -f1)
Depends: libwebkit2gtk-4.1-0, libgtk-3-0 | libgtk-3-0t64, libasound2 | libasound2t64, libayatana-appindicator3-1, xdg-utils
Recommends: libvulkan1
Section: utils
Priority: optional
Description: Perry, an assistant that sees your screen and works in your apps
 Perry lives at the top of your screen. Talk or type to it to get answers about
 what is on screen, run tasks in your apps with your approval, follow guided
 steps, and dictate into any text field.
EOF
    package=$out/perry_${version}_amd64.deb
    fakeroot dpkg-deb --build --root-owner-group -Zxz "$root" "$package" > /dev/null
    dpkg-deb --info "$package" | sed 's/^/   /'
    check_deb "$package"
    ;;
windows)
    pack_id=PerryApp
    data_folder=$(awk '/var_os\("LOCALAPPDATA"\)/{f=1} f&&/^[[:space:]]*\.join\("[^"]+"\)[[:space:]]*$/{match($0,/"[^"]+"/); print substr($0,RSTART+1,RLENGTH-2); exit}' \
        "$desktop/crates/perry-brain/src/mcp/server.rs")
    if [ -z "$data_folder" ]; then
        echo "package.sh: could not read the Windows data folder from perry-brain socket_auth::support_directory" >&2
        exit 1
    fi
    install_root=$(printf '%s' "%LOCALAPPDATA%/$pack_id" | tr '[:upper:]' '[:lower:]')
    data_root=$(printf '%s' "%LOCALAPPDATA%/$data_folder" | tr '[:upper:]' '[:lower:]')
    case "$data_root/" in "$install_root/"*)
        echo "package.sh: the Velopack install root $install_root equals or contains the data root $data_root; Velopack's uninstall would delete the person's data" >&2
        exit 1 ;;
    esac
    case "$install_root/" in "$data_root/"*)
        echo "package.sh: the Velopack install root $install_root is inside the data root $data_root" >&2
        exit 1 ;;
    esac
    vpk=${PERRY_VPK:?PERRY_VPK names the vpk executable}
    "$vpk" pack --packId "$pack_id" --packVersion "$version" --packTitle Perry --packAuthors Perry --shortcuts StartMenuRoot \
        --runtime win-x64 --packDir "$(cygpath -w "$stage")" --mainExe perry.exe --icon "$(cygpath -w "$app/icons/icon.ico")" \
        --outputDir "$(cygpath -w "$out")"
    ;;
*)
    echo "unknown system: $system" >&2
    exit 2
    ;;
esac
if [ "$system" = linux ]; then
    tauri_version=2.12.4
    tauri=$cache/tauri-$tauri_version/cargo-tauri
    if [ ! -x "$tauri" ]; then
        mkdir -p "$(dirname "$tauri")"
        curl -fsSL "https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v$tauri_version/cargo-tauri-x86_64-unknown-linux-gnu.tgz" | tar -xz -C "$(dirname "$tauri")"
    fi
    resources=
    for entry in "$stage"/*; do
        name=$(basename "$entry")
        [ "$name" = perry ] && continue
        if [ -d "$entry" ]; then
            resources+="${resources:+, }\"$entry/\": \"$name/\""
        else
            resources+="${resources:+, }\"$entry\": \"$name\""
        fi
    done
    strip --strip-unneeded "$release/perry"
    config=$cache/tauri-bundle-linux.json
    cat > "$config" <<JSON
{
  "bundle": {
    "active": true,
    "publisher": "Perry",
    "category": "Utility",
    "shortDescription": "$description",
    "longDescription": "Perry lives at the top of your screen. Talk or type to it to get answers about what is on screen, run tasks in your apps with your approval, follow guided steps, and dictate into any text field.",
    "resources": { $resources },
    "linux": {
      "deb": {
        "depends": ["libasound2 | libasound2t64", "xdg-utils"],
        "recommends": ["libvulkan1"],
        "desktopTemplate": "$here/perry.desktop.hbs"
      }
    }
  }
}
JSON
    echo "== linux: tauri bundle $tauri_version (deb, appimage) with $config"
    (cd "$app" && LD_LIBRARY_PATH="$stage" APPIMAGE_EXTRACT_AND_RUN=1 "$tauri" bundle --config "$config" --bundles deb,appimage)
    for bundle in "$release"/bundle/deb/*.deb "$release"/bundle/appimage/*.AppImage; do
        if [ -f "$bundle" ]; then cp "$bundle" "$out/tauri-$(basename "$bundle")"; fi
    done
    for deb in "$out"/tauri-*.deb; do
        check_deb "$deb"
    done
fi
echo "== $system: packages in $out"
du -sh "$out"/* | sed 's/^/   /'
