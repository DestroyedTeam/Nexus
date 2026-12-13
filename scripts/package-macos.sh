#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SKIP_NPM_CI=0
UNIVERSAL="${NEXUS_UNIVERSAL:-0}"
RAW_VERSION=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-npm-ci)
      SKIP_NPM_CI=1
      shift
      ;;
    --universal)
      UNIVERSAL=1
      shift
      ;;
    -h|--help)
      cat <<'EOF'
Usage: scripts/package-macos.sh [version] [--skip-npm-ci] [--universal]

Packages Nexus AI Harness for macOS into dist/release/<version>/:
  - nexus-cli-<version>-macos-<arch>.tar.gz
  - Nexus-<version>-macos-<arch>.app.tar.gz
  - Nexus-<version>-macos-<arch>.dmg
  - SHA256SUMS.txt

Arguments:
  version         Optional release tag or semver (e.g., v0.3.0 or 0.3.0).
                  Defaults to [workspace.package].version in Cargo.toml.
  --skip-npm-ci   Skip `npm ci` in apps/desktop when node_modules is already up to date.
  --universal     Build Universal macOS binaries (arm64 + x86_64 via lipo).

Environment:
  NEXUS_CODESIGN_IDENTITY
                  Optional codesign identity override. When set to a
                  "Developer ID Application: ..." identity, automatically enables
                  Hardened Runtime (`--options runtime`) and `--timestamp`.
                  Defaults to "RWI Local Development" when available locally,
                  falling back to "-" (ad-hoc) in CI or unprovisioned hosts.
  NEXUS_ENTITLEMENTS_PLIST
                  Optional path to entitlements.plist passed to codesign.
  NEXUS_UNIVERSAL
                  Set to 1 to build Universal (arm64 + x86_64) release binaries.
  APPLE_NOTARY_KEYCHAIN_PROFILE | (APPLE_ID + APPLE_TEAM_ID + APPLE_APP_SPECIFIC_PASSWORD)
                  When configured alongside a Developer ID signing identity,
                  automatically submits Nexus.app and the .dmg to `xcrun notarytool`
                  and staples the notarization tickets with `xcrun stapler`.
EOF
      exit 0
      ;;
    *)
      if [[ -z "$RAW_VERSION" ]]; then
        RAW_VERSION="$1"
        shift
      else
        echo "Error: unexpected argument '$1'" >&2
        exit 1
      fi
      ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "Error: scripts/package-macos.sh requires macOS (Darwin)." >&2
  exit 1
fi

if [[ -z "$RAW_VERSION" ]]; then
  SEMVER="$(awk '
    /^\[workspace\.package\]/ { in_section=1; next }
    /^\[/ { in_section=0 }
    in_section && /^version[[:space:]]*=/ {
      gsub(/"/, "", $3)
      print $3
      exit
    }
  ' "$REPO_ROOT/Cargo.toml")"
  if [[ -z "$SEMVER" ]]; then
    echo "Error: unable to determine workspace version from Cargo.toml" >&2
    exit 1
  fi
else
  SEMVER="${RAW_VERSION#v}"
fi

TAG_VERSION="v${SEMVER}"
if [[ "$UNIVERSAL" == "1" ]]; then
  ARCH="universal"
else
  ARCH="$(uname -m)"
fi
OUT_DIR="$REPO_ROOT/dist/release/${TAG_VERSION}"
APP_DIR="$OUT_DIR/Nexus.app"
ICON_SRC="$REPO_ROOT/apps/desktop/src-tauri/icons/icon.icns"

CLI_TAR="nexus-cli-${TAG_VERSION}-macos-${ARCH}.tar.gz"
APP_TAR="Nexus-${TAG_VERSION}-macos-${ARCH}.app.tar.gz"
DMG_NAME="Nexus-${TAG_VERSION}-macos-${ARCH}.dmg"

echo "==> Packaging Nexus AI Harness ${TAG_VERSION} (semver ${SEMVER}, macOS ${ARCH})"

echo "==> [1/5] Building Desktop frontend (apps/desktop)"
(
  cd "$REPO_ROOT/apps/desktop"
  if [[ "$SKIP_NPM_CI" -eq 0 ]]; then
    npm ci
  else
    echo "    (--skip-npm-ci set; reusing existing apps/desktop/node_modules)"
  fi
  npm run build
)

STAGE_TMP="$(mktemp -d "${TMPDIR:-/tmp}/nexus-pkg-XXXXXX")"
cleanup() {
  rm -rf "$STAGE_TMP"
}
trap cleanup EXIT

echo "==> [2/5] Building Rust release binaries (nexusd, nexus-cli, nexus-pty-shim, nexus-desktop)"
if [[ "$UNIVERSAL" == "1" ]]; then
  (
    cd "$REPO_ROOT"
    for target in aarch64-apple-darwin x86_64-apple-darwin; do
      cargo build --release --target "$target" -p nexusd -p nexus-cli -p nexus-pty-shim
      cargo build --release --target "$target" --manifest-path apps/desktop/src-tauri/Cargo.toml --features custom-protocol
    done
  )
  UNI_BIN_DIR="$STAGE_TMP/universal-bin"
  mkdir -p "$UNI_BIN_DIR"
  for bin_name in nexus nexusd nexus-pty-shim; do
    lipo -create \
      "$REPO_ROOT/target/aarch64-apple-darwin/release/$bin_name" \
      "$REPO_ROOT/target/x86_64-apple-darwin/release/$bin_name" \
      -output "$UNI_BIN_DIR/$bin_name"
  done
  lipo -create \
    "$REPO_ROOT/apps/desktop/src-tauri/target/aarch64-apple-darwin/release/nexus-desktop" \
    "$REPO_ROOT/apps/desktop/src-tauri/target/x86_64-apple-darwin/release/nexus-desktop" \
    -output "$UNI_BIN_DIR/nexus-desktop"
  NEXUS_BIN="$UNI_BIN_DIR/nexus"
  NEXUSD_BIN="$UNI_BIN_DIR/nexusd"
  PTY_SHIM_BIN="$UNI_BIN_DIR/nexus-pty-shim"
  DESKTOP_BIN="$UNI_BIN_DIR/nexus-desktop"
else
  (
    cd "$REPO_ROOT"
    cargo build --release -p nexusd -p nexus-cli -p nexus-pty-shim
    cargo build --release --manifest-path apps/desktop/src-tauri/Cargo.toml --features custom-protocol
  )
  NEXUS_BIN="$REPO_ROOT/target/release/nexus"
  NEXUSD_BIN="$REPO_ROOT/target/release/nexusd"
  PTY_SHIM_BIN="$REPO_ROOT/target/release/nexus-pty-shim"
  DESKTOP_BIN="$REPO_ROOT/apps/desktop/src-tauri/target/release/nexus-desktop"
fi

for required_bin in "$NEXUS_BIN" "$NEXUSD_BIN" "$PTY_SHIM_BIN" "$DESKTOP_BIN"; do
  if [[ ! -x "$required_bin" ]]; then
    echo "Error: expected executable not found: $required_bin" >&2
    exit 1
  fi
done
if [[ ! -f "$ICON_SRC" ]]; then
  echo "Error: expected icon not found: $ICON_SRC" >&2
  exit 1
fi

resolve_codesign_identity() {
  if [[ -n "${NEXUS_CODESIGN_IDENTITY:-}" ]]; then
    printf '%s\n' "$NEXUS_CODESIGN_IDENTITY"
    return 0
  fi

  if command -v security >/dev/null 2>&1 \
    && security find-identity -v -p codesigning 2>/dev/null | grep -Fq '"RWI Local Development"'; then
    printf '%s\n' "RWI Local Development"
    return 0
  fi

  printf '%s\n' "-"
}

SIGN_IDENTITY="$(resolve_codesign_identity)"
IS_DEVELOPER_ID=0
if [[ "$SIGN_IDENTITY" == Developer\ ID\ Application:* ]]; then
  IS_DEVELOPER_ID=1
fi

if [[ "$SIGN_IDENTITY" == "-" ]]; then
  echo "==> [3/5] Assembling & ad-hoc signing Nexus.app in $OUT_DIR (no signing identity found; falling back to '-')"
elif [[ "$IS_DEVELOPER_ID" -eq 1 ]]; then
  echo "==> [3/5] Assembling & Developer ID signing Nexus.app in $OUT_DIR (Hardened Runtime + timestamp)"
else
  echo "==> [3/5] Assembling & signing Nexus.app in $OUT_DIR (identity: ${SIGN_IDENTITY})"
fi
rm -rf "$OUT_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources/bin"

cp -p "$DESKTOP_BIN" "$APP_DIR/Contents/MacOS/nexus-desktop"
cp -p "$NEXUS_BIN" "$APP_DIR/Contents/Resources/bin/nexus"
cp -p "$NEXUSD_BIN" "$APP_DIR/Contents/Resources/bin/nexusd"
cp -p "$PTY_SHIM_BIN" "$APP_DIR/Contents/Resources/bin/nexus-pty-shim"
cp -p "$ICON_SRC" "$APP_DIR/Contents/Resources/icon.icns"

chmod 0755 \
  "$APP_DIR/Contents/MacOS/nexus-desktop" \
  "$APP_DIR/Contents/Resources/bin/nexus" \
  "$APP_DIR/Contents/Resources/bin/nexusd" \
  "$APP_DIR/Contents/Resources/bin/nexus-pty-shim"

# Provide Contents/Resources/nexusd -> bin/nexusd so Tauri's bundled daemon auto-discovery
# finds the single-source daemon inside Nexus.app without duplicating Mach-O bytes.
ln -sf "bin/nexusd" "$APP_DIR/Contents/Resources/nexusd"

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Nexus</string>
  <key>CFBundleExecutable</key>
  <string>nexus-desktop</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>dev.nexus.harness.desktop</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Nexus</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${SEMVER}</string>
  <key>CFBundleVersion</key>
  <string>${SEMVER}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
EOF

APP_INFO_PLIST_FRAGMENT="$REPO_ROOT/apps/desktop/src-tauri/Info.plist"
if [[ -f "$APP_INFO_PLIST_FRAGMENT" ]]; then
  /usr/libexec/PlistBuddy -c "Merge $APP_INFO_PLIST_FRAGMENT" "$APP_DIR/Contents/Info.plist"
fi
plutil -lint "$APP_DIR/Contents/Info.plist" >/dev/null

CODESIGN_EXTRA_ARGS=()
if [[ "$IS_DEVELOPER_ID" -eq 1 ]]; then
  CODESIGN_EXTRA_ARGS+=(--options runtime --timestamp)
  ENTITLEMENTS="${NEXUS_ENTITLEMENTS_PLIST:-$REPO_ROOT/apps/desktop/src-tauri/entitlements.plist}"
  if [[ -f "$ENTITLEMENTS" ]]; then
    CODESIGN_EXTRA_ARGS+=(--entitlements "$ENTITLEMENTS")
  fi
fi

codesign --force ${CODESIGN_EXTRA_ARGS[@]+"${CODESIGN_EXTRA_ARGS[@]}"} --sign "$SIGN_IDENTITY" "$APP_DIR/Contents/Resources/bin/nexus"
codesign --force ${CODESIGN_EXTRA_ARGS[@]+"${CODESIGN_EXTRA_ARGS[@]}"} --sign "$SIGN_IDENTITY" "$APP_DIR/Contents/Resources/bin/nexusd"
codesign --force ${CODESIGN_EXTRA_ARGS[@]+"${CODESIGN_EXTRA_ARGS[@]}"} --sign "$SIGN_IDENTITY" "$APP_DIR/Contents/Resources/bin/nexus-pty-shim"
codesign --force --deep ${CODESIGN_EXTRA_ARGS[@]+"${CODESIGN_EXTRA_ARGS[@]}"} --sign "$SIGN_IDENTITY" "$APP_DIR"
codesign --verify --deep --strict --verbose=2 "$APP_DIR"

notarize_artifact() {
  local artifact_path="$1"
  if [[ -n "${APPLE_NOTARY_KEYCHAIN_PROFILE:-}" ]]; then
    xcrun notarytool submit "$artifact_path" \
      --keychain-profile "$APPLE_NOTARY_KEYCHAIN_PROFILE" \
      --wait
  elif [[ -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_SPECIFIC_PASSWORD:-}" ]]; then
    xcrun notarytool submit "$artifact_path" \
      --apple-id "$APPLE_ID" \
      --team-id "$APPLE_TEAM_ID" \
      --password "$APPLE_APP_SPECIFIC_PASSWORD" \
      --wait
  else
    return 1
  fi
}

SHOULD_NOTARIZE=0
if [[ "$IS_DEVELOPER_ID" -eq 1 ]] && { [[ -n "${APPLE_NOTARY_KEYCHAIN_PROFILE:-}" ]] || [[ -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_SPECIFIC_PASSWORD:-}" ]]; }; then
  SHOULD_NOTARIZE=1
fi

if [[ "$SHOULD_NOTARIZE" -eq 1 ]]; then
  echo "==> Notarizing & stapling Nexus.app via Apple notarytool"
  APP_ZIP="$STAGE_TMP/Nexus-notary.zip"
  ditto -c -k --keepParent "$APP_DIR" "$APP_ZIP"
  notarize_artifact "$APP_ZIP"
  xcrun stapler staple "$APP_DIR"
  xcrun stapler validate "$APP_DIR"
fi

echo "==> [4/5] Building release archives (.tar.gz, .app.tar.gz, .dmg)"
CLI_STAGE="$STAGE_TMP/cli"
mkdir -p "$CLI_STAGE"
cp -p "$APP_DIR/Contents/Resources/bin/nexus" "$CLI_STAGE/nexus"
cp -p "$APP_DIR/Contents/Resources/bin/nexusd" "$CLI_STAGE/nexusd"
cp -p "$APP_DIR/Contents/Resources/bin/nexus-pty-shim" "$CLI_STAGE/nexus-pty-shim"
COPYFILE_DISABLE=1 tar -czf "$OUT_DIR/$CLI_TAR" -C "$CLI_STAGE" nexus nexusd nexus-pty-shim

COPYFILE_DISABLE=1 tar -czf "$OUT_DIR/$APP_TAR" -C "$OUT_DIR" Nexus.app

DMG_STAGE="$STAGE_TMP/dmg"
mkdir -p "$DMG_STAGE"
ditto "$APP_DIR" "$DMG_STAGE/Nexus.app"
ln -s /Applications "$DMG_STAGE/Applications"
hdiutil create \
  -volname "Nexus" \
  -srcfolder "$DMG_STAGE" \
  -ov \
  -format UDZO \
  "$OUT_DIR/$DMG_NAME"

if [[ "$SHOULD_NOTARIZE" -eq 1 ]]; then
  echo "==> Signing, notarizing & stapling $DMG_NAME"
  codesign --force --timestamp --sign "$SIGN_IDENTITY" "$OUT_DIR/$DMG_NAME"
  notarize_artifact "$OUT_DIR/$DMG_NAME"
  xcrun stapler staple "$OUT_DIR/$DMG_NAME"
  xcrun stapler validate "$OUT_DIR/$DMG_NAME"
fi

echo "==> [5/5] Generating and verifying SHA256SUMS.txt"
(
  cd "$OUT_DIR"
  shasum -a 256 "$CLI_TAR" "$APP_TAR" "$DMG_NAME" > SHA256SUMS.txt
  shasum -a 256 -c SHA256SUMS.txt
)

echo "==> Release artifacts ready in $OUT_DIR:"
ls -lh "$OUT_DIR/$CLI_TAR" "$OUT_DIR/$APP_TAR" "$OUT_DIR/$DMG_NAME" "$OUT_DIR/SHA256SUMS.txt"
