# 07 — Sources, link check and verification status

Research date: **2026-12-12**. This note records how the claims in `01`–`06` were
checked, what broke, and what is still unconfirmed, so the next person knows
which sentences to re-test instead of re-reading everything.

---

## 1. Method

| Step | What was done |
|---|---|
| Primary sources first | Protocol facts come from upstream source files at a pinned commit (`permissionlesstech/bitchat` @ `669d5ea1`, tag `v2.2.1`), not from blog summaries. Hardware facts come from vendor datasheets/wiki/schematic pages. |
| Source code over prose | Where a README and the code disagreed, the code won and the disagreement is recorded (e.g. `04` §4.2 on packet type tables; `03` on zlib vs LZ4). |
| Version and date capture | Every crate/board claim carries the version and the date it was read (crates.io metadata, `git tag`, Docker Hub tags). |
| Own re-derivation | Key numbers were re-computed rather than copied: 320×240×2 bytes = 153.6 KB, ~31 ms at 40 MHz; 8-byte peer ID = SHA-256 prefix; padding buckets to 2048. |
| Link check | All 115 unique URLs in `01`–`06` were fetched with a browser-like user agent and HTTP status recorded (§3). |
| Explicit uncertainty | Anything not confirmed is marked **UNVERIFIED** inline and listed again in the owning document. |

## 2. What was verified first-hand in this session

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
  "Coded PHY") from Espressif's own product page.
- The runtime this research ran in (Debian 13, python 3.14.11, `vibe 3.2.3`, no
  Docker daemon, no Rust) — which is why `06` insists the toolchain must live in
  the agent's own image.

## 3. Link check results

115 unique URLs across `01`–`06`; **101 returned 200/3xx**, 14 flagged:

| Status | URL | Reason / action |
|---|---|---|
| 403 | `api.github.com/repos/permissionlesstech/bitchat` (+ `/releases`, `/security-advisories`) | unauthenticated GitHub API rate limit (60/h) exhausted during the run; the same endpoints answered 200 earlier, and the data is quoted in `03` |
| 404 | `crates.io/crates/<name>` (11 URLs) | crates.io's HTML frontend answers 404 to non-browser clients (SPA). The **API** endpoint `crates.io/api/v1/crates/<name>` returns 200, and `docs.rs/<name>` is stable — `06` now links to `docs.rs` |
| 404 | `raw.githubusercontent.com/esp-rs/espup/main/install.sh` | that install script path no longer exists; the supported route is `cargo install --locked espup && espup install`, which `docker/Dockerfile` now uses |

Notes:

- `docs.esp-rs.org` refuses automated fetching (returns "site does not allow
  automated access"), so its content was **not** machine-verified; the book link
  is kept because it is the canonical human reference.
- A 200 proves the page exists, not that it still says what it said on
  2026-12-12. Anything version-dependent should be re-read before relying on it.

## 4. Still unverified (collected)

From `01` (hardware): Freenove FNK0104B flash/PSRAM size; panel controller
per batch; Waveshare 2.8 audio BCK pin (48 vs 18 in vendor docs); Guition
JC3248W535 touch controller/address; marketplace "ESP32-S3 CYD" pinouts; Elecrow
"CrowPanel Advance" S3 2.8"; Makerfabs S3 modules; current prices.

From `02` (Rust): `esp-idf-sys` cold-build wall-clock; measured FPS of Rust GUIs on
S3 SPI panels (all performance numbers are arithmetic, not benchmarks);
RustCrypto/`snow` cycle counts on Xtensa LX7; `snow` heap/stack footprint; whether
scanning works through `esp-idf-svc`'s NimBLE wrapper; Zephyr+Rust dual-role
viability; licence text of Espressif's radio blobs.

From `03` (protocol): no CVE identifier found in a primary source; blog-reported
January-2026 "cache poisoning" and Android "zero-click mesh DoS" have matching
hardening commits but no advisory text; real BLE connection parameters (neither
client requests them); whether `announceV2` (0x2C) ships with this layout;
whether a frozen specification is intended at all.

From `04` (repo analysis): whether the firmware has ever interoperated with a
stock app version (its README log is self-produced); behaviour of its `0x20`
fragment path against upstream; effect of `west.yml` tracking Zephyr `main` on
reproducibility.

From `06` (dev env): the image has **not been built** in this session (no Docker
daemon available) — `compose.yaml` parses and the shell scripts pass `bash -n` /
`sh -n`, but the first real build and flash are host-side work. `./dev.sh`
argument dispatch was exercised against a stub `docker` binary.

## 5. Reproducing this research

```bash
# protocol source of truth, pinned
git clone https://github.com/permissionlesstech/bitchat && cd bitchat && git checkout 669d5ea1
# the ESP32-C6 reference implementation
git clone --depth 1 https://github.com/hackerhouse-opensource/bitchat-esp32
# crate versions as of the research date
curl -sS https://crates.io/api/v1/crates/esp-hal | jq '.crate.max_stable_version'
```

Local scratch clones during the session lived in `.research/` (git-ignored).
