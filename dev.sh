#!/usr/bin/env bash
#
# One command that brings up the whole development stack.
#
#   ./dev.sh                 -> build the image if needed, then start the Vibe agent
#                               inside it, with the board attached and Rust ready
#   ./dev.sh shell           -> plain bash in the same container
#   ./dev.sh build           -> cargo +esp build --release
#   ./dev.sh flash [ELF]     -> espflash flash --monitor (default: release binary)
#   ./dev.sh board           -> espflash board-info
#   ./dev.sh monitor         -> espflash monitor
#   ./dev.sh secrets         -> show which credentials are persisted (names only)
#   ./dev.sh forget-creds    -> delete the persisted credentials
#   ./dev.sh <cmd> [args...] -> run any command inside the container
#
# Everything the container needs is derived on the host: uid/gid (file ownership),
# the serial device's group (so the unprivileged user can open it), and the
# credentials. Credentials you export once are captured into the persistent
# `vibe-secrets` volume (0600, outside the repo), so after a rebuild, a
# `compose down` or a reboot you can restart with no environment at all.
#
# Override with env vars: ESPFLASH_PORT, DIALOUT_GID, USER_UID, USER_GID,
# MISTRAL_API_KEY, GH_TOKEN, SKIP_BUILD=1.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "$0")" && pwd -P)"
cd "$SCRIPT_DIR"
ROOT="$PWD"

die() { printf 'dev.sh: %s\n' "$*" >&2; exit 1; }
say() { printf '\033[1;36m▸\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!\033[0m %s\n' "$*" >&2; }

# --- 1. prerequisites --------------------------------------------------------
command -v docker >/dev/null 2>&1 || die "docker not found"
docker compose version >/dev/null 2>&1 || die "docker compose v2 not found (try 'docker compose version')"
docker info >/dev/null 2>&1 || die "cannot talk to the Docker daemon (is it running? are you in the docker group?)"

# --- 2. host identity, so files in the bind mount stay yours -----------------
export USER_UID="${USER_UID:-$(id -u)}"
export USER_GID="${USER_GID:-$(id -g)}"

# --- 3. find the board and its group ----------------------------------------
if [ -z "${ESPFLASH_PORT:-}" ]; then
    for candidate in /dev/ttyACM0 /dev/ttyACM1 /dev/ttyUSB0 /dev/ttyUSB1; do
        if [ -e "$candidate" ]; then ESPFLASH_PORT="$candidate"; break; fi
    done
fi
export ESPFLASH_PORT="${ESPFLASH_PORT:-/dev/ttyACM0}"

if [ -e "$ESPFLASH_PORT" ]; then
    export DIALOUT_GID="${DIALOUT_GID:-$(stat -c '%g' "$ESPFLASH_PORT" 2>/dev/null || stat -f '%g' "$ESPFLASH_PORT")}"
    say "board: $ESPFLASH_PORT (group $DIALOUT_GID)"
else
    export DIALOUT_GID="${DIALOUT_GID:-20}"
    warn "no board at $ESPFLASH_PORT - the container starts anyway, flashing will fail until it is plugged in"
fi

# --- 4. tokens: environment only --------------------------------------------
# A host-side .env (gitignored) is sourced if present, so `cp .env.example .env`
# works as documented. Inside the container that same path is masked with
# /dev/null (compose.yaml), so this never reaches the image or the agent.
if [ -f "$ROOT/.env" ]; then
    set -a
    # shellcheck disable=SC1091
    . "$ROOT/.env"
    set +a
fi
# Never fall back to the host's gh login: the container only gets a token you
# export explicitly (the entrypoint then persists it in the vibe-secrets volume).
if [ -z "${GH_TOKEN:-}" ] && [ -z "${GITHUB_TOKEN:-}" ]; then
    warn "GH_TOKEN/GITHUB_TOKEN is not set: git/gh in the container stay unauthenticated until you export a token once (it then persists)"
fi
# No MISTRAL_API_KEY check on purpose: the agent key is configured by signing
# in inside Vibe on its first run in the container, never forwarded from here.
export GH_TOKEN="${GH_TOKEN:-}" GITHUB_TOKEN="${GITHUB_TOKEN:-}" MISTRAL_API_KEY="${MISTRAL_API_KEY:-}"

# --- 5. compose flags -------------------------------------------------------
COMPOSE_FILES=(-f compose.yaml)
case "$(uname -s)" in
    Darwin) COMPOSE_FILES+=(-f compose.macos.yaml); warn "macOS: USB serial passthrough is unavailable; build works, flashing needs a Linux host or a VM" ;;
    Linux)  : ;;
    *)      warn "unsupported host $(uname -s); device passthrough may fail" ;;
esac
compose() { docker compose "${COMPOSE_FILES[@]}" "$@"; }

# --- 6. make sure the .env mask targets exist -------------------------------
mkdir -p .vb/.vibe

# --- 7. build once (cached after the first run) -----------------------------
if [ "${SKIP_BUILD:-0}" != "1" ]; then
    if ! docker image inspect bitchat-cyd-dev:local >/dev/null 2>&1; then
        say "first run: building the image (several minutes, ~5 GB)"
    fi
    compose build
fi

# --- 8. dispatch ------------------------------------------------------------
cmd="${1:-agent}"
if [ $# -gt 0 ]; then shift; fi

run_in() { compose run --rm dev "$@"; }

# The build directory is bind-mounted from the host and cargo writes into it as
# *your* uid. One left behind by a root container is unwritable, and cargo then
# fails three layers down with
#   error: failed to create directory `/work/target/release`
# Create it here, owned by you, and fail early with the fix if a previous root
# run owns it.
prepare_build_dir() {
    local dir="$ROOT/target" owner
    if [ ! -e "$dir" ]; then
        mkdir -p "$dir"
        return
    fi
    if [ ! -d "$dir" ]; then
        die "$dir exists but is not a directory"
    fi
    if [ ! -w "$dir" ]; then
        owner="$(stat -c '%u' "$dir" 2>/dev/null || stat -f '%u' "$dir" 2>/dev/null || echo '?')"
        die "$dir is owned by uid $owner, but the container builds as your uid $(id -u) and cannot write there.
     keep the cache:  sudo chown -R \"$(id -u):$(id -g)\" \"$dir\"
     drop the cache:  sudo rm -rf \"$dir\""
    fi
}

case "$cmd" in
    agent|vibe)
        say "starting Vibe inside the dev container (VIBE_HOME=/work/.vb/.vibe)"
        run_in vibe "$@"
        ;;
    shell|bash)
        run_in bash "$@"
        ;;
    build)
        prepare_build_dir
        # No `+esp`: rust-toolchain.toml pins `channel = "esp"`, so a plain `cargo`
        # resolves it through the rustup shim. That also keeps working on an image
        # built before the PATH fix in docker/entrypoint.sh: a toolchain cargo
        # ignores `+toolchain` but still builds for the target pinned in
        # .cargo/config.toml.
        say "cargo build --release (channel 'esp' via rust-toolchain.toml)"
        run_in cargo build --release "$@"
        ;;
    flash)
        prepare_build_dir
        elf="${1:-target/xtensa-esp32-none-elf/release/bitchat-cyd}"
        if [ $# -gt 0 ]; then shift; fi
        # target/ is a named volume, so the ELF is not on the host: let espflash
        # report a missing file rather than checking here.
        say "espflash flash --monitor $elf"
        run_in espflash flash --monitor --port "$ESPFLASH_PORT" "$elf" "$@"
        ;;
    board|info)
        run_in espflash board-info --port "$ESPFLASH_PORT" "$@"
        ;;
    monitor)
        run_in espflash monitor --port "$ESPFLASH_PORT" "$@"
        ;;
    test)
        prepare_build_dir
        # No host crates exist yet (only the `no_std` firmware). When crates/ lands this
        # needs the host target and to exclude the firmware, e.g.
        #   cargo +stable test --target "$(rustc +stable -vV | sed -n 's/^host: //p')"
        # otherwise .cargo/config.toml's xtensa target + build-std applies.
        say "host unit tests (stable toolchain)"
        run_in cargo test "$@"
        ;;
    secrets)
        # Show which credentials are persisted. Key names only, never values.
        say "persisted credentials (vibe-secrets volume):"
        compose run --rm --no-deps dev sh -lc '
            f="$HOME/.secrets/env"
            if [ -s "$f" ]; then
                printf "  %-20s %s\n" "KEY" "SET"
                for k in MISTRAL_API_KEY GH_TOKEN GITHUB_TOKEN GIT_AUTHOR_NAME GIT_AUTHOR_EMAIL; do
                    v=$(grep -m1 "^$k=" "$f" | cut -d= -f2-)
                    [ -n "$v" ] && printf "  %-20s yes (%s chars)\n" "$k" "${#v}"
                done
                printf "  file: %s (mode %s)\n" "$f" "$(stat -c %a "$f")"
            else
                printf "  none yet: export MISTRAL_API_KEY / GH_TOKEN on the next run\n"
            fi'
        ;;
    forget-creds)
        [ "${FORCE:-0}" = "1" ] || { printf 'This deletes the persisted credentials (vibe-secrets volume). Continue? [y/N] '; read -r a; case "$a" in y|Y) ;; *) die "cancelled" ;; esac; }
        docker volume rm $(docker volume ls -q -f name=bitchat-cyd_vibe-secrets) 2>/dev/null || warn "no persisted credentials found"
        say "credentials removed; the next run will capture what you export"
        ;;
    -h|--help|help)
        sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'
        ;;
    *)
        run_in "$cmd" "$@"
        ;;
esac
