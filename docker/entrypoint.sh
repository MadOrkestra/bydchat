#!/usr/bin/env bash
# Entrypoint for the bitchat-cyd development container.
#
# Responsibilities, in order:
#   1. make sure the mounted workspace (and Vibe's state dir) exist and are writable
#   2. wire git to the GH_TOKEN environment variable (no token on disk)
#   3. load the Xtensa toolchain environment (espup's export-rs.sh)
#   4. print a short capability report, so a broken device/permission is obvious
#   5. exec the requested command
set -euo pipefail

log() { printf '[entrypoint] %s\n' "$*" >&2; }

WORKDIR="${WORKDIR:-/work}"
VIBE_HOME="${VIBE_HOME:-$WORKDIR/.vb/.vibe}"

# --- 1. workspace + Vibe state ------------------------------------------------
if [ -d "$WORKDIR" ]; then
    mkdir -p "$VIBE_HOME" 2>/dev/null || log "WARNING: cannot create $VIBE_HOME (check the bind mount's uid)"
else
    log "WARNING: $WORKDIR does not exist; did you mount the workspace?"
fi

# Git refuses to operate on a repo owned by another uid; the workspace is
# intentionally host-owned, so trust it explicitly.
git config --global --add safe.directory "${WORKDIR}" 2>/dev/null || true
git config --global init.defaultBranch main 2>/dev/null || true
git config --global --get user.email >/dev/null 2>&1 || \
    git config --global user.email "${GIT_AUTHOR_EMAIL:-dev@localhost}" 2>/dev/null || true
git config --global --get user.name >/dev/null 2>&1 || \
    git config --global user.name "${GIT_AUTHOR_NAME:-developer}" 2>/dev/null || true

# --- 2. credentials: environment first, then the persisted store -------------
# Credentials live in a dedicated volume (HOME/.secrets), NOT in the repository: a
# repo .env file is masked with /dev/null by compose, and a token passed on the
# first run is captured here so later runs need no environment at all.
SECRETS_DIR="${SECRETS_DIR:-$HOME/.secrets}"
SECRETS_FILE="$SECRETS_DIR/env"
SECRET_KEYS="MISTRAL_API_KEY GH_TOKEN GITHUB_TOKEN GIT_AUTHOR_NAME GIT_AUTHOR_EMAIL"

mkdir -p "$SECRETS_DIR" 2>/dev/null && chmod 700 "$SECRETS_DIR" 2>/dev/null || true
[ -f "$SECRETS_FILE" ] || { umask 077; : >> "$SECRETS_FILE"; }
chmod 600 "$SECRETS_FILE" 2>/dev/null || true

# Load stored values, but never override a variable the caller exported.
loaded=""
set -f
while IFS='=' read -r key value; do
    case "$key" in ""|\#*) continue ;; esac
    case " $SECRET_KEYS " in
        *" $key "*) ;;
        *) continue ;;
    esac
    if [ -z "$(printenv "$key" 2>/dev/null || true)" ] && [ -n "$value" ]; then
        export "$key=$value"
        loaded="$loaded $key"
    fi
done < "$SECRETS_FILE"

# Capture anything new (or rotated) that the caller provided.
stored=""
for key in $SECRET_KEYS; do
    value="$(printenv "$key" 2>/dev/null || true)"
    [ -n "$value" ] || continue
    case "$value" in
        *'
'*) log "WARNING: $key contains a newline; not persisted (export it each run)"; continue ;;
    esac
    if grep -q "^${key}=" "$SECRETS_FILE" 2>/dev/null; then
        if [ "$(grep "^${key}=" "$SECRETS_FILE" | head -n1 | cut -d= -f2-)" != "$value" ]; then
            tmp="$(mktemp)"
            grep -v "^${key}=" "$SECRETS_FILE" > "$tmp" || true
            printf '%s=%s\n' "$key" "$value" >> "$tmp"
            mv "$tmp" "$SECRETS_FILE"
            stored="$stored ${key}(updated)"
        fi
    else
        printf '%s=%s\n' "$key" "$value" >> "$SECRETS_FILE"
        stored="$stored $key"
    fi
done
set +f

[ -n "$loaded" ] && log "credentials: loaded from $SECRETS_DIR (${loaded# })"
[ -n "$stored" ] && log "credentials: persisted to $SECRETS_DIR (${stored# }), 0600, outside the repo"
if [ -z "$loaded$stored" ] && [ ! -s "$SECRETS_FILE" ]; then
    log "credentials: none yet - export MISTRAL_API_KEY / GH_TOKEN once and they will be kept"
fi

# --- 3. git credentials: read from the environment at call time ---------------
if [ -n "${GH_TOKEN:-}" ] || [ -n "${GITHUB_TOKEN:-}" ]; then
    git config --global credential."https://github.com".helper /usr/local/bin/git-credential-gh.sh
    log "git: GitHub HTTPS credentials come from the environment (no token written to disk)"
else
    log "git: no GH_TOKEN/GITHUB_TOKEN in the environment; pushes over HTTPS will fail"
fi
if [ -n "${GIT_AUTHOR_NAME:-}${GIT_AUTHOR_EMAIL:-}" ]; then
    [ -n "${GIT_AUTHOR_NAME:-}" ]  && git config --global user.name "$GIT_AUTHOR_NAME"
    [ -n "${GIT_AUTHOR_EMAIL:-}" ] && git config --global user.email "$GIT_AUTHOR_EMAIL"
fi

# --- 4. Xtensa toolchain environment -----------------------------------------
# espup installs the toolchain under RUSTUP_HOME and bundles an esp-clang. Rather
# than sourcing espup's script (written for the build-time $HOME), point at the
# locations directly, which works for whatever uid runs the container.
#
# PATH ORDER MATTERS. The esp toolchain ships its own real `cargo`/`rustc`
# binaries, which ignore both `+toolchain` and rust-toolchain.toml's `channel`.
# If that directory precedes rustup's shims, `cargo +esp build` dies with
#     error: no such command: `+esp`
# (observed 2026-12-12). So: rustup shims first, toolchain dirs after them.
ESP_TOOLCHAIN_DIR="${RUSTUP_HOME:-/opt/rustup}/toolchains/esp"

SHIM_DIR=""
for candidate in "${HOME}/.cargo/bin" /opt/cargo/bin; do
    if [ -x "${candidate}/rustup" ] || [ -x "${candidate}/cargo" ]; then
        SHIM_DIR="$candidate"
        break
    fi
done

TOOLCHAIN_PATH=""
if [ -d "$ESP_TOOLCHAIN_DIR" ]; then
    esp_clang="$(ls -d "${ESP_TOOLCHAIN_DIR}"/xtensa-esp32-elf-clang/esp-*/esp-clang 2>/dev/null | head -n1 || true)"
    TOOLCHAIN_PATH="${ESP_TOOLCHAIN_DIR}/bin"
    if [ -n "$esp_clang" ]; then
        export LIBCLANG_PATH="${esp_clang}/lib"
        TOOLCHAIN_PATH="${esp_clang}/bin:${TOOLCHAIN_PATH}"
        # The board is a classic ESP32; the s3 pair is kept so an S3 build in this
        # same image still finds a compiler.
        export CC_xtensa_esp32_none_elf="${esp_clang}/bin/clang"
        export AR_xtensa_esp32_none_elf="${esp_clang}/bin/llvm-ar"
        export CC_xtensa_esp32s3_none_elf="${esp_clang}/bin/clang"
        export AR_xtensa_esp32s3_none_elf="${esp_clang}/bin/llvm-ar"
    fi
elif [ -f /usr/local/bin/export-rs.sh ]; then
    # shellcheck disable=SC1091
    . /usr/local/bin/export-rs.sh
fi

if [ -n "$SHIM_DIR" ] && [ -n "$TOOLCHAIN_PATH" ]; then
    export PATH="${SHIM_DIR}:${TOOLCHAIN_PATH}:${PATH}"
elif [ -n "$SHIM_DIR" ]; then
    export PATH="${SHIM_DIR}:${PATH}"
elif [ -n "$TOOLCHAIN_PATH" ]; then
    export PATH="${TOOLCHAIN_PATH}:${PATH}"
fi

# --- 5. capability report ----------------------------------------------------
if command -v rustc >/dev/null 2>&1; then
    log "rustc: $(rustc --version)"
fi
# Check the invocation that actually builds the firmware, not merely that the
# toolchain exists: this is the failure mode that PATH order above prevents.
if command -v cargo >/dev/null 2>&1 && cargo +esp --version >/dev/null 2>&1; then
    log "xtensa: $(cargo +esp --version 2>/dev/null | head -n1) via 'cargo +esp'"
elif rustup toolchain list 2>/dev/null | grep -q '^esp'; then
    log "WARNING: esp toolchain installed but 'cargo +esp' fails - a non-rustup cargo shadows the shims (cargo: $(command -v cargo))"
else
    log "WARNING: no esp toolchain found; firmware builds will fail"
fi
command -v espflash >/dev/null 2>&1 && log "espflash: $(espflash --version 2>/dev/null | head -n1)"
command -v gh >/dev/null 2>&1 && log "gh: $(gh --version | head -n1)"

# Cargo writes into the bind-mounted build dir; one left root-owned by an earlier
# container fails every build with "failed to create directory .../release".
CARGO_TARGET="${CARGO_TARGET_DIR:-/work/target}"
if [ -d "$CARGO_TARGET" ]; then
    if [ ! -w "$CARGO_TARGET" ]; then
        owner_uid="$(stat -c '%u' "$CARGO_TARGET" 2>/dev/null || echo '?')"
        log "WARNING: $CARGO_TARGET is not writable by uid $(id -u) (owner uid $owner_uid) - cargo builds will fail"
        log "         on the host run: sudo chown -R \"\$(id -u):\$(id -g)\" ${CARGO_TARGET#/work/}"
    fi
else
    mkdir -p "$CARGO_TARGET" 2>/dev/null || log "WARNING: cannot create $CARGO_TARGET"
fi

PORT="${ESPFLASH_PORT:-/dev/ttyACM0}"
# Only complain about a missing board when the command actually needs one: the
# macOS/Linux-without-passthrough workflow builds in the container and flashes
# on the host (flash-host.sh), so a build-only run has no device by design.
NEEDS_SERIAL=0
case "${1:-}" in
    *espflash*|*monitor*) NEEDS_SERIAL=1 ;;
esac
if [ -e "$PORT" ]; then
    if [ -r "$PORT" ] && [ -w "$PORT" ]; then
        log "serial: $PORT is readable and writable; flashing should work"
    else
        log "serial: $PORT exists but is not readable/writable by uid $(id -u) - add --group-add <dialout gid>"
    fi
elif [ "$NEEDS_SERIAL" = "1" ]; then
    log "serial: $PORT not present - flashing needs the device passed with --device"
else
    log "serial: no board on $PORT (fine for a build; flash-host.sh flashes from the host)"
fi

# --- 6. run ------------------------------------------------------------------
exec "$@"
