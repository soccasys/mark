#!/usr/bin/env bash
set -euo pipefail

APP_ID="com.soccasys.mark"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
BIN_DIR="${MARK_BIN_DIR:-$HOME/.local/bin}"
APPS_DIR="${DATA_HOME}/applications"
ICONS_DIR="${DATA_HOME}/icons/hicolor"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [[ "${1:-}" == "--uninstall" ]]; then
    rm -f "${APPS_DIR}/${APP_ID}.desktop"
    for sz in 48 128 256 512; do
        rm -f "${ICONS_DIR}/${sz}x${sz}/apps/${APP_ID}.png"
    done
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t "${ICONS_DIR}" >/dev/null 2>&1 || true
    fi
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "${APPS_DIR}" >/dev/null 2>&1 || true
    fi
    echo "Removed Mark desktop entry and icons from ${DATA_HOME}"
    exit 0
fi

# Locate assets whether invoked from an extracted release archive or from the git repo.
if [[ -f "${SCRIPT_DIR}/assets/icons/mark-256.png" ]]; then
    ROOT_DIR="${SCRIPT_DIR}"
elif [[ -f "${SCRIPT_DIR}/../../assets/icons/mark-256.png" ]]; then
    ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"
else
    echo "error: could not locate assets/icons/mark-*.png relative to ${SCRIPT_DIR}" >&2
    exit 1
fi

DESKTOP_SRC="${ROOT_DIR}/assets/linux/${APP_ID}.desktop"
if [[ ! -f "${DESKTOP_SRC}" ]]; then
    echo "error: could not locate ${DESKTOP_SRC}" >&2
    exit 1
fi

# Install binary if bundled alongside the script (release archive) unless --desktop-only is passed.
EXEC_CMD="mark"
if [[ "${1:-}" != "--desktop-only" && -x "${ROOT_DIR}/mark" ]]; then
    mkdir -p "${BIN_DIR}"
    install -m 755 "${ROOT_DIR}/mark" "${BIN_DIR}/mark"
    EXEC_CMD="${BIN_DIR}/mark"
    echo "Installed binary -> ${BIN_DIR}/mark"
fi

mkdir -p "${APPS_DIR}"
for sz in 48 128 256 512; do
    src="${ROOT_DIR}/assets/icons/mark-${sz}.png"
    if [[ -f "${src}" ]]; then
        mkdir -p "${ICONS_DIR}/${sz}x${sz}/apps"
        install -m 644 "${src}" "${ICONS_DIR}/${sz}x${sz}/apps/${APP_ID}.png"
    fi
done

sed "s|^Exec=.*|Exec=${EXEC_CMD} %F|" "${DESKTOP_SRC}" > "${APPS_DIR}/${APP_ID}.desktop"
chmod 644 "${APPS_DIR}/${APP_ID}.desktop"

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "${ICONS_DIR}" >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${APPS_DIR}" >/dev/null 2>&1 || true
fi

echo "Installed ${APP_ID}.desktop and hicolor icons into ${DATA_HOME}"
