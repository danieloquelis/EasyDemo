#!/bin/bash
# Build EasyDemo.app from the Rust workspace.
#   scripts/bundle.sh            target/release/EasyDemo.app, for development and self-tests
#   scripts/bundle.sh --sandbox  target/sandbox/EasyDemo.app, with the App Store sandbox
#   scripts/bundle.sh --store    target/store/EasyDemo.pkg, universal, ready to upload
#
# The first two use their own bundle id (com.easydemo.rust) so they never clash with the App Store app.
# They are signed with an Apple Development certificate when there is one, because macOS forgets
# granted permissions after every rebuild of an ad-hoc signed app.
#
# --store needs an "Apple Distribution" and a "Mac Installer Distribution" certificate in the keychain
# and PROVISIONING_PROFILE pointing at the Mac App Store profile. Without them it signs with what there
# is, to check the build, and makes no package.
# VERSION_NUMBER and BUILD_NUMBER override the version.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
MODE="${1:-}"
case "$MODE" in "" | --sandbox | --store) ;; *) echo "unknown option $MODE" >&2; exit 2 ;; esac

VERSION="${VERSION_NUMBER:-$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"(.*)"/\1/')}"
BUILD="${BUILD_NUMBER:-$(date +%s)}"
BUNDLE_ID=com.easydemo.rust
# Must match LSMinimumSystemVersion.
export MACOSX_DEPLOYMENT_TARGET=15.0

identity() { security find-identity -v ${2:-} | awk -v k="$1" 'index($0, k) {print $2; exit}'; }

echo "==> Building release binary"
case "$MODE" in
--store)
    OUT="$ROOT/target/store"
    BUNDLE_ID=com.easydemo
    cargo build --release --locked -p easydemo --target aarch64-apple-darwin --target x86_64-apple-darwin
    mkdir -p "$OUT"
    lipo -create -output "$OUT/easydemo" target/{aarch64,x86_64}-apple-darwin/release/easydemo
    BIN="$OUT/easydemo"
    ;;
*)
    if [ -z "$MODE" ]; then OUT="$ROOT/target/release"; else OUT="$ROOT/target/sandbox"; fi
    cargo build --release -p easydemo
    BIN=target/release/easydemo
    ;;
esac

APP="$OUT/EasyDemo.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/EasyDemo"
sed -e "s/__VERSION__/$VERSION/" -e "s/__BUILD__/$BUILD/" -e "s/__BUNDLE_ID__/$BUNDLE_ID/" \
    packaging/Info.plist > "$APP/Contents/Info.plist"
python3 scripts/acknowledgements.py "$APP/Contents/Resources/Acknowledgements.txt"

echo "==> Building icon"
ICONSET="$(mktemp -d)/AppIcon.iconset"
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
    sips -z $s $s assets/AppIcon.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
    d=$((s * 2))
    sips -z $d $d assets/AppIcon.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

DEVELOPMENT="${CODESIGN_IDENTITY:-$(identity "Apple Development" "-p codesigning")}"
if [ -z "$MODE" ]; then
    echo "==> Signing (${DEVELOPMENT:-ad-hoc})"
    codesign --force --sign "${DEVELOPMENT:--}" "$APP"
    echo "Built $APP"
    exit
fi

ENTITLEMENTS="$OUT/EasyDemo.entitlements"
cp packaging/EasyDemo.entitlements "$ENTITLEMENTS"
SIGN="${DEVELOPMENT:--}"
DISTRIBUTION=""
[ "$MODE" = --store ] && DISTRIBUTION="$(identity "Apple Distribution" "-p codesigning")"
if [ -n "$DISTRIBUTION" ] && [ -n "${PROVISIONING_PROFILE:-}" ]; then
    SIGN="$DISTRIBUTION"
    cp "$PROVISIONING_PROFILE" "$APP/Contents/embedded.provisionprofile"
    # TestFlight compares these with the profile.
    PROFILE="$(mktemp)"
    security cms -D -i "$PROVISIONING_PROFILE" > "$PROFILE"
    TEAM="$(/usr/libexec/PlistBuddy -c 'Print :TeamIdentifier:0' "$PROFILE")"
    /usr/libexec/PlistBuddy -c "Add :com.apple.application-identifier string $TEAM.$BUNDLE_ID" \
        -c "Add :com.apple.developer.team-identifier string $TEAM" "$ENTITLEMENTS"
fi
echo "==> Signing with the sandbox ($SIGN)"
xattr -cr "$APP"
codesign --force --options runtime --entitlements "$ENTITLEMENTS" --sign "$SIGN" "$APP"
codesign --verify --strict "$APP"
echo "Built $APP"

if [ "$MODE" = --store ]; then
    INSTALLER="$(identity "Mac Developer Installer")"
    [ -n "$INSTALLER" ] || INSTALLER="$(identity "Mac Installer Distribution")"
    if [ "$SIGN" != "$DISTRIBUTION" ] || [ -z "$INSTALLER" ]; then
        echo "No package: the App Store certificates or PROVISIONING_PROFILE are missing." >&2
        [ -z "${CI:-}" ] || exit 1
        exit
    fi
    productbuild --component "$APP" /Applications --sign "$INSTALLER" "$OUT/EasyDemo.pkg"
    echo "Built $OUT/EasyDemo.pkg"
fi
