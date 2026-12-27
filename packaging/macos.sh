#!/bin/bash
# Package the already-built release executable. No installed app is touched.
set -euo pipefail
trap 'printf "macOS packaging failed on line %s (exit %s)\n  %s\n" "$LINENO" "$?" "$BASH_COMMAND" >&2' ERR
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
        hdiutil detach "$stage/mount" || return 1
    fi
    rm -rf "$stage"
}
trap cleanup EXIT

# DiskImages can briefly hold a device after creating or reading a DMG.
# Retry a busy create/detach or an explicit transient verification error.
retry_busy_image_operation() {
    local delay output status unavailable detail
    for delay in 1 2 0; do
        if output="$(LC_ALL=C hdiutil "$@" 2>&1)"; then
            if [[ "$1" == verify ]]; then printf '%s\n' "$output"; fi
            return 0
        else
            status=$?
        fi
        printf 'hdiutil %s (%s) failed with exit %s\n%s\n' "$1" "$arch" "$status" "$output" >&2
        if [[ "$delay" == 0 ]]; then return "$status"; fi
        if [[ "$1" == verify ]]; then
            # Never retry a checksum mismatch or other verification failure.
            unavailable="hdiutil: verify failed - Resource temporarily unavailable"
            detail="hdiutil: verify: unable to recognize \"$2\" as a disk image. (Resource temporarily unavailable)"
            if [[ "$output" != "$unavailable" && "$output" != "$detail"$'\n'"$unavailable" ]]; then
                return "$status"
            fi
        elif [[ "$output" != *"Resource busy"* ]]; then
            return "$status"
        fi
        echo "Retrying hdiutil $1 in ${delay}s" >&2
        sleep "$delay"
    done
}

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
# The automatic size can run out of space while copying the Universal binary
# into the image. Count logical bytes even on a compressed or cloned volume,
# then reserve room for the filesystem and temporary allocation during copy.
payload_mib="$(du -Asm "$stage/image" | awk '{print $1}')"
image_mib=$((payload_mib + 64))
echo "Creating $dmg with $payload_mib MiB of files in a $image_mib MiB image"
df -h "$stage"
# Only the private staging directory can contain a partial image from a prior attempt.
retry_busy_image_operation create -ov -size "${image_mib}m" -volname Filepace \
    -srcfolder "$stage/image" -format UDZO "$stage/$dmg"
retry_busy_image_operation verify "$stage/$dmg"
mkdir "$stage/mount"
hdiutil attach -readonly -nobrowse -mountpoint "$stage/mount" "$stage/$dmg"
mounted=true
installed="$stage/mount/Filepace.app"
codesign --verify --deep --strict "$installed"
cmp "$app/Contents/MacOS/filepace" "$installed/Contents/MacOS/filepace"
cmp LICENSE "$installed/Contents/Resources/LICENSE.txt"
cmp NOTICE "$installed/Contents/Resources/NOTICE.txt"
[[ "$(readlink "$stage/mount/Applications")" == /Applications ]]
retry_busy_image_operation detach "$stage/mount"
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

# Native self-updates carry a complete, signed app without the DMG's
# Applications link. Keep DMGs and the Tauri archive for older clients.
if [[ "$version" == "$numeric" ]]; then
    update="Filepace_${version}_${arch}.app.zip"
    (cd "$bundle" && /usr/bin/zip -q -r -X "$stage/$update" Filepace.app)
    /usr/bin/unzip -qq "$stage/$update" -d "$stage/check"
    codesign --verify --deep --strict "$stage/check/Filepace.app"
    diff -qr "$bundle/Filepace.app" "$stage/check/Filepace.app"
    mv "$stage/$update" "$bundle/$update"
    shasum -a 256 "$bundle/$update"
fi
