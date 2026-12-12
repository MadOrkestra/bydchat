# STATUS — read this first

**Last updated:** 2026-12-12, end of session 2 (P0 skeleton written, compiled, image accepted).
**Next action for a fresh agent:** the owner flashes `firmware/` from the host
(§5 step 1). The agent cannot: no board is attached to the sandbox.

This file is the handoff. `AGENTS.md` holds the standing rules; this file holds the
*state*: what exists, what has been proven, what has not, and what to do next.
Update it at the end of every session; keep it short.

---

## 1. Project in one paragraph

A from-scratch **Rust** port of **bitchat** (serverless BLE mesh messenger) to the
**board already on the desk**: `espflash board-info` says **classic ESP32, revision
v3.1, 4 MB flash, no PSRAM**, behind a USB-serial bridge — a Sunton
`ESP32-2432S028`-style CYD with a 2.8" 240×320 panel, **not** the ESP32-S3 the whole
research assumed. Research and design are complete and documented but written against
an S3; the only code so far is the **P0 skeleton** in `firmware/` (boot banner +
500 ms tick over UART0), written to prove the flash loop before anything real depends
on it. Plan of record: `docs/research/05-port-architecture-and-roadmap.md`
(phases P0 → P8), whose P0.5 → P8 phases now need an S3-vs-classic re-read (§4).

## 2. What exists

| Path | State |
|---|---|
| `README.md` | project overview, one-command quickstart, honest interop caveats |
| `AGENTS.md` | standing rules for agents (layers, codec, sources, secrets, commits) |
| `docs/README.md` | index and reading order |
| `docs/bringup-log.md` | board identification: **§1 filled from `espflash board-info` (classic ESP32 v3.1, 4 MB, no PSRAM)**; candidate A (S3) ruled out, candidate B (classic CYD) live but unconfirmed |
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
| `Cargo.toml` | workspace root: `members = ["firmware"]`, resolver 3, profiles |
| `.cargo/config.toml` | target `xtensa-esp32-none-elf`, `build-std = ["core"]`, `linker = "rust-lld"`, espflash runner |
| `rust-toolchain.toml` | `channel = "esp"` (Xtensa fork; esp-hal 1.3.0 needs its 1.100.0) |
| `firmware/` | **P0 skeleton**: `no_std` binary for classic ESP32, boot banner + 500 ms tick over UART0 (115200 via the bridge), GPIO4 heartbeat; see `firmware/README.md` |
| `Cargo.lock` | committed, as `02` requires (esp-radio pins are pre-release) |

No `crates/` yet and no display/BLE code — that is deliberate (see §5).

## 3. Proven vs assumed

**Verified on hardware (2026-12-12, board C):**
- **Phase P0 passed.** The P0 skeleton flashed over the CH340 bridge with
  `./flash-host.sh` and its tick line appeared on UART0 at 115200 through
  `espflash monitor` — the acceptance test of `05` §3 P0. The build → flash → monitor
  loop is now proven end to end, which is what the whole toolchain question hung on.
- GPIO4 drives a discrete LED: the heartbeat was seen blinking at 1 Hz, which is the
  first entry in the confirmed pin map (bringup log §4b).
- Still unconfirmed: the panel controller, the backlight pin, and whether touch is
  resistive (XPT2046 on SPI) or capacitive (I²C). The P0.5 probe discriminates.

**Verified in session 2 (2026-12-12), container only, no board:**
- The P0 skeleton **compiles for `xtensa-esp32-none-elf`** (and, before the board
  turned out to be a classic ESP32, for `xtensa-esp32s3-none-elf`) from the
  workspace root with esp-hal 1.3.0 / esp-bootloader-esp-idf 0.7.0 / esp-println
  0.18.0; the output is a `Tensilica Xtensa` ELF (checked with `file`).
- `cargo clippy --release -- -D warnings` and `cargo fmt --check` are clean.
- `espflash save-image --chip esp32 --flash-size 4mb` accepts the ELF: 85 KB app,
  2.07 % of the 4 MB table — espflash can build a bootloader-valid image from it.
- `rust-lld` (MabezDev LLVM fork, LLD 23.1.2, inside the esp toolchain) links the
  Xtensa ELF, so the separate `xtensa-esp32s3-elf-gcc` package is not required. The
  `esp-generate` scaffold assumes it and passes gcc-only flags (`-nostartfiles`,
  rejected by lld): do not copy its `build.rs`/`rustflags` verbatim.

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

0. **Which chip is the project target?** **Resolved 2026-12-12 — no longer a
   decision.** Owner: *"we will only develop for this board."* The single hardware
   target is the classic ESP32 CYD with touch (board C, `6c:c8:40:5c:fc`): `esp32` v3.1,
   4 MB flash, no PSRAM, BLE 4.2, CH340 bridge. Consequences for everything else:
   - no S3 support, no chip-selection cargo feature, no second CI target: the S3
     material in `01`/`02`/`05` is reference, not roadmap;
   - boards A and B are **test peers only** (A↔B direct, A↔B↔C relay), they never
     diverge in firmware;
   - the PSRAM/8 MB assumptions in `05` §2.1 are void; `research/08` §3 replaces them
     with a stripe budget, and `bringup-log.md` §1 holds the evidence. Options: (a) retarget the plan to classic ESP32 — no PSRAM framebuffers
   (150 KB/frame at 240×320 RGB565 must be striped), BLE 4.2 throughput/link count, no
   USB-JTAG, 4 MB flash for everything, but zero cost and **two nodes for interop
   testing from day one**; (b) buy/borrow an S3 CYD and keep the plan;
   (c) support both chips behind a build feature — esp-hal covers both, at the cost of
   two CI targets. `esp-radio` does expose BLE for `esp32` (`ble` feature pulls
   `esp-wifi-sys-esp32?/bt`). **Dual-role quality is now decision 0a**: settle it with
   a P3 spike before any UI work; if the controller cannot hold central + peripheral at
   once, the fallback is role time-slicing (`08` §4).
0a. **BLE dual role on the classic ESP32 controller.** bitchat needs peer and
   scanner at once; the chip is BLE 4.2 and the link count is unverified. P3 starts
   with a spike that advertises and scans from one board while connecting to another,
   logging both links and the negotiated MTU (`08` §4).
1. **Noise implementation:** `snow` (battle-tested, needs `alloc`) vs hand-rolled
   `no_std` on RustCrypto. Proposal stands: `snow` first.
2. **Persistence:** NVS layout for identity, nickname, favourites, last N messages.
3. **License files:** MIT OR Apache-2.0, to land with the first code.

## 5. Immediate next actions

1. ~~**Phase P0 on hardware**~~ — **done 2026-12-12**: flashed on board C, tick
   confirmed in the monitor (bringup log §6). The toolchain loop is proven.
2. **Phase P0.5 — Probe** — **done on board C 2026-12-12.** Display: solid magenta
   fill, primaries correct, so SCLK 14 / MOSI 13 / CS 15 / DC 2 and RGB/MADCTL 0x48 are
   confirmed, BL 21 inferred. Touch: **XPT2046 on SPI3** — SCLK 25, MOSI 32, MISO 39,
   CS 33, PENIRQ 36 — values track the finger and PENIRQ moves; no I²C device exists on
   16/17 or 22/23, so it is resistive, not capacitive. Remaining unknowns, both of
   which the *next* phase measures anyway: the exact panel controller (ILI9341 vs
   ST7789, decided by whether INVON flips white/black) and the touch coordinate
   transform (four-corner tap at P2). Raw touch samples hit the rails, so the P2 driver
   has to settle/discard readings. The command, if it needs re-running:

   ```sh
   ELF_REL=/target/xtensa-esp32-none-elf/release/probe ./flash-host.sh
   ```

   It scans I²C on two pin pairs, lights the backlight candidates 21 and 27, then
   initialises a generic panel on the classic-CYD SPI pins and fills magenta, red,
   green, blue, white — twice, once with INVON, once without. Every step prints a
   `PROBE …` line. Paste that log back and it goes into `docs/bringup-log.md`
   §2–§4b, which is the phase that turns "a Sunton-style CYD" into a pin map.
   Free DRAM is deliberately *not* in this probe: it needs an allocator and belongs
   with the BLE heap at P3 (`research/08` §3).
3. **Phase P1 — Display** — **passed on board C 2026-12-12**: the six colour bars came
   out in the right order and the 5×7 font is readable, so BGR/MADCTL and the glyph
   pipeline are right and `Config::inverted = false` (INVOFF) is the correct default.
   The panel model stays unidentified (no ID register read) but nothing needs it yet.
   `crates/cyd-board` holds the confirmed pin map, a chunked display driver
   (no framebuffer: 153.6 KB does not fit in DRAM), a 5×7 font written as legible
   ASCII rows and compiled to column bitmaps, and host tests for clipping, pixel byte
   order and glyph bits (10 tests, run with `./dev.sh test`). `firmware/src/bin/p1.rs`
   is the acceptance demo: full-screen fills, six colour bars, border, text, counter.
   Run it with:

   ```sh
   ELF_REL=/target/xtensa-esp32-none-elf/release/p1 ./flash-host.sh
   ```

   Acceptance met for colours and text. Not separately reported: full-screen fill
   coverage at the edges and counter smearing — both cosmetic, both re-checkable in P2.
4. **Phase P2 — Touch** — **partly passed on board C 2026-12-12**: all four corner taps
   registered, so the driver, the rail filter and the tap detection work. The
   *calibration*-dependent half is still unrecorded: rerun `p2` and paste the
   `P2 calibration: …`, `P2 check …` and `P2 tolerance: …` lines, which is what fills
   bringup-log §3 and lets a real `Touch` default be hard-coded. Written details:
   `crates/cyd-board`: `touch` (host-tested: rail rejection, median of 5, calibration
   derived from corner taps including swap/invert detection, clamping) and `xpt2046`
   (discards the first conversion after CS, then medians 5 samples per axis).
   `firmware/src/bin/p2.rs` runs the acceptance: four corner taps to measure the wiring,
   the same four again to print the pixel error, then live dots. Run it with:

   ```sh
   ELF_REL=/target/xtensa-esp32-none-elf/release/p2 ./flash-host.sh
   ```

   Acceptance: worst corner error under ~25 px and dots tracking the finger. The
   printed `P2 calibration: …` line is what finally fills bringup-log §3's coordinate
   transform row. Multi-touch is not a question here — the XPT2046 is single-point.
5. **Phase P4 — Codec** — started while the board is idle (no hardware needed).
   `crates/bitchat-proto` (no_std, no dependencies) now has the **frame** layer (v1 and v2
   headers, sender/recipient, route hops, signature, unknown flag bits preserved) and
   **padding** (256-byte wire stride, plus the legacy `len + 16` signing rule), with the
   upstream conformance gate passing: all three `binaryProtocol.frames` vectors decode,
   agree with their stated fields, and re-encode byte-identically. 15 host tests.
   Still to do in P4: TLV announce sections, peer-ID derivation (`SHA-256(key)[0..8]`,
   needs a SHA-256 decision), fragmentation, and the compressed-payload flag path. See
   `crates/bitchat-proto/README.md`.
6. **Then a BLE dual-role spike** (decision 0a) before P1 UI work gets deep: one board
   advertises *and* scans while connecting to another; log both links and the MTU.
   Everything architectural downstream depends on the answer.
7. Then P6 (chat between boards A/B/C) — see `05` §3 and the phase deltas in `08` §7.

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
- **`cargo +esp` needs rustup's shim first on `PATH`.** The esp toolchain ships a real
  `cargo` that ignores `+toolchain` and `rust-toolchain.toml`; with it ahead of
  `/opt/cargo/bin` every firmware build dies with `error: no such command: '+esp'`.
  Hit on 2026-12-12; `docker/entrypoint.sh` §4 now orders `PATH` and asserts
  `cargo +esp --version` at startup, and `dev.sh build` no longer passes `+esp` at all
  (it relies on `rust-toolchain.toml`).
- **The cargo build dir must live outside the bind mount.** It used to be the
  `target-cache` named volume mounted at `/work/target`; Docker creates such a volume
  root-owned, cargo runs as the unprivileged user, and every build died with
  `error: failed to create directory '/work/target/release'` (hit 2026-12-12, and no
  amount of `chown` on the host directory helps — the container never sees it).
  `CARGO_TARGET_DIR` is now `/target`, created and chowned in the image, so the volume
  is initialised with the right owner. Symptom of a stale volume: the container's
  startup report warns, and `docker volume rm bitchat-cyd_target-cache` fixes it.
- All three boards enumerate as `/dev/cu.usbserial-21440` (identical CH340 serial
  strings), so a port name cannot select a board: flash and monitor one at a time.

## 7. Environment notes

- The `vb` sandbox has **no Docker daemon and no board**: flashing and `board-info`
  happen on the host through `./dev.sh`. This session's sandbox did expose the esp
  toolchain (`cargo 1.100.0`, `espflash 4.7.0`, `rust-lld`), so build + clippy can be
  verified agent-side; only touching the board is out of reach. `target/` there is
  root-owned — build with `CARGO_TARGET_DIR=/tmp/...`.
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
