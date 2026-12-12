# STATUS — read this first

**Last updated:** 2026-12-12, at the end of the first research session.
**Next action for a fresh agent:** confirm Phase P0 (see §5), then run the probe.

This file is the handoff. `AGENTS.md` holds the standing rules; this file holds the
*state*: what exists, what has been proven, what has not, and what to do next.
Update it at the end of every session; keep it short.

---

## 1. Project in one paragraph

A from-scratch **Rust** port of **bitchat** (serverless BLE mesh messenger) to the
**ESP32-S3 CYD variant already on the desk**: Sunton `ESP32-2432S028`-style board,
ESP32-S3 module, 2.8" 240×320 SPI panel with touch. Research and design are
complete and documented; **no firmware code exists yet**. Plan of record:
`docs/research/05-port-architecture-and-roadmap.md` (phases P0 → P8).

## 2. What exists

| Path | State |
|---|---|
| `README.md` | project overview, one-command quickstart, honest interop caveats |
| `AGENTS.md` | standing rules for agents (layers, codec, sources, secrets, commits) |
| `docs/README.md` | index and reading order |
| `docs/bringup-log.md` | board identification + pin map: **candidate A/B filled in, nothing confirmed on hardware** |
| `docs/research/01` | hardware: CYD family map, S3 variants, pin tables, §10 identification procedure |
| `docs/research/02` | Rust on S3: esp-hal/esp-radio vs esp-idf, `trouble-host` dual role, display/touch crates, crypto |
| `docs/research/03` | bitchat protocol v2.2.1 from source: types, header, padding, TLVs, Noise XX, flood control |
| `docs/research/04` | line-level analysis of `hackerhouse-opensource/bitchat-esp32` (the C/Zephyr port) |
| `docs/research/05` | the plan: wire-format decision, stack, architecture, memory budget, roadmap, risks |
| `docs/research/06` | containerised toolchain: rationale, udev, USB passthrough, failure modes |
| `docs/research/07` | source verification: 115 URLs checked, what failed, what is still UNVERIFIED |
| `docker/` | `Dockerfile` (Rust + Xtensa + espflash + gh + vibe), `entrypoint.sh`, `git-credential-gh.sh`, `99-espressif.rules`, `README.md` |
| `compose.yaml`, `compose.macos.yaml` | workspace mount, device passthrough, `.env` masks, persistent volumes |
| `dev.sh` | one command: agent / shell / build / flash / board / monitor / test / secrets |

Nothing else. No `firmware/`, no `crates/` yet — that is deliberate (see §5).

## 3. Proven vs assumed

**Verified in the first session (trust these):**
- bitchat wire format, packet types, padding buckets, GATT UUIDs — read from upstream
  source at a pinned commit; the C firmware's conflicting type table is documented
  with file:line evidence in `04`.
- crate versions/dates (esp-hal 1.3.0, espflash 4.7.0, trouble-host 0.8.0, mipidsi
  0.10.0, snow 0.10.3…), Docker Hub image tags, ESP32-S3 BLE capability quote.
- Shell/YAML syntax of everything in `docker/` and `dev.sh`; `dev.sh` dispatch
  against a stub `docker`; the credential store end-to-end in a fake `$HOME`.

**Assumed, not verified (do not build on these silently):**
- The Docker image has **never been built**; the toolchain has **never** compiled
  anything; **nothing has been flashed**. First `./dev.sh` on the host is the test.
- `espup install --targets esp32s3` is the correct invocation *as of the espup
  release seen on 2026-12-12*; drop `--targets` if a newer espup rejects it.
- Which of candidate A / candidate B in `docs/bringup-log.md` §4a matches the board.
- Whether `trouble-host` dual-role works on this board in practice (maintainer
  endorses it; few shipping users).
- `compose.macos.yaml` uses Compose `!reset` tags → needs Compose ≥ 2.24.

## 4. Open decisions

1. **Noise implementation:** `snow` (battle-tested, needs `alloc`) vs hand-rolled
   `no_std` on RustCrypto. Proposal stands: `snow` first.
2. **Persistence:** NVS layout for identity, nickname, favourites, last N messages.
3. **License files:** MIT OR Apache-2.0, to land with the first code.

## 5. Immediate next actions

1. `./dev.sh` → `./dev.sh board` → `./dev.sh shell` then `cargo +esp --version`.
   Fix the Dockerfile if the Xtensa step disagrees with reality; re-run.
2. **Phase P0** — workspace skeleton (`firmware/`, `crates/bitchat-proto`,
   `crates/bitchat-noise`, `crates/cyd-board`), a binary that logs over
   USB-Serial-JTAG and blinks something. Done when the log appears in
   `./dev.sh monitor`.
3. **Phase P0.5 — Probe** — throwaway binary that prints board-info, scans I²C
   `0x08–0x77`, tries candidate A then B panel init, sweeps backlight pins.
   Fill `docs/bringup-log.md` §1–§4b from its output. This is the phase that turns
   the board from "a Sunton-style S3" into a pin map.
4. Then P1 (display), P2 (touch), P3 (BLE shape) — see `05` §3.

Do **not** start with UI, protocol polish or the Nostr path. The roadmap order is
there because each phase's failure mode is invisible from the phase above it.

## 6. Traps already paid for (do not rediscover)

- The ESP32-C6 reference firmware is **not** wire-compatible with current apps; its
  `0x01 = message` matches no upstream version. Use upstream vectors (`04` §4.2).
- Padding applies to **Noise frames only**, 256-byte stride; not to every packet.
- `payload_len` from the wire must be validated before parsing (the C firmware does
  not, and can read past its buffer).
- The S3's `esp-radio` BLE is behind an `unstable` feature at a pre-release version:
  pin exact versions, keep `Cargo.lock` committed.
- GPIO0/3/45/46 are strapping pins; candidate A puts DC and backlight on 46 and 45,
  so the panel must not drive them during boot.
- `brltty` and `ModemManager` grab USB-serial ports on desktop Linux; if `espflash`
  sees no port, that is the usual culprit.

## 7. Environment notes

- The `vb` sandbox has **no Docker daemon and no Rust**: build/flash happens on the
  host through `./dev.sh`, not inside the sandbox.
- Credentials persist in the `vibe-secrets` volume (`~/.secrets/env`, 0600); repo
  `.env` files are masked with `/dev/null`. `./dev.sh secrets` shows key names only.
- `.research/` holds scratch clones of the upstream repos (git-ignored, deletable).
- A git repository exists (`.git`, branch `main`) but **has no commits yet**: the
  first `git add -A && git commit` is still to do. `.gitignore` already excludes
  `.vb/`, `.research/`, `.env*`, `target/`, `*.bin`, `*.elf`.
- Files written by the first session are **root-owned** (the sandbox ran as root)
  but world-readable: modes were normalised to 644 for data and 755 for scripts, so
  a normal host user can read and run them. To take ownership:
  `sudo chown -R "$(id -u):$(id -g)" /workspace`.
