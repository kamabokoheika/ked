#!/bin/sh
# ked installer - downloads the latest release binary for your platform.
#
#   curl -fsSL https://raw.githubusercontent.com/kamabokoheika/ked/main/install.sh | sh
#
# Supported: Linux x86_64/aarch64 (musl static), macOS x86_64/aarch64,
#            Termux (Android aarch64). Windows: please grab the zip from
#            https://github.com/kamabokoheika/ked/releases
#
# Overrides (mostly for testing / forced installs):
#   KED_INSTALL_DIR=/path   install destination (default: /usr/local/bin,
#                           $PREFIX/bin on Termux, ~/.local/bin as fallback)
#   KED_OS=Linux            force OS (Linux | Darwin)
#   KED_ARCH=x86_64         force arch (x86_64 | aarch64)
set -eu

REPO="kamabokoheika/ked"

fetch() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$1"
    elif command -v wget >/dev/null 2>&1; then
        wget -qO- "$1"
    else
        echo "ked installer: need curl or wget" >&2
        exit 1
    fi
}

fetch_to() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL -o "$2" "$1"
    else
        wget -qO "$2" "$1"
    fi
}

# ---- platform ------------------------------------------------------------

os=${KED_OS:-$(uname -s)}
arch_in=${KED_ARCH:-$(uname -m)}
forced=0
[ -n "${KED_OS:-}" ] || [ -n "${KED_ARCH:-}" ] && forced=1

case "$arch_in" in
    x86_64|amd64)  arch="x86_64" ;;
    aarch64|arm64) arch="aarch64" ;;
    *)
        echo "ked installer: unsupported architecture '$arch_in'" >&2
        exit 1
        ;;
esac

if [ "$os" = "Linux" ] && [ -n "${TERMUX_VERSION:-}" ]; then
    asset="android-$arch"
elif [ "$os" = "Linux" ]; then
    asset="linux-$arch-musl"
elif [ "$os" = "Darwin" ]; then
    asset="macos-$arch"
else
    echo "ked installer: unsupported OS '$os'." >&2
    echo "  Windows: download the zip from https://github.com/$REPO/releases" >&2
    exit 1
fi

# ---- resolve the latest release (no jq required) --------------------------

tag=$(fetch "https://api.github.com/repos/$REPO/releases/latest" |
    grep -m1 '"tag_name"' |
    sed -E 's/.*"v?"?([0-9][0-9.]*)".*/\1/')
if [ -z "$tag" ]; then
    echo "ked installer: could not resolve the latest release" >&2
    echo "  (no release published yet, or GitHub API rate limit from this IP)" >&2
    exit 1
fi

url="https://github.com/$REPO/releases/download/v$tag/ked-$tag-$asset.tar.gz"
echo "ked installer: $url"

# ---- download & extract ----------------------------------------------------

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fetch_to "$url" "$tmp/ked.tgz"
tar -xzf "$tmp/ked.tgz" -C "$tmp"
bin="$tmp/ked-$tag-$asset"
if [ ! -f "$bin" ]; then
    echo "ked installer: binary not found in the archive" >&2
    exit 1
fi
chmod +x "$bin"

# ---- install ---------------------------------------------------------------

SUDO=""
if [ -n "${KED_INSTALL_DIR:-}" ]; then
    dest="$KED_INSTALL_DIR"
elif [ "$asset" = "android-$arch" ] && [ -n "${PREFIX:-}" ]; then
    dest="$PREFIX/bin"
elif [ -w /usr/local/bin ] || [ "$(id -u)" = "0" ]; then
    dest="/usr/local/bin"
elif command -v sudo >/dev/null 2>&1; then
    dest="/usr/local/bin"
    SUDO="sudo"
else
    dest="$HOME/.local/bin"
fi
mkdir -p "$dest"

if [ -w "$dest" ]; then
    cp "$bin" "$dest/ked"
    chmod 755 "$dest/ked"
else
    $SUDO cp "$bin" "$dest/ked" && $SUDO chmod 755 "$dest/ked"
fi

echo "ked installer: installed to $dest/ked"

# On forced installs (e.g. cross-installing from another OS) the binary may
# not be executable here - that is fine, skip the smoke check in that case.
if [ "$forced" = "0" ]; then
    "$dest/ked" --version | sed -n 1p
fi
