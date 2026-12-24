#!/bin/sh
set -eu
mkdir -p target/design-qa/interaction
rustc --edition=2024 --crate-type=staticlib -O src/scroll.rs -o target/libscroll.a
clang -O2 -fobjc-arc -mmacosx-version-min=14.0 -Isrc tests/native.m src/macos.m src/assistant.m src/models.m src/translation.m target/libscroll.a \
    -framework Carbon -framework AppKit -framework QuartzCore -framework ImageIO -framework UniformTypeIdentifiers \
    -framework ScreenCaptureKit -framework CoreVideo -framework CoreMedia \
    -framework Security -framework ServiceManagement -framework Vision -framework CoreGraphics -framework CoreText -o target/test-native
ZHEYE_TEST_NO_PASTEBOARD=1 target/test-native "$@"
