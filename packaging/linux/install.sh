#!/bin/sh
set -eu

REPO="Sanekek/SiFlux"
VERSION="${SIFLUX_VERSION:-}"
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"

usage() {
    cat <<'EOF'
Install SiFlux for Linux x86-64 into ~/.local/bin and ~/.local/share.

Usage:
  install.sh [--version <tag>]

Options:
  --version <tag>  Install a specific release tag (e.g. v0.1.0). Defaults to latest release.
  -h, --help       Show this help message.
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --version)
            if [ "$#" -lt 2 ]; then
                echo "Error: --version requires a release tag." >&2
                exit 1
            fi
            VERSION="$2"
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "Error: unknown argument: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
done

OS="$(uname -s)"
ARCH="$(uname -m)"
if [ "$OS" != "Linux" ] || [ "$ARCH" != "x86_64" ]; then
    echo "Error: this installer supports Linux x86_64 (detected: ${OS} ${ARCH})." >&2
    exit 1
fi

for cmd in curl tar sha256sum awk; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "Error: required command '$cmd' not found." >&2
        exit 1
    fi
done

if [ -z "$VERSION" ]; then
    VERSION="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
        | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
    if [ -z "$VERSION" ]; then
        echo "Error: could not resolve latest release tag. Pass --version <tag> explicitly." >&2
        exit 1
    fi
fi

ARCHIVE="siflux-${VERSION}-linux-x86_64.tar.gz"
BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

echo "Downloading SiFlux ${VERSION}..."
curl -fsSL -o "${TMP_DIR}/${ARCHIVE}" "${BASE_URL}/${ARCHIVE}"
curl -fsSL -o "${TMP_DIR}/SHA256SUMS.txt" "${BASE_URL}/SHA256SUMS.txt"

echo "Verifying SHA-256 checksum..."
(
    cd "$TMP_DIR"
    awk -v f="$ARCHIVE" '$2 == f { found=1; print } END { exit !found }' SHA256SUMS.txt \
        | sha256sum -c -
)

tar -xzf "${TMP_DIR}/${ARCHIVE}" -C "$TMP_DIR"
SRC_DIR="${TMP_DIR}/siflux-${VERSION}-linux-x86_64"

mkdir -p \
    "$BIN_DIR" \
    "${DATA_DIR}/applications" \
    "${DATA_DIR}/metainfo" \
    "${DATA_DIR}/icons/hicolor/256x256/apps" \
    "${DATA_DIR}/licenses/siflux"

install -m 0755 "${SRC_DIR}/siflux" "${BIN_DIR}/siflux"
install -m 0644 "${SRC_DIR}/siflux.png" "${DATA_DIR}/icons/hicolor/256x256/apps/org.siflux.SiFlux.png"
install -m 0644 "${SRC_DIR}/org.siflux.SiFlux.desktop" "${DATA_DIR}/applications/org.siflux.SiFlux.desktop"
install -m 0644 "${SRC_DIR}/org.siflux.SiFlux.metainfo.xml" "${DATA_DIR}/metainfo/org.siflux.SiFlux.metainfo.xml"
install -m 0644 "${SRC_DIR}/LICENSE" "${DATA_DIR}/licenses/siflux/LICENSE"
install -m 0644 "${SRC_DIR}/THIRD-PARTY-LICENSES.txt" "${DATA_DIR}/licenses/siflux/THIRD-PARTY-LICENSES.txt"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q "${DATA_DIR}/applications" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f "${DATA_DIR}/icons/hicolor" || true
fi

echo "Installed SiFlux ${VERSION} to ${BIN_DIR}/siflux."
case ":${PATH}:" in
    *":${BIN_DIR}:"*) ;;
    *)
        echo "Note: ${BIN_DIR} is not in your PATH. Add it to your shell profile to run 'siflux'."
        ;;
esac
echo "For USB board uploads and serial monitor access, add your user to the 'dialout'"
echo "group (Debian/Ubuntu/Fedora) or 'uucp' group (Arch) and re-login."
