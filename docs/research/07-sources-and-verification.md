# 07 — Sources, link check and verification status

Research date: **2026-12-12**. This note records how the claims in `01`–`06` were
checked, what broke, and what is still unconfirmed, so the next person knows which
sentences to re-test instead of re-reading everything.

**Re-checked 2026-12-13**, when the repository had code to run: §2 now separates what
was *read* from what was *built and measured*, §2c lists what running the code
disproved, and §4 has been pruned of items that are settled. The rule has not changed —
a claim is verified when someone ran it, not when a page fetched.

---

## 1. Method

| Step | What was done |
|---|---|
| Primary sources first | Protocol facts come from upstream source files at a pinned commit (`permissionlesstech/bitchat` @ `669d5ea1`, tag `v2.2.1`), not from blog summaries. Hardware facts come from vendor datasheets/wiki/schematic pages. |
| Source code over prose | Where a README and the code disagreed, the code won and the disagreement is recorded (e.g. `04` §4.2 on packet type tables; `03` on zlib vs LZ4). |
| Version and date capture | Every crate/board claim carries the version and the date it was read (crates.io metadata, `git tag`, Docker Hub tags). |
| Own re-derivation | Key numbers were re-computed rather than copied: 320×240×2 bytes = 153.6 KB, ~31 ms at 40 MHz; 8-byte peer ID = SHA-256 prefix; padding buckets to 2048. |
| Link check | All 115 unique URLs in `01`–`06` were fetched with a browser-like user agent and HTTP status recorded (§3). |
| **Build and run, not just read** | From 2026-12-13: `cargo +esp build`/`clippy`, the four crates' host tests, `espflash save-image`, and on the owner's desk flash + monitor. Anything asserted in `05`–`08` about the toolchain, memory or pins now rests on one of these. |
| Explicit uncertainty | Anything not confirmed is marked **UNVERIFIED** inline and listed again in the owning document. |

## 2. What was verified first-hand in this session (2026-12-12, by reading)

- Repo metadata for `hackerhouse-opensource/bitchat-esp32` and
  `permissionlesstech/bitchat` via the GitHub REST API (stars, forks, licence,
  created/pushed dates, default branch, release tags `v1.1` … `v2.2.1`).
- The full source of `bitchat-esp32` was cloned and read (4,270-line `main.c`,
  765-line `bitchat_crypto.c`, 206-line protocol header); every claim in `04`
  cites a file and line.
- Upstream wire constants read directly from
  `localPackages/BitFoundation/Sources/BitFoundation/{MessageType,MessagePadding}.swift`
  at `main` **and** at tags `v1.1`, `v1.8.1`, plus the original July-2025 commit
  `20ebaa109c`, to establish that the ESP32 firmware's `0x01 = message` matches no
  published version.
- GATT UUIDs read from `bitchat/Services/BLE/BLEService.swift:18,20`, confirming
  `…4B5A` = testnet/DEBUG and `…4B5C` = mainnet (the C firmware hard-codes mainnet
  while its comment claims testnet).
- Crate versions and release dates via `crates.io/api/v1` (esp-hal 1.3.0,
  espflash 4.7.0, trouble-host 0.8.0, mipidsi 0.10.0, snow 0.10.3, …).
- Docker Hub tag list for `espressif/idf-rust` (`esp32s3_latest`,
  `esp32s3_1.95.0.0`, …).
- The ESP32-S3 BLE capabilities quote ("advertisement extension", "2 Mbps PHY",
  "Coded PHY") from Espressif's own product page — **moot for this board**, which is
  BLE 4.2.
- The runtime this research ran in (Debian 13, python 3.14.11, `vibe 3.2.3`, no
  Docker daemon, no Rust) — which is why `06` insists the toolchain must live in the
  agent's own image. The "no Rust" half is no longer true; see §2b.

### 2b. Verified by building and running (2026-12-13)

Measured in this repository, with the commands quoted:

| Claim | How it was checked | Result |
|---|---|---|
| The toolchain builds this chip | `cargo +esp build --release` — run **here on 2026-12-13** as well as in CI, after `7c3ed2b` made the BLE stack a default feature | all six bins built (`bitchat-cyd`, `probe`, `p1`, `p2`, `p3`, `p4`); CI's clippy is `-D warnings` clean at `6dbe968` |
| rust-lld links Xtensa, no GCC/binutils needed | the builds above, plus `espflash save-image --chip esp32 --flash-size 4mb` — re-run here 2026-12-13 | accepted; `bitchat-cyd` 85,312 B and `p3` 355,344 B in a 4,128,768-byte app partition |
| Wire format matches upstream | `cargo +stable test -p bitchat-proto --target <host> --features selftest` — run here 2026-12-13 | **81 tests**, including the conformance gate over the vendored `wire-format-test-vectors.json` and an Ed25519 case whose signature was produced by OpenSSL, not by the library under test |
| Board support maths is right | `cargo +stable test -p cyd-board --target <host>` — run here | **23 tests** |
| Mesh policy is right | `cargo +stable test -p bitchat-mesh --target <host>` — run here | **36 tests**, including signature enforcement (an announce verifies against its own key, a forgery is dropped and not relayed) |
| Noise XX matches the official vectors | `cargo +stable test -p bitchat-noise --target <host>` — run here | **17 tests**, reproduces upstream's `bitchatTests/Noise/NoiseTestVectors.json` (cacophony and snow transcripts) byte for byte; empty-payload XX lengths 32/96/64 |
| Noise spec revision | Noise spec rev 34, 2018-07-11 — page fetched 2026-12-13 and the revision/date read off it | confirmed |
| The board's pins and touch behaviour | owner runs of `probe`, `p1`, `p2` on the board | recorded in `docs/bringup-log.md` §2–§4b; 12/12 buttons hit, worst offset 13 px |
| CI is green | GitHub Actions at commit `6dbe968`, as recorded for this session — the run was not re-fetched here | both jobs green |
| Versions in `06` are current | `crates.io/api/v1`, re-read 2026-12-13 | unchanged: espflash 4.7.0, esp-generate 2.0.0, esp-hal 1.3.0, esp-radio 1.0.0-rc.0 (pre-release; 0.18.0 stable), esp-rtos 0.5.0, trouble-host 0.8.0, probe-rs-tools 0.32.0, mipidsi 0.10.0, snow 0.10.3 |
| What the sandbox is now | `cargo +esp --version`, `cargo +stable --version`, `espflash --version`, `docker` | `+esp` 1.100.0-nightly, `+stable` 1.100.1, espflash 4.7.0, **no Docker daemon**; `/work/target` is root-owned, so builds need `CARGO_TARGET_DIR=/tmp/…` |

### 2c. What building it disproved or corrected

- **`06` §2.4's "the sandbox has no Rust toolchain"** — true on 2026-12-12, false on
  2026-12-13. Corrected in place.
- **This note's own "the image has not been built"** — it has been, on the owner's
  host, and it flashed P0 through P2. It still cannot be built inside this sandbox.
- **`docs.esp-rs.org` "refuses automated fetching"** — it answered `200` to a
  browser-UA `curl` on 2026-12-13. Content still not machine-verified, but the link
  is not dead.
- **"40 MHz SPI"** (`02` §5.1, `05` §2.1, `08` §5) — the driver that passes P1/P2 on
  this board runs the panel at **10 MHz**. The 40 MHz figures are arithmetic, not this
  board's configuration.
- **"PSRAM/stripe framebuffers"** (`05` §2.1, `08` §3) — the shipped driver keeps no
  frame, line *or* stripe buffer: `cyd-board::display` streams clipped rectangles in
  64-px (128-byte) chunks. Both documents now say so.
- **Panel/touch identification by vendor procedure** (`01` §10, `05` §1.1) — it was
  answered by the P0.5 probe instead: XPT2046 on SPI3, and the panel works with the
  generic init. The vendor tables stayed a hypothesis until a probe step passed.
- **`espup -x esp32s3`** (`06` §2.1, first draft) — the flag is `--targets` (checked
  against espup 0.19.0 in CI), and `--targets esp32s3` still builds `xtensa-esp32-none-elf`.
- **BLE behind `unstable` in `esp-radio` 1.0.0-rc.0** — still true, and the firmware
  now enables `esp-hal/requires-unstable` for it, which retires the old "we can't take
  `unstable` this early" argument in `05` §2.

## 3. Link check results

115 unique URLs across `01`–`06`; **101 returned 200/3xx**, 14 flagged (2026-12-12):

| Status | URL | Reason / action |
|---|---|---|
| 403 | `api.github.com/repos/permissionlesstech/bitchat` (+ `/releases`, `/security-advisories`) | unauthenticated GitHub API rate limit (60/h) exhausted during the run; the same endpoints answered 200 earlier and again on 2026-12-13, so this was rate limiting, not a dead link |
| 404 | `crates.io/crates/<name>` (11 URLs) | crates.io's HTML frontend answers 404 to non-browser clients (SPA). The **API** endpoint `crates.io/api/v1/crates/<name>` returns 200, and `docs.rs/<name>` is stable — `06` links to `docs.rs` |
| 404 | `raw.githubusercontent.com/esp-rs/espup/main/install.sh` | that install script path no longer exists; the supported route is `cargo install --locked espup && espup install`, which `docker/Dockerfile` and CI both use |

Re-checked on **2026-12-13** (7 representative URLs, same browser-UA `curl`):
`noiseprotocol.org/noise.html`, `docs.esp-rs.org/book/`, `github.com/esp-rs/espflash`,
`github.com/embassy-rs/trouble`, `api.github.com/repos/permissionlesstech/bitchat`,
`github.com/esp-rs/espup`, `hub.docker.com/r/espressif/idf-rust/tags` — all **200**.
Still 404 on that date, as above: `crates.io/crates/esp-hal` (SPA) and the espup
`install.sh` raw path.

Notes:

- A 200 proves the page exists, not that it still says what it said. Anything
  version-dependent should be re-read before relying on it — which is what §2b tried
  to do for everything the code now depends on.
- `RUSTUP_HOME`/`CARGO_HOME`-style facts in `06` come from reading the Dockerfile, not
  from a URL; that is why `06` cites the files themselves.

## 4. Still unverified (collected)

Pruned on 2026-12-13: the board's chip, flash, PSRAM absence, pin map and touch
controller are measured (`docs/bringup-log.md`); the toolchain, the wire format and the
Noise vectors are run.

From `01` (hardware): Freenove FNK0104B flash/PSRAM size; panel controller per batch;
Waveshare 2.8 audio BCK pin (48 vs 18 in vendor docs); Guition JC3248W535 touch
controller/address; marketplace "ESP32-S3 CYD" pinouts; Elecrow "CrowPanel Advance"
S3 2.8"; Makerfabs S3 modules; current prices. Most of these are about boards nobody
here owns — the project targets classic ESP32 only.

From `02` (Rust): `esp-idf-sys` cold-build wall-clock; measured FPS of Rust GUIs on
SPI panels (all performance numbers in `02` are arithmetic, not benchmarks — and the
board runs its panel at 10 MHz, not the 40 MHz the arithmetic assumed); RustCrypto
cycle counts on this 240 MHz core (the `02` figures were for the S3's core); whether
scanning works through `esp-idf-svc`'s NimBLE wrapper; Zephyr+Rust dual-role
viability; licence text of Espressif's radio blobs. `snow`'s heap/stack footprint no
longer matters: `bitchat-noise` is allocator-free by construction (`05` §6).

From `03` (protocol): no CVE identifier found in a primary source; blog-reported
January-2026 "cache poisoning" and Android "zero-click mesh DoS" have matching
hardening commits but no advisory text; real BLE connection parameters (neither client
requests them); whether `announceV2` (0x2C) ships with this layout; whether a frozen
specification is intended at all. Added 2026-12-13: how peers actually react to a
compressed payload we refuse to inflate — the vector only proves we can *read* one
stored block, not what a stock app sends.

From `04` (repo analysis): whether the firmware has ever interoperated with a stock app
version (its README log is self-produced); behaviour of its `0x20` fragment path
against upstream; effect of `west.yml` tracking Zephyr `main` on reproducibility.

From `06` (dev env): the image builds and flashes on the owner's host, but a rebuild
from the tracked Dockerfile has **not** been done since; `espup` is unpinned inside the
image, so the same Dockerfile can produce different toolchains. Not buildable in this
sandbox (no Docker daemon).

New, and blocking later phases:

- **`esp-radio` 1.0.0-rc.0 BLE for `esp32`: compiles, but never run.** The feature graph
  says the controller is there (`ble` → `esp-wifi-sys-esp32?/bt`), the workspace pins
  `esp32` + `ble`, and `firmware/src/bin/p3.rs` links and builds as of `7c3ed2b`
  (verified here: `cargo +esp build --release` produced all six bins). What is still
  unverified is **behaviour**: dual role, link count, negotiated MTU and free heap have
  never been observed on a board.
- **Dual role, link count, negotiated MTU, free DRAM with BLE up** — all four need the
  P3 spike on a desk (`08` §4). None of them is measured.
- **Which chunk sizes iOS/Android actually send** under a live connection — `03`/`STATUS`
  give 469/500 from source reading; no capture exists.
- **Ed25519**: no crate chosen, no implementation, so signature interop is untested.
- **Panel controller model** (ILI9341 vs ST7789): still unidentified, still not needed.
- **QEMU covering classic `esp32`**, and `espflash`'s default partition table being
  right for this 4 MB part.

## 5. Reproducing this research

```bash
# protocol source of truth, pinned
git clone https://github.com/permissionlesstech/bitchat && cd bitchat && git checkout 669d5ea1
# the ESP32-C6 reference implementation
git clone --depth 1 https://github.com/hackerhouse-opensource/bitchat-esp32
# crate versions as of the research date
curl -sS https://crates.io/api/v1/crates/esp-hal | jq '.crate.max_stable_version'
```

Local scratch clones during the session lived in `.research/` (git-ignored, deletable):
`.research/upstream/` holds the upstream files the wire claims were read from
(`BF_MessageType.swift`, `BF_MessagePadding.swift`, `bitchat_Protocols_Packets.swift`,
`WHITEPAPER.md`, `SECURITY.md`), `.research/bitchat-esp32/` the C reference clone, and
`.research/esp-hal/` the crate sources used for the `esp-radio` feature graph.

Re-running the checks in §2b, from a shell with the esp toolchain on `PATH`
(`/opt/cargo/bin` first, so the rustup shims win):

```bash
export CARGO_TARGET_DIR=/tmp/doc-check        # /work/target is root-owned here
H=$(rustc +stable -vV | sed -n 's/^host: //p')
cargo +stable test -p cyd-board     --target "$H"                          # 23
cargo +stable test -p bitchat-proto --target "$H" --features selftest      # 70
cargo +stable test -p bitchat-mesh  --target "$H"                          # 29
cargo +stable test -p bitchat-noise --target "$H"                          # 17
cargo +esp build --release && cargo +esp clippy --release -- -D warnings
```

`--target` is not optional: `.cargo/config.toml` pins `xtensa-esp32-none-elf` for the
whole workspace. On a machine where `rust-toolchain.toml`'s `channel = "esp"` is not
installed, prefix the bootstrap command with `RUSTUP_TOOLCHAIN=stable` — that is the
same trick CI uses. The last line builds every bin in the `firmware` package, `p3`
included since `7c3ed2b`; `.cargo/config.toml` therefore builds `alloc` from source too
(`build-std = ["core", "alloc"]`), which needs no `-Z` flag on the command line. CI's
build does the same; its `ls` names only five bins, so a missing `p3` would not be
caught by that assertion.
