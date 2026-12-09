#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SKIP_NPM_CI=0
RAW_VERSION=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-npm-ci)
      SKIP_NPM_CI=1
      shift
      ;;
    -h|--help)
      cat <<'EOF'
Usage: scripts/package-macos.sh [version] [--skip-npm-ci]

Packages Nexus AI Harness for macOS into dist/release/<version>/:
  - nexus-cli-<version>-macos-<arch>.tar.gz
  - Nexus-<version>-macos-<arch>.app.tar.gz
  - Nexus-<version>-macos-<arch>.dmg
  - SHA256SUMS.txt

Arguments:
  version         Optional release tag or semver (e.g., v0.2.1 or 0.2.1).
                  Defaults to [workspace.package].version in Cargo.toml.
  --skip-npm-ci   Skip `npm ci` in apps/desktop when node_modules is already up to date.

Environment:
  NEXUS_CODESIGN_IDENTITY
                  Optional codesign identity override. Defaults to
                  "RWI Local Development" when available in the local keychain,
                  falling back to "-" (ad-hoc) in CI or unprovisioned hosts.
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
ARCH="$(uname -m)"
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

echo "==> [2/5] Building Rust release binaries (nexusd, nexus-cli, nexus-pty-shim, nexus-desktop)"
(
  cd "$REPO_ROOT"
  cargo build --release -p nexusd -p nexus-cli -p nexus-pty-shim
  cargo build --release --manifest-path apps/desktop/src-tauri/Cargo.toml --features custom-protocol
)

NEXUS_BIN="$REPO_ROOT/target/release/nexus"
NEXUSD_BIN="$REPO_ROOT/target/release/nexusd"
PTY_SHIM_BIN="$REPO_ROOT/target/release/nexus-pty-shim"
DESKTOP_BIN="$REPO_ROOT/apps/desktop/src-tauri/target/release/nexus-desktop"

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
if [[ "$SIGN_IDENTITY" == "-" ]]; then
  echo "==> [3/5] Assembling & ad-hoc signing Nexus.app in $OUT_DIR (no local signing identity found; falling back to '-')"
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

# Local self-signed identities (such as "RWI Local Development") do not use an Apple
# timestamp server; omit --timestamp so offline/local builds verify cleanly while
# preserving a stable certificate-leaf Designated Requirement across rebuilds.
codesign --force --sign "$SIGN_IDENTITY" "$APP_DIR/Contents/Resources/bin/nexus"
codesign --force --sign "$SIGN_IDENTITY" "$APP_DIR/Contents/Resources/bin/nexusd"
codesign --force --sign "$SIGN_IDENTITY" "$APP_DIR/Contents/Resources/bin/nexus-pty-shim"
codesign --force --deep --sign "$SIGN_IDENTITY" "$APP_DIR"
codesign --verify --deep --strict --verbose=2 "$APP_DIR"

echo "==> [4/5] Building release archives (.tar.gz, .app.tar.gz, .dmg)"
STAGE_TMP="$(mktemp -d "${TMPDIR:-/tmp}/nexus-pkg-XXXXXX")"
cleanup() {
  rm -rf "$STAGE_TMP"
}
trap cleanup EXIT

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

echo "==> [5/5] Generating and verifying SHA256SUMS.txt"
(
  cd "$OUT_DIR"
  shasum -a 256 "$CLI_TAR" "$APP_TAR" "$DMG_NAME" > SHA256SUMS.txt
  shasum -a 256 -c SHA256SUMS.txt
)

echo "==> Release artifacts ready in $OUT_DIR:"
ls -lh "$OUT_DIR/$CLI_TAR" "$OUT_DIR/$APP_TAR" "$OUT_DIR/$DMG_NAME" "$OUT_DIR/SHA256SUMS.txt"
