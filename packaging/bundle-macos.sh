#!/bin/sh
set -eu

[ "$(uname -s)" = "Darwin" ] || { echo "This task requires macOS." >&2; exit 1; }

cargo build --locked "$@"
profile=debug
for option in "$@"; do
    if [ "$option" = "--release" ]; then
        profile=release
    fi
done
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)
bundle="target/macos/折页.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
install -m 755 "target/$profile/zheye" "$bundle/Contents/MacOS/zheye"
cp packaging/Info.plist "$bundle/Contents/Info.plist"
cp packaging/AppIcon.icns "$bundle/Contents/Resources/AppIcon.icns"
/usr/libexec/PlistBuddy -c "Add :CFBundleVersion string $version" "$bundle/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Add :CFBundleShortVersionString string $version" "$bundle/Contents/Info.plist"
identity="${ZHEYE_SIGN_IDENTITY:-}"
if [ -z "$identity" ]; then
    identity=$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Apple Development: [^"]*\)".*/\1/p' | head -n 1 || true)
fi
if [ -z "$identity" ]; then
    identity="-"
fi
echo "Signing with identity: $identity"
codesign --force --options runtime --sign "$identity" "$bundle"
codesign --verify --strict "$bundle"
printf '%s/%s\n' "$PWD" "$bundle"
