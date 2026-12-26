#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

NATIVE_MANIFEST="$REPO_ROOT/crates/rustyrar-native/Cargo.toml"
NATIVE_BIN="$REPO_ROOT/crates/rustyrar-native/target/release/rustyrar-desktop"
OUT_APP="$REPO_ROOT/crates/rustyrar-native/target/release/RustyRAR.app"

APPEX_NAME="RustyRARFinderSync"
APPEX_DIR="$OUT_APP/Contents/PlugIns/$APPEX_NAME.appex"

UNIVERSAL=0
for arg in "$@"; do
  case "$arg" in
    --universal) UNIVERSAL=1 ;;
    *)
      echo "Unknown option: $arg" >&2
      echo "Usage: $0 [--universal]" >&2
      exit 1
      ;;
  esac
done

ARCH="$(uname -m)"
VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$NATIVE_MANIFEST" | head -n 1)"
if [[ -z "$VERSION" ]]; then
  echo "Could not read version from $NATIVE_MANIFEST" >&2
  exit 1
fi
if [[ "$ARCH" != "arm64" && "$ARCH" != "x86_64" ]]; then
  echo "Unsupported architecture: $ARCH" >&2
  exit 1
fi

echo "==> Assembling $OUT_APP..."
rm -rf "$OUT_APP"
mkdir -p "$OUT_APP/Contents/MacOS"
mkdir -p "$OUT_APP/Contents/Resources"
mkdir -p "$APPEX_DIR/Contents/MacOS"
mkdir -p "$APPEX_DIR/Contents/Resources"

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"

if [[ "$UNIVERSAL" -eq 1 ]]; then
  echo "==> Building rustyrar-native (universal: arm64 + x86_64)..."
  cargo build --release --manifest-path "$NATIVE_MANIFEST" --target aarch64-apple-darwin

  X86_EXTRA_RUSTFLAGS=""
  TMP_ASM_DIR=""
  if [[ "$ARCH" != "x86_64" ]]; then
    # libzstd-rs-sys's build.rs checks host target_arch instead of CARGO_CFG_TARGET_ARCH,
    # so huf_decompress_amd64.S is skipped when cross-compiling x86_64 on arm64.
    CARGO_HOME_DIR="${CARGO_HOME:-$HOME/.cargo}"
    HUF_ASM="$(find "$CARGO_HOME_DIR/registry/src" -path "*/libzstd-rs-sys-*/lib/decompress/huf_decompress_amd64.S" 2>/dev/null | head -n 1 || true)"
    if [[ -n "$HUF_ASM" ]]; then
      TMP_ASM_DIR="$(mktemp -d)"
      clang -arch x86_64 -mmacosx-version-min="$MACOSX_DEPLOYMENT_TARGET" -c "$HUF_ASM" -o "$TMP_ASM_DIR/huf_decompress_amd64.o"
      X86_EXTRA_RUSTFLAGS="-C link-arg=$TMP_ASM_DIR/huf_decompress_amd64.o"
    fi
  fi

  if [[ -n "$X86_EXTRA_RUSTFLAGS" ]]; then
    RUSTFLAGS="${RUSTFLAGS:-} $X86_EXTRA_RUSTFLAGS" \
      cargo build --release --manifest-path "$NATIVE_MANIFEST" --target x86_64-apple-darwin
  else
    cargo build --release --manifest-path "$NATIVE_MANIFEST" --target x86_64-apple-darwin
  fi
  [[ -n "$TMP_ASM_DIR" ]] && rm -rf "$TMP_ASM_DIR"

  lipo -create \
    "$REPO_ROOT/crates/rustyrar-native/target/aarch64-apple-darwin/release/rustyrar-desktop" \
    "$REPO_ROOT/crates/rustyrar-native/target/x86_64-apple-darwin/release/rustyrar-desktop" \
    -output "$OUT_APP/Contents/MacOS/rustyrar-desktop"
else
  echo "==> Building rustyrar-native (release, $ARCH)..."
  cargo build --release --manifest-path "$NATIVE_MANIFEST"
  cp "$NATIVE_BIN" "$OUT_APP/Contents/MacOS/rustyrar-desktop"
fi
chmod +x "$OUT_APP/Contents/MacOS/rustyrar-desktop"
sed "s/__VERSION__/$VERSION/g" "$SCRIPT_DIR/App/Info.plist" > "$OUT_APP/Contents/Info.plist"

# App icon: reuse existing .icns if present, otherwise generate from 128x128.png
if [[ -f "$REPO_ROOT/target/release/bundle/dmg/RustyRAR.icns" ]]; then
  cp "$REPO_ROOT/target/release/bundle/dmg/RustyRAR.icns" "$OUT_APP/Contents/Resources/RustyRAR.icns"
elif [[ -f "$REPO_ROOT/desktop/src-tauri/icons/128x128.png" ]]; then
  ICONSET="$(mktemp -d)/RustyRAR.iconset"
  mkdir -p "$ICONSET"
  cp "$REPO_ROOT/desktop/src-tauri/icons/128x128.png" "$ICONSET/icon_128x128.png"
  iconutil -c icns "$ICONSET" -o "$OUT_APP/Contents/Resources/RustyRAR.icns"
  rm -rf "$(dirname "$ICONSET")"
fi

# Menu icon for Finder Sync Extension
cp "$REPO_ROOT/desktop/src-tauri/icons/32x32.png" "$APPEX_DIR/Contents/Resources/MenuIcon.png"
sed "s/__VERSION__/$VERSION/g" "$SCRIPT_DIR/FinderSync/Info.plist" > "$APPEX_DIR/Contents/Info.plist"

SDK_PATH="$(xcrun --show-sdk-path)"
if [[ "$UNIVERSAL" -eq 1 ]]; then
  echo "==> Compiling Finder Sync Extension (universal: arm64 + x86_64)..."
  TMP_APPEX_DIR="$(mktemp -d)"
  for slice in arm64 x86_64; do
    swiftc \
      -O \
      -target "$slice-apple-macos13.0" \
      -sdk "$SDK_PATH" \
      -module-name "$APPEX_NAME" \
      -application-extension \
      -framework Cocoa \
      -framework FinderSync \
      -Xlinker -e -Xlinker _NSExtensionMain \
      "$SCRIPT_DIR/FinderSync/FinderSync.swift" \
      -o "$TMP_APPEX_DIR/$APPEX_NAME-$slice"
  done
  lipo -create \
    "$TMP_APPEX_DIR/$APPEX_NAME-arm64" \
    "$TMP_APPEX_DIR/$APPEX_NAME-x86_64" \
    -output "$APPEX_DIR/Contents/MacOS/$APPEX_NAME"
  rm -rf "$TMP_APPEX_DIR"
else
  echo "==> Compiling Finder Sync Extension ($ARCH)..."
  swiftc \
    -O \
    -target "$ARCH-apple-macos13.0" \
    -sdk "$SDK_PATH" \
    -module-name "$APPEX_NAME" \
    -application-extension \
    -framework Cocoa \
    -framework FinderSync \
    -Xlinker -e -Xlinker _NSExtensionMain \
    "$SCRIPT_DIR/FinderSync/FinderSync.swift" \
    -o "$APPEX_DIR/Contents/MacOS/$APPEX_NAME"
fi

echo "==> Ad-hoc signing extension and app bundle..."
codesign --force --sign - \
  --entitlements "$SCRIPT_DIR/FinderSync/FinderSync.entitlements" \
  "$APPEX_DIR"

codesign --force --sign - "$OUT_APP"

echo "==> Done: $OUT_APP"
echo ""
echo "To install and enable the Finder context menu:"
echo "  1. Copy RustyRAR.app to /Applications (or keep it here and open it once):"
echo "     cp -R \"$OUT_APP\" /Applications/RustyRAR.app"
echo "     open -a /Applications/RustyRAR.app"
echo "  2. Enable the extension in:"
echo "     System Settings -> General -> Login Items & Extensions -> Finder Extensions -> RustyRAR Finder Extension"
echo "     (or run: pluginkit -e use -i dev.rustyrar.native.FinderSync)"
