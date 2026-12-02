#!/bin/sh
# Written by render-install.py in github.com/ChenezDigital/build-tools from build-tools.toml: change those, then
# run it again, rather than editing this file.
# Cyberdog installer for Linux and macOS (x86_64 / aarch64). For Windows see install.ps1.
#
#   curl -fsSL https://raw.githubusercontent.com/ChenezDigital/cyberdog/main/install.sh | sh
#
# Environment variables:
#   CYBERDOG_VERSION          release tag to install, e.g. v0.1.0 (default: latest)
#   CYBERDOG_INSTALL_DIR      where to put the program (default: ~/.local/bin)
#   CYBERDOG_REPO             GitHub repository to download from (default: ChenezDigital/cyberdog)
#   CYBERDOG_BASE_URL         download base URL; overrides CYBERDOG_REPO/CYBERDOG_VERSION (mirrors, testing)
#   CYBERDOG_NO_DESKTOP_ENTRY set to 1 to skip the application-menu entry on Linux
#
# Installing again updates Cyberdog in place; Cyberdog also updates itself from the same releases.
set -eu

REPO="${CYBERDOG_REPO:-ChenezDigital/cyberdog}"
VERSION="${CYBERDOG_VERSION:-latest}"
INSTALL_DIR="${CYBERDOG_INSTALL_DIR:-$HOME/.local/bin}"

say() { printf '%s\n' "cyberdog-install: $*"; }
die() { printf '%s\n' "cyberdog-install: error: $*" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

detect_target() {
    os=$(uname -s)
    arch=$(uname -m)
    case "$arch" in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
        *) die "unsupported CPU architecture: $arch (supported: x86_64, aarch64)" ;;
    esac
    case "$os" in
        # glibc builds: a GUI program loads the system's display libraries.
        Linux) echo "$arch-unknown-linux-gnu" ;;
        Darwin)
            # A shell running under Rosetta reports x86_64 on Apple silicon; prefer the native build.
            if [ "$arch" = x86_64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
                arch=aarch64
            fi
            echo "$arch-apple-darwin"
            ;;
        MINGW* | MSYS* | CYGWIN*)
            die "on Windows run this in PowerShell instead: irm https://raw.githubusercontent.com/$REPO/main/install.ps1 | iex" ;;
        *) die "unsupported OS: $os (supported: Linux, macOS; Windows via install.ps1)" ;;
    esac
}

download() {
    if has curl; then
        curl --proto '=https' --tlsv1.2 -fsSL "$1" -o "$2"
    elif has wget; then
        wget --https-only -qO "$2" "$1"
    else
        die "curl or wget is required"
    fi
}

# Some URLs used in testing are plain http on localhost; allow those explicitly.
download_any() {
    case "$1" in
        https://*) download "$1" "$2" ;;
        http://127.0.0.1* | http://localhost*)
            if has curl; then curl -fsSL "$1" -o "$2"; else wget -qO "$2" "$1"; fi ;;
        *) die "refusing non-HTTPS URL: $1" ;;
    esac
}

verify() {
    # $1 = directory containing the archive and its .sha256 file, $2 = checksum file name
    if has sha256sum; then
        (cd "$1" && sha256sum -c "$2" >/dev/null)
    elif has shasum; then
        (cd "$1" && shasum -a 256 -c "$2" >/dev/null)
    else
        die "sha256sum or shasum is required to verify the download"
    fi
}

# Cyberdog's icon in the user's icon theme (freedesktop.org hicolor), from the archive's icons/ folder: one PNG per
# size, and the SVG for any other. Prints the name the menu entry uses, or a stock icon when the archive has none.
install_icons() {
    src="$1/icons"
    if [ ! -f "$src/cyberdog-256.png" ]; then
        echo system-file-manager
        return
    fi
    theme="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor"
    for size in 16 24 32 48 64 128 256 512; do
        [ -f "$src/cyberdog-$size.png" ] || continue
        mkdir -p "$theme/${size}x${size}/apps"
        cp "$src/cyberdog-$size.png" "$theme/${size}x${size}/apps/cyberdog.png"
    done
    if [ -f "$src/cyberdog.svg" ]; then
        mkdir -p "$theme/scalable/apps"
        cp "$src/cyberdog.svg" "$theme/scalable/apps/cyberdog.svg"
    fi
    # A newer folder time tells desktops to look at the theme again. No icon cache is written here: other apps'
    # icons in this folder would be missing from it.
    touch "$theme"
    echo cyberdog
}

# An entry in the application menu (freedesktop.org), so Cyberdog starts like any other app. $2: its icon's name.
desktop_entry() {
    dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    mkdir -p "$dir"
    cat > "$dir/cyberdog.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Cyberdog
GenericName=File Transfer
Comment=Dual-pane file transfer for the local disk and cloud storage
Exec="$1" %U
Icon=$2
Terminal=false
Categories=Network;FileTransfer;
StartupWMClass=cyberdog
EOF
    if has update-desktop-database; then
        update-desktop-database "$dir" >/dev/null 2>&1 || true
    fi
    say "added Cyberdog to the application menu ($dir/cyberdog.desktop)"
}

main() {
    target=$(detect_target)
    if [ -n "${CYBERDOG_BASE_URL:-}" ]; then
        base="$CYBERDOG_BASE_URL"
    elif [ "$VERSION" = latest ]; then
        base="https://github.com/$REPO/releases/latest/download"
    else
        base="https://github.com/$REPO/releases/download/$VERSION"
    fi
    archive="cyberdog-$target.tar.gz"

    tmp=$(mktemp -d 2>/dev/null || mktemp -d -t cyberdog)
    trap 'rm -rf "$tmp"' EXIT INT TERM

    say "downloading $archive ($VERSION)"
    download_any "$base/$archive" "$tmp/$archive" || die "download failed: $base/$archive"
    download_any "$base/$archive.sha256" "$tmp/$archive.sha256" || die "checksum download failed"
    verify "$tmp" "$archive.sha256" || die "checksum mismatch for $archive"
    say "checksum verified"

    tar -xzf "$tmp/$archive" -C "$tmp"
    new="$tmp/cyberdog-$target/cyberdog"
    [ -f "$new" ] || die "$archive does not contain cyberdog-$target/cyberdog"
    mkdir -p "$INSTALL_DIR"
    dest="$INSTALL_DIR/cyberdog"
    # Copied beside the old program and renamed over it: a running Cyberdog keeps its file, and the swap is atomic.
    staged="$INSTALL_DIR/.cyberdog-install-$$"
    if ! { cp "$new" "$staged" && chmod 755 "$staged" && mv -f "$staged" "$dest"; }; then
        rm -f "$staged"
        die "could not install to $dest"
    fi
    say "installed $("$dest" --version) to $dest"

    if [ "$(uname -s)" = Linux ] && [ "${CYBERDOG_NO_DESKTOP_ENTRY:-0}" = 0 ]; then
        desktop_entry "$dest" "$(install_icons "$tmp/cyberdog-$target")"
    fi

    case ":$PATH:" in
        *":$INSTALL_DIR:"*) ;;
        *) say "note: $INSTALL_DIR is not on your PATH; to start Cyberdog from a terminal, add it in your shell profile:"
           say "  export PATH=\"$INSTALL_DIR:\$PATH\"" ;;
    esac
    say "Cyberdog uses rclone for connections; it offers to install it on first use (or see https://rclone.org/install/)"
}

main "$@"
