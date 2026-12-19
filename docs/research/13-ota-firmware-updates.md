# OTA firmware updates over WiFi: feasibility, evidence, and the de-risked order

**Written 2026-12-19.** Status: **feasibility-assessed, tabled by owner decision the same
day** — no phase is committed, no dependency is added, no partition table has been touched.
This document answers issue #171's opening question ("is this possible?") with evidence
gathered in-tree, and records what would have to be true for each step. Companion
documents: `12-wifi-and-internet.md` (the WiFi link itself, the DRAM budget, the rules any
internet feature inherits), `09-threat-model.md` (what a self-flashing board adds to the
threat surface), `../releases.md` (the artifact flow an OTA consumer would download from).

---

## 1. Verdict

**Yes, possible — and better evidenced than #171 assumed when it was written.** The
issue's biggest **UNVERIFIED** — "a `no_std` OTA path exists but is UNVERIFIED against our
pinned esp-hal version" — is resolved by evidence in the repo's own esp-hal research copy
(`.research/esp-hal/`): the bootloader crate we **already pin** ships the OTA slot machinery
and a working example. The remaining unknowns are the partition-table migration (which
collides with our NVS log — §3.1), the WiFi DRAM cost (sidesteppable for OTA — §3.2), TLS
(skippable by design — §3.3), and rollback semantics (§3.4). All of it is tabled until the
owner reopens it.

## 2. What is already proven available (exact pinned versions)

- **The bootloader does OTA slot switching.** `esp-bootloader-esp-idf` **0.7.0** — the exact
  version in `firmware/Cargo.toml` — carries `src/ota.rs` (`OtaImageState`, otadata
  read/write), `src/ota_updater.rs` (`OtaUpdater`: `next_partition()`,
  `selected_partition()`, `current_ota_state()`, `set_current_ota_state()`, `reset_data()`),
  and `testdata/factory_app_two_ota.csv` (nvs + otadata + phy_init + factory + ota_0 +
  ota_1). [S1]
- **A working example exists.** `.research/esp-hal/examples/ota/update/` reads the partition
  table, writes an image sector-by-sector into the inactive app slot, updates otadata, and
  reboots into the new slot; its own docs say the image can come "via HTTP(S), UART or from
  an sd-card etc." — the transport is deliberately left to the application. [S2]
- **The release artifact format is already the OTA write format.** The example builds its
  slot image with `espflash save-image` and writes those bytes verbatim into the app
  partition — the same tool that produces our released `bydchat-vX.Y.Z.bin`. No new build
  step, confirming #171's "Artifacts" point. [S2][S4]
- **The image fits.** The v0.3.0 release image is 845,888 B against a 4,128,768 B app
  partition today; a standard three-slot layout (factory + ota_0 + ota_1 at 1 MB each) fits
  the board's 4 MB flash with room to spare, and 846 KB fits a 1 MB slot. [S4]
- **The flash-write path is already proven on our boards.** Raw sector read/erase/write via
  `esp-storage` backs the NVS identity/group/favourites/clock log (`bringup-log.md`
  §6zf–§6zo); the example uses esp-hal's `Flash` driver the same way. [S3]

## 3. The hard parts, with the new evidence

### 3.1 Partition migration collides with our NVS log (new finding)

The standard OTA layout places `otadata` at **0xD000, size 0x2000 (0xD000–0xEFFF)** [S1][S2].
Per the measured partition map in `bringup-log.md` §6zf, **our identity log lives at 0xD000
and the group store at 0xE000** — exactly on top of where `otadata` would go. So step B of
#171 is not a mechanical CSV swap: either `otadata` moves to a custom offset (the partition
table is ours to define) or the NVS log is relocated, and **whether the existing NVS store
survives any layout change remains UNVERIFIED**. Any attempt starts with a full
`esptool read_flash` backup of one board.

### 3.2 WiFi DRAM — but OTA does not need coexistence (key insight)

Unlike always-on internet chatting (tabled in `12` §7), OTA can run in a **dedicated update
mode with BLE switched off** — user-triggered, or "when docked/powered". WiFi-alone is the
smallest station footprint, and the `coex` question that makes concurrent WiFi+BLE scary
(`12` §2, UNVERIFIED on esp-radio 1.0.0-rc.0 + classic ESP32) simply does not apply. The
real DRAM cost of a WiFi station on our build is still **UNVERIFIED** — every figure in
`12` §2 is a community range — which is what an update-mode spike would measure.

### 3.3 TLS is skippable by design

GitHub's releases API demands HTTPS, and ecosystem field reports put an mbedtls TLS session
at **~23–30 KB RAM** — worse than `12` §2's 8–16 KB estimate [S5], **UNVERIFIED on our
stack**. But #171's own security note already states the real security control: **Ed25519
verification of the image against a pinned release-signing key before the slot switch**.
Plain HTTP to a release mirror plus signature verification is therefore a defensible shape,
with HTTPS as confidentiality-only later. (A board that flashed whatever a URL served
without signature verification would be a remote-flash primitive — step D is not optional.)

### 3.4 Rollback gap

The example's docs state that application rollback requires a second-stage bootloader built
with `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE`, and that **the bootloader `espflash` writes
leaves that option disabled**: an image that passes verification but crashes stays selected
and boot-loops [S2]. Mitigations: verify before switching (step D), never touch the factory
slot, and bench-test the actual fallback semantics (does the bootloader fall back when the
selected slot's image state is invalid — `ota.rs` suggests state handling exists, but this
is **UNVERIFIED** on our setup).

### 3.5 WiFi credentials UX (owner design call, unresolved)

The board has no keyboard. Options: a serial console command (bench-only), a touchscreen
keyboard in `cyd-ui`, or a soft-AP setup mode. Any of them stores the WiFi password in
plaintext flash, growing #24's keys-at-rest scope — the same inheritance `12` §4 lists for
every internet feature.

## 4. De-risked order (supersedes #171's A–D table while tabled)

| step | content | gate |
|---|---|---|
| 1 | **Step D groundwork, host-side**: Ed25519 signing of the release `.bin` in the release flow + in-tree verify module with the release pubkey pinned, host-tested | a tampered/truncated image fails verification in host tests |
| 2 | **Update-mode WiFi spike**: join WiFi with BLE off, fetch a file over plain HTTP from a bench server, measure DRAM | the fetch completes inside a measured heap budget |
| 3 | **Partition migration on one board**, after a full `esptool read_flash` backup, with a custom `otadata` offset that dodges the NVS log (§3.1) | both boards still boot; NVS identity/groups/favourites/clock intact or knowingly migrated |
| 4 | **The full loop**: check → download → verify → switch → reboot | a newer signed image boots from the inactive slot; a tampered one is refused |

## 5. Owner decisions pending (all tabled 2026-12-19)

- Credential entry UX (console / touchscreen / soft-AP) — §3.5.
- Plain HTTP + signature vs HTTPS — §3.3.
- What triggers update mode (console command / button / docked-power detection) — §3.2.
- Whether rollback semantics (§3.4) are acceptable without a custom bootloader build.
- Whether any of this resumes at all: both WiFi features (#163 internet chatting, #171 OTA)
  are **tabled by owner decision on 2026-12-19**; see `12-wifi-and-internet.md` §7.

## 6. Sources

- [S1] `.research/esp-hal/esp-bootloader-esp-idf/` **v0.7.0** (version confirmed against
  `firmware/Cargo.toml`'s pin): `src/ota.rs`, `src/ota_updater.rs`,
  `testdata/factory_app_two_ota.csv`. Read 2026-12-19.
- [S2] `.research/esp-hal/examples/ota/update/` — `partitions.csv`, `src/main.rs`, and the
  module docs on image transport and `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE`. Read 2026-12-19.
- [S3] `docs/bringup-log.md` §6zf–§6zo — measured NVS partition map (identity log 0xD000,
  group store 0xE000, phy_init 0xF000) and the esp-storage write path. Read 2026-12-19.
- [S4] `docs/STATUS.md` 2026-12-17 entry — v0.3.0 release image 845,888 B = 20.49 % of the
  4,128,768 B app partition; `espflash save-image` artifact flow in `docs/releases.md`.
- [S5] mbedtls TLS session RAM ~23–30 KB: esp-rs/mbedtls-rs discussion #82 and ESP-IDF field
  reports (via web search 2026-12-19). **UNVERIFIED on our stack and board.**
  https://github.com/esp-rs/mbedtls-rs/discussions/82
- [S6] GitHub issue #171 (MadOrkestra/bydchat) — the OTA feature request, its A–D order, and
  its security note. Read 2026-12-19.
- [S7] `docs/research/12-wifi-and-internet.md` §2/§4 — DRAM budget, `coex` UNVERIFIED, the
  rules any internet feature inherits. Read 2026-12-19.
