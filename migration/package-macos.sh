#!/bin/bash
# WKWebView identifies its persistent store by the macOS bundle identifier.
set -euo pipefail
cd "$(dirname "$0")"
target="${CARGO_TARGET_DIR:-target}/release"
app="$target/Filepace Settings Export.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 644 ../LICENSE "$app/Contents/Resources/LICENSE.txt"
install -m 644 ../NOTICE "$app/Contents/Resources/NOTICE.txt"
install -m 755 "$target/filepace-export" "$app/Contents/MacOS/filepace-export"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>app.filepace.desktop</string>
<key>CFBundleName</key><string>Filepace Settings Export</string>
<key>CFBundleExecutable</key><string>filepace-export</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "已生成 $app"
