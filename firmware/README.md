# firmware/ — ESP32 CYD firmware, phase by phase

The binary crate for the board. `src/main.rs` is the deliberately boring **P0 skeleton**
whose only job was to prove the build → flash → monitor loop on real hardware. Next to it
sits one throwaway binary per phase (`probe`, `p1`, `p2`, `p4`, and the P3 BLE spike
`p3`),
each answering a question the host tests cannot: what does this panel do, where does a tap
land, does the target agree with the host about bytes, can this chip hold two BLE roles.
Acceptance criteria are the roadmap's (`docs/research/05` §3); the phase state is
`docs/STATUS.md`.

## The board it targets (read this first)

`espflash board-info`, 2026-12-12:

```
Chip type: esp32 (revision v3.1)   Flash size: 4MB   Features: WiFi, BT, Dual Core, 240MHz
```

**Classic ESP32, not ESP32-S3** — no USB-Serial-JTAG, no PSRAM, 4 MB flash, BLE 4.2.
Consequences baked into this crate and `.cargo/config.toml`:

| S3 assumption | Reality here |
|---|---|
| target `xtensa-esp32s3-none-elf` | `xtensa-esp32-none-elf` |
| logs over USB-Serial-JTAG | logs over **UART0 at 115200** through the CH34x/CP210x bridge (`esp-println` backend `uart`) |
| 8/16 MB flash, PSRAM for framebuffers | 4 MB, no PSRAM: the RGB565 framebuffer budget in `05` §2.1 does not apply |
| BLE 5, dual-role comfortable | BLE 4.2; dual-role is an open question, and the P3 spike exists to answer it (`08` §4) |

## The P0 skeleton (`src/main.rs`)

```
bydchat P0 skeleton v0.2.0
chip: classic ESP32 (4 MB flash, no PSRAM)
heartbeat GPIO4 every 500ms
if you can read this, flashing and monitor work
tick 0
tick 1
…
```

* One line per 500 ms. Tick numbers are monotonic per boot: watching them restart
  distinguishes "the app reset" from "the monitor reconnected" — the cheap crash
  detector, and the reason the log is the acceptance criterion rather than the LED.
* GPIO4 is toggled in the same loop. It is **LED 4** in the confirmed pin map
  (`docs/bringup-log.md` §4b) and the owner saw it blink at 1 Hz during the P0 run, which
  made it the first electrically confirmed pin. Only one GPIO is wired up on purpose:
  before the pin map existed, every pin driven was a guess that could fight the panel.
* Panics print a `PANIC: …` line (with file:line) and halt instead of vanishing.

## The P0.5 probe (`src/bin/probe.rs`)

The binary that turned "a Sunton-style CYD" into the pin map in `docs/bringup-log.md` §4b.
It did its job; it stays in the tree because it is the reproducible record of *how* each row
was confirmed, and because any doubt about a pin is settled by running it again, not by
reading a vendor wiki.

```sh
ELF_REL=/target/xtensa-esp32-none-elf/release/probe ./flash-host.sh
```

It is a **one-shot scripted sequence**, not a loop, and every step prints
`PROBE t=<ms> step=N …` so the panel and the log are correlated by timestamp rather
than memory. Run it once and read the steps off:

1. `step=0` — both backlight candidates low for 5 s: is the panel dark? If it still
   glows, the backlight is hardwired.
2. `step=1` / `step=2` — GPIO21 then GPIO27 high, 5 s each, with dark gaps between:
   which one lights the panel. (Result: the panel is GPIO-backlight-controlled; the
   pin-level 21-vs-27 attribution was not captured, so `LCD_BL = 21` is still *inferred*.)
3. I²C scan on 16/17 and 22/23 — a hit would be a capacitive controller with an address;
   there was silence, which pointed at the resistive XPT2046 on SPI.
4. `step=3` — generic init with INVON=off, filling white, red, green, blue, black
   (4 s each): are the primaries correct, is the fill full-screen, is it clean?
5. `step=4` — same init with INVON=on, white then black first: do white and black
   swap? That is how the controller type is decided (ILI9341-like wants INVOFF,
   ST7789-IPS wants INVON). (Result: INVOFF is right for this panel; INVON is honoured,
   so the controller is not identified and does not need to be.)
6. `step=6` — XPT2046 presence test on its own bus (SPI3: SCLK 25, MOSI 32, MISO 39,
   CS 33, PENIRQ 36): idle readings, then a verdict. Constant `0x000`/`0xFFF` means no
   chip at that wiring; plausible, slightly noisy values mean the pins are right.
7. `step=7` — a 10 s window that prints `TOUCH THE PANEL NOW` then reports the spread
   of X and Y samples: a spread above 150 counts means the values track the finger.
8. `step=8` — polls PENIRQ (pull-up) for 6 s and reports whether the line moves when
   you touch and release.
9. `step=5` — rests holding magenta so the panel can be inspected at leisure.

Paste the log into the bring-up log; that is the deliverable, not the binary. (An
earlier looping version alternated passes forever, which made "which pass is on
screen" and "was it lit before the sweep" impossible to answer — hence one-shot.)

Free DRAM is deliberately not measured here — it needs an allocator and belongs with
the BLE heap at P3 (`docs/research/08` §3).

## The P1 display demo (`src/bin/p1.rs`)

Acceptance test for `crates/cyd-board`: does the driver draw what it should?

```sh
ELF_REL=/target/xtensa-esp32-none-elf/release/p1 ./flash-host.sh
```

It prints a marker per step and paints, in order: full-screen WHITE, RED, GREEN, BLUE,
BLACK (1.2 s each), then six vertical bars (RED GREEN BLUE CYAN MAGENTA YELLOW) with a
2-px white border, then text `P1 OK` / `CYD 240X320`, then a `TICK` counter that
increments once a second in place.

Read it as: wrong colours on the fills or swapped bars = BGR/MADCTL, not a broken
driver; inverted image = flip `Config::inverted` (ST7789 wants INVON, ILI9341 does
not); smearing around the counter = the panel is being written while it scans out
(there is no framebuffer to double-buffer, so keep animated regions small).

Result: **passed on the board, 2026-12-12** — bars in the expected order, 5×7 text
readable, MADCTL 0x48 and INVOFF confirmed (`docs/bringup-log.md` §2).

## The P2 touch demo (`src/bin/p2.rs`)

Acceptance test for the XPT2046 driver and the calibration maths: does a tap land where it
should?

```sh
ELF_REL=/target/xtensa-esp32-none-elf/release/p2 ./flash-host.sh
```

Four passes, all announced on the panel and on the serial log:

1. **Calibration** — tap each inset crosshair in the order it appears (top-left, top-right,
   bottom-left, bottom-right; targets at 24/216 × 24/296 px). Each tap prints
   `P2 <CORNER>: raw=(x, y)`, then one line:
   `P2 calibration: x_min=… x_max=… y_min=… y_max=… x_at=(…) y_at=(…) swap=… invert_x=…
   invert_y=… self_check=…px`. Swap and inversion are *derived* from where the taps landed,
   not assumed, and the four taps are treated as **anchors, not panel edges** — a tap aimed
   at pixel 24 must map to 24. A pass whose taps map more than `MAX_CALIBRATION_ERROR_PX`
   (40 px) from their own targets is **rejected** and asked for again, up to three times
   (`P2 calibration attempt N: REJECTED …`). The demo arms each target only after release
   plus a 400 ms delay, because a target that moves under the finger is how the first
   session produced 186 px and 344 px "errors" that were aiming lag, not hardware.
2. **Tolerance** — the same four corners again; each reports
   `P2 check <CORNER>: target=(tx,ty) got=(x,y) dx=… dy=… err=…px`, and the run ends with
   `P2 tolerance: worst corner error Npx (accept if under 25)`. A clean pass maps back to
   ~6 px rather than 0, because the corner taps themselves scatter by ~90 raw counts
   (film resistance varies with pressure).
3. **Buttons** — a 3×4 grid of 64 px buttons, 8 px gaps; tap the yellow one each time it
   moves. Every tap prints `P2 button i/12: got=(x,y) centre=(cx,cy) err=…px hit=true|false`,
   then `P2 buttons: 12/12 hit, worst offset from a button centre 13px (accept if all hit)`
   and `P2 RESULT: OK` or `P2 PARTIAL`. This is the criterion that matters: twelve buttons
   is what the UI is.
4. Freehand drawing is deliberately **not** a pass criterion — it measured penmanship, not
   tap accuracy.

Nobody should have to guess x from y here: if the axes come out transposed or mirrored,
the corner pass detects it and the printed line says so. Result: **P2 accepted on the board,
2026-12-12** — `x_min=549 x_max=3519 y_min=495 y_max=3390`, `swap=false invert_x=true
invert_y=false`, 12/12 buttons (`docs/bringup-log.md` §3). The maths is host-tested in
`crates/cyd-board/src/touch.rs`, including the board's measured corner taps (the run-1 set:
`x_min=585 x_max=3527 y_min=461 y_max=3476`), so rerun `p2` after touching the touch stack.

## The P3 BLE spike (`src/bin/p3.rs`) — run once, one link

Answers the question that decides the architecture (decision 0a in `docs/STATUS.md` §4):
**can the classic ESP32 controller hold a central link and a peripheral link at the same
time?** One `trouble_host::Stack` drives a peripheral role (advertising bitchat's service
UUID with one read/write/notify characteristic) and a central role (scanning for the same
UUID and connecting to the first peer that advertises it) at once. Every state change is a
`P3 …` line, and a status line every 10 s (`STATUS_PERIOD`, `status_loop`) reports links,
peak links, per-link MTU, connect/fail/disconnect counters, advertisements seen and matched,
GATT writes, completed packets and heap use. The line that answers the question is
`P3 dual-role:` — it only appears when both links are up at the same time.

Status, 2026-12-13: **run once on the board, and it works up to one link.** The full log is
`logs/flash-p3-run1-2026-12-13.log` (`logs/` is git-ignored; `flash-host.sh` writes one per
run now). Measured: the whole stack boots on the classic ESP32 (`esp-hal` → `esp-radio`
BTDM → `esp-rtos` → `trouble-host`), the 128-bit service UUID fits a 21-of-31-byte legacy
advertisement, advertising and a 100 %-duty scan run together, a stock bitchat app connects
as the **peripheral**, the link settles at **ATT MTU 251**, and the app writes real packets
to us (13 writes / 1645 bytes in 30 s: 168-byte announces, then 104–108-byte frames) while
the heap sits at 14.7 KB of 73 KB.

Two links at once is still unproven, and the first run's negative signal was a bug here, not
a controller limit: BLE allows **one ACL per peer**, so the scan side kept dialling the phone
that was already connected to us and got `Hci(Connection Already Exists)` six times. `p3` now
remembers the peers it has links to (either role), never dials one of them, counts the skips
in `linked_skips=`, and dumps the head of the first five packets a peer writes — the only
real-world wire bytes this project has (they come from the phone app).

It is a normal default bin, so the plain build produces it:

```sh
cargo +esp build --release           # p3 is in the output like the other five
ELF_REL=/target/xtensa-esp32-none-elf/release/p3 ./flash-host.sh
```

Two build details exist because of it, and both are load-bearing:

* the BLE dependency set (`esp-radio` 1.0.0-rc.0, `esp-rtos` 0.5.0, `esp-alloc` 0.12.0,
  `trouble-host` 0.8.0, `bt-hci` 0.10.1, embassy) is behind the **`p3-ble` feature, which is
  on by default** (`firmware/Cargo.toml` `[features]`) so that `./dev.sh build` and
  `./flash-host.sh` produce every acceptance binary with no extra flags. It adds no code to
  the bins that do not mention it — unused crates are compiled, not linked — only build time;
* `.cargo/config.toml` now rebuilds **`core` and `alloc`** from source (`build-std =
  ["core", "alloc"]`), because the BLE stack links `alloc` for its queues and packet pool.
  That is why no `-Z build-std` appears on any command line any more.

`src/bin/p3.rs`'s module header documents the same two facts, so the bin, the manifest and
`.cargo/config.toml` no longer disagree with each other.

## The P4 codec self-test (`src/bin/p4.rs`)

Answers a different question from the host tests: does the **board** turn the same
vectors into the same bytes? The host is `std` on a 64-bit little-endian CPU; the board is
`no_std` on 32-bit Xtensa. `u64` timestamps, big-endian `u16` fragment fields, shifts,
`usize` width and alignment are exactly what a host run cannot prove on the target's
behalf.

```sh
ELF_REL=/target/xtensa-esp32-none-elf/release/p4 ./flash-host.sh
./dev.sh monitor
```

The cases are not written here: they live in `bitchat-proto`'s `selftest` module, gated
behind its `selftest` feature, and `crates/bitchat-proto/tests/selftest.rs` runs the very
same function on the host. So a typo in a vector constant fails `./dev.sh test` rather
than only failing when somebody next attaches a board.

Expected output — eleven cases, then a verdict:

```
P4 PASS frame_v1_public_round_trip
P4 PASS announce_full_round_trip
P4 PASS peer_id_sha256
P4 PASS fragment_split_and_reassemble
P4 PASS private_message_round_trip
P4 PASS file_packet_round_trip
P4 PASS peer_state_round_trip
P4 PASS inner_envelope_and_alias
P4 PASS capabilities_minimal_le
P4 PASS signing_preimage_foreign_frame
P4 summary: 11/11 passed
P4 RESULT: OK - board codec matches upstream vectors
```

A failure names the case and the first differing byte (`got 0x… want 0x…`), which is
usually enough to tell an endianness bug from a wrong constant without a debugger.
**`p4` has not run on target yet** (`docs/STATUS.md` §3): the same cases pass on the host,
so the residual risk is target-only width and endianness. That run is the next thing that
needs the owner and the board.

## The P5 node (`src/bin/bydchat.rs`) — a bitchat peer, not a demo

The first binary that is a **peer**: `p3`'s BLE stack wired to `crates/bitchat-node`, so a
stock bitchat app on the phone can announce to us, we announce to it, the Noise `XX`
handshake can complete and a private message can arrive. It keeps `p3`'s initialisation
order, its logging helpers and its 10-second status line, and adds exactly three things:

* **the real GATT shape at the real size** — service `f47b5e2d-…4B5C`, characteristic
  `a1b2c3d4-…4C5D`, read/write/write-without-response/notify, with a **512-byte value**
  instead of `p3`'s 32. 512 is upstream's `bleMaxMTU` planning constant and a 512-byte ATT
  MTU gives a 509-byte value (research/03 §8); `p3`'s 32-byte value was smaller than one
  announce, and the phone wrote 168-byte values into it anyway;
* **one node, shared by both roles** — identity, peer table and Noise sessions have to be one
  instance or the same phone appears twice and no session matches. It sits in a static
  (22,936 bytes of RAM) filled by `main` before either role task starts, because `Node::new`
  is not a `const fn`;
* **frames, not bytes** — every write on the peripheral link and every notification on the
  central link is exactly one bitchat frame, handed to `Node::on_frame`; the `Event` decides
  what leaves. A frame too big for one ATT write is split with `bitchat_proto::fragment` at
  `limit − 43` per chunk (research/03 §7 point 10).

```sh
# from the sandbox/host with the boards attached (ports /dev/ttyUSB0, /dev/ttyUSB1):
BITCHAT_UI=1 cargo +esp build --release --locked --bin bydchat
espflash flash --port /dev/ttyUSB0 target/xtensa-esp32-none-elf/release/bydchat   # then USB1 for c2
# the container/host split workflow still works too:
ELF_REL=/target/xtensa-esp32-none-elf/release/bydchat ./flash-host.sh
```

**Build flags for `bydchat` (load-bearing, 2026-12-14):** `BITCHAT_UI=1` compiles in the P7 touch
UI — without it the board boots and logs a perfectly healthy radio but the glass stays dark.
The panel init is chosen per MAC from the `BOARDS` table, so `BITCHAT_PANEL` is *not* needed
for `bydchat` (it remains only for `ui_demo`, which still reads it). `BITCHAT_DEV=1` enables
bench-only behaviour such as the automatic `ack:` reply.

What to read in the log (every line starts with `P5 `):

| Line | Means |
|---|---|
| `announce: sending our signed announce …` | our announce left, as a notification (we are the peripheral) or a write (we are the central) |
| `announce: waiting for the ATT MTU exchange` | the link is still at ATT MTU 23, where 20 value bytes fit and the announce is ~169 — wait for the peer's exchange |
| `announce: refreshing ours …` | the 10 s cadence: a stock peer expires peers it stops hearing, and the announce built at link-up may predate the clock sync |
| `noise: starting XX with …` | we opened a Noise handshake with a peer we just met, retried every 15 s until a session exists (the phone never initiates one) |
| `noise: handshake role=… step=1 …` | a peer's fresh XX message 1 arrived and we answered it with message 2 (we are the responder) |
| `rx: … bytes from … (peripheral link)` | one frame arrived as a write and went to the node |
| `noise: handshake role=… step=2 … established=yes` | we dialled, that was their message 2, our message 3 left, and the session exists |
| `noise: handshake role=… step=3 … established=yes` | we answered, that was their message 3, and the session exists |
| `peer: … new=yes` | an announce verified and entered the peer table |
| `pm: from=… kind=0x01 len=… text="…"` | a decrypted private message, body as text (`kind` 0x01 only; every other inner type is logged by kind and length) |
| `public: from=… ts=… text="…"` | a public message for us: raw UTF-8 text, signed, delivered whole or reassembled |
| `sync: peer asked for a sync (0x21), answering with our announce` | the app sent `requestSync` (link-local) and we answered it with an announce, which is what that frame asks for |
| `clock: adopted the peer's time, offset … ms` | the peer stamped a frame, so our frames are now stamped in the peer's window instead of with our uptime (research/03 §7 point 9 drops anything more than ±120 s off) |
| `frame: ignored kind=0x… reason=… head=…` | the node dropped a frame and now says **why**: the mesh's verdict (duplicate, fragment pending, unknown type, bad signature, malformed, TTL expired), the type byte and the first 16 payload bytes — "ignored" alone cannot be acted on |
| `frame: ignored kind=0x11 reason=NoSession\|DecryptFailed\|BadInner` | an encrypted frame that did not open, and *which* step failed: no session for that sender, a ciphertext that will not open under it (a key mismatch — the halves disagree about who sends with which key), or something inside that is not an inner payload. `DecryptFailed` is the one to read carefully |
| `unusable: …` | the frame decodes but nothing can be done with it, and the log cannot say more: a rebuilt frame that does not fit this binary's two 1088-byte buffers, or a handshake payload that fits no XX step |
| `relay: no central/peripheral link …` | the mesh wanted a forward and there is no second link (always true with one phone) |
| `status t=…s …` | every 10 s: links, per-role MTU, transport counters and the node's `frames`/`verified`/`bad_signatures`/`unverified`/`inflated`. `inflated` counts compressed frames expanded — a stock app compresses, so this rising is healthy |

The **clock** is learnt, not assumed: this board has no RTC, and a stock peer drops frame
timestamps more than ±120 s from its own time, so `bitchat_node::Clock` adopts
`peer_ms − boot_ms` from the first frame the phone stamps and shifts everything we send into
that window (`status t=… clock=synced(offset=…)`). Until the first inbound frame it reports
`clock=unsynced(...)` and our stamps are uptime, which the peer will likely reject — that is
why the line exists rather than a silent guess.

**Fragmented frames are understood.** A peer that splits an announce, a private message or a
frame addressed to somebody else gets `Event::Peer`, `Event::Private` or `Event::Relay` once,
exactly as if it had sent the frame whole: `bitchat_node::Node::on_frame` rebuilds the set
inside `frame` and sends it back through its own router, so the signature is checked, the peer
is tabled, the ciphertext is decrypted and the TTL is decremented once
(`docs/STATUS.md` §4 decision 5). What this binary adds is a ceiling: the rebuilt frame has to
fit `FRAME_BUF` and `OUT_BUF` (both 576), and a larger set is `unusable` rather than
truncated.

**The board posts nothing on its own.** It announced and then posted one public message while that
was being proven (bringup §6e), and the posting is gone: a public message is a message in a channel
other people read, and bitchat has no delete (`research/03` §3.2 lists no unsend or retraction
type), so anything posted is permanent in every peer's chat. `Node::send_public` still exists and
is host-tested — when there is a keyboard, that is what will send.

Known gaps, stated rather than worked around: a **relayed** frame is dropped for want of a
second link (one board, one phone — `docs/STATUS.md` §3), so a fragmented announce we reassemble
reaches this node and stops here; and the two identity secrets are compiled-in constants (NVS
is the next step). Two links are still untestable here.

## Build, flash, monitor

All seven binaries, each with the command that flashes it:

| Binary | Proves | Flash |
|---|---|---|
| `p0` | P0: the build → flash → monitor loop; tick on UART0 | `./flash-host.sh` (it is the default `ELF_REL`) |
| `probe` | P0.5: the pin map | `ELF_REL=/target/xtensa-esp32-none-elf/release/probe ./flash-host.sh` |
| `p1` | P1: fills, bars, border, text, counter | `ELF_REL=/target/xtensa-esp32-none-elf/release/p1 ./flash-host.sh` |
| `p2` | P2: corners, tolerance, 12 buttons | `ELF_REL=/target/xtensa-esp32-none-elf/release/p2 ./flash-host.sh` |
| `p3` | P3: both BLE roles at once, and the MTU each link negotiates | `ELF_REL=/target/xtensa-esp32-none-elf/release/p3 ./flash-host.sh` |
| `p4` | P4: the board's codec equals the host's | `ELF_REL=/target/xtensa-esp32-none-elf/release/p4 ./flash-host.sh` |
| `bydchat` | P5: a real bitchat peer — 512-byte GATT value, signed announce, fragmented transport, node events on the log | `ELF_REL=/target/xtensa-esp32-none-elf/release/bydchat ./flash-host.sh` |

Beyond the phase-acceptance set above, the tree carries the bench bins the later phases
added — `ui_demo` (panel-init/font checks), `fontdemo` (the eight-font sheet),
`sdtest` (on-target SD acceptance) and the `probe19`–`probe21` SD SPI probes — documented
where they were used (`docs/bringup-log.md` §6, `docs/research/10`), not here.

The build happens in the dev container; flashing happens on the host, because Docker on macOS
cannot pass the USB serial device into a container:

```sh
./flash-host.sh            # build in the container, copy ELF out, flash + monitor
./flash-host.sh nobuild    # flash the ELF copied last time
./flash-host.sh board      # espflash board-info (read-only, ~10 s)
./flash-host.sh monitor    # just the log
```

On Linux, where passthrough works, `./dev.sh build` / `./dev.sh flash [ELF]` /
`./dev.sh monitor` / `./dev.sh board` do the same thing. `./dev.sh test` runs the host-side
suites for `cyd-board`, `bitchat-proto` (with `selftest`), `bitchat-mesh` and
`bitchat-noise`. When the boards are attached directly (check `ls /dev/ttyUSB*` first —
see `AGENTS.md` §2), the sandbox flashes them itself: `espflash flash --port /dev/ttyUSBx
<elf>`.

## What success and failure look like

| Symptom | Meaning |
|---|---|
| banner + rising `tick N` | P0 passed, move to P0.5 (the probe) |
| boot ROM text, then nothing | app did not start: wrong chip/target flashed, or monitor on the wrong port |
| `PANIC: …` | reported at the panic site |
| ticks restart from 0 repeatedly | brownout or watchdog reset — record it in the bring-up log |
| `espflash` sees no port | the bridge driver, `brltty`/`ModemManager` (Linux holding the port), or set `ESPFLASH_PORT=/dev/cu.usbserial-XXXX` explicitly |
| `error: failed to create directory '…/target/release'` | a stale, root-owned `target-cache` volume from an image that used `/work/target`: `docker volume rm bydchat_target-cache`, then rebuild. `CARGO_TARGET_DIR` is `/target` now (outside the bind mount) exactly so this cannot happen |
| `error: no such command: '+esp'` | a real `cargo` precedes rustup's shims on `PATH`; rebuild the image (`./dev.sh build`) — `docker/entrypoint.sh` now puts `/opt/cargo/bin` first and verifies it at startup |
| `can't find crate for 'alloc'` | `build-std` in `.cargo/config.toml` no longer lists `alloc` (the BLE stack links it); restore `build-std = ["core", "alloc"]` rather than adding `-Z` flags to one command |
| garbage characters | baud mismatch: `espflash monitor` defaults to 115200, which matches |

## Build decisions worth knowing (2026-12-12)

* **`linker = "rust-lld"`.** rust-lld ships inside the esp toolchain (MabezDev LLVM
  fork) and links Xtensa, so the separate `xtensa-esp32-elf-gcc` binutils package is
  not required. Consequence: no gcc-driver flags — the `esp-generate` scaffold's
  `-nostartfiles` is rejected by lld ("unknown argument"), and startup is handled by
  `linkall.x` anyway.
* **No `esp_hal::delay`**: it sits behind esp-hal's `unstable` feature in 1.3.0, so
  every wait in this crate busy-waits on `Instant` (`main.rs`, `p1`, `p2`, and the driver's
  own `wait_ms`). Fine at 500 ms; revisit if the UI ever needs a real timer.
* **`esp-println` with `default-features = false`**: its build script panics if more
  than one backend is enabled, and the default `auto` counts as one.
* **Version pins**: esp-hal 1.3.0, esp-bootloader-esp-idf 0.7.0, esp-println 0.18.0;
  `Cargo.lock` is committed, as `docs/research/02` requires. The P3 set added on
  2026-12-13 is esp-radio 1.0.0-rc.0, esp-rtos 0.5.0, esp-alloc 0.12.0, bt-hci 0.10.1,
  bt-hci-transport 0.1.0, trouble-host 0.8.0, embassy-executor 0.10.0, embassy-time 0.5.0,
  embassy-futures 0.1, esp-sync 0.4.0, static_cell 2.1.1 — all behind the `p3-ble` feature,
  which is a default feature.
* **Two `bt-hci` versions coexist** (0.10.1 for our code, 0.9 through esp-radio's `ble`
  feature). That is a semver-range split, not a duplicate requirement, and cargo allows it;
  it is documented at the dependency site so the next reader does not "fix" it.

## Verified, and not

Verified in the sandbox (no board), 2026-12-13: `cargo +esp build --release --locked` builds
all twelve binaries — `p0`, `probe`, `p1`, `p2`, `p3`, `p4`, `bydchat` — for
`xtensa-esp32-none-elf`; `cargo +esp fmt --all --check` is clean and `cargo +esp clippy
--release --locked -- -D warnings` is clean; the ELFs are
`Tensilica Xtensa` binaries and `espflash save-image --chip esp32 --flash-size 4mb` accepts
them (measured on the `p1` ELF: 95,568 bytes, 2.31 % of a 4 MB app partition). CI's *esp32
firmware build* job runs the same build and clippy and asserts all six binaries; it was last
green at `6dbe968`, and `7c3ed2b` (the `p3` commit) was verified the same way locally but has
not been through CI yet.

Verified on hardware too: **P0 passed on 2026-12-12** — this binary was flashed on
the board through the CH340 bridge and its tick line appeared on UART0 at 115200 in
`espflash monitor` (`docs/bringup-log.md` §6), with the GPIO4 heartbeat blinking.
P1 and P2 passed on the same board the same day (§2, §3).

`bydchat`'s numbers, measured the same way: `espflash save-image --chip esp32 --flash-size 4mb`
reports **596,640 / 4,128,768 bytes (14.45 %)** for the `bydchat` ELF (`p3`: 354,592, 8.59 %), so
the node and its crypto cost ~245 KB of flash out of a 3.9 MB app partition (the P7 build is
729,408 / 4,128,768 bytes, 17.67 %). DRAM is the tight resource on this chip, not flash:
`dram_seg` holds `.data`, `.bss` **and** the main stack. The current `bydchat` build has a 32 KiB
heap and a **34,464-byte main stack**; a 4 KiB static (the group-store sector buffer) once
shrank that stack to 30,688 bytes and both boards died at the stack guard inside `Node::new`
(2026-12-14) — the buffer is now 324 bytes (`GROUP_STORE_USED`), and the boot-halt fix plus
its hardware verification are in `docs/bringup-log.md` §6ze. `bydchat`'s BLE behaviour **is**
hardware-verified since 2026-12-13 on the two bench boards (XX with the stock app,
board-to-board DMs, two simultaneous links, group chats, touch UI — `docs/STATUS.md`).

Not verified: three-hop relays (no third board), and the
panel *controller* model — no ID register has been read and nothing needs it.
