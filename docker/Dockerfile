# syntax=docker/dockerfile:1.7
#
# bitchat-cyd development image
#
# A fresh, self-contained toolchain for the classic-ESP32 CYD firmware (board C):
# Rust for the `xtensa-esp32-none-elf` target, espflash/probe-rs for the board,
# gh + git for the repo, and the Vibe agent, so the same container can build,
# flash and read the boot log.
#
# Nothing secret is baked in: tokens arrive as environment variables at run time
# and .env files are masked by compose (see compose.yaml and docker/README.md).
#
# Build:  docker compose build
# Run:    docker compose run --rm dev
#
FROM debian:trixie-slim

ARG DEBIAN_FRONTEND=noninteractive

# Identity of the in-container user; match your host uid/gid so files created in
# the bind-mounted workspace are not root-owned on the host.
ARG USER_NAME=dev
ARG USER_UID=1000
ARG USER_GID=1000

# Pinned tool versions (checked on crates.io 2026-12-12)
ARG PIN_ESPFLASH=4.7.0
ARG PIN_ESP_GENERATE=2.0.0
ARG PIN_PROBE_RS=0.32.0
ARG PIN_UV_PYTHON=3.13
ARG INSTALL_PROBE_RS=false

# ---------------------------------------------------------------------------
# 1. System packages
# ---------------------------------------------------------------------------
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential pkg-config libssl-dev libudev-dev \
        clang libclang-dev llvm \
        git curl ca-certificates xz-utils unzip zip jq less file \
        make cmake ninja-build \
        python3 python3-venv \
        udev usbutils iproute2 procps psmisc \
        passwd \
        bash-completion locales \
    && rm -rf /var/lib/apt/lists/* \
    && sed -i 's/^# *en_US.UTF-8/en_US.UTF-8/' /etc/locale.gen && locale-gen

ENV LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8 TERM=xterm-256color

# ---------------------------------------------------------------------------
# 2. GitHub CLI (authenticates from GH_TOKEN / GITHUB_TOKEN at run time)
# ---------------------------------------------------------------------------
RUN mkdir -p -m 0755 /etc/apt/keyrings \
    && curl -fsSL https://cli.github.com/packages/githubcli-archive-keyring.gpg \
         -o /etc/apt/keyrings/githubcli-archive-keyring.gpg \
    && chmod go+r /etc/apt/keyrings/githubcli-archive-keyring.gpg \
    && echo "deb [signed-by=/etc/apt/keyrings/githubcli-archive-keyring.gpg] https://cli.github.com/packages stable main" \
         > /etc/apt/sources.list.d/github-cli.list \
    && apt-get update && apt-get install -y --no-install-recommends gh \
    && rm -rf /var/lib/apt/lists/*

# ---------------------------------------------------------------------------
# 3. uv + the Vibe agent (same install path Vibe itself uses: `uv tool install`)
# ---------------------------------------------------------------------------
RUN curl -LsSf https://astral.sh/uv/install.sh | env UV_INSTALL_DIR=/usr/local/bin sh

ENV UV_TOOL_DIR=/opt/uv/tools \
    UV_TOOL_BIN_DIR=/usr/local/bin \
    UV_PYTHON_INSTALL_DIR=/opt/uv/python

RUN uv tool install --python ${PIN_UV_PYTHON} mistral-vibe && vibe --version

# ---------------------------------------------------------------------------
# 4. Rust: stable toolchain (host tests) + Xtensa `esp` toolchain (firmware)
# ---------------------------------------------------------------------------
# RUSTUP_HOME/CARGO_HOME stay root-owned under /opt so a UID change does not
# invalidate these layers; the binaries land in /opt/cargo/bin, on everyone's PATH.
ENV RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/opt/cargo \
    PATH=/opt/cargo/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin

RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs -o /tmp/rustup-init.sh \
    && sh /tmp/rustup-init.sh -y --profile minimal --default-toolchain stable \
         --component rustfmt --component clippy --no-modify-path \
    && rm -f /tmp/rustup-init.sh

RUN cargo install --locked \
        espflash@${PIN_ESPFLASH} \
        cargo-espflash@${PIN_ESPFLASH} \
        esp-generate@${PIN_ESP_GENERATE}

RUN if [ "$INSTALL_PROBE_RS" = "true" ]; then \
        cargo install --locked probe-rs-tools@${PIN_PROBE_RS}; \
    fi

# Xtensa support is a Rust fork; espup installs it as the `esp` toolchain.
RUN cargo install --locked espup \
    && espup install --targets esp32s3 \
    && rustup toolchain list \
    && espflash --version

# espup writes its env script into $HOME (root at build time); copy it somewhere
# readable so the unprivileged user can source it too.
RUN if [ -f /root/export-rs.sh ]; then cp /root/export-rs.sh /usr/local/bin/export-rs.sh; fi \
    && [ -e /usr/local/bin/export-rs.sh ] && chmod 0755 /usr/local/bin/export-rs.sh || true

# ---------------------------------------------------------------------------
# 5. Unprivileged user whose uid/gid match the host
# ---------------------------------------------------------------------------
# The host gid often already exists in Debian (macOS: 20 = dialout), so reuse
# it instead of failing; and never swallow useradd errors — a missing user
# breaks `USER dev` at container start with "no matching entries in passwd".
# useradd/groupadd live in /usr/sbin, which the PATH set above does not
# include — call them by absolute path.
RUN if ! getent group "${USER_GID}" >/dev/null 2>&1; then \
        /usr/sbin/groupadd --gid "${USER_GID}" "${USER_NAME}"; \
    fi \
    && /usr/sbin/useradd --uid "${USER_UID}" --gid "${USER_GID}" -m -s /bin/bash "${USER_NAME}" \
    && id "${USER_NAME}"

RUN chmod -R a+rX /opt/rustup /opt/cargo /opt/uv

ENV CARGO_HOME=/home/${USER_NAME}/.cargo \
    PATH=/home/${USER_NAME}/.cargo/bin:/opt/cargo/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin \
    RUST_BACKTRACE=1 \
    CARGO_TARGET_DIR=/target \
    ESPFLASH_PORT=/dev/ttyACM0 \
    HOME=/home/${USER_NAME}

# Volumes are initialised from the image, so create every mount point here with
# the right owner: cargo cache, persisted credentials, tool caches.
# CARGO_TARGET_DIR is /target, deliberately NOT /work/target: a named volume mounted
# inside the bind mount is created root-owned by Docker and cargo (running as the
# unprivileged user) then fails with "failed to create directory /work/target/release".
# Outside the bind mount the volume is initialised from this image, so it inherits
# the ownership set here.
RUN mkdir -p "${CARGO_HOME}" "/target" "/home/${USER_NAME}/.secrets" "/home/${USER_NAME}/.cache" "/home/${USER_NAME}/.config" \
    && chown -R "${USER_UID}:${USER_GID}" \
         "${CARGO_HOME}" "/target" "/home/${USER_NAME}/.secrets" "/home/${USER_NAME}/.cache" "/home/${USER_NAME}/.config"

COPY docker/entrypoint.sh /usr/local/bin/entrypoint.sh
COPY docker/git-credential-gh.sh /usr/local/bin/git-credential-gh.sh
RUN chmod 0755 /usr/local/bin/entrypoint.sh /usr/local/bin/git-credential-gh.sh

WORKDIR /work
USER ${USER_NAME}

ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
CMD ["bash"]
