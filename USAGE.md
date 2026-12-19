# Using bydchat — flashing and running the firmware

This guide is for someone who has the hardware and wants **bitchat on it**: flash the
firmware, let it find the mesh, and chat. For the project overview see
[`README.md`](README.md); the development documentation (toolchain, hardware and pins,
research) lives under [`docs/README.md`](docs/README.md).

**Status: beta (0.x).** The firmware is a working bitchat peer — BLE mesh with the stock
bitchat app, encrypted DMs with delivered/read receipts, public channels, group chats, a
touch UI, and an identity that survives reboot — but the wire format it speaks is not
declared stable yet and the feature set is still growing. What is proven and what is not
is tracked honestly in [`docs/STATUS.md`](docs/STATUS.md) (development notes) and
[`docs/KNOWN-LIMITATIONS.md`](docs/KNOWN-LIMITATIONS.md).

---

## 1. Hardware you need

- A **classic ESP32 "Cheap Yellow Display"**: 240×320 SPI TFT + XPT2046 resistive touch
  (Sunton `ESP32-2432S028`-style). Requirements: **classic ESP32** (not S3, not C6),
  **4 MB flash**, and the XPT2046 touch controller.
- Known-working variants (measured on real boards):
  - the **CYD2USB** flavour — ST7789 panel (green and black cases);
  - the yellow case with the **ILI9341** panel.
  The firmware picks the panel init per board MAC, so a known board needs no panel flag.
- A **USB-serial bridge** to flash and watch the log — the CH340 these boards ship with
  works; it appears as `/dev/ttyUSBx` (Linux) or `/dev/cu.usbserial-…` (macOS).
- A phone running the official [bitchat app](https://github.com/permissionlesstech/bitchat)
  is the easiest first peer, but two boards talk to each other directly as well.

An unknown board variant may need `BITCHAT_PANEL` (panel init) and `BITCHAT_CAL`
(raw touch calibration) at build time — see §4 and
[`docs/display-and-pins.md`](docs/display-and-pins.md).

## 2. Tooling

- [`espflash`](https://github.com/esp-rs/espflash) for flashing and the serial monitor:
  `cargo install espflash` (a prebuilt binary also works). Only the *host* side of
  espflash is needed — the build supplies the ELF.
- To build from source (§4) you additionally need the ESP32 toolchain; the repository
  ships a container that has everything (`./dev.sh`, Docker). Building without it means
  installing the Xtensa Rust fork yourself (`espup`).
- The flashing commands below assume Linux (`/dev/ttyUSB0`); on macOS use the
  `/dev/cu.usbserial-…` name instead.

## 3. Flashing a release

Releases are cut per [`docs/releases.md`](docs/releases.md) and published on the GitHub
[Releases](https://github.com/MadOrkestra/bydchat/releases) page, with the changes in
[`CHANGELOG.md`](CHANGELOG.md). A release carries two assets for the `bydchat` node: the
flashable image (`bydchat-vX.Y.Z.bin`, for `esptool` or `espflash`) and the ELF
(`bydchat-vX.Y.Z.elf`, which `espflash` converts on the fly). The firmware version is in the
boot banner, so the banner tells you which release you are running.

```bash
# from a release: download bydchat-vX.Y.Z.bin (or the .elf) from the Releases page, then
espflash flash --port /dev/ttyUSB0 --flash-size 4mb bydchat-v0.2.0.bin
espflash monitor --port /dev/ttyUSB0        # watch the boot log; the banner names the version
```

## 4. Building from source

```bash
git clone https://github.com/MadOrkestra/bydchat
cd bydchat

# inside the provided container (Docker):
./dev.sh build    # builds every firmware binary
# …or, on a host with the esp toolchain, the same command directly:
BITCHAT_UI=1 cargo +esp build --release --locked --bin bydchat

espflash flash --port /dev/ttyUSB0 target/xtensa-esp32-none-elf/release/bydchat
espflash monitor --port /dev/ttyUSB0
```

`bydchat` is the binary that is a bitchat peer. The other binaries under `firmware/src/bin/`
are phase acceptance demos (display, touch, codec self-test) — useful for checking a new
board, not for chatting. Per-binary detail: [`firmware/README.md`](firmware/README.md).

Build flags that matter for a flashed node:

| Flag | Meaning |
|---|---|
| `BITCHAT_UI=1` | compile in the touch UI. **Without it the board runs fine but the screen stays dark** — a build flag, not a fault. Always set it for a chat node. |
| `BITCHAT_PANEL` | panel init (`cyd2usb` / ILI9341-generic) **only for boards the per-MAC table does not know**. |
| `BITCHAT_CAL` | raw touch calibration `x_min,x_max,y_min,y_max` for an unknown board; falls back to measured defaults. |
| `BITCHAT_NICKNAME` | build-time nickname override (normally set on the device instead — see §5). |
| `ALLOW_DEV_IDENTITY` | **bench-only.** Uses the compiled-in development identity instead of generating one. Never set it on a board you intend to use: a dev-seed identity's keys are publicly derivable (`docs/research/09-threat-model.md`). |

## 5. First boot: identity and nickname

- On first boot the firmware **generates a fresh identity from the hardware RNG** — an
  X25519 Noise static key, an Ed25519 signing seed and the nickname — and persists it to
  the flash's NVS partition. It survives reboot **and** reflash. Your peer ID is the first
  8 bytes of `SHA-256(Noise key)`, printed as `board: mac=… nickname=… generation=…` and
  in the announce.
- The **nickname** is what other peers see. Change it on the device: the header's chevron
  drops the conversation list, which contains the settings entry; the edited name is
  persisted on the next status tick.
- The clock has no RTC behind it: the board adopts the time from the first peer that
  stamps a frame (`clock: adopted the peer's time` in the log) and persists the offset.
  Frames sent before any peer is heard carry uptime stamps and are rejected by
  well-behaved peers — power the board near a peer and this fixes itself within seconds.

## 6. Using the device

The screen has four bands: header (current room + unread dot + chevron), the message
list, the compose line, and (when raised) the on-screen keyboard.

| | |
|---|---|
| ![Boot splash with the version](docs/img/screen-splash.png) | ![A public channel](docs/img/screen-chat-public.png) |
| ![The conversation list](docs/img/screen-dropdown.png) | ![The on-screen keyboard](docs/img/screen-typing.png) |

*The boot splash, a public channel, the conversation list and the keyboard.
More mock-ups — DMs with the checkmark states, group chats, the settings rows —
live in [`docs/img/`](docs/img/) and are generated from the firmware's own layout
constants by `docs/img/generate.py` (the conversations pictured are invented).*

- **Conversations**: tap the chevron to drop the conversation list. Rooms sort
  newest-activity-first; each carries an unread count. New peers appear once their signed
  announce is verified.
- **Private messages**: tap a peer, type, SEND. A session is established lazily — the
  first DM to a newly met peer triggers the Noise XX handshake, so it leaves after
  ~1–3 s. One checkmark beside the HH:MM stamp, colour-coded: grey sent, white delivered,
  green read. Read receipts on the *phone* side require the app's "Send Read Receipts"
  setting to be on (and its Stealth Mode silently disables them).
- **Public channels**: a `#hashtag` in the text selects the channel. **Boards running
  this firmware publish only the SHA-256 digest of a public message, never its text** —
  a public frame is a broadcast every peer in radio range receives and relays, so nothing
  public identifies you. Receiving and displaying the stock app's public messages works
  normally; a peer that was told what to expect can verify the digest.
- **Group chats**: groups are ChaCha20-Poly1305 rooms with keys handed out over
  encrypted sessions. Invites from the stock app are verified (creator-pinned, signed,
  epoch-checked) before a key is stored; a discovered group whose key we do not hold is
  listed as `no key` rather than hidden. Storage caps: 6 members/group pass the
  membership check, 8 wire admins.
- **History**: the newest twelve lines are persisted to flash and restored at boot;
  drag the log to scroll back further (a chevron + count hints at pages). The outbox is
  at-least-once: a DM queued while a peer was offline is re-sealed and re-sent when the
  session comes back, retired by the delivered receipt.
- **Serial console** (115200 baud): every event is logged with a reason
  (`frame: ignored kind=… reason=…`, `pm:`, `noise:`, 10 s `status` line with heap and
  counters). The same line also accepts dev commands (`dm`, `pub`, `gnew`, `fav`, …);
  the bench-only automatic `ack:` reply needs a `BITCHAT_DEV=1` build and is off in
  release firmware.

## 7. Troubleshooting

| Symptom | Meaning / fix |
|---|---|
| Screen dark, boot log healthy | built without `BITCHAT_UI=1`. Rebuild with it; `ui: panel init …` must appear in the boot log |
| Screen white (backlight on, no image) | wrong panel init — only possible on a board the per-MAC table does not know; set `BITCHAT_PANEL` |
| Touch lands in the wrong place | set `BITCHAT_CAL` with your board's measured raw ranges |
| `espflash` sees no port | bridge driver not loaded, or `brltty`/`ModemManager` is holding the port (Linux); or pass the port explicitly (`--port /dev/cu.usbserial-…`) |
| App shows "nobody around" for ~30 s | normal until the clock is adopted from a peer's stamped frame; keep the app open, the announce refresh follows |
| DMs never arrive, log says `reason=NoSession` repeatedly | the two sides disagree about who initiates; a stock app + board normally converge — if it persists, capture the log and check `docs/KNOWN-LIMITATIONS.md` |
| Board halts after long uptime with `BLE: out of memory` | a known esp-radio 1.0.0-rc.0 resource leak after many phone-initiated disconnects (`docs/KNOWN-LIMITATIONS.md`); reflash to recover |

## 8. License

The repository is dual-licensed MIT OR Apache-2.0 — see [`LICENSE`](LICENSE). The bitchat
protocol this firmware reimplements is upstream's (public domain); this port is not
affiliated with its authors.
