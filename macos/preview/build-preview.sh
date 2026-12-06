#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# macos/preview/build-preview.sh — build the two Quick Look extensions (ORS.33) and copy them into a built Studio .app BEFORE it is
# signed. Run on the Mac (Xcode command line tools + Rust with the two apple-darwin targets). NOT RUN YET.
#
#   macos/preview/build-preview.sh <Studio.app> <version> [<signing identity>]    # identity "-" = ad hoc
#
# Result: Studio.app/Contents/PlugIns/CadCraftThumbnail.appex and CadCraftPreview.appex. Sign the app afterwards as usual (the
# script signs the two extensions itself when it is given an identity; the app's own signing must come after, with --deep off).
set -eu
APP=$1; VER=$2; ID=${3:--}
HERE=$(cd "$(dirname "$0")" && pwd)
LIB=$HERE/../../cc-preview
OUT=${TMPDIR:-/tmp}/cc-preview-build; rm -rf "$OUT"; mkdir -p "$OUT"
for T in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --release --manifest-path "$LIB/Cargo.toml" --target "$T" --target-dir "$OUT/target" --lib
done
lipo -create "$OUT"/target/aarch64-apple-darwin/release/libcc_preview.a "$OUT"/target/x86_64-apple-darwin/release/libcc_preview.a -output "$OUT/libcc_preview.a"
mkdir -p "$APP/Contents/PlugIns"
build_one () {  # <ExecutableName> <source> <plist>
  X=$APP/Contents/PlugIns/$1.appex; rm -rf "$X"; mkdir -p "$X/Contents/MacOS"
  for A in arm64 x86_64; do
    swiftc -O -parse-as-library -module-name "$1" -target "$A-apple-macos12.0" -application-extension \
      -import-objc-header "$HERE/cc_preview.h" -Xlinker -e -Xlinker _NSExtensionMain \
      "$HERE/Common.swift" "$HERE/$2" -L "$OUT" -lcc_preview \
      -framework QuickLook -framework QuickLookThumbnailing -framework UniformTypeIdentifiers -o "$OUT/$1.$A"
  done
  lipo -create "$OUT/$1.arm64" "$OUT/$1.x86_64" -output "$X/Contents/MacOS/$1"
  sed "s/\$(CC_VERSION)/$VER/g" "$HERE/$3" > "$X/Contents/Info.plist"
  codesign --force --options runtime --timestamp=none --entitlements "$HERE/extension.entitlements" --sign "$ID" "$X"
}
build_one CadCraftThumbnail Thumbnail.swift Thumbnail.Info.plist
build_one CadCraftPreview Preview.swift Preview.Info.plist
echo "ok: extensions in $APP/Contents/PlugIns (sign the app next; Info.plist needs the keys from macos/preview/Studio.PreviewTypes.plist)"
