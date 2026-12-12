# Development container

One image that can compile for the ESP32-S3, flash the board, read the boot log,
and run the Vibe agent — built fresh, with no secrets inside it.

| Piece | What it is |
|---|---|
| Base | `debian:trixie-slim` |
| Rust | stable (host tests) + Xtensa `esp` toolchain via `espup install --targets esp32s3` |
| Flashing | `espflash` / `cargo-espflash` **4.7.0**, optional `probe-rs-tools` 0.32.0 (`INSTALL_PROBE_RS=true`) |
| Scaffolding | `esp-generate` 2.0.0 |
| Repo tooling | `git`, `gh`, `jq`, `make`, `cmake`, `ninja` |
| Agent | `uv` + `mistral-vibe` (`vibe`, from the same `uv tool` install path) |
| Secrets | **none** — tokens come from the environment, `.env` files are masked |

Files: `Dockerfile`, `entrypoint.sh`, `git-credential-gh.sh`, `99-espressif.rules`,
and `../compose.yaml`.

## One command

From the repository root:

```bash
export GH_TOKEN=...               # a token created for this container, for git+gh
./dev.sh                          # sign in to Mistral inside Vibe on its first run
```

`./dev.sh` builds the image if it is missing, works out your uid/gid and the
board's serial device from the host, then starts the **agent inside the
container** with Rust, espflash and the board attached. Sub-commands:

| Command | Effect |
|---|---|
| `./dev.sh` | start Vibe inside the container (agent can build and flash) |
| `./dev.sh shell` | plain bash in the same container |
| `./dev.sh build` | `cargo +esp build --release` |
| `./dev.sh flash [ELF]` | `espflash flash --monitor` (default: release binary) |
| `./dev.sh board` | `espflash board-info` |
| `./dev.sh monitor` | `espflash monitor` |
| `./dev.sh test` | host-side unit tests on the stable toolchain |
| `./dev.sh <cmd> …` | anything else, inside the container |

Raw compose is still there if you prefer it (`docker compose run --rm dev`).

`./dev.sh` derives the serial device's group itself (`DIALOUT_GID=$(stat -c '%g'
/dev/ttyACM0)`); with raw compose you have to pass it:

```bash
DIALOUT_GID=$(stat -c '%g' /dev/ttyACM0) docker compose run --rm dev
```

If your board revision uses a CH340/CP210x instead of the S3's native USB:
`ESPFLASH_PORT=/dev/ttyUSB0 docker compose run --rm dev` (and adjust the udev rule
for that vendor — 1a86 / 10c4).

## Credentials: export once, then they persist

Credentials are handled in two layers, and neither one puts a secret in the repo
or in an image layer.

**1. Persisted store (survives everything).** On the first run the entrypoint
copies any of these it receives into a dedicated volume at `~/.secrets/env`
(mode `0600`, `~/.secrets` mode `0700`):

| Variable | Used for |
|---|---|
| `GH_TOKEN` / `GITHUB_TOKEN` | `gh` and `git push` over HTTPS |
| `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL` | commit identity |

The agent's Mistral key is deliberately **not** forwarded: sign in inside Vibe on
its first run in the container. Use a GitHub token created for this container
(a fine-grained PAT or a dedicated bot), never the host's `gh auth token` —
`./dev.sh` no longer falls back to the host login.

So this is a complete workflow:

```bash
export GH_TOKEN=...                                       # once (container-specific token)
./dev.sh                                                  # captured, then used
docker compose down                                       # spin down
./dev.sh                                                  # no env needed: loaded from the volume
```

A variable you export always overrides the stored value (that is how you rotate a
key). The volume is `bitchat-cyd_vibe-secrets`, outside the workspace and outside
git; `./dev.sh secrets` lists which keys are stored (names and lengths only),
`./dev.sh forget-creds` deletes them.

**2. Repo `.env` masking (the `/dev/null` workaround).** Independently, every
`.env` file in the workspace is bind-mounted from `/dev/null`, so it exists inside
the container but is always empty:

```yaml
- /dev/null:/work/.env:ro
- /dev/null:/work/.vb/.vibe/.env:ro
```

This is the belt-and-braces part: even if a project `.env` (or Vibe's own key file
at `$VIBE_HOME/.env`) contains keys, nothing in the container can read them. The
only path in is the environment, and the only persistence out is the 0600 store
above. Add one line per extra path you want masked.

`git` is pointed at `/usr/local/bin/git-credential-gh.sh`, which echoes the token
from the environment on each `get` — so `git push` works and no token lands in
`~/.git-credentials`.

`VIBE_HOME` defaults to `/work/.vb/.vibe`, so Vibe's **sessions and config** live
in the workspace and survive rebuilds; `.vb/` is in `.gitignore`.

## Using it

| Task | Command |
|---|---|
| Interactive shell | `docker compose run --rm dev` |
| One-off command | `docker compose run --rm dev cargo +esp build --release` |
| Host-side unit tests | `docker compose run --rm dev cargo test` (stable toolchain, x86) |
| Flash + monitor | `docker compose run --rm dev espflash flash --monitor …` |
| Debug (probe-rs) | rebuild with `INSTALL_PROBE_RS=true`, then `probe-rs run --chip esp32s3 …` |
| Generate a new project | `docker compose run --rm dev esp-generate --chip esp32s3 firmware` |
| Run the agent | `docker compose run --rm dev vibe` |

The entrypoint prints a capability report on every start (rustc version, `esp`
toolchain present?, `espflash` version, and whether `$ESPFLASH_PORT` is readable
and writable), so a permissions or device problem is visible before you build.

## Caches and ownership

- The build cache is the `target-cache` volume mounted at `/target`, **not**
  `/work/target`: a named volume inside the bind mount is created root-owned and the
  unprivileged user cannot write it (that failed on 2026-12-12).
- `cargo-home` and `target-cache` are named volumes: rebuilds stay fast and the
  host workspace does not fill with root-owned artifacts.
- The container user is `dev` with `USER_UID`/`USER_GID` build args, so files it
  creates in the bind mount are owned by **you**. Rebuild with
  `USER_UID=$(id -u) USER_GID=$(id -g) docker compose build` if your ids differ
  from 1000.
- Changing `USER_UID`/`USER_GID` rebuilds only the last cheap layers; Rust lives
  in `/opt` for exactly that reason.

## Caveats

- **Linux only, really.** `devices:` needs a Docker daemon with direct hardware
  access. macOS Docker Desktop cannot pass USB serial devices at all — run the
  toolchain natively there. On Windows, attach via WSL2 (`usbipd attach --wsl`)
  and run Docker inside WSL2; the USB-Serial-JTAG path is known to be fragile
  under WSL2, so a cheap USB-UART bridge is often the pragmatic choice.
- A container started *before* the board was plugged in never sees the node;
  restart it (or add `--device-cgroup-rule`).
- `brltty` on some distros grabs USB-serial adapters; if `espflash` sees no port,
  check `sudo systemctl stop brltty-udev.service`.
- The `.env` masks require the parent directory to exist; run `mkdir -p .vb/.vibe`
  on a fresh clone.
- **Unverified in this repository so far**: the image has not been built in this
  environment (no Docker daemon available), so treat the Dockerfile as reviewed
  but not yet proven. `docker compose config` and the shell scripts were
  syntax-checked; build and flash are the first things to validate on a host.
