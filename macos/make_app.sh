#!/bin/bash
# Wraps the built program as REDACTER.app in REDACTER-<version>.dmg (Apple Silicon + Intel).
# Run from the project folder with the two built programs at bin/arm64/redacter and
# bin/x86_64/redacter (the GitHub workflow puts them there).
set -euo pipefail
NAME="REDACTER"; EXE="redacter"
VERSION=$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')
OUT="dist"; APP="$OUT/$NAME.app"
rm -rf "$OUT"; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/$EXE" "bin/arm64/$EXE" "bin/x86_64/$EXE"
chmod +x "$APP/Contents/MacOS/$EXE"
lipo -info "$APP/Contents/MacOS/$EXE"
sed -e "s/VERSION/$VERSION/g" macos/Info.plist > "$APP/Contents/Info.plist"
ICONSET="$OUT/AppIcon.iconset"; mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z $s $s macos/icon_1024.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) macos/icon_1024.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET"
codesign --force --deep --sign - "$APP"
ln -s /Applications "$OUT/Applications"
DMG="$NAME-$VERSION.dmg"
hdiutil create -volname "$NAME $VERSION" -srcfolder "$OUT" -ov -format UDZO "$DMG"
echo "Made $DMG"
