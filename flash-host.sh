#!/usr/bin/env bash
#
# flash-host.sh — the HOST-side flash workflow (macOS / no USB passthrough).
#
# Docker Desktop on macOS cannot pass USB serial devices into containers, so
# `./dev.sh flash` never sees the board there. Instead:
#
#   ./flash-host.sh            build in the container, copy the ELF out, flash + monitor
#   ./flash-host.sh nobuild    skip the build, flash the previously copied ELF
#   ./flash-host.sh board      espflash board-info on the host
#   ./flash-host.sh monitor    espflash monitor on the host (no flashing)
#
# Overrides: ESPFLASH_PORT=/dev/cu.usbserial-XXXX ./flash-host.sh
#            ELF_OUT=/path/to/elf ./flash-host.sh nobuild
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "$0")" && pwd -P)"
cd "$SCRIPT_DIR"

# Override to flash the probe:  ELF_REL=/target/xtensa-esp32-none-elf/release/probe ./flash-host.sh
ELF_REL="${ELF_REL:-/target/xtensa-esp32-none-elf/release/bitchat-cyd}"
ELF_OUT="${ELF_OUT:-$SCRIPT_DIR/bitchat-cyd.elf}"

die() { printf 'flash-host.sh: %s\n' "$*" >&2; exit 1; }
say() { printf '\033[1;36m▸\033[0m %s\n' "$*"; }

command -v espflash >/dev/null 2>&1 || \
    die "espflash not found on the host — install with: cargo install --locked espflash@4.7.0"

# compose file selection, same as dev.sh (macOS override strips USB devices)
COMPOSE_FILES=(-f compose.yaml)
[ "$(uname -s)" = "Darwin" ] && COMPOSE_FILES+=(-f compose.macos.yaml)
compose() { docker compose "${COMPOSE_FILES[@]}" "$@"; }

# --- serial port (host side) ---------------------------------------------------
if [ -z "${ESPFLASH_PORT:-}" ]; then
    for candidate in /dev/cu.usbserial-* /dev/cu.usbmodem* /dev/tty.usbserial-* /dev/ttyACM*; do
        if [ -e "$candidate" ]; then ESPFLASH_PORT="$candidate"; break; fi
    done
fi
if [ -z "${ESPFLASH_PORT:-}" ] || [ ! -e "$ESPFLASH_PORT" ]; then
    die "no USB serial device found — plug in the board, or set ESPFLASH_PORT=/dev/cu.usbserial-XXXX"
fi
say "port: $ESPFLASH_PORT"

cmd="${1:-flash}"
[ $# -gt 0 ] && shift || true

case "$cmd" in
    board|info) espflash board-info --port "$ESPFLASH_PORT" "$@"; exit 0 ;;
    monitor)    espflash monitor --port "$ESPFLASH_PORT" "$@"; exit 0 ;;
esac

# --- build inside the container and copy the ELF out ---------------------------
if [ "$cmd" = "nobuild" ]; then
    [ -f "$ELF_OUT" ] || die "$ELF_OUT not found — run './flash-host.sh' (with build) first"
else
    say "building in the container (./dev.sh build)"
    ./dev.sh build
    say "copying ELF out of the container's target volume"
    compose run --rm dev sh -c "cat '$ELF_REL'" > "$ELF_OUT"
fi
[ -s "$ELF_OUT" ] || die "$ELF_OUT is empty or missing"

say "flashing $ELF_OUT"
espflash flash --monitor --port "$ESPFLASH_PORT" "$ELF_OUT" "$@"
