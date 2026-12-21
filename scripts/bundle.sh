#!/bin/bash
# Build EasyDemo.app from the Rust workspace.
#   scripts/bundle.sh  -> target/release/EasyDemo.app
#
# Uses its own bundle id (com.easydemo.rust) so it never clashes with the App Store build.
# Signs with an Apple Development certificate when there is one, because macOS forgets
# granted permissions after every rebuild of an ad-hoc signed app.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION="$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"(.*)"/\1/')"
BUILD="$(git rev-list --count HEAD 2>/dev/null || echo 1)"

echo "==> Building release binary"
cargo build --release -p easydemo

APP="$ROOT/target/release/EasyDemo.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp target/release/easydemo "$APP/Contents/MacOS/EasyDemo"
sed -e "s/__VERSION__/$VERSION/" -e "s/__BUILD__/$BUILD/" packaging/Info.plist > "$APP/Contents/Info.plist"

echo "==> Building icon"
ICONSET="$(mktemp -d)/AppIcon.iconset"
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
    sips -z $s $s assets/AppIcon.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
    d=$((s * 2))
    sips -z $d $d assets/AppIcon.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

IDENTITY="${CODESIGN_IDENTITY:-$(security find-identity -v -p codesigning | awk '/Apple Development/ {print $2; exit}')}"
echo "==> Signing (${IDENTITY:-ad-hoc})"
codesign --force --sign "${IDENTITY:--}" "$APP"

echo "Built $APP"
