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

Lifecycle safety:
  Gracefully stops any running /Applications/Nexus.app GUI process and
  Nexus AI Harness `nexusd` daemon BEFORE swapping bundles so no stale
  unlinked Mach-O daemon lingers on the live UDS socket.

Safety guarantee:
  NEVER touches Nexus Memory System, Nexus Memory Migrate, or Nexus Menu Bar:
    - /Applications/Nexus Memory System.app
    - /Applications/Nexus Memory Migrate.app
    - /Applications/Nexus Menu Bar.app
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
echo "    - /Applications/Nexus Menu Bar.app"
echo "    - $LOCAL_BIN/nexus-memory-* , $LOCAL_BIN/nms* , $LOCAL_BIN/nmm*"

if [[ ! -d "$SRC_APP" ]]; then
  echo "Error: packaged bundle not found at $SRC_APP" >&2
  echo "Run: bash scripts/package-macos.sh ${TAG_VERSION}" >&2
  exit 1
fi

if [[ ! -w "/Applications" ]]; then
  echo "Error: /Applications is not writable by $(id -un). Re-run with appropriate permissions." >&2
  exit 1
fi

echo "==> Verifying source bundle signature: $SRC_APP"
codesign --verify --deep --strict "$SRC_APP"

# Gracefully stop any running Nexus.app GUI and Nexus AI Harness `nexusd` BEFORE swapping
# bundles to prevent stale unlinked daemon binaries from causing protocol/version drift.
# Match ONLY exact Nexus.app / nexusd executable paths — strictly never matching nms*/nmm*.
stop_pid_gracefully() {
  local pid="$1"
  local label="$2"
  if ! kill -0 "$pid" 2>/dev/null; then
    return 0
  fi
  echo "    Stopping running ${label} (pid=${pid})..."
  kill -TERM "$pid" 2>/dev/null || true
  for _ in $(seq 1 30); do
    if ! kill -0 "$pid" 2>/dev/null; then
      return 0
    fi
    sleep 0.1
  done
  echo "    ${label} (pid=${pid}) did not exit after 3s; sending SIGKILL."
  kill -KILL "$pid" 2>/dev/null || true
}

echo "==> Checking for running Nexus.app / nexusd processes"
while IFS= read -r pid; do
  [[ -n "$pid" ]] && stop_pid_gracefully "$pid" "Nexus.app"
done < <(pgrep -f '^/Applications/Nexus\.app/Contents/MacOS/nexus-desktop([[:space:]]|$)' || true)

while IFS= read -r pid; do
  [[ -n "$pid" ]] && stop_pid_gracefully "$pid" "nexusd"
done < <(pgrep -x 'nexusd' || true)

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

for bin_name in nexus nexusd nexus-pty-shim; do
  staged_target="$STAGING_APP/Contents/Resources/bin/$bin_name"
  if [[ ! -x "$staged_target" ]]; then
    echo "Error: missing executable inside staged app: $staged_target" >&2
    exit 1
  fi
done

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
  ln -sfn "$target" "$LOCAL_BIN/$bin_name"
done

export PATH="$LOCAL_BIN:$PATH"

echo "==> Post-install self-check"
which nexus
INSTALLED_NEXUS_VER="$(nexus --version)"
INSTALLED_NEXUSD_VER="$(nexusd --version)"
INSTALLED_SHIM_VER="$(nexus-pty-shim --version)"
echo "    $INSTALLED_NEXUS_VER"
echo "    $INSTALLED_NEXUSD_VER"
echo "    $INSTALLED_SHIM_VER"
if [[ "$INSTALLED_NEXUSD_VER" != *"$SEMVER"* ]]; then
  echo "Warning: installed nexusd version ($INSTALLED_NEXUSD_VER) differs from expected $SEMVER" >&2
fi
if pgrep -x 'nexusd' >/dev/null 2>&1; then
  echo "Warning: a nexusd process is already running; verify it was spawned from $DEST_APP" >&2
fi
ls -ld /Applications/Nexus*
ls -la "$LOCAL_BIN/nexus" "$LOCAL_BIN/nexusd" "$LOCAL_BIN/nexus-pty-shim"
