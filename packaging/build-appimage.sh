#!/usr/bin/env bash
# Builds dist/NodeSound-<version>-x86_64.AppImage with FFmpeg inside, its .zsync
# file for updates, and dist/bundled-packages.txt listing what was taken from the
# system.
# Meant for Ubuntu 24.04: the result needs a glibc at least as recent as the
# build system's. Run from anywhere in the repository.
set -euo pipefail

cd "$(dirname "$0")/.."

# Downloaded tools are pinned and checked before being run.
LINUXDEPLOY_URL=https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
LINUXDEPLOY_SHA256=c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
RUNTIME_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

fetch() { # url sha256 file
    [ -f "$3" ] || curl --fail --silent --show-error --location --output "$3" "$1"
    echo "$2  $3" | sha256sum --check --quiet
    chmod +x "$3"
}

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
metainfo=packaging/io.github.philouvb_oss.NodeSound.metainfo.xml
grep -q "<release version=\"$version\"" "$metainfo" ||
    { echo "$metainfo has no line for version $version" >&2; exit 1; }
# Where update tools look for the next version. It is written in the AppImage:
# the names of the published files must keep matching it.
update="gh-releases-zsync|philouvb-oss|NodeSound|latest|NodeSound-*-x86_64.AppImage.zsync"
appimage="NodeSound-$version-x86_64.AppImage"
tools=target/appimage-tools
appdir=target/AppDir
mkdir -p "$tools" dist
rm -rf "$appdir"
fetch "$LINUXDEPLOY_URL" "$LINUXDEPLOY_SHA256" "$tools/linuxdeploy"
fetch "$RUNTIME_URL" "$RUNTIME_SHA256" "$tools/runtime"

cargo build --release --locked -p ns-app

# Loaded at run time under X11, and not installed everywhere.
extra=$(ldconfig -p | awk '/libxkbcommon-x11\.so\.0 .*x86-64/ { print $NF; exit }')

install -Dm644 LICENSE "$appdir/usr/share/doc/nodesound/LICENSE"
install -Dm644 "$metainfo" "$appdir/usr/share/metainfo/$(basename "$metainfo")"
install -Dm644 packaging/nodesound-mime.xml "$appdir/usr/share/mime/packages/nodesound.xml"
# Runs without FUSE, as in CI containers. Not stripped: the reports of the error
# log need the names of the functions. Ubuntu strips its own libraries.
APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 \
    LDAI_RUNTIME_FILE="$PWD/$tools/runtime" \
    LDAI_OUTPUT="dist/$appimage" \
    LDAI_UPDATE_INFORMATION="$update" \
    "$tools/linuxdeploy" \
    --appdir "$appdir" \
    --executable target/release/nodesound \
    ${extra:+--library "$extra"} \
    --desktop-file packaging/nodesound.desktop \
    --icon-file packaging/nodesound.svg \
    --output appimage
# Written in the current folder.
mv "$appimage.zsync" dist/
test "$(dist/"$appimage" --appimage-updateinformation)" = "$update"

# The exact versions, to find the matching sources (GPL).
for library in "$appdir"/usr/lib/*.so*; do
    dpkg -S "*/$(basename "$library")" 2>/dev/null | head -n 1 | cut -d: -f1
done | sort -u | xargs dpkg-query -W -f '${source:Package} ${source:Version}\n' |
    sort -u >dist/bundled-packages.txt
