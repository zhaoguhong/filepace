#!/bin/bash
# Package the already-built release executable. No installed app is touched.
set -euo pipefail
cd "$(dirname "$0")/.."
target="${CARGO_TARGET_DIR:-target}/release"
bundle="$target/bundle"
binary="$target/filepace"
test -x "$binary" || { echo "Run cargo build --locked --release first." >&2; exit 1; }
version="$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml | head -1)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?$ ]] || exit 1
numeric="${version%%[-+]*}"
case "$(lipo -archs "$binary")" in
    arm64) arch=aarch64 ;;
    x86_64) arch=x64 ;;
    "x86_64 arm64"|"arm64 x86_64") arch=universal ;;
    *) echo "Unexpected architecture" >&2; exit 1 ;;
esac
mkdir -p "$bundle"
bundle="$(cd "$bundle" && pwd -P)"
stage="$(mktemp -d "$bundle/.filepace.XXXXXXXX")"
mounted=false
cleanup() {
    if [[ "$mounted" == true ]]; then
        hdiutil detach -quiet "$stage/mount" || return 1
    fi
    rm -rf "$stage"
}
trap cleanup EXIT
app="$stage/image/Filepace.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "$binary" "$app/Contents/MacOS/filepace"
install -m 644 icons/icon.icns "$app/Contents/Resources/Filepace.icns"
install -m 644 LICENSE "$app/Contents/Resources/LICENSE.txt"
install -m 644 NOTICE "$app/Contents/Resources/NOTICE.txt"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>app.filepace.native</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleName</key><string>Filepace</string>
<key>CFBundleExecutable</key><string>filepace</string>
<key>CFBundleIconFile</key><string>Filepace.icns</string>
<key>CFBundleShortVersionString</key><string>$numeric</string>
<key>CFBundleVersion</key><string>$numeric</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAppleEventsUsageDescription</key><string>Filepace 使用 Finder 读取受限的废纸篓项目、将所选文件移到废纸篓或查看系统简介。</string>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
ln -s /Applications "$stage/image/Applications"
dmg="Filepace_${version}_${arch}.dmg"
hdiutil create -quiet -volname Filepace -srcfolder "$stage/image" -format UDZO "$stage/$dmg"
hdiutil verify -quiet "$stage/$dmg"
mkdir "$stage/mount"
hdiutil attach -readonly -nobrowse -quiet -mountpoint "$stage/mount" "$stage/$dmg"
mounted=true
installed="$stage/mount/Filepace.app"
codesign --verify --deep --strict "$installed"
cmp "$app/Contents/MacOS/filepace" "$installed/Contents/MacOS/filepace"
cmp LICENSE "$installed/Contents/Resources/LICENSE.txt"
cmp NOTICE "$installed/Contents/Resources/NOTICE.txt"
[[ "$(readlink "$stage/mount/Applications")" == /Applications ]]
hdiutil detach -quiet "$stage/mount"
mounted=false
if [[ -e "$bundle/Filepace.app" ]]; then
    mv "$bundle/Filepace.app" "$stage/previous.app"
fi
mv "$app" "$bundle/Filepace.app"
mv "$stage/$dmg" "$bundle/$dmg"
shasum -a 256 "$bundle/$dmg"
# Keep the lowercase executable path for restarts by 0.14 on case-sensitive volumes.
if [[ "$version" == "$numeric" && "$arch" == aarch64 ]]; then
    COPYFILE_DISABLE=1 tar -C "$bundle" -czf "$bundle/Filepace.app.tar.gz" Filepace.app
    shasum -a 256 "$bundle/Filepace.app.tar.gz"
fi
