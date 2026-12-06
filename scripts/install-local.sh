#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RAW_VERSION="${1:-}"

if [[ "$RAW_VERSION" == "-h" || "$RAW_VERSION" == "--help" ]]; then
  cat <<'EOF'
Usage: scripts/install-local.sh [version]

Atomically installs the packaged Nexus AI Harness app bundle and CLI binaries:
  - /Applications/Nexus.app
  - ~/.local/bin/{nexus, nexusd, nexus-pty-shim}

Safety guarantee:
  NEVER touches Nexus Memory System or Nexus Memory Migrate:
    - /Applications/Nexus Memory System.app
    - /Applications/Nexus Memory Migrate.app
    - ~/.local/bin/nexus-memory-*
    - ~/.local/bin/nms*
    - ~/.local/bin/nmm*
EOF
  exit 0
fi

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "Error: scripts/install-local.sh requires macOS (Darwin)." >&2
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
SRC_APP="$REPO_ROOT/dist/release/${TAG_VERSION}/Nexus.app"
DEST_APP="/Applications/Nexus.app"
LOCAL_BIN="$HOME/.local/bin"

echo "==> Safety guard: Nexus AI Harness installer ONLY manages:"
echo "    - $DEST_APP"
echo "    - $LOCAL_BIN/{nexus, nexusd, nexus-pty-shim}"
echo "    Protected (STRICTLY UNTOUCHED):"
echo "    - /Applications/Nexus Memory System.app"
echo "    - /Applications/Nexus Memory Migrate.app"
echo "    - $LOCAL_BIN/nexus-memory-* , $LOCAL_BIN/nms* , $LOCAL_BIN/nmm*"

if [[ ! -d "$SRC_APP" ]]; then
  echo "Error: packaged bundle not found at $SRC_APP" >&2
  echo "Run: bash scripts/package-macos.sh ${TAG_VERSION}" >&2
  exit 1
fi

echo "==> Verifying source bundle signature: $SRC_APP"
codesign --verify --deep --strict "$SRC_APP"

STAGING_APP="/Applications/.Nexus.app.staging.$$"
BACKUP_APP="/Applications/.Nexus.app.backup.$$"

cleanup_on_err() {
  rm -rf "$STAGING_APP"
  if [[ ! -d "$DEST_APP" && -d "$BACKUP_APP" ]]; then
    mv "$BACKUP_APP" "$DEST_APP"
  fi
}
trap cleanup_on_err ERR

echo "==> Atomically installing $DEST_APP"
rm -rf "$STAGING_APP" "$BACKUP_APP"
ditto "$SRC_APP" "$STAGING_APP"
codesign --verify --deep --strict "$STAGING_APP"

if [[ -e "$DEST_APP" ]]; then
  mv "$DEST_APP" "$BACKUP_APP"
fi
mv "$STAGING_APP" "$DEST_APP"
rm -rf "$BACKUP_APP"
trap - ERR

codesign --verify --deep --strict "$DEST_APP"

echo "==> Installing CLI symlinks in $LOCAL_BIN (single source from $DEST_APP)"
mkdir -p "$LOCAL_BIN"
for bin_name in nexus nexusd nexus-pty-shim; do
  target="$DEST_APP/Contents/Resources/bin/$bin_name"
  if [[ ! -x "$target" ]]; then
    echo "Error: missing executable inside installed app: $target" >&2
    exit 1
  fi
  chmod 0755 "$target"
  ln -sfn "$target" "$LOCAL_BIN/$bin_name"
done

export PATH="$LOCAL_BIN:$PATH"

echo "==> Post-install self-check"
which nexus
nexus --version
nexusd --version
nexus-pty-shim --version
ls -ld /Applications/Nexus*
ls -la "$LOCAL_BIN/nexus" "$LOCAL_BIN/nexusd" "$LOCAL_BIN/nexus-pty-shim"
