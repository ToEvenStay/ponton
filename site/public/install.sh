#!/bin/sh
# Installs Ponton, a small macOS app that puts Spotify beside the Dock.
#   curl -fsSL https://ponton.toevenstay.com/install.sh | sh
#
# What it does: downloads the latest release from GitHub, checks its SHA-256,
# copies Ponton.app to /Applications (or ~/Applications) and opens it. No sudo.
# To uninstall, quit Ponton and move the app to the Trash.
set -eu

fail() {
    echo "Ponton: $1" >&2
    exit 1
}

main() {
    base="${PONTON_URL:-https://github.com/ToEvenStay/ponton/releases/latest/download}"

    [ "$(uname -s)" = Darwin ] || fail "this installer is for macOS."
    [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ] ||
        fail "an Apple Silicon Mac (M1 or later) is required."
    version=$(sw_vers -productVersion)
    major=${version%%.*}
    rest=${version#*.}
    minor=${rest%%.*}
    if [ "$major" -lt 14 ] || { [ "$major" -eq 14 ] && [ "$minor" -lt 4 ]; }; then
        fail "macOS 14.4 or later is required (this Mac runs $version)."
    fi

    tmp=$(mktemp -d)
    trap 'hdiutil detach -quiet "$tmp/image" 2>/dev/null || true; rm -rf "$tmp"' EXIT

    echo "Downloading Ponton..."
    curl -fsSL "$base/Ponton.dmg" -o "$tmp/Ponton.dmg" || fail "download failed."
    curl -fsSL "$base/Ponton.dmg.sha256" -o "$tmp/Ponton.dmg.sha256" || fail "download failed."
    (cd "$tmp" && shasum -a 256 -c Ponton.dmg.sha256 >/dev/null 2>&1) ||
        fail "the downloaded file is damaged (checksum mismatch). Please try again."

    mkdir "$tmp/image"
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$tmp/image" "$tmp/Ponton.dmg" ||
        fail "could not open the disk image."

    dir="${PONTON_DIR:-/Applications}"
    if [ ! -w "$dir" ]; then
        dir="$HOME/Applications"
        mkdir -p "$dir"
    fi

    # Copy next to the old version first, so a failed copy never leaves you without the app.
    rm -rf "$dir/.Ponton.new"
    ditto "$tmp/image/Ponton.app" "$dir/.Ponton.new" || fail "could not copy to $dir."
    pkill -f "^$dir/Ponton.app/Contents/MacOS/ponton" 2>/dev/null || true
    # Without a paid certificate, macOS ties the permission to one exact version and would
    # keep a dead entry for the old one. Clear it, for Ponton only, so the new one can ask.
    if [ -d "$dir/Ponton.app" ]; then
        tccutil reset AppleEvents com.toevenstay.ponton >/dev/null 2>&1 || true
    fi
    rm -rf "$dir/Ponton.app"
    mv "$dir/.Ponton.new" "$dir/Ponton.app"

    echo "Installed in $dir/Ponton.app"
    [ -n "${PONTON_NO_OPEN:-}" ] || open "$dir/Ponton.app"
}

# Everything runs from here, so a download cut halfway executes nothing.
main
