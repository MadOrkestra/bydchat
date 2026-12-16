# Bring-up log — the board on the desk

One board, one row per fact confirmed on **real hardware**. Agents and humans both
read this file: it is the only authority for pin numbers in this repository. Fill
it in from the identification procedure in
`docs/research/01-hardware-esp32s3-cyd-touch.md` §10.

Rule: never write a value here that was not observed. Copying a pinout from a
vendor wiki into this file is how the next person loses a day — put vendor claims
in `Notes` with the URL, and move them to the confirmed table only after a test.

## 1. Identity

| Field | Value | How confirmed |
|---|---|---|
| Chip / revision | **ESP32 (classic), revision v3.1** — 40 MHz crystal, dual core 240 MHz, WiFi + BT, BLE 4.2, no security features | `./flash-host.sh board` → `espflash board-info`, 2026-12-12 |
| Board MAC | `6c:c8:40:5c:54:fc` — **the one board**, with the working touch panel | same, 2026-12-12 |
| Silkscreen / model number | _to fill_ | photo of the back of the PCB |
| Magnetic/where bought, order date | _to fill_ | |
| PCB colour / size (mm) | _to fill_ | ruler |
| MCU module marking | _to fill_ (expect `ESP32-WROOM-32`/`-32U`/`-32E` on a classic CYD) | silkscreen on the can |
| Flash size | **4 MB** | `espflash board-info` lists no PSRAM line (a `N8R2`/`N16R8` part would) |
| PSRAM present? size, OPI or QSPI | **none reported** — treat as no PSRAM until tested | `espflash board-info`, 2026-12-12 |
| USB: native USB-Serial-JTAG or bridge chip | **bridge chip** — port enumerates as `/dev/cu.usbserial-21440` (CH34x/CP210x class; marking not read yet) | macOS port name + `espflash` connecting through it |
| USB connector type | _to fill_ (USB-C / micro-USB) | |
| Buttons | _to fill_ (BOOT on GPIO0? RESET?) | press + `espflash board-info` |
| Battery header / charger | _to fill_ | |
| Speaker / mic / codec | _to fill_ (e.g. PAM8302 + DAC on GPIO26) | |

**One board, and a phone.** The development setup is this board (`6c:c8:40:5c:54:fc`,
the touch unit) plus a phone running the official bitchat app. Everything from P0
onwards is developed and tested on that pair. There is no second board, so a test
that needs two of *our* nodes — a relay, or two simultaneous links — cannot be run
here at all; the phone app is the only peer we have, and the only reference peer.

`board-info` cannot say *which* touch controller the board has, and it does not need to
any more: the P0.5 probe answered it — **resistive XPT2046 on SPI3**, no I²C device on
16/17 or 22/23 (§3). The CH340 bridge enumerates as `/dev/cu.usbserial-21440` (the
string is shared by CH340 clones), so the port name says nothing about which device it
is: confirm the MAC with `board-info` before believing you are talking to the board.

**This is not an ESP32-S3.** `board-info` reports `esp32`, 4 MB flash, no PSRAM,
and the serial port is a bridge chip rather than the S3's native USB-Serial-JTAG.
Every S3 assumption in `research/01`, `research/02` and the P0 plan (`05` §3) has to
be re-read against that; the firmware target is `xtensa-esp32-none-elf`, logs go out
of UART0 at 115200, and there is no PSRAM budget.

## 1b. Known: board family

Confirmed from the owner, 2026-12-12: **Sunton `ESP32-2432S028`-style board with an
ESP32-S3 module, 2.8" 240×320 panel.** Superseded the same day by `board-info`
(§1): the board on the desk is a **classic ESP32 at revision v3.1**, 4 MB flash, no
PSRAM, behind a USB-serial bridge — i.e. the plain `ESP32-2432S028` CYD, not an S3
re-spin. Two candidate wiring families were listed in §4 before that; candidate A
was an S3 map, so only candidate B (classic CYD numbering) is still live, and it is
still unconfirmed electrically.

**Closed 2026-12-12 by the P0.5 probe**: candidate B's LCD and touch numbering is the
live one and is now electrically confirmed in §4b. The table below stays as provenance
for how the question was settled.

Discriminators, cheapest first:

| Question | If yes | If no |
|---|---|---|
| Is the touch panel glass (fingernail taps work)? | capacitive, I²C — FT6x36/CST8xx/GT911 | resistive, XPT2046 on SPI — the common 2432S028R |
| Does the panel flex when pressed? | resistive film | capacitive glass |
| Do GPIO 14/13/12/15/2/21 drive the panel? | candidate B (classic CYD numbering) | trace the ribbon, or sweep pins in the P0.5 probe |

## 1c. Board variants on the bench (2026-12-14)

There is more than one physical board in play, and they are **not** the same variant.
**Case colour identifies a board** (owner, 2026-12-14): the **yellow** case is the current
primary with the working touchscreen; the two newly connected boards are **black**
(secondary) and **green** (primary) — from 2026-12-14 all bring-up probes are re-run from
P0 on those two.

| MAC | Case | Role | Display + touch | Verdict |
|---|---|---|---|---|
| `6c:c8:40:5c:54:fc` | **yellow** | primary (c1) until 2026-12-14 | panel driven correctly, XPT2046 touch works, calibration in §3 measured on this board | the outlier — full P7 UI acceptance ran here |
| `00:70:07:81:4b:ec` | — | secondary (old c2) | white screen (backlight on, no image), no touch response | radio-only test node |
| `c0:cd:d6:85:75:9c` | — | secondary (previous c2) | white screen, no touch response — same symptom as the old secondary | radio-only test node |
| `ec:64:c9:90:f9:28` | **green**, on `/dev/ttyUSB0` | CYD2USB node c1 | CYD2USB ST7789 start-up, XPT2046 touch, both confirmed 2026-12-14 (§2) | full node: P7 UI + touch + mesh |
| `c0:cd:d6:85:75:9c` | **black** (the two-USB unit swapped in 2026-12-14), on `/dev/ttyUSB1` | CYD2USB node c2 | same as green; own touch calibration (§2) | full node |
| `00:70:07:81:4b:ec` | black (retired unit, unplugged) | — | never showed an image under any init; that unit was swapped out | retired |

## 1d. The green and black boards' panels are not on the classic-CYD SPI map (2026-12-14)

Re-ran the P0.5 probes on the two new boards (`firmware/src/bin/probe.rs`, then the
`probe3` bus sweep):

- **Backlight: works.** The one-shot probe's steps 0–2 made the panel light and go dark
  on both boards, so the backlight pin is drivable and the panel is alive.
- **Image: none.** The probe's generic ILI9341/ST7789 init with INVON off and on
  (fills white/red/green/blue/black, then white/black/red) produced **no colour change
  at all** on either board — pure white the whole way.
- **Bus sweep (`probe3`, six candidates, one distinct colour each):** (14,13)/cs15/dc2;
  the same with a reset line on GPIO4 and on GPIO5; (18,23)/cs15/dc2; (18,23)/cs5/dc4;
  (14,13)/cs15/dc4. Every candidate left the panel white.

So the panel is not reachable over SPI on any of the classic-CYD candidate wirings.
What is left: a different controller command set (ST7735-style), an 8-bit parallel
panel variant, or a bus wired through different pins entirely. **UNVERIFIED which** —
the silkscreen was not readable in this session.

**Consequence, and the decision:** the green and black boards are **radio-only test
nodes**. They run `p5` (BLE, Noise XX, mesh, groups) exactly like the yellow board —
they just show nothing. All P7 UI work and acceptance stays on the yellow-case board
`6c:c8:40:5c:54:fc`. Do not spend UI effort on the other two.

The sweep itself is kept: `firmware/src/bin/probe3.rs` (throwaway, like `probe`) paints
a distinct colour per candidate so a human reads one colour off the panel and the log
names the pin set — no serial log needed at the bench.


Observed 2026-12-14: both old secondary boards show the identical white-screen / no-touch
behaviour, so they are probably the same board type as each other and the yellow-case
primary is the outlier (different panel or touch wiring — UNVERIFIED which). Do not spend
UI effort on white-screen boards; use them for radio/mesh testing only.

## 1e. What was tried on the white-screen boards (2026-12-14) — all clean misses

The green (`ec:64:c9:90:f9:28`) and black (`00:70:07:81:4b:ec`) boards were labelled
`ESP32-2432S028` (black has two USB ports, like the working yellow board) and their
seller demo drove display *and* touch. Everything below failed: the panel stayed white.

| Probe | Covered | Result |
|---|---|---|
| `probe` (P0.5 one-shot) | known-good CYD map, ILI9341 minimal, INVON off/on | no colour change; XPT2046 reads x=0 y=4095, PENIRQ never low |
| `probe3` | paint-per-candidate bus sweep: 14/13 cs15 dc2; +reset 4; +reset 5; 18/23 cs15 dc2; 18/23 cs5 dc4; 14/13 cs15 dc4 | white on every candidate |
| full ILI9341 (TFT_eSPI `ILI9341_Init.h`, power/VCOM/DFUNCTL/gammas) | the init a CYD actually needs | white |
| full ST7789 (`ST7789_Init.h`), reset variants: none / GPIO4 pulse / GPIO5 pulse | the CYD2USB controller | white |
| ST7796 in the same footprint | — | white |
| ILI9341 + ST7789 with the touch CS (33) and SD CS (5) parked high | bus contention from floating chip selects | white |
| `probe10` read-id sweep | 12 buses x 16 (cs, dc) pairs, commands 0x04/0xD3/0xDA/0x0B | only hits on sclk 25 / mosi 32 / miso 39 — that is the **XPT2046 answering**, not a display. Note a read-id sweep cannot prove a display absent: `TFT_MISO` is often not wired on clones. |
| I²C sweep for a capacitive touch controller | 21 SDA/SCL pairs, 0x08–0x77 | never completed: the driver blocks on a pair with no pull-ups and hangs (no hardware timeout in `esp_hal` I²C) |

Read-offs worth keeping:

- **The touch chip is alive on 25/32/39** and answers whatever CS is driven, i.e. its CS
  floats on these boards. The earlier "no touch" verdict came from reading an *untouched*
  panel (x=0, y=4095) with nobody touching during the window — not proof of absence.
- The yellow board shows colours with the *minimal* ILI9341 init and the same pins, so the
  init sequence is not the variable; these two panels are on a different bus or controller
  that no candidate here reached.
- One cyan frame was seen once, in the `probe12` matrix (ST7789 + GPIO4 reset), and never
  reproduced with that same combination alone — treated as a transition artefact, not a hit.

Follow-ups after the black board was swapped for another two-USB unit (`c0:cd:d6:85:75:9c`):

- The damaged unit's replacement behaves identically: white, no read-id, no touch.
- The seller demo did drive both display and touch on these units, so the hardware works —
  the wiring/controller simply is not any documented CYD configuration.
- lcdwizard's board presets (read 2026-12-14) were checked against the symptoms: the
  capacitive variant `ESP32-2432S028C` uses a **CST820 at I²C 0x15 on SDA 33 / SCL 32**
  with RGB colour order and inversion off. Neither board answers 0x15/0x38/0x48/0x5D on
  33/32 or 27/22, so they are not the capacitive variant either. Painting with the
  capacitive variant's own colour settings (MADCTL 0x40/0x00, inversion off) is also white.
- Both panels did show one CYAN frame in the `probe12` matrix (the ST7789 + GPIO4-reset
  slot) and again on the fresh board; replaying that combination alone, and replaying it
  with the ILI9341-full prelude, is white. Treated as a transition artefact.

**Status: SOLVED (2026-12-14).** The boards are the **CYD2USB** flavour — 2.8" + resistive
touch + micro-USB *and* USB-C, which witnessmenow's decision tree classifies as "CYD, but
CYD2USB flavor". Same pins as the yellow board, but an **ST7789** panel that stays white
under any ILI9341 init; its CYD2USB start-up (see §2) paints. Touch is the XPT2046 on
25/32/39/33 as expected — the earlier "no touch" reading came from a mapping bug, not from
absent hardware. Both boards now run the P7 UI with working touch, using per-board
calibrations (`BITCHAT_CAL`) from `p2`.

## 2. Display

| Field | Value | How confirmed |
|---|---|---|
| Panel size / resolution | 2.8" 240×320 — **a 240×320 fill lands on the whole panel** (probe magenta fill, owner-confirmed 2026-12-12); a 1-px border test still owes exact edges | probe + owner |
| Controller | **works with the generic init and INVOFF**: SWRESET, SLPOUT, COLMOD 0x55, MADCTL 0x48, INVOFF, DISPON + 0x2A/0x2B/0x2C. Images are correct at that setting, so `Config::inverted = false` is the right default. The controller **does implement inversion**: enabling it visibly inverts the image, so INVON is honoured, and INVOFF stays the correct default because colours and text are right there. The **model itself is still unidentified** (ILI9341 vs ST7789) — no ID register has been read | probe + P1 demo, owner-confirmed 2026-12-12 |
| Colour bars / text | **passed**: six bars in the expected order (RED GREEN BLUE CYAN MAGENTA YELLOW) and the 5×7 font is readable — no BGR swap, glyph plumbing works | P1 demo, owner 2026-12-12 |
| Bus | **SPI, 4-wire** (SCLK + MOSI + CS + DC, software reset — no RST line needed) | probe drove it and the panel drew |
| Colour order | **RGB with MADCTL = 0x48** (MX | BGR): red, green and blue came out correct on the INVON=off pass, so no channel swap is needed | probe primaries, owner-confirmed 2026-12-12 |
| Backlight control | **GPIO-driven, active high** — the panel lights when the probe drives it and goes dark when released, so it is not hardwired. Which pin (21 or 27) is still **inferred 21**, not observed: the sweep reported "lights up and goes off correctly" without pin-level detail. One targeted observation settles it | probe steps 0–2, owner 2026-12-12 |
| Pin map | see §4 | one row per signal, verified by test |

## 3. Touch

| Field | Value | How confirmed |
|---|---|---|
| Technology | **resistive film** — an XPT2046 answered on SPI, and the absence of any I²C device on 16/17 or 22/23 rules out a capacitive controller there | probe steps 6–8, 2026-12-12 |
| Controller | **XPT2046** | SPI ADC answers with plausible values, and PENIRQ moves on touch |
| Address / chip-select | **CS = GPIO33** (no address: it is not an I²C device) | probe step 6 drove it |
| Bus + pins | **SPI3 (VSPI): SCLK 25, MOSI 32, MISO 39, CS 33, PENIRQ 36** — no reset line used | probe steps 6–8 |
| Multi-touch | **no** — the XPT2046 scans one axis at a time; single point by design (chip property, not likely to need a test) | datasheet behaviour |
| Coordinate transform | **measured on the board, 2026-12-12, twice.** Run 1: TL (3527, 461), TR (585, 475), BL (3435, 3476), BR (557, 3484). Run 2 (with the fixed `p2`): TL (3519, 495), TR (549, 486), BL (3429, 3390), BR (536, 3443) → `x_min=549 x_max=3519 y_min=495 y_max=3390 x_at=(216,24) y_at=(24,296) swap=false invert_x=true invert_y=false`. Raw **x counts down to the right**, raw y counts down the screen; the two runs agree within ~90 counts. | `p2` calibration passes, pasted by the owner |
| Tap accuracy achieved | **12/12 buttons hit, worst offset from a button centre 13 px** on a 3×4 grid of 64 px buttons covering the panel (run 2, fixed mapping). That is the criterion that matters: a fingertip hits a 64 px target. | `P2 buttons: 12/12 hit, worst offset from a button centre 13px` |
| Corner-tap spread | the four corner taps themselves scatter by ~90 raw counts (BL read x=3429 where TL read 3519), i.e. ~6 px — film resistance varies with pressure. This is why the self-check limit is 40 px and why a "clean" pass maps back to ~6 px, not 0. | run 2 numbers, `touch::worst_corner_error` host test |
| Aiming lag | the first run-2 tolerance pass read TL's position twice and TR's for BL (186 px and 344 px "errors") because the target moved under the finger between taps. Fixed in the demo, not the board: `p2` now waits for release plus a 400 ms arm delay before accepting a tap, and **rejects a corner pass whose four taps map more than 40 px from their own targets** instead of computing a transform from it. | run 2 log + `fix(cyd-board)` commit |
| Mapping convention | the four taps are **anchors, not panel edges**: a tap aimed at pixel 24 must map to 24, so the transform interpolates between `(x_min → x_at_min)` and `(x_max → x_at_max)`. Treating inset crosshairs as the edges compressed the mapping and produced a systematic ~24 px inward error at every corner (32 px worst) — a demo bug, not hardware. Fixed 2026-12-12; the measured taps now land within **7 px** (host test `board_c_measured_taps_land_within_ten_pixels`) | `crates/cyd-board/src/touch.rs`, same log |
| Raw span | x 2942 counts across 192 px of travel ≈ 15.3 counts/px; y 3015 counts across 272 px ≈ 11.1 counts/px — so one count is well under a pixel and the panel is not the limiting factor, the fingertip is | derived from the corner taps above |
| Raw sample quality | samples reach the rails (**x 0…2719, y 1342…4095** in the touch window), i.e. invalid readings are mixed in with real ones: the P2 driver must settle/discard (dummy clock, discard first conversion, median of N) | probe step 7, 2026-12-12 |
| Dead zone | **there is none — on the hardware.** The XPT2046 keeps reporting plausible values past the outermost calibration anchors all the way to the panel edge (raw x≈3890 at pixel 0 is a real reading, not a rail). The 24 px edge dead zone seen in the P7 UI on 2026-12-14 was an artifact of the mapper, not the panel: `Calibration::map` clamped raw to the anchor span, so every edge tap collapsed onto the anchor pixel (x=24) and the left keyboard column (x=0..23) was unreachable. Fixed by `Calibration::extend_to_edges`, which extrapolates the same linear map to the panel edges; host test `extend_to_edges_keeps_anchors_and_unlocks_the_edges` | code analysis + host test, 2026-12-14 |

**Solved 2026-12-14: the black and green boards are the `CYD2USB` flavour.** Same pins as
the yellow board, but the panel is an **ST7789** that needs the CYD2USB start-up
(`witnessmenow/ESP32-Cheap-Yellow-Display`, `DisplayConfig/CYD2USB/User_Setup.h`:
`ST7789_DRIVER`, `TFT_RGB_ORDER TFT_BGR`, `TFT_INVERSION_OFF`, BL 21, 14/13/12, CS 15,
DC 2, RST -1, HSPI), transcribed from TFT_eSPI's `ST7789_Init.h`: SLPOUT, NORON,
MADCTL **0x08** (BGR, no mirror), `0xB6`=0A 82, RAMCTRL `0xB0`=00 E0, COLMOD 0x55,
PORCTRL 0C 0C 00 33 33, GCTRL 35, VCOMS 28, LCMCTRL 0C, VDVVRHEN 01 FF, VRHS 10,
VDVSET 20, FRCTR2 0F, PWCTRL1 A4 A1, the two 14-byte gamma tables, INVON then INVOFF,
CASET/RASET 0..239 / 0..319, DISPON — plus the reference's red pre-fill before the
sleep-out. Confirmed on both boards: RED, GREEN, BLUE and WHITE all paint.

Two bugs found while porting it into `crates/cyd-board`:

- `Display::fill` releases CS on return, so the init's red pre-fill de-selected the panel
  and every following command was dropped — the glass stayed white. The init now takes CS
  back after the pre-fill.
- `Calibration::from_targets` decided the axis swap from the sum of both edges; on these
  panels the vertical raw span (~3,157 counts) is slightly larger than the horizontal
  (~2,973), so it chose swapped and the fit was 344 px out. It now compares the **top
  edge** only (x moved 2,904 counts there, y moved 15). Host test
  `swap_is_decided_from_the_top_edge_not_the_total_span`.

Touch calibrations measured with `p2` on each board (12/12 buttons hit, worst offset
15–16 px; anchors at panel 24/216 x 24/296, swap=false, invert_x=true, invert_y=false):

| Board | MAC | x_min | x_max | y_min | y_max | self-check |
|---|---|---|---|---|---|---|
| green | `ec:64:c9:90:f9:28` | 608 | 3494 | 484 | 3624 | 4 px |
| black | `c0:cd:d6:85:75:9c` | 481 | 3416 | 469 | 3513 | 6 px |
| yellow | `6c:c8:40:5c:54:fc` | 549 | 3519 | 495 | 3390 | 12/12, worst 13 px |

Build selection: `BITCHAT_PANEL=cyd2usb` picks the ST7789 start-up, `BITCHAT_CAL=x_min,
x_max,y_min,y_max` supplies the board's touch ranges. Both boards run the P7 UI with
working touch (owner-confirmed 2026-12-14).

## 4. Pin map: candidates, then the confirmed table

### 4a. Candidates to try (vendor documents, NOT verified on this board)

**Candidate A — LCDWiki ES3C28P / Freenove FNK0104B wiring.** **Ruled out for this
board (2026-12-12):** it is an ESP32-S3 map and the board reports `esp32` rev v3.1
(§1). Kept as provenance only — it is the map to use *if* an S3 CYD ever arrives.

| Signal | GPIO |
|---|---|
| LCD SCLK | 12 |
| LCD MOSI | 11 |
| LCD MISO | 13 |
| LCD CS | 10 |
| LCD DC | 46 |
| LCD RST | −1 (tied to reset) / confirm |
| LCD BL | 45 |
| Touch SDA | 16 |
| Touch SCL | 15 |
| Touch RST | 18 |
| Touch INT | 17 |
| WS2812 | 42 |
| Battery ADC | 9 |

**Candidate B — classic CYD numbering** (documented for the ESP32-WROOM-32 CYD,
`witnessmenow/ESP32-Cheap-Yellow-Display` PINS.md; *not* documented for an S3
re-spin, so treat as a hypothesis): ILI9341 on SPI, XPT2046 resistive touch on a
second SPI bus.

| Signal | GPIO |
|---|---|
| LCD SCLK | 14 |
| LCD MOSI | 13 |
| LCD MISO | 12 |
| LCD CS | 15 |
| LCD DC | 2 |
| LCD RST | −1 |
| LCD BL | 21 |
| Touch SCLK | 25 |
| Touch MOSI | 32 |
| Touch MISO | 39 |
| Touch CS | 33 |
| Touch IRQ | 36 |
| SD CS / MOSI / MISO / SCLK | 5 / 23 / 19 / 18 |
| Discrete RGB LEDs | 4 / 16 / 17 |
| Speaker (DAC) | 26 |

Watch for strapping pins: GPIO0, 3, 45, 46. Candidate A puts the backlight on 45
and DC on 46 — both sampled at boot, so the panel must be left floating until
after reset.

### 4b. Confirmed pin map

Only signals electrically confirmed on this board. Copy rows here from 4a once a
test passes, and delete nothing from 4a (it stays as provenance).

| Signal | GPIO | Verified by |
|---|---|---|
| LCD SCLK | **14** | probe filled the panel magenta, owner-confirmed 2026-12-12 |
| LCD MOSI | **13** | same |
| LCD MISO | (never driven — 12 per candidate B; the panel is write-only, so this pin is untested and unused) | — |
| LCD CS | **15** | same; held low across the whole init + fill |
| LCD DC | **2** | same; command/data framing worked, so DC is right |
| LCD RST | **none used** — software reset (0x01) was enough | probe never touched a reset line |
| LCD BL | **21**, active high (**inferred**, see §2 — confirmation pending) | probe steps 0–2 |
| Touch SDA / MOSI | **32** | probe step 6, XPT2046 answered |
| Touch SCL / CLK | **25** | same |
| Touch MISO | **39** | same (XPT2046 is a full 4-wire SPI device) |
| Touch CS | **33** | same |
| Touch RST | **none used** | probe never drove one |
| Touch INT / IRQ | **36** (PENIRQ, active low, needs pull-up) | probe step 8: low=208, high=392 samples while touching and releasing |
| SD CS / CLK / MOSI / MISO | **5 / 18 / 23 / 19** | `probe21` bit-banged SD SPI-mode init (CMD0/CMD8/ACMD41/CMD58), read CID/CSD, wrote and verified 8 blocks both ways — on **both** boards, 2026-12-16 (§6zz-3) |
| Discrete LED (one of the RGB LEDs; colour not recorded) | **4** | P0 heartbeat toggled GPIO4 at 1 Hz and the owner saw it blink, 2026-12-12 |
| RGB LED / WS2812 | | |
| Free GPIOs (usable) | | |

## 5. Electrical and RF

| Field | Value |
|---|---|
| Idle current, screen on, BLE idle (mA) | |
| Peak current during BLE TX (mA) | |
| Brownout / reset when USB-powered? | |
| Wi-Fi/BLE coexistence observed issues | |
| Strapping-pin conflicts (GPIO0/3/45/46) | |
| Antenna: PCB / IPEX | |
| Thermal: anything hot after 10 min | |

## 6. Bring-up sequence log

| Date | Phase (roadmap P0…P8) | What was tested | Result | Notes / commit |
|---|---|---|---|---|
| 2026-12-12 | P0 | `espflash board-info` (`./flash-host.sh board`) | `esp32` rev v3.1, 4 MB flash, **no PSRAM**, bridge-chip port, MAC `6c:c8:40:5c:54:fc` | §1 filled; S3 assumptions retired (`08`) |
| 2026-12-12 | P0 | build + `espflash save-image` of `firmware/` (container, **no board**) | 85 KB app, image accepted for `xtensa-esp32-none-elf` / 4 MB | `firmware/README.md`, commit `cfbae2e` |
| 2026-12-12 | P0 | **flash + monitor on the board** (`./flash-host.sh`) | **passed**: image flashed over the CH340 bridge and the tick line was confirmed on UART0 at 115200 | owner-run; the acceptance test of `05` §3 P0 |
| 2026-12-12 | P0 | GPIO4 heartbeat visibility | **passed**: the LED blinks at 1 Hz — first electrically confirmed pin (§4b) | owner-observed during the P0 run |
| 2026-12-12 | P0.5 | probe: I²C scan, backlight sweep, panel init (ILI9341/ST7789) | **display works**: solid magenta fill, owner-confirmed. I²C: **no devices** on 16/17 or 22/23, so touch is not capacitive on those pins | `firmware/src/bin/probe.rs`; LCD pins now confirmed in §4b. Colour order, controller model and touch controller still open |
| 2026-12-12 | P0.5 | probe v2: one-shot scripted sequence (dark baseline, per-pin backlight, INVON on/off) | **run**: v1 looped forever, so the rewrite made every step one-shot and announced; the rows below are its results | `firmware/src/bin/probe.rs`; run with `ELF_REL=/target/xtensa-esp32-none-elf/release/probe ./flash-host.sh` |
| 2026-12-12 | P0.5 | probe v2 steps 0–2 (backlight baseline, then 21, then 27) | **panel is GPIO-backlight-controlled**: it lights when driven and goes dark when released, so firmware must drive it | pin-level attribution (21 vs 27) not reported; §2 records 21 as inferred |
| 2026-12-12 | P0.5 | XPT2046 presence test on SPI3 (SCLK 25, MOSI 32, MISO 39, CS 33, PENIRQ 36): idle ADC values, a 10 s touch window, then PENIRQ polling | **passed**: X/Y track the finger (spread 2719 / 2753 counts) and PENIRQ moves (low 208, high 392 samples) | owner-run, probe steps 6–8; raw samples hit the rails, see §3 |
| 2026-12-12 | P1 | `cyd-board` driver + `p1` demo: full-screen fills, 6 colour bars, border, 5×7 text, live counter | **passed**: bars in the correct order, font readable | owner-run; acceptance of `05` §3 P1. Smearing on the counter not reported — see the note in `firmware/README.md` about animated regions |
| 2026-12-12 | P2 | `p2` v1: four-corner calibration, corner-error check, live dots | **failed twice, both demo bugs**: corner taps mapped 32 px inward (inset crosshairs used as panel edges) and a later pass accepted taps aimed at the previous target (aiming lag) | fixed in `crates/cyd-board/src/touch.rs` (`d7490a5`) and in the demo (`2cbf396`); host tests added |
| 2026-12-12 | P2 | `p2` v2 on the board: calibration, corner re-check, 3×4 grid of 64 px buttons | **passed**: calibration run 2 → `x_min=549 x_max=3519 y_min=495 y_max=3390 x_at=(216,24) y_at=(24,296) swap=false invert_x=true invert_y=false`; button phase **12/12 hit**, worst offset from centre 13 px; corner self-check worst error well inside the 40 px reject limit | owner-run; §3 now holds the transform, the spread and the accuracy numbers. `ELF_REL=/target/xtensa-esp32-none-elf/release/p2 ./flash-host.sh` |
| 2026-12-13 | P4 | `p4`: eleven cases through `bitchat_proto::selftest` (ten codec, one Ed25519) | **passed on target**: `P4 summary: 11/11 passed`, `P4 RESULT: OK`. Ed25519 arithmetic, the signing preimage and a full frame sign→encode→decode→verify all run on the Xtensa core | owner-run, `logs/flash-p4-20261213T151136Z.log`; image 190,032 B (4.6 %) |
| 2026-12-13 | P3 | `p3` first run: BLE stack boot, advertise + scan, accept one link, log the ATT MTU | **mostly passed**: the esp-radio/trouble-host stack boots and runs on the classic ESP32; a real bitchat phone app connected, negotiated **ATT MTU 251**, and wrote 168-byte packets into the characteristic. Link *count* still unproven — see §6b | `firmware/src/bin/p3.rs`; log in `logs/flash-p3-run1-2026-12-13.log` |

## 6b. BLE — first P3 run (2026-12-13)

First time any BLE code ran on this board. Owner-flashed `p3`; the full console is
`logs/flash-p3-run1-2026-12-13.log` (`logs/` is git-ignored, and `flash-host.sh`
now writes one file per run). What it established:

| Fact | Evidence |
|---|---|
| The whole stack boots on a classic ESP32: `esp-hal` 1.3.0 → `esp-radio` 1.0.0-rc.0 BTDM controller → `esp-rtos` → `trouble-host` 0.8, with a 72 KB heap | `P3 boot: esp-hal init ok (cpu 240MHz, ble_lp_clk=Xtal)`, `radio: BLE controller up (esp32 BTDM, max_connections=2, hci_slots=4)`, `host: trouble-host 0.8 up` — app running 210 ms after `POWERON_RESET` |
| Our 128-bit service UUID fits a legacy advertisement | `adv payload 21 of 31 bytes` |
| Advertising and scanning run at the same time | `adv: advertising, connectable` and `scan: scanning… 100% duty` interleaved in one log; 23 advertising reports collected in 30 s in a normal room |
| A stock bitchat app finds us and connects, in the peripheral role | `link up: role=peripheral peer=… mtu=23` (the phone's resolvable-random address, `d8:23:04:ae:cc:70`) |
| The ATT MTU it negotiates is **251** (requested 251, granted 251), i.e. a 247-byte payload per packet | `mtu: peripheral link negotiated att_mtu=251`, `link: data length updated (peripheral) tx_octets=27 rx_octets=251` |
| A real client *sends* bitchat packets to us | 13 writes / 1645 bytes in 30 s: `len=168` (an announce), then 106/108/104/106/105 — plus one 2-byte write to a non-packet handle |
| Runtime memory is not a problem at one link | `heap_used=14752/73728` with the GATT server live — ~59 KB spare |
| **Dual role is still unproven**, and the first attempt to prove it was measuring the wrong thing | `connect: failed … Hci(Connection Already Exists)` ×6 — the scan side kept dialling the phone that was *already connected to us*, see below |

**One ACL per peer.** BLE allows a single link per peer address, so dialling the
peer that already holds a link always fails with `Connection Already Exists`.
The spike had no memory of its own links and retried every scan cycle, which
produced the six failures and burned the first run's verdict line. That is a
bug in the spike, not a limit of the controller: `p3` now tracks the peers it is
linked to (either role), skips them as connect candidates, reports the skip in
`linked_skips=`, and names the case if it ever happens again.

**Two links cannot be tested in this setup, and that is a design input, not a gap
to close later.** The phone is the only peer available, and one peer means one
link. What `p3` measured is what a bitchat node actually needs to join a mesh and
hold a conversation: advertise + scan + one link, simultaneously, with the ATT MTU
settled. Everything above the radio must therefore work with one link at a time —
a relay role is a feature this hardware cannot exercise until a second peer exists.

Two smaller findings for later phases: the app writes packets larger than the
32-byte characteristic value, so the real GATT table must use a ≥512-byte value
plus notifications; and `gatt: other request (no handle accessor in 0.8)` is
`trouble-host` 0.8 lacking accessors, not a protocol error.

## 6c. First P5 run — the node's own construction overflows the stack (2026-12-13)

Owner-flashed `p5` (the first binary that is a bitchat peer). It did **not** get as far
as the radio: it panicked ~300 ms after the second-stage bootloader handed over.

```text
P5 panic: panicked at esp-hal-1.3.0/src/soc/mod.rs:457:5:
stack pointer out of range: sp=0x3ffd4dc0, bottom=0x3ffda320, top=0x3ffe0000
```

| Fact | Evidence |
|---|---|
| The stack guard works and our panic handler runs | the line above is *our* handler printing esp-hal's message; the board then idled instead of rebooting |
| The stack overflowed by one node-sized temporary | `bottom − sp = 0x5560 = 21,856` bytes below the stack region, against `size_of::<bitchat_node::Node>() = 22,936` at that build |
| Why: the node was built *after* the host stack and the GATT tables | `let mut resources = HostResources::new()` and the server tables were already live in `main`'s frame when `node_init()` ran; `Some(Node::new(identity))` then needed a whole-node temporary, and `dram_seg` had only 48 bytes of slack |
| `.stack` is not a configured size — it is whatever `.data` + `.bss` leave | 23,968 bytes at the time; `llvm-size -A` now reports 37,024 after the fix below |
| Two root causes, both real | the node was 22,936 bytes dominated by the fragment reassembler's **4 × 4 KiB** slots for frames that can never arrive (a 512-byte characteristic cannot deliver 4 KiB), and the temporary was built at the worst point in `main` |

Fixes, in the order they matter: `bitchat_mesh::reassembly::MAX_FRAME` is **1024** (twice the
largest frame a 512-byte GATT value can carry) so the node is **9,688 bytes**; `node_init()`
now runs as the first thing `main` does, before the allocator and the host stack; and a host
test (`the_node_fits_the_stack_that_has_to_hold_a_temporary_of_it`) holds the budget so a
future field cannot silently break the boot again. The boot log now prints the node's size.

**Lesson recorded for the rest of the port:** on this chip the stack is the leftover of DRAM
after `.data` and `.bss`, `esp-rtos` runs the embassy executor *on that stack* (so a
function-local array is stack, not future), and a value returned by value needs stack the
size of the value. Build large statics first, and count the temporary.

## 6d. Second P5 run — the stack fix works, and the node is talking (2026-12-13)

Owner-flashed the fixed `p5`. Console: `logs/flash-p5-20261213T155855Z.log`. The boot that
used to die now completes, and the firmware got further than any previous build:

| Fact | Evidence |
|---|---|
| The stack fix holds | `P5 node: 9680 bytes of static RAM for the node`, then `radio: BLE controller up`, `host: trouble-host 0.8 up`, `gatt: … 512-byte value` — no guard panic |
| The phone connects and settles at ATT MTU 251 | `link up: role=peripheral … mtu=23`, `link: data length updated … rx_octets=251`, `mtu: peripheral link negotiated att_mtu=251` |
| Our 512-byte characteristic accepts the app's writes | `gatt: write handle=0x0009 … len=168 bitchat_char=yes` |
| **Our announce reaches the phone's table** — not provable from this log, but our side is right | `announce: sending our signed announce … as a notification (163 bytes, att_mtu=251)` |
| **The phone's announce verifies here** | `peer: [e0, ab, b1, 95, b8, fc, 21, 9b] new=yes (announce checked and tabled)` — a real signature from a stock app checked against its own key TLV |
| The clock is learnt from it | `clock: adopted the peer's time, offset 1797177578508 ms` → `status … clock=synced` on every line after that |
| Our public message goes out | `public: sending "hello from bitchat-cyd (P5)" … (113 bytes, att_mtu=251)` |
| No handshake ever starts | zero `noise:` lines in 160 s: the phone does not open XX by itself, so this board has to |
| Two bugs the log exposed | (1) the CCCD was read as `frame[1] != 0`, so a subscribed phone logged `subscribed=no` — a little-endian u16 has its bit in byte 0; (2) 45 dropped frames printed only "ignored", which cannot be acted on |
| Still unknown at the time of this run | what those 45 frames were: 94–117-byte frames, no `unusable` lines, so not encrypted payloads. The next build prints `kind=0x.. reason=.. head=..` for each |

What changed as a result: the CCCD parse, `Event::Ignored { kind, reason }` (the mesh's verdict
now reaches the log), a 16-byte payload head on every dropped frame, and a Noise handshake this
side opens with a peer it has just met (retried every 15 s while no session exists) — because the
phone never initiates one, and without a session no private message can be decrypted.

## 6e. Third P5 run — the public chat works, and the handshake does not (2026-12-13)

Owner-flashed `p5` with the reason-carrying `ignored` line, then sent a private message from the
app. Console: `logs/flash-p5-20261213T160520Z.log`. Two firsts and one hard failure:

| Fact | Evidence |
|---|---|
| **The public message appears in the app** | owner-confirmed on the phone; the board's side is `public: sending "hello from bitchat-cyd (P5)" … (113 bytes)` |
| The CCCD fix was right | `wrote the CCCD (2 bytes) subscribed=yes`, followed immediately by a second `announce: sending our signed announce` |
| The dropped frames are now identified | `kind=0x21 reason=UnknownType(33)` = authenticated peer state, which this port does not implement; `kind=0x20` = fragments, with `FragmentPending` and `FragmentRejected` |
| **Our XX message 1 was ignored by the app** | `noise: starting XX with [e0, ab, …] (62 bytes of message 1)`, then no answer, `sessions=0` for the whole run — and `62 = 14 header + 8 sender + 8 recipient + 32-byte XX e`, so the frame's shape was right |
| The cause: the frame said 1970 | `encode_handshake` set `timestamp: 0`; research/03 §7 point 9 has a stock peer drop stamps more than ±120 s from its own clock, and an announce stamped with the learnt clock is exactly what the app *did* accept |
| The phone drops us after ~40 s | `link down: role=peripheral … reason=Connection Timeout`, after which the scan side finds a matching advertiser and runs the central role (`links=2`, the untestable case, appearing by accident rather than by design) |

Fix: `begin_handshake`, its reply path, `send_private` and `encode_handshake` all take `now_ms`
and stamp the frame with it; `p5` passes `wall_ms()` (the learnt peer clock). A host test
(`handshake_and_private_frames_carry_the_callers_clock`) fails if any of them goes back to 0.

Also fixed in the same commit: the `frame: ignored … head=…` line decoded the *whole 576-byte
receive buffer* instead of `buf[..received]`, so the payload head it printed was stale garbage
and the length was always 576. The reason and type byte were correct; only the hex was not.

## 6f. Fourth P5 run — the handshake is fragmented, and one fragment is refused (2026-12-13)

Owner-flashed the build with `requestSync` answered and the hello removed, then sent a private
message. Console: `logs/flash-p5-20261213T161121Z.log`. The log is now precise about the failure:

```text
rx: 183 bytes … → frame: ignored kind=0x20 reason=FragmentRejected len=183
                   head=[00,da,f3,53,b1,bd,c7,94, f4,c4, 9c,81, 81, ...]
rx:  94 bytes … → frame: ignored kind=0x20 reason=FragmentPending  len=94
                   head=[4e,24,3d,de,02,62,e4,37, 00,01, 00,02, 10, 82,82,82]
```

The second line decodes perfectly: fragment **index 1 of 2**, original type **0x10
(noiseHandshake)**, i.e. the app fragments its XX answer into two writes — so the header layout
this port implements is right. The first line does not: `index = 0xf4c4 = 62,660` against
`total = 0x9c81 = 40,065`, which can only be `BadIndex`. Because that piece is refused, the set
never completes, no session is established, and the private message has nowhere to go.

Also established by this run: the `requestSync` answer works (`sync: peer asked for a sync (0x21),
answering with our announce`, five times, each followed by the app writing an announce back), the
CCCD reports `subscribed=yes`, and the clock is synced on every status line.

What changed as a result: `Ignored::FragmentRejected` now carries the reassembler's own error
(`BadIndex`, `Truncated`, `TooLarge`, `Nested`) instead of one vague variant; `p5` prints the
parsed fragment fields **and** the frame's `version`/`flags`/`ttl`/`payload`/`consumed` for every
0x20 frame, so the next run says whether the sender is malformed or this port reads its header at
the wrong offset; and four incomplete sets can no longer stall reassembly for 30 s — the oldest
slot is reclaimed instead of refusing the new set, which is how a peer with no ack would otherwise
deadlock the board.

## 6g. Resolved: the peer compresses, so the port had to learn DEFLATE (2026-12-13)

The fourth run's `frag:` lines named it: every fragment frame that failed carried `flags=0x05`
(`hasRecipient | isCompressed`) and a 2-byte original length in front of a DEFLATE stream, while
the fragment that parsed carried `flags=0x01`. So the app compresses its handshake fragments —
`205`-byte chunk + 13-byte header = 218 bytes expanded, 151 on the wire, which is only worth
doing because the padded chunk is a run of `0x82`.

`crates/bitchat-proto/src/inflate.rs` is now a hand-written RFC 1951 decoder: no `no_std`
dependency, no allocator, canonical Huffman tables on the stack and **the caller's output buffer
used as the back-reference dictionary** (so no 32 KiB LZ table — a distance beyond what has been
written is a corrupt stream, which is also the bounds check). `Node::inflate_frame` expands a
compressed frame in place and clears the flag, so fragments, announces and messages all take the
uncompressed path afterwards.

Evidence that it is right, not just plausible: the unit vectors are real `zlib` output, including
a 218-byte fragment payload built to the shape the log shows; the node-level tests feed a
compressed public message and a two-fragment compressed message through `Node::on_frame` and get
the text out; and the existing sweeps (every truncation, every single-byte corruption) prove the
decoder fails typed instead of panicking.

## 6h. Fifth P5 run — the board took the central role and deadlocked on discovery (2026-12-13)

Owner-flashed the DEFLATE build. This time the phone's app was *advertising*, so the scan side
connected out and the board ran as **GATT client** — a path that had never been exercised
(`p3`'s connect attempts all failed). Console: `logs/flash-p5-20261213T162004Z.log`.

```text
link up: role=central … mtu=23          ← connected
gatt: client up on the central link, att_mtu=251
status t=10s / t=20s / t=30s … pkts_completed=2, gatt_writes=0, announces=0
gatt: service discovery failed on the central link: BleHost(Timeout)   ← 30 s later
```

Nothing in between: no characteristic, no subscribe, no announce, no error until the timeout.

The cause is an ordering bug, not a protocol one. `Client::new` completes the ATT MTU exchange
through the stack runner (that is why `att_mtu=251` appears), but every *client operation* —
discovery, subscribe, write confirmations, notifications — is routed by `client.task()`, and this
code created that task only after discovery, inside the `join`. `services_by_uuid().await` was
therefore waiting for a response nobody was delivering, and trouble-host's ATT timeout fired.

Fix: `client.task()` is created immediately after `Client::new` and everything else — discovery,
subscriber, announce, the frame loop — runs inside the future that `join`s it, which is the shape
trouble-host's own examples use. The task now being polled is also what makes the subscribe's
listener deliver notifications, which is the next thing this path needs.

## 6i. Sixth P5 run — **Noise XX completes over the air** (2026-12-13)

Owner-flashed the client-task fix. Console: `logs/flash-p5-20261213T162310Z.log`. The board again
ran as **central** (the phone was advertising), and this time the whole sequence ran:

```text
gatt: peer characteristic handle=0x0043 props=0x9e writable=yes notifies=yes
gatt: subscribed to the peer's characteristic (CCCD written)
announce: sending our signed announce … as a write to handle 0x0043 (163 bytes, att_mtu=251)
rx: 168 bytes notified by … (central link)
clock: adopted the peer's time, offset 1797179034643 ms
peer: [e0,ab,b1,95,b8,fc,21,9b] new=yes (announce checked and tabled; sessions=0)
noise: starting XX with [e0,ab,…] (62 byte frame, XX message 1)
rx: 183 bytes notified by …            ← the compressed first fragment
rx:  94 bytes notified by …            ← the second fragment completes the set
noise: handshake step role=central peer=Some([e0,ab,…]) reply_len=94 established=yes sessions=1
status t=10s … sessions=1 inflated=1
```

| Fact | What it settles |
|---|---|
| `established=yes sessions=1` | **Noise XX completes with a stock app over BLE.** First session this project has had on hardware |
| `inflated=1` | The session needed the DEFLATE decoder: the app compressed the first fragment of its XX answer. Without it the set is refused and XX cannot finish |
| characteristic `0x0043`, `props=0x9e`, writable + notifies | The app's GATT table matches research/03 §2.1 |
| clock synced before the handshake | The announce's stamp was adopted in time for our XX message 1 to be inside ±120 s |
| `requestSync` answered three times | The app asks; we answer with an announce and it writes an announce back |

Not yet seen: a `pm:` line. The capture ends at the 10 s status line, so the private message either
arrived after the monitor stopped or never left the app — the next run will say which.

One diagnostic bug came out of this run and is fixed: the drop line decoded the receive buffer
*after* `Node::on_frame` had inflated and rebuilt it, so a compressed fragment that decoded
perfectly printed `header did not decode`. `p5` now snapshots the header and the first 16 payload
bytes before handing the frame over.

## 6j. Seventh P5 run — the handshake holds, the private message is still out of reach (2026-12-13)

Owner-flashed the step-fix. Console: `logs/flash-p5-20261213T162822Z.log` (86 lines — the
monitor was stopped around `t=10s`, so the capture ends before anything arrived):

```text
link up: role=central mtu=23 (before the exchange)
gatt: client up on the central link, att_mtu=251
gatt: peer characteristic handle=0x0043 props=0x9e writable=yes notifies=yes
announce: sending our signed announce … as a write to handle 0x0043 (163 bytes)
rx: 168 bytes … clock: adopted the peer's time, offset 1797179345700 ms
peer: [e0,ab,…] new=yes (announce checked and tabled; sessions=0)
noise: starting XX with [e0,ab,…] (62 byte frame, XX message 1)
rx: 182 bytes … frame: ignored kind=0x20 reason=FragmentPending len=182 (…payload=152…)
rx:  94 bytes …
noise: handshake role=central step=2 peer=Some([e0,ab,…]) reply_len=94 established=yes sessions=1
```

| Fact | What it settles |
|---|---|
| `step=2 … established=yes sessions=1` | The reworked `on_handshake` still completes the initiator path, and the console now says *which* XX message it was |
| no `unusable` for the whole run | The churn seen in §6i is gone for this window; the app did not restart XX |
| `mtu: central link negotiated att_mtu=251` absent, `central=up(mtu=23)` in the status line | A reporting bug, now fixed: the MTU watcher was seeded with the live MTU, so the "changed" branch could never fire and every status line understated the link (see below) |

**Why a private message still has not been observed:** the capture stops at `t=10s` with
`rx_frames=3` (their announce, and the two fragments of their XX message 2). Nothing was
sent after that point, or it was sent after the monitor closed. The run proves the session;
it says nothing about `pm:`.

**What was changed because of this run** (no hardware behaviour is claimed for it):

1. The encrypted path used to collapse three different failures into `unusable`. It now
   reports `Ignored::NoSession`, `Ignored::DecryptFailed` and `Ignored::BadInner`
   (`crates/bitchat-mesh`), so the next run says *which* step a private message dies in —
   `DecryptFailed` would mean the two halves disagree about who sends with which key, and no
   amount of retrying fixes that.
2. A fresh XX message 1 is accepted only at exactly 32 bytes of payload. Message 1 is `e`
   plus an optional payload and carries no MAC, so a 96-byte message 2 also "reads" as a
   valid message 1 — the last resort in `on_handshake` must not answer that with garbage.
   Found by the new loopback test, which addressed a frame to the wrong peer and watched the
   fall-through accept a message 2 as message 1.
3. Both MTU watchers are seeded with 0 instead of the live MTU. The phone sends
   `ATT_EXCHANGE_MTU_REQ` right after subscribing, so the value was already 251 when the
   watcher started and the status line reported 23 forever.

## 6l. Eighth P5 run — the phone connected to **us**, and the stack overflowed (2026-12-13)

Owner-flashed the padded-XX build. Console: `logs/flash-p5-20261213T164329Z.log`. This time the
roles were the other way round — the **app** was the central — and the board died before it
could answer a handshake:

```text
link up: role=peripheral peer=Address(…) mtu=23 (ATT default until the peer exchanges)
mtu: peripheral link negotiated att_mtu=251 (one notification carries 248 value bytes)
gatt: peer wrote the CCCD (2 bytes) subscribed=yes (a subscription re-sends our announce)
gatt: write handle=0x0009 offset=0 len=168 bitchat_char=yes
rx: 168 bytes … (peripheral link)
clock: adopted the peer's time, offset 1797180253144 ms
P5 panic: … Detected a write to the stack guard value on ProCpu
```

| Fact | What it settles |
|---|---|
| `role=peripheral` | The app does connect to us; both roles must work, and the peripheral route is a *deeper* call tree (the GATT server handler is several frames below the role loop) |
| `subscribed=yes`, `write handle=0x0009 … 168 bytes` | Our 512-byte characteristic, the CCCD and the app's announce all work on this route too |
| the panic | Announcing is fine; **verifying** it is not — `on_frame` reserved 4 KB of preimage buffers at the top of the function, for *every* frame including fragments, and on this route that spike wrote past the 37,024-byte task stack |

**Fixed in two places, both measured rather than guessed:**

1. `bitchat-mesh`: one `MAX_PREIMAGE_LEN` scratch (2 KB) instead of two (4 KB), declared on the
   signed branches only, so an unsigned frame — a fragment, say — pays nothing.
   `Key::verify_frame` now takes one buffer: it builds the canonical preimage, verifies, and only
   rebuilds the legacy iOS form into the *same* buffer when that fails. The conformance tests
   still pass, which is the point: the two accepted preimages and the impossible-pad refusal are
   unchanged, only how many of them are materialised at once.
2. `p5`: `HEAP_BYTES` 48 KiB → 36 KiB. The linker gives the task stack whatever `.bss` does not
   take, so `.stack` went from 37,024 to **46,624 bytes** (`llvm-size -A`). Heap live use has
   been 14,752 bytes on every `p5` run, so ~22 KB of the 36 KiB stays unused.

This is the second stack overflow on this board (§6c was the first). The rule both times: a
large `[u8; N]` in the receive path is stack, the executor runs on the main stack, and the
figure is only knowable from `llvm-size -A` plus a run — not from reading the code.

Not yet seen on either route: an XX handshake completing with the app as responder, or a single
`0x11` encrypted frame. The padded XX payload token (§6k) is still untested — this run died
before a handshake could happen.

## 6m. Ninth P5 run — the app's message 2 is 96 bytes, and it hangs up (2026-12-13)

Console: `logs/flash-p5-20261213T164806Z.log`. No panic this time (the §6l stack fix holds;
`heap_used=14752/36864`), and the new `in_len` field answered the framing question on the first
try:

```text
noise: handshake role=central step=2 in_len=96  in_head=[c6,94,bd,9c,…] reply_len=110 established=yes
noise: handshake role=central step=1 in_len=32  in_head=[8b,9d,0c,e7,…] reply_len=142 established=no
noise: handshake role=central step=1 in_len=32  in_head=[26,1a,e9,7f,…] reply_len=142 established=no
link down: … reason=Remote User Terminated Connection
```

| Fact | What it settles |
|---|---|
| `in_len=96` on the app's message 2 | Its payload token is **empty**. `e` 32 + encrypted static 48 + tag 16. The §6k padding guess is wrong, and one block of PKCS#7 changed nothing |
| `in_len=32` on both of its message 1s | Its cleartext message 1 is unpadded too, as assumed |
| the two `in_head` values differ | Each retry uses a **fresh** ephemeral: the app restarts XX rather than replaying a spooled message 1 |
| `Remote User Terminated Connection` right after each exchange | The app gives up **on the link**, not just on the handshake |
| zero `0x11` frames across nine flashes | It never gets a session, in either role |

So our replies have the stock shape, present the static key our announce advertises (proven:
sessions are keyed by `SHA-256(remote_static)[0..8]` and the loopback lookups by peer ID
succeed), and are still not accepted. What we cannot see from here is the app's own state.

**Two changes, one of them a discriminator rather than a fix:**

1. The padded payload token is reverted. The app's message 2 measured 96, so stock pads
   nothing; matching the observed shape beats a documented-but-unobserved convention. A test
   now pins 62 / 126 / 94 (`handshake_messages_have_the_shape_a_stock_peer_sends`).
2. `p5` gained `IDENTITY_GEN` (now 2, nickname `cyd2`). A phone persists Noise sessions,
   spooled packets and **pending private messages** keyed by peer ID, and this board has used
   one peer ID for all nine flashes while four of the owner's messages sit undelivered. A new
   generation gives the app a peer with no history: if the handshake completes, the blocker was
   app-side state for that peer ID; if it fails identically, the blocker is ours and the next
   suspect is fragment reassembly (the log shows lone `FragmentPending` notifications alongside
   completed sets, and their sizes and indices do not add up to the payload we then read).

## 6n. Padding belongs to the frame, not to the XX payload (2026-12-13)

The §6k attempt padded the wrong layer. Re-reading the ninth run's fragment heads makes the
right one visible: a stock peer's handshake fragments carry runs of a single repeated byte —

```text
head=[00, da, bb, 2d, be, ef, 64, 10, d7, aa, 08, 06, 06, 06, 26, 01]   payload=86
head=[22, 49, 46, 66, ef, fd, 10, ff, 00, 01, 00, 02, 10, c2, c2, c2]   payload=64
```

— which is a PKCS#7 tail, and it also explains why those frames compress to a third of their
size before they are fragmented: a long run of one byte is what DEFLATE is best at. So the app
pads **frames** to the wire bucket (256, 512, …) and leaves the XX payload empty, which is
consistent with `in_len=96` on its message 2 and with `research/03` §8's "emit padded frames,
accept unpadded ones". Every `p5` flash before this one sent bare frames.

`encode_handshake` now pads in place — the tail bytes are written *after* the encoded frame, so
no second buffer is needed — and a test pins both halves: message 1 leaves as 256 bytes and
`padding::unpadded_len` recovers the 62-byte frame from it. Encrypted frames are deliberately
**not** padded yet: they can exceed the 1088-byte buffers, and 1280-byte padding would not fit;
that is a separate change with its own buffer budget.

## 6o. Tenth P5 run — reassembly is fine, padded frames are not (2026-12-13)

Console: `logs/flash-p5-20261213T165642Z.log`, identity generation 2 (`cyd2`), handshake frames
sent padded to 256. The instrumentation from §6n answered its question on the first try:

```text
FragmentPending { id: [253,25,169,253,180,15,61,73], index: 0, total: 2, original_type: 16, chunk: 205 }
noise: handshake role=peripheral step=1 in_len=32 reply_len=256 established=no sessions=0
```

| Measurement | What it settles |
|---|---|
| six `index: 0, total: 2, original_type: 16` fragments, each followed by a completed handshake | **Reassembly works.** Every parked fragment is a first half; its second half completes the set and produces the `step=1` line right after. The earlier "lone fragments" reading was wrong — a completing fragment is not logged as pending |
| `chunk: 205` on a frame whose payload is 86 | The chunk comes from the *inflated* frame: `[00 da]` says 218, minus the 13-byte header leaves 205. 205 + 51 = 256, i.e. the app's XX message 1 is a **256-byte frame**, padded, then fragmented |
| **0 of 4** of our XX message 1s answered (`starting XX` 4, `step=2|3` 0) | Padded frames are the problem, not the fix. In every earlier unpadded run the app answered our message 1 — twice as `step=2 established=yes` (§6i, §6j) — and with padding it answered none |

**Correction (§6p):** that last reading was wrong. A padded handshake frame is 256 bytes and
this link's write limit is 248, so those four message 1s were never delivered — the app did not
ignore them, it never saw them. Its parser accepts a padded frame *and* strips the tail
leniently (`BinaryProtocol.decode` tries exact consumption first, then `MessagePadding.unpaddedCount`),
which is byte-identical to `crates/bitchat-proto/src/padding.rs`. Padding is therefore legal but
must be **fragmented** when it exceeds the write limit; bare frames are equally acceptable and
that is what `encode_handshake` does again.

What remains, unchanged from §6i: the app answers our message 1 (unpadded) and then discards
our message 2, and it ignores our message 2 when it is the one that sent message 1. Both
directions fail at the same point — the first message that carries an encrypted token — with no
`0x11` frame in ten flashes. Our crypto is byte-exact against the cacophony and snow vectors and
our own two nodes complete XX on the host, so the open question is what the app checks besides
the bytes: identity binding, session ownership, its queue of undelivered messages for this peer,
or a handshake policy that hangs the link up when it expires. That is being researched against
the Swift source rather than guessed at further.

## 6p. Reading the app's handshake code instead of guessing (2026-12-13)

Upstream Swift was read at `669d5ea1` (local checkout under `.research/`, not part of the repo).
What it says about a received `noiseHandshake`, in the order the app applies it:

| Gate | Rule | Silent? |
|---|---|---|
| decode | the frame must consume the buffer exactly, **or** end in a PKCS#7 tail whose last byte `N` is repeated `N` times | yes |
| recipient | `packet.recipientID` must equal the app's own peer ID, else the handler returns `processed: false` | **completely** |
| ingress | timestamp within ±120 s, dedup on `sender-timestamp-type-payload[0..4]` | logged |
| **fresh initiation** | `message.count == 32 \|\| no existing session` decides whether the bytes are *message 1* | no |
| existing session | if a session is established and the bytes are not a fresh initiation → ignored | debug |
| **crossed initiation** | if the app already has a handshaking initiator and `localPeerID < peerID.toShort()`, it **ignores the inbound message 1**; otherwise it yields and becomes responder | **yes** |
| rate limit | 10 handshakes/min per peer, 30/min globally, **shared between received and initiated** | warning |
| completion | `SHA-256(remote static)[0..8]` must equal the frame's `sender` — else the session is reset, **terminally and silently** | warning, terminal |

Three consequences, and one of them corrects §6o:

1. **Padding cannot be the cause.** `decode` accepts a padded frame and strips a valid tail
   leniently; our `padding.rs` is byte-identical to upstream's. A padded handshake frame is 256
   bytes and the link's write limit is 248, so §6o's four padded message 1s were never
   transmitted at all. Padding is legal if it is fragmented; bare frames are legal too.
2. **The app emits inner type `0x21` the instant a session establishes**, before it drains its
   queued messages. So "did a `0x11` frame ever arrive?" is the handshake oracle, and `p5` now
   prints it as `SESSION UP: …`. Ten flashes of "no `0x11`" means the session never once completed
   on the app's side, in either role.
3. **Two mechanisms explain the observed pattern and both are ours to fix.** The crossed-initiation
   arbiter means our own message 1 competes with the app's, decided by a peer-ID comparison — so a
   peer that only ever answers can never be ignored by it. And the app's rate limiter is shared
   between received and initiated handshakes while **every announce we publish can mint a new
   initiation in the app** (ours advertises the capability bits that trigger it), so a 10 s
   announce cadence was spending the budget on ourselves; exhaustion looks exactly like "answers
   message 1, ignores everything after".

Changes: `INITIATE_XX = false` (answer only, never open), `ANNOUNCE_PERIOD` 10 s → 20 s, the
`SESSION UP` line for inner `0x21`, and the identity invariant as a test —
`the_xx_static_key_is_the_announced_noise_key` (it passes: our XX static *is* the announced noise
key, so the terminal identity-mismatch gate is not our bug).

**The clean case has still never been run.** Runs 6/7 were clean but captured 10 s, shorter than
the app's 20 s responder deadline; run 9 sent a padded payload token (an AEAD failure by
construction); run 10 sent 256-byte frames that did not fit a write. The next run is the first
with bare frames, an empty payload token, no competing initiation, a slower announce cadence, and
a capture long enough to see the responder deadline.

## 6r. Twelfth P5 run — padded *and* fragmented, still silent (2026-12-13)

Console: `logs/flash-p5-20261213T173610Z.log`. Handshake frames now go out in the shape the
app uses for its own: PKCS#7 tail to 256 bytes, then fragmented. The log confirms the path ran
(6 `padding the handshake frame 126 -> 256 bytes`, 12 `fragmenting`, no `tx: write … failed`),
so this is the first time a padded handshake frame of ours was actually **transmitted**.

Result: 7 app-initiated handshakes, each answered, `SESSION UP: 0`, `step=3: 0`, `0x11: 0`,
`tx(writes=23 fragments=12)`, `heap_used=14752/36864`. The app received correctly addressed,
correctly framed, cryptographically reference-exact XX messages in the same shape it sends, and
still did not establish, in either role, across twelve flashes.

**What is proven, and should not be re-litigated:**

| Claim | Evidence |
|---|---|
| Our XX is byte-exact | cacophony + snow vectors, incl. `set_ephemeral` on both roles (`crates/bitchat-noise/tests/vectors.rs:126`) |
| Our framing is correct | flags `0x01`, big-endian 2-byte length, 8-byte sender/recipient; the app's `expectedFrameLength` computes exactly our length |
| Our addressing is correct | recipient = the app's own peer ID, identical to its announce sender |
| Our announce is accepted | the app lists the board and answers with `requestSync` |
| Reassembly works | fragment instrumentation: 6+ sets, each a first half completed by its second |
| The app speaks raw XX, not TLV | we decrypted its 96-byte message 2 with a valid tag |
| Padding was never the blocker | tried at the wrong layer (§6k), then as 256-byte single writes that cannot fit a 248-byte write (§6o), now properly padded+fragmented (§6r) |
| It is not write type, initiation races, announce cadence, or sync format | §6m–§6q, each measured |

**What is left is inside the app**, and every candidate is invisible from the board: its
per-peer handshake slot (`isFreshInitiation` reclassifying our 96/64-byte message as message 1
when its initiator state has expired), a `quarantinedTransport` with a 60 s rollback cooldown,
its shared handshake rate limiter (10/min per peer, 30/min global, warning-only), a stuck
per-central inbound write buffer, or the terminal `peerIdentityMismatch` reset.

**The next step is not another firmware change.** It is the app's own log, which names the gate:

```sh
log stream --device-name "iPhone" --predicate 'subsystem == "chat.bitchat"'
# or: Console.app -> the phone -> filter "chat.bitchat"
```

Expected strings and what each means: `Per-peer handshake rate limit exceeded` (limiter),
`⌛ Waiting for remaining … to complete BLE frame` / `❌ Failed to decode packet from central`
(stuck buffer), `Packet timestamp skewed by …ms` (clock), `peerIdentityMismatch` / a
`readMessage` failure (crypto, which would contradict §6r's table), or **nothing at all** (the
frames are not reaching its handler — then the fault is in the BLE layer, not the protocol).

**Postscript (2026-12-13, from source, not from the board):** the reason no `0x11` payload could
ever have decrypted here is found — a stock app frames every `noiseEncrypted` payload as
`[4-byte BE nonce][ciphertext][16-byte tag]` with a 1,024-message replay window
(`useExtractedNonce: true`, upstream `NoiseSession.swift:127` / `NoiseProtocol.swift:476,749` at
`669d5ea1` and in tag `v2.2.1`), while this port's `bitchat-noise` transport implemented only the
spec's implicit-nonce framing. The handshake churn above may still have an app-side component, but
the `pm:` path was broken by our framing regardless. Fixed as `into_transport_bitchat()`
(host-pinned against the cacophony vector; `docs/research/03` §7 point 8, `docs/STATUS.md`).

## 6s. Thirteenth P5 run — the app never even received our message 2 (2026-12-13)

Console: `logs/flash-p5-20261213T175307Z.log`. Same symptom as §6r (app stuck on
"establishing encryption", sends message 1 as a padded 256-byte frame in two fragments, we answer
`step=1 reply_len=126`, then the app hangs up without ever sending message 3; `sessions=0`
throughout). Reading `p5`'s own outbound path against upstream's `BLEOutboundFragmentPlanner.swift`
found why: **our fragments were not frames**. `build_fragments` staged only the 13-byte fragment
header + chunk (`fragment::write`) and wrote that raw to the characteristic — no version/type
`0x20`/sender/recipient header — so the app's decoder read the fragment ID's first byte as the
protocol version and discarded every fragment; the message-2 set never assembled. Two more
latent bugs in the same path: `chunk_limit` sized from the MTU instead of the write limit
(`mtu − 43` = 208 instead of `write_limit − 43` = 205 — the app's own observed chunk at MTU
251 — so a properly framed fragment would have been 251 bytes and silently truncated to 248
by the host), and fragment envelopes did not carry the recipient ID (upstream's
`makeFragmentPacket` preserves it on every fragment of a directed packet).

Fixed: `fragment::write_frame` in `bitchat-proto` builds a complete `0x20` frame copying the
original's sender/recipient/timestamp/TTL (host-tested: decodes as a frame, keeps the recipient,
payload round-trips through `parse`), `p5` uses it, `chunk_limit` is `write_limit(mtu) − 43`, and
the pad-to-256 handshake experiment is reverted — at MTU 251 a bare 126-byte message 2 fits one
248-byte write, and a bare message 1 is the one shape the app has twice answered (§6i/§6j).
`cargo +esp build`/`clippy -D warnings` and the host suites pass (2026-12-13).

## 6t. Fourteenth P5 run — message 2 was well-framed but stamped 1970 (2026-12-13)

Console: `logs/flash-p5-20261213T180301Z.log`. With §6s's framing fixes in, our message-2
reply left as one bare 126-byte `0x10` frame (`step=1 reply_len=126`, `fragments=0`) — and the
app *still* never sent message 3 (`sessions=0` throughout, repeated fresh message 1s, link hang-ups).
Reading `p5`'s clock plumbing against the app's ingress checks found the last gate: `p5`'s
`node_on_frame` passed `Instant::now().as_millis()` — **boot-relative uptime, ~70 000 ms, i.e.
January 1970** — as `now_ms` to `Node::on_frame`, and `encode_handshake` stamps the reply with
exactly that value. The app's `BLEIngressLinkRegistry.validatePayload` drops any frame whose
stamp is more than ±120 s from its own clock, silently ("Packet timestamp skewed by …ms"). That
is the whole asymmetry the logs had been showing: our announces and `begin_handshake` message 1
were stamped `wall_ms()` (peer-synced) and *were* accepted — the app answered our message 1 in
§6i/§6j — while every `on_frame` reply (message 2/3) carried uptime and was discarded before
crypto. One-line fix: `node_on_frame` now passes `wall_ms()` (`firmware/src/bin/p5.rs`);
`expire_peers` keeps `boot_ms()` (monotonic is all expiry needs). `bitchat-node` already pins
"replies carry the caller's clock" (`handshake_and_private_frames_carry_the_callers_clock`), so
the node layer was never the suspect — the transport fed it the wrong clock.
`cargo +esp build`/`clippy -D warnings` pass (2026-12-13).

## 6u. Fifteenth P5 run — the app is encrypted, we are not: fragment-flood eviction (2026-12-13)

Console: `logs/flash-p5-20261213T181313Z.log`. Big change: the phone's chat now shows as
**encrypted** — the timestamp fix (§6t) worked, the app completed XX as initiator and flooded its
queued ciphertexts (105 `0x11` fragments). But `sessions=0` on our side the whole run: we answered
message 1 (`step=1 reply_len=126`), the app sent message 3 as a padded 256-byte frame in two
fragments — only the first (`id=[201,194,…]`, `original_type: 16`) arrived; its second never
did — and then ~73 encrypted fragment sets poured in. Our reassembler holds
[`MAX_CONCURRENT = 4`](crates/bitchat-mesh/src/reassembly.rs) slots and evicted the **oldest**
set on every new one, so the half-parked handshake set was evicted before its second fragment
could land (32 `0x11` second fragments logged `FragmentPending` because their sets were already
gone; 5 completed sets were dropped `NoSession`). The app never resends message 3, so we sat at
`sessions=0` while the phone believed the session was up.

Fixed two ways: (1) eviction now prefers the oldest **non-handshake** set — a `0x10` set is
evicted only if every slot holds one (host test
`a_handshake_set_is_not_evicted_by_a_flood_of_encrypted_sets`); (2) `p5` now answers the app's
own recovery rule — a `0x11` that fails with `NoSession` means the peer has a session and we
don't, so we open XX ourselves, throttled by the existing retry timer
(`BLENoisePacketHandler`: "without session; initiating handshake"). Also pinned the app's
acceptance gates against our frames in `bitchat-node` loopback
(`a_stock_apps_gates_accept_our_handshake_reply_and_dm_wire_shape`: recipient, ±120 s stamp,
96-byte message 2, `[BE nonce][ct][tag]` on `0x11`). All host suites, `cargo +esp build`,
clippy `-D warnings`, fmt pass (2026-12-13).

## 6v. Sixteenth P5 run — the self-heal trigger read a mutated buffer (2026-12-13)

Console: `logs/flash-p5-20261213T183018Z.log`. The app again completed XX on its side and sent
`0x11` fragments (`NoSession` here, `sessions=0` throughout), but our §6u self-heal ("start XX
on a `0x11` with `NoSession`") did **not** fire, unlike the previous run. Cause: the trigger
decoded the sender from `frame[..received]` *after* `Node::on_frame` had rebuilt the
reassembled frame into that buffer in place, so the slice was a truncated mix of fragment and
rebuilt frame, `frame::decode` failed, and the sender came back `None`. Fixed by capturing the
sender before the node runs (`sender_id` in `node_on_frame`). `cargo +esp build`, clippy
`-D warnings`, fmt, host suites all green (2026-12-13).

## 6w. Seventeenth P5 run — board fully works; the reply's message id was not UTF-8 (2026-12-13)

Console: `logs/flash-p5-20261213T184632Z.log`. Complete success on the board: `step=2 …
established=yes sessions=1`, two `SESSION UP` (the app sent inner 0x21 — it established and
authenticated us), `pm: … text="yolo"` decrypted, and `pm: replying … (72 byte 0x11 frame)` sent
without panic. The phone still showed nothing. Cause found in the app's parser:
`PrivateMessagePacket.decode` does `String(data: value, encoding: .utf8)` for the message ID and
returns nil (dropping the message) on invalid UTF-8; our auto-reply used raw binary id bytes.
Upstream uses `UUID().uuidString`. Fixed: the reply id is now 16 ASCII hex chars. `cargo +esp
build`, clippy `-D warnings`, fmt green (2026-12-13).

## 6x. Eighteenth P5 run — reply sorted above the sent message: stale stamps moved our clock (2026-12-13)

Console: `logs/flash-p5-20261213T184632Z.log` (session + `pm:` + `ack` reply all worked). The
phone showed the reply **above** the message it answered, i.e. our reply's frame timestamp was
older than the sent message's. Cause: the app re-sends *stored* packets with their **original**
timestamps (`GossipSyncManager._handleRequestSync` resends the stored packet with only
`ttl`/`isRSR` changed; queued DMs likewise keep their send-time stamp), and `p5` fed every
foreign frame's stamp into `Clock::observe` — a stale sample differed from the running offset by
more than `RESYNC_MS` and was adopted, dragging our offset backward, so our reply was stamped in
the past. Fix in `bitchat-node::Clock`: a sample may only move the offset **forward** (or within
jitter); backward jumps are stale frames and are ignored (a real clock never runs backward).
Host test `a_stale_resent_frame_never_drags_the_offset_backward` pins it. All suites, `cargo +esp
build`, clippy `-D warnings`, fmt green (2026-12-13).

## 6y. Eighteenth P5 run — pending messages after a link drop: stale-session recovery (2026-12-13)

Console: `logs/flash-p5-20261213T185516Z.log`. First full loop on the board: `step=3
established=yes sessions=1`, `SESSION UP`, `pm: text="hey"` → `pm: replying … "ack: hey"` → the
app's delivered receipt (`kind=0x03`) came back, twice (`hey`, `boop`). The remaining gap the
owner reported: after the phone drops the link (it does every ~15–50 s) and reconnects with a
pending message, the app re-initiates XX and — as initiator — establishes by *writing* message 3,
which can be lost to us; we then hold the OLD session while it holds the NEW one, so its pending
DM fails here with `DecryptFailed` (line 413) and our replies are sealed under keys it no longer
has — "message gets sent, no message back". Fix, mirroring the app's own recovery
(`BLENoisePacketHandler`: "Failed to decrypt … clearing session and re-initiating handshake"):
`Node::drop_session` (new, host-tested) and `p5` now drop the stale session on `DecryptFailed` and
treat both `NoSession` and `DecryptFailed` on a `0x11` as the trigger to re-open XX (throttled
5 s). The app resends its queued DMs on each reconnect, so once the sessions converge the backlog
decrypts and is answered. All suites, `cargo +esp build`, clippy `-D warnings`, fmt green
(2026-12-13).

## 6z. Nineteenth P5 run — stop the phone recycling our central link; initiate XX ourselves (2026-12-13)

Console: `logs/flash-p5-20261213T190115Z.log` (short run: link cycled, one NoSession trigger at
line 214, no session established before the window closed). Two changes from the log correlation
across all runs to date: peripheral-role links (phone connects to us) were **never** dropped in
any run; central-role links (we dial the phone) were terminated by the phone 5–9 times per run,
every ~15–30 s. Cause: while our central link is up we keep advertising, so the phone's scanner
re-discovers us as a peripheral candidate, and its connection scheduler answers a re-discovered
already-connected peer with `cancelStaleConnection` (upstream
`BLEConnectionScheduler.swift:138`) — it recycles the link. Fix 1: the peripheral role now
advertises only while `links == 0`, and while waiting in `accept()` it re-checks the link count
twice a second; if the central side brought a link up, the accept future (which owns the
advertiser) is dropped and advertising stops for the life of that link (trouble-host 0.8
`Advertiser::drop` cancels advertising). Fix 2: `INITIATE_XX` is back on — on meeting a peer with
no session we now send XX message 1 ourselves instead of waiting for the app's queued DMs to
drive it, because on a short link window the app's message 1 can be lost and the window closes
first (the 19:01 run). The crossed-initiation case is safe: the app's arbiter keeps the lower
peer ID as initiator (`e0ab…` < our `fad8…`), so while its own handshake is in flight it
ignores our message 1 and we answer its message 1 instead — both paths converge on one session.
The NoSession/DecryptFailed → drop-session + re-open-XX trigger stays as the backstop. All
suites, `cargo +esp build`, clippy `-D warnings`, fmt green (2026-12-13).

## 6z (continued). Nineteenth P5 run, second flash — the pending messages were fragmented and never reassembled (2026-12-13)

Console: `logs/flash-p5-20261213T190826Z.log`. The owner's two pending DMs arrived as 2-fragment
sets (`original_type: 17`, chunk 205 + 51) — **117 fragments, 89 distinct sets, zero reassembled**;
the run established a session only at t=60 s (whole-frame XX) and no `pm:` line ever printed.
Root cause, two parts. (1) The phone sends fragments in *waves*: ~35 `index: 0` notifications
in a row, then the wave of `index: 1`s. With `MAX_CONCURRENT = 4` every set's slot was evicted
before its second fragment arrived. (2) Worse, eviction fired on *any* new fragment: each
`index: 1` for an already-evicted ID evicted the oldest surviving `index: 0` slot, cascading
until nothing could complete. Fix in `bitchat-mesh/src/reassembly.rs`: `MAX_CONCURRENT` 4 → 8 and
`MAX_FRAME` 1024 → 512 (8 × 512 keeps `size_of::<Node>()` under the 12 KiB stack budget the
loopback test guards — `.bss` and the main stack share one DRAM region on this board), and a
fragment with `index > 0` for an unknown ID is now dropped instead of evicting (it can never
complete; the app re-sends with fresh IDs). Host test
`a_wave_of_first_fragments_still_lets_the_newest_sets_complete` reproduces the wave and checks
the surviving sets reassemble byte-identically. Link drops: the phone still terminated our
central-role link every ~25–30 s (3× `Remote User Terminated Connection` in 90 s) even with
advertising gated off while linked — so the drops are *not* (only) the `cancelStaleConnection`
re-discovery; the app-side trigger is UNVERIFIED. Mitigation in `p5`: after a remote-terminated
central link, dialing pauses 8 s while the peripheral role advertises (links == 0), giving the
phone the chance to connect to *us* — peripheral-role links were never dropped in any run.
All suites, `cargo +esp build`, clippy `-D warnings`, fmt green (2026-12-13).

## 6z (second addendum). Twentieth P5 run — links stable, in-session DMs answered; offline queue needed a retry path (2026-12-13)

Console: `logs/flash-p5-20261213T192251Z.log`. Big step: the phone connected to **us**
(`link up: role=peripheral`, `disconnects=0` for 130 s straight — the advertise-while-unlinked
gating plus the phone's own scanning made the stable role the one that happens). Sessions
established within seconds, and reassembled DMs were answered (`pm: text="yo"` → `ack: yo`,
`what` → `ack: what`, `hello?` → `ack: hello?`) — the wave reassembly fix works on the air.
Remaining gap, exactly the owner's report: a message queued on the phone while the board was
unplugged ("tester offline") arrived in the no-session window and was dropped with
`NoSession`/`DecryptFailed`, and only gets answered if the phone's resend happens to land after
the sessions converge. Fix (this build): `p5` now parks every whole `0x11` frame that fails with
NoSession/DecryptFailed in a small static stash (4 × 512 B, deduplicated by nonce) and replays each
one through the node the moment a handshake reports `established` (`SESSION_JUST_UP` flag →
`drain_stash_here!` in both role loops). Encrypted frames bypass the mesh dedup set, so the
replay is not swallowed as a duplicate — proven by the loopback test
`an_encrypted_frame_rejected_with_no_session_decrypts_when_replayed_after_handshake`.
All suites, `cargo +esp build`, clippy `-D warnings`, fmt green (2026-12-13).

Stack-guard crash after the 20:30 flash ("Detected a write to the stack guard value on
ProCpu"): the stash was a 2 KiB static, and `.bss` plus the main stack share one DRAM region,
so it shrank the main stack enough that the node-sized temporary in `main` (or the drain loop's
2 KiB table copy on a role-task stack) hit the guard. Fix: the stash is heap-allocated now
(`Option<Box<Stash>>` behind the mutex, ~20 KiB heap free), and the drain takes one 512-byte
frame at a time instead of copying the table. `.bss` is back to the 19:22 build's, which booted
fine. All suites, build, clippy, fmt green (2026-12-13).

## 6za (third addendum). Two boards on the bench, and why the app said "nobody around" (2026-12-13)

Console: `logs/appopen-c1-20261213.log`, `logs/reboot-c1-20261213.log`,
`logs/reboot-c2-20261213.log`. Second board added through a second CH340 port
(`compose.yaml`, `ESPFLASH_PORT_2`), so two of our own nodes now exist:

| | port | MAC | nickname | peer_id | identity generation |
|---|---|---|---|---|---|
| c1 | `/dev/ttyUSB0` | `6c:c8:40:5c:54:fc` | `c1` | `ed 13 df d8 ce 30 ca 6c` | 3 |
| c2 | `/dev/ttyUSB1` | `00:70:07:81:4b:ec` | `c2` | `cb 52 1c 9d 98 e1 dd 6c` | 4 |

`p5`'s seeds are derived from `IDENTITY_GEN`, so one binary flashed onto two boards gave them
one peer ID *and* one key pair — the mesh would treat them as one peer. Both constants are now
build-time overridable (`BITCHAT_IDENTITY_GEN`, `BITCHAT_NICKNAME`); defaults are unchanged.
The peer IDs above were reproduced independently in Python (X25519 public → SHA-256 → 8 bytes),
which also found the ceiling: the increment lands in the seed's last byte and X25519 clamping
clears exactly that byte's top bit, so generations 0…29 differ while generation 30 (`0x80`)
clamps onto a scalar generation 222 already uses.

**The bug this exposed, and the cause of the owner's "nobody around":** our announce was built
at link-up, *before* any frame had arrived, and therefore stamped with our uptime — ~2 ms after
1970 — which a stock peer drops as outside its ±120 s window. The only second chance was
`ANNOUNCE_PERIOD` (30 s), and the phone terminates a central-role link at 25–30 s (§6x), so the
retry regularly never came: the log showed a completed session (`handshake … established=yes
sessions=1`), the app writing frames to us, and the app still listing nobody. Fix: when the
peer's clock is first adopted, `clock_observe` sets `ANNOUNCE_AFTER_SYNC`, and both role loops
re-announce on their next 200 ms tick. With the fix, c1 appeared in the app within seconds of
the flash; c2 followed on its next peripheral connection (in that role we can only speak when
the phone dials and subscribes). Observed, not inferred: owner confirmed both listed.

Two traps paid for here: `espflash monitor --after no-reset` leaves the chip **in the serial
bootloader**, so the app is not running while it is attached — two "silent board" captures were
that, not a dead firmware. And with a link up, `p5` drops its advertiser (§ "advertiser dropped
so the phone does not recycle the link"), so two boards cannot discover each other while the
phone holds both: a c1↔c2 test needs the app out of the picture.

## 6zb (fourth addendum). `p5` gets a console, so a board can start a conversation (2026-12-13)

Console: `logs/console-v2-20261213.log`. `p5` only ever **answered** a message: there was no
input path at all (no touch UI, no buttons, no console), so two boards on the bench could not say
anything to each other — each could only echo what a phone sent it. `p5` now reads **UART0 RX**
(GPIO3, the CH340's TX) asynchronously and takes four commands:

| command | effect |
|---|---|
| `dm <text>` | seal a text DM to the peer of the last established session, queue it for the role loop that owns that link |
| `status` | links, MTUs, session count, clock state, last session peer |
| `announce` | re-announce on the next tick of a live link |
| `help` | the list |

Verified on c1 by typing at the board through `espflash monitor` (2026-12-13): `help` answered,
`status` answered (`links central=true peripheral=false mtu=23/0 sessions=0 clock=unsynced`), and
the boot log is complete. The frame leaves through the same `plan_outbound` → fragment →
notify/write path an answer takes, so a console DM exercises the real transport.

**Trap, and it cost two flashes:** configure UART0 **before the first log line**. On this chip
`esp_println` writes through the ROM's tx-one-char routine and does no configuring of its own, so
it inherits whatever divider the init programs. Configuring UART0 later resets the peripheral
under a half-drained FIFO: the line in flight is truncated mid-word and **every line after it is
lost** — the log stopped dead at `P5 hint: o`, twice, which looks like a hang and is not. Fix:
`Uart::new(UART0, ..).with_tx(GPIO1).with_rx(GPIO3).split()` at the top of `main`, keep the TX half
bound so dropping it cannot deconfigure TX, and give the RX half to the console via `into_async`.
`esp_hal::pac` is `pub(crate)`, so reading the RX FIFO behind esp-hal's back is not an option.

Cost of the console: image 607,664 → 634,192 bytes (15.36 %). Still unproven: a **c1↔c2** session
— the two boards cannot find each other while the phone holds them (see §6za).

## 6zc (fifth addendum). Two boards talking while the phone is in the room: the second peripheral slot (2026-12-13)

Consoles: `/tmp/c1-v1.log` … `/tmp/c2-v5.log` (serial drivers on `/dev/ttyUSB0`/USB1, reset by an
RTS pulse, commands through a fifo — `espflash monitor` works too but holds the port and its
`--after no-reset` trap is §6za).

**The blocker, measured, not guessed.** With the phone dialled into both boards as peripheral,
c1 dialled c2 as central and the controller accepted the ACL — but c2's peripheral role was already
serving the phone, so no GATT server was ever attached to the new connection and c1's ATT service
discovery timed out ~20 s later:

```
c1: P5 link up: role=central peer=…[0,112,7,129,75,236] (c2) links=2
c1: P5 gatt: service discovery failed on the central link: BleHost(Timeout)
c2: (no "link up: role=peripheral" for that connection — its one slot was busy)
```

One serve slot per role meant a board could hold **one** peer, and with a phone on the peripheral
slot, two boards could never link. That is the whole of the user's "my phone prevents c1 talking to
c2" — it was never the phone, it was our single-slot accept loop. A second bug was visible in the
same logs: `select(advertiser.accept(), 500 ms)` plus `if links_up() > 0` dropped the advertiser
every 500 ms whenever *any* link was up (`adv: a link came up while advertising` ~1/s), so the board
was only discoverable in the gaps and in-progress connections were cancelled mid-handshake.

**The fix (this build).** `p5` now serves **two peripheral slots**: `LinkId { role, slot }` keys every
per-link table (session peers, outbound queue, relay slot, MTU, link-up flags), the old inline serve
body moved verbatim into `serve_peripheral_link(stack, server, link, connection)`, and the role is
`accept slot 0 → join(serve(0), async { accept slot 1 → serve(1) })` with **one advertiser at a time**
(BTDM has a single legacy adv set). Advertising is gated on a free connection slot
(`links < CONNECTIONS_MAX`) and a free peripheral slot; a connection that arrives anyway is refused
with a counter (`link_refused_full`). `#[gatt_server(connections_max = 2)]` turned out to be
required, not cosmetic: the generated server defaults to a 1-entry CCCD table, so the second peer's
`AttributeServer::connect` fails with `ConnectionLimitReached` — link up, no GATT, the same dead end.
`AttributeServer::notify` walks *every* connection, so notifications now go through
`notify_raw(conn, …)` on the link's own `GattConnection` (with two peripheral links the shared
`notify` would have leaked a frame sealed for the phone to the other board).

**Measured on the boards (2026-12-13, both flashed with the two-slot build):**

- c2 held **both** peripheral links at once, minutes at a time, both with sessions:
  `links=2 (peak=2) peripheral0=up(mtu=251) peripheral1=up(mtu=251) … sessions=2 … heap_used=14848/36864`,
  `session peers peripheral0=Some([ed,13,…] c1) peripheral1=Some([e0,ab,…] phone)`, 479 GATT writes,
  `disconnects=0`. That is three peers in one mesh: c1 —central→ c2 ←peripheral— phone.
- c1↔c2 DM end to end over the direct link, no phone needed:
  `dm ping from c1 to c2 over the direct link` → c2 `pm: from=[ed,13,…] text="ping from c1 to c2 …"` →
  c2 answers → c1 `pm: from=[cb,52,…] text="ack: ping from c1 to c2 over the direct link"`.
- **Delivered receipts (inner 0x03, body = the sender's message id)** are now sent for every text
  DM, and inbound 0x02/0x03 are logged — this is what stops a stock app showing our answers as
  unrelated pending messages (the "misaligned replies"). Observed matching ids both ways:
  c1 sends id `…31…3d40`, c2 logs `delivered receipt … for message id [30,…,31,…,3d,40]`, and c1 logs
  `from=[cb,52,…] delivered receipt for message id […3d40]`.
- **Queued frames now leave on the next 200 ms tick**, not only when an inbound frame happens to
  arrive on that link (a DM queued while the phone's link was quiet sat unsent for minutes before).
- **Echo loop found and fixed:** both boards answering each other's `ack:` with another `ack:`
  ping-ponged `ack: ack: ack: …` forever on the first two-slot run; a text that already carries the
  `ack: ` prefix now gets the receipt only.
- New console command `dmto <16-hex peer id> <text>` — seal to a peer that is not the last session
  peer (the frame's recipient routes it; the relay target now prefers the other role but falls back
  to the *other slot of the same role*, since both links can be peripheral).

Host gates at this revision: 235 host tests green (incl. the 14 upstream golden vectors), `cargo +esp
clippy --release --locked -- -D warnings` and `cargo +esp fmt --check` clean. Image ~9.77 MB ELF
(15.4 % of 4 MB app slot). Still open: NVS identity; flooding policy for announces/public messages
(deliberately not relayed, STATUS §4 decision 5).

**Two more fixes from the same bench round (final build, 2026-12-13):**

- **Session-initiation deadlock with a second peer.** Both XX-initiation sites required
  `sessions == 0` — the *total* session count. With the phone's session already up, that never
  holds again, so the board with the phone session never initiated with the other board, while
  the tie-break (`should_dial`, lower peer id initiates) made the other board wait: the c1↔c2
  link carried announces but no session, indefinitely. Both sites now test "no session with
  *this* peer" (`Node::session(&peer).is_none()`). After the fix, c2 held sessions with c1
  (`central0=Some([ed13…])`) **and** the phone (`peripheral0=Some([e0ab…])`) at once.
- **`dmto` now leaves on the link that carries the addressed peer** (a DM for the phone goes out
  on the phone's link, not on the board-to-board link where it would only be relayed). Verified
  on air: c2 `dmto e0abb195b8fc219b …` → `console: sending a 164 byte frame on the peripheral1
  link`, and the phone answered — a text DM back (`pm: from=[e0,ab,…] text="dm received, carry
  on"`) **and a delivered receipt for our message id** (`pm: from=[e0,ab,…] delivered receipt for
  message id [30,…]`), which is the board→phone update path working end to end, receipt included.
- Also verified on this build: c1→c2 DM with the phone linked (`pm: … text="final build - c1 to
  c2"` → receipt → `ack:` echo → receipt, ids matching both ways), and c2 at `links=2 … sessions=2
  … disconnects=0` with both peripheral slots up.

## 6zc2. One identity per board, derived from the MAC (2026-12-14)

Both bench boards were flashed with the default build flags and therefore with the **same
compiled-in identity**: `BITCHAT_IDENTITY_GEN` defaulted to 2 and `BITCHAT_NICKNAME` to `cyd2`,
so the two boards had one peer ID, one key pair and one nickname. The app showed a single
contact, and each board listed the other as "cyd2" — indistinguishable from itself.

Per-build flags were the wrong mechanism: whether a board is `c1` or `c2` is a fact about the
hardware, not about the build. Identity and touch calibration now come from a table keyed by
the station MAC (`p5`'s `BOARDS`):

| board | MAC | nickname | identity gen | peer ID |
|---|---|---|---|---|
| green (`/dev/ttyUSB0`) | `ec:64:c9:90:f9:28` | `c1` | 3 | `ed 13 df d8 ce 30 ca 6c` |
| black (`/dev/ttyUSB1`) | `c0:cd:d6:85:75:9c` | `c2` | 4 | `cb 52 1c 9d 98 e1 dd 6c` |
| yellow (desk) | `6c:c8:40:5c:54:fc` | `cyd` | 2 | unchanged |

One binary now flashes both, and prints what it decided at boot:

```
P5 board: mac=[ec, 64, c9, 90, f9, 28] nickname="c1" generation=3 (identity derived from the MAC; NVS is the next step)
P5 node: peer_id=[ed, 13, df, d8, ce, 30, ca, 6c]
```

That line is the check: if two boards print the same `peer_id`, the table is wrong and the log
says so before the radio comes up. `BITCHAT_NICKNAME` / `BITCHAT_IDENTITY_GEN` / `BITCHAT_CAL`
still override the table for a board it does not know. The generation must stay below 30 — see
the X25519 clamping note on `generation_seed`.

A board that is in nobody's table names itself after its MAC's last byte rather than borrowing
a nickname that is already taken.

## 6zd. P7 UI rebuilt on `cyd-ui` — the design, locked (2026-12-14)

The hand-drawn P7 screen was rejected on the bench ("I am unhappy with the UI"), and the
first `embedded-graphics` attempt with it. Three requests shaped what replaced it: no product
name in the header, the keyboard only when the input is tapped, and equal padding.

**Why not LVGL.** Measured, not assumed (`docs/research/05` §2): `oxivgl` 0.9.2 does build
for xtensa — gcc and esp-clang are in the Espressif toolchain — but it needs `lv_conf.h` via
`DEP_LV_CONFIG_PATH`, the `CC_/AR_/RANLIB_xtensa_esp32_none_elf` overrides, `BINDGEN_EXTRA_CLANG_ARGS`
and roughly 48 KB of heap. This part has 32 KiB and no PSRAM. Rejected.

**Fonts.** `embedded-graphics` ships only fixed-advance `MonoFont`s, which set a chat UI in
the look of a serial console. `u8g2-fonts` 0.9.1 provides proportional bitmap fonts with the
properties that matter here — bitmaps, no allocator, no rasteriser, no C toolchain — plus a
`TextRenderer` shim, so `Text`/`TextBox` keep working. The face was chosen *on the glass*
from an eight-font sheet (`firmware/src/bin/fontdemo.rs`), not from metrics:
**Boutique Bitmap 9×9**, bold cut for key caps and the header. Metrics, asserted by host
test: 9 px glyph box, 12 px line pitch, 78 px for `hello mesh 123` (~39 chars per line).

**Two real bugs the rebuild exposed.**

1. `DrawTarget::fill_contiguous` streamed pixel colours **without opening a window**, so
   every filled rounded rectangle (all 40 keys, every bubble) landed wherever the RAM pointer
   had been left. A plain `Rectangle` was unaffected — that is why the old UI looked right and
   the new one came up scrambled. It now clips, opens its own window and consumes the colour
   stream positionally (`crates/cyd-board/src/display.rs`).
2. The first new demo put the spacebar at `y = 241`, one pixel into the second letter row,
   because it computed the bottom row instead of owning a layout. Fixed by deletion: the
   geometry is a table (`cyd_ui::Layout`) and a host test asserts the bands tile 320 px.

**The design, locked** (`crates/cyd-ui/src/lib.rs` carries the same list in the crate docs):

| band | heights | notes |
|---|---|---|
| header | 22 | conversation name, elided to `PANEL_W − CHEVRON_W − 8` with `..`, chevron right |
| log | 276 chat / 142 typing | bubbles, `mine` right, 15 / 7 rows |
| input | 22 | text + 2 px blinking caret; empty until tapped |
| keys | — / 134 | four 24 px rows of ten, then SPACE 166 / SEND 74 |

* **Bubble padding is one number, four sides**: `BUBBLE_PAD = 4`, bubble height
  `9 + 2×4 = 17`, `BUBBLE_GAP = 4`. Both the height and the baseline derive from it, and a
  test asserts all four sides come out equal.
* **The keyboard is a mode, not furniture.** `Layout::chat()` gives the conversation the
  panel; `Layout::typing()` shrinks the log and puts the input line above the keys. Tapping
  the input raises it, tapping the conversation drops it.
* **The dropdown replaced a list screen.** Tapping the header drops a panel over the
  conversation: rooms, direct chats and groups, 22 px rows, the open one marked, a dimmed
  detail on the right. A row opens it; any other tap closes it; while open nothing underneath
  responds. The conversation stays visible behind it, so switching is one tap each way.

**What it costs** (green board, 26 MHz): full repaint 108–140 ms depending on mode, a
keypress one key plus the input line, caret blink 58–72 µs. Arms-length rule kept: a region
is repainted, never a frame, except on a mode change or a room switch where every band moved.

**Into the live client.** `p5` no longer draws anything itself: `ui_draw`/`ui_tap` ask
`cyd_ui` for every rect and every hit test. The log now remembers which conversation each
line belongs to (`UiLine::target`), so a room, a DM and a group each show their own messages
instead of one mixed stream; a `#tag` public post retargets to that room and drops the tag
from the body. Sending echoes locally into the log **on our own screen only** — what leaves
the board is unchanged (a digest for anything public, per the standing rule). 14 host tests
cover the crate: both layouts tile, keys don't overlap, spacebar/SEND own the bottom row,
taps match drawn rects per mode, bubbles mirror and are inset, padding is symmetric, the
caret stays in the strip however long the line, dropdown rows are tappable where drawn, and
elision never reaches the chevron.

**Follow-ups, same day (second pass).**

* **The dropdown no longer repaints the frame.** The panel is opaque, so opening it writes its
  own rect and closing it repaints exactly the log rows it covered (`dropdown_covered_rows`,
  `ui_restore_dropdown`). The panel is anchored on the header's bottom edge and its outline is
  drawn *inside* that rect, which is what makes the restore a row range instead of a frame.
  Opening also drops the keyboard first — with the keys up the list would cover the input line.
* **Group discovery.** A `0x25` envelope carries the group ID in the clear, so a group the
  board cannot decrypt is still a group it knows exists: `Node::seen_group_ids()` lists readable
  groups (with a key) and discovered ones (without), and the dropdown shows the latter as
  `no key`, refusing to send instead of failing silently. `MAX_SEEN_GROUPS = 4` because `Node`
  is a stack temporary with ~96 bytes of budget headroom (`the_node_fits_the_stack…`).
  **Still missing:** decoding the inner `0x06` invite so a discovered group becomes readable —
  the key path, not the discovery path.
* **Bench behaviour is behind `BITCHAT_DEV=1`.** The automatic `ack:` reply to a text DM
  exists to exercise the send path over the air; a shipped build no longer answers on its own
  and only sends the delivered receipt.
* **[`design-ui.md`](design-ui.md)** is the design system: bands, typography, colour tokens,
  bubbles, dropdown, redraw strategy, and which host test guards each rule.

**Still open in P7.** Long messages are elided, not wrapped (a 64-hex digest is cut); unread
counts have a slot in the dropdown detail but nothing feeds it yet; the redraw after a new
message repaints the whole screen rather than shifting the log by one row; a discovered group
stays unreadable until the invite is decoded.

## 6ze. Two-board bring-up on the CYD2USB pair: what actually blocked c1↔c2 (2026-12-14, night)

All observed on green `ec:64:c9:90:f9:28` (/dev/ttyUSB0, c1) and black `c0:cd:d6:85:75:9c`
(/dev/ttyUSB1, c2), phone `e0:ab:b1:95:b8:fc:21:9b`, logs `/tmp/p5gD.log` + `/tmp/p5bD.log`.

* **Both boards halted right after `boot: esp-hal init ok` (2026-12-14, night).** Root cause was
  the new group persistence: `group_store_load()` ran *inside* `node_init()`, whose frame still
  holds the 12 KiB `Node` temporary (`Node::new` returns by value), and esp-storage 0.11's
  `FlashStorage::read`/`write` always allocate a 4 KiB `FlashSectorBuffer` **on the stack** —
  the two together wrote past the main stack guard. Fix in `p5.rs`: the sector buffer is a
  `#[repr(align(4))]` static so `read_nor`/`write_nor` read and write it directly (no stack
  buffer — the alignment requirement is why the wrapper exists), and `group_store_load()` is
  called from `main` *after* `node_init()` has returned and its frame is popped. Verified in the
  sandbox 2026-12-14: `cargo +esp build --release --locked`, clippy `-D warnings`, fmt and all
  host suites green; on hardware the owner should see the boot continue past the `node:` line.
* **The first fix was not enough — the sector buffer itself was the stack cost (2026-12-14,
  night).** After moving the load out of `node_init`, both boards *still* died at the stack guard,
  this time inside `curve25519_dalek` during `Node::new` (panic PC resolved with addr2line): the
  4 KiB `GROUP_SECTOR` static had shrunk the main stack from 34,464 to 30,688 bytes
  (`_stack_start_cpu0`/`_stack_end_cpu0` from the ELF symbols), and `Node::new`'s by-value
  temporary no longer fit. Fix: the buffer is now `GROUP_STORE_USED` = 324 bytes
  (magic+count+crc+4 records, rounded to a word); only the *erase* still covers the full sector —
  stack back to 34,464 bytes. Verified on hardware 2026-12-14: both boards flash, boot past
  `node:`, bring the radio up, link to each other (`sessions=1` each way) and table the phone's
  announce; built with `BITCHAT_UI=1` both log `ui: panel init Cyd2Usb` + `ui: repaint 168 ms`
  (logs `logs/p5ui-c1-…`, `logs/p5ui-c2-…`). Build note: `p5` only drives the display when compiled
  with `BITCHAT_UI=1` — without it the boot log is healthy and the glass stays dark; that is a
  build flag, not a fault.
* **"c2 reachable on mesh but never security-verified" — root-caused (2026-12-14, night).** The
  `Event::Peer` duplicate-link check condemned the link an announce arrived on whenever the
  announce's *sender* was served on another slot — but a relayed announce names a third party:
  c1's announce riding the phone's link to c2 hung up the *phone's* link mid-handshake
  (`logs/inv-c2-20261214T023331Z.log`: `step=1 … established=no` then `redundant link …
  disconnecting`; zero `established=yes` with the phone on c2, while c1 completed repeatedly).
  Fix: only an announce whose sender equals the link's own `SESSION_PEERS` entry may mark the
  link duplicate. Verified after the fix: c2 logs `established=yes` with the phone
  (`logs/fix-c2-20261214T024107Z.log`).
* **A touchscreen-sent message drew twice on the sender's screen (2026-12-14).** `ui_send`
  pushed the local echo into `UI_LOG` and then the `console_dm_to`/`console_pub`/`console_gdm`
  path echoed again via `console_echo` — one send, two log lines ("OP", then "OP2", on c2).
  Fixed by removing the push from `ui_send` (6b32e80).
* **Incoming message in the open chat cleared and redrew the whole log band** (~84% of the
  panel — a visible flash). It now draws only the new bottom row when the log does not scroll
  (`ui: one-row append repaint`, 9dc2c17); a scroll still repaints the band.

* **White screens were the panel build flag, not the panel.** `BITCHAT_PANEL` was a compile-time
  choice and the daily builds forgot it, so both boards ran the generic ILI9341 start-up on ST7789
  panels: backlight on, no image, while the firmware happily logged `ui: repaint 108 ms` and
  answered touch taps (taps *were* in the log while the glass was white — that combination is how
  it was told apart from a dead firmware). `ui_demo` flashed with each init settled it: green with
  ILI9341 = white, black with CYD2USB = UI, and with the flag on both, both paint. The panel init
  now lives in the per-MAC `BOARDS` table next to the nickname and calibration, so one binary
  cannot be built wrong for a known board.
* **The ESP32 controller halts when an initiator is armed while a `CONNECT_IND` is in flight.**
  c2 died with `ASSERT_PARAM(0 0), in llc.c at line 135` (`Illegal` exception, no reboot) at the
  moment it dialled c1 while the phone was connecting to it — upstream IDFGH-18923. Fix: the
  advertiser is withdrawn for the duration of a dial (`DIAL_PENDING`) and the dial waits 500 ms
  first, so an in-flight connection completes before our initiator starts.
* **A dial that never completes wedges the central role forever.** c2 dialled c1, c1 logged
  `peripheral slot=0` from c2, and c2's `central.connect()` never returned (no link-up, no error,
  scan never resumed — `adv_seen` frozen at 8 for minutes). trouble-host's `connect()` selects on a
  central-role connection event whose address matches the accept list; when that event does not
  come, only a timeout can end it. Fix: 10 s `DIAL_TIMEOUT`, the dropped future cancels the
  initiator, and the next candidate from `SEEN` is tried.
* **The scan reports each address once** (`FilterDuplicates::Enabled`), and the old code queued
  only the first matching advert — so a peer seen while already linked was never dialled again
  (`adv_match=1 linked_skips=1 central0=down` all run). Fix: a `SEEN` table records every match
  and `pick_dialable()` chooses from it.
* **The phone's rotating random address defeats address-keyed dedupe.** c1 once held two
  peripheral links that were both the phone (two addresses), leaving no controller slot for
  c2. Fix: `PEER_ADDR` maps peer id → last address; a link whose announce reveals a peer another
  link already serves is hung up (`DUPLICATE`), and an address known to belong to a peer we have
  a session with is never dialled.
* **The XX tie-break ("lower peer id dials") starves a board that only ever waits.** c1's peer id
  sorts above both the phone's and c2's, so c1 sat at `sessions=0` for a whole run and every DM it
  tried died with `NoSession` — while a stock app never initiates an XX at all. Fix: after a peer
  has announced twice on a link with no session starting, the tie-break is dropped and we dial.
* **A relayed copy of our own announce was tabled as a peer** (c2 started an XX with its own peer
  id). Fix: an announce whose peer id equals ours is relayed but never acted on.
* **Retransmitted DMs were displayed three times** (the app resends `0x11` until the delivered
  receipt arrives). Fix: a `SEEN_DM` ring of (sender, message id); the receipt is still sent for
  every copy.
* **Group names.** The `0x25` envelope carries only the group id; the name and key travel in the
  creator-signed inner `0x06`/`0x07` state, a TLV with tags `0x01` groupID(16), `0x02` name,
  `0x03` key(32), `0x04` epoch(4) — `GroupStatePayload.FieldType` in upstream
  `Services/Groups/GroupProtocol.swift` (read 2026-12-14). `group::decode_state` parses it
  (lengths validated against the buffer, never trusted) and `Node` tables the key; the name goes
  to a firmware-side label table because `Node` is a stack temporary with a 12 KiB budget. The
  creator signature is **not** verified yet — the invite only reaches that code inside an
  established Noise session, so the sender is authenticated, and a wrong key can only produce
  group frames that fail their own AEAD tag. Host test:
  `a_group_invite_inside_a_session_tables_the_group_by_name`.
* **Verified working end to end:** c1 `dmto cb521c9d98e1dd6c hello-from-c1` → c2
  `pm: … text="hello-from-c1"` → c2 delivered receipt → c1 `pm: delivered receipt …`, and c2's
  screen repainted immediately (`ui: repaint 109 ms` after the `pm:` line).

## 6zf. NVS identity store on hardware (2026-12-14, #22)

`p5` built with `BITCHAT_UI=1 ALLOW_DEV_IDENTITY=1` flashed to both CYD2USB boards
(`espflash flash --chip esp32 --port /dev/ttyUSB0|1 …/release/p5`):

- First boot on each board: the store at 0xC000–0xDFFF was empty, so the dev-seed branch ran
  (flag set) and **persisted** the generation-3/4 dev identity — verified by dumping the
  region: records at 0xD000 (c1) / 0xC000 (c2), key 1 payload starting with the ASCII
  `p5/cyd-noise-static-dev-seed…` constant, all CRC-valid, nickname records `c1`/`c2`.
- Reflash + reboot (c1 flashed twice): every boot logs `nvs: identity loaded from flash at
  0xc000` + `nickname loaded from flash`, and the peer ID is **stable across reflashes**
  (c1 `ed13dfd8ce30ca6c`, c2 `cb521c9d98e1dd6c`) — NVS survives the app reflash, which is the
  point. c1↔c2 then announce and complete XX (`established=yes sessions=1` both ways).
- Both paint with `BITCHAT_UI=1` (`ui: panel init Cyd2Usb`, repaint 109 ms).
- esp-storage 0.11 gotcha found the hard way: without its `bytewise-read` feature,
  `read_nor`/`write_nor` return `NotAligned` for unaligned offsets/lengths — the first build's
  mount failed (`nvs: identity store mount failed (Flash)`) and fell back to a non-persisted
  TRNG identity. Fixed by a word-wise read-modify-write adapter (`RawFlash` in p5.rs;
  `current & new` per word, NOR clears bits only). Sector erases were already aligned.
- nvs partition map on c1 (read 2026-12-14): 0x9000–0xBFFF vendor WiFi NVS data, 0xC000 vendor
  tail (310 non-FF bytes), 0xD000 identity log (99 B), 0xE000 group store (magic only).
  The log treats 0xC000 as dirty and appends on the 0xD000 side; phy_init (0xF000) untouched.

## 6zg. Group store on the NVS log (2026-12-14, #24)

The raw 0xE000 sector store is replaced by 77-byte records (id 16 + key 32 + epoch 4 +
name_len 1 + name 24) under log keys 4–7 in the same 0xC000–0xDFFF region. Verified on both
boards (`BITCHAT_UI=1 ALLOW_DEV_IDENTITY=1`, espflash 4.7.0):

- c1 `gnew` over UART0 → next status tick logs `group store: wrote 1 group(s) to the NVS
  log`; flash dump of 0xD000 shows the key=4 record; **reflash + boot logs
  `group store: loaded [d2,80,…] epoch=0`** — the group survives an app reflash.
- c2 `gjoin <id> <key>` → `wrote 3 group(s)`; reboot reloads all of them from the log.
- Legacy migration: a hand-built `CYDGRP01` sector written to c2's 0xE000 booted as
  `group store: migrated 1 group(s) from the legacy 0xE000 sector into the NVS log, sector
  erased`; next boot loads it from the log (`name="test"`) and a 0xE000 dump is all 0xFF.
- Group-name display: a temporary boot log of the room list on c2 showed
  `("#PUBLIC","public"), ("#test","group"), ("#D280","group")` — invite names render as
  `#name`, unnamed groups as `#<id prefix>` (debug line removed after the check).
- Bug found by this test: `group_store_save` originally called `n_group()` inside a `node()`
  closure, but `NODE` is a `NonReentrantMutex` → `panic: lock is not reentrant` on the first
  tick after `gnew`. Fixed by reading the key inside the single closure.
- Test-harness note: on these CH340 boards DTR **high** = EN high = run; dropping DTR holds
  the board in reset (a python logger that cleared DTR recorded 0 bytes from a healthy
  board). Keep DTR asserted while logging.
- Wire-side name propagation (invite `0x06` → `Event::GroupState` name) is host-proven by
  `a_group_invite_inside_a_session_tables_the_group_by_name` in bitchat-node's loopback
  tests; boards cannot originate a named invite (pairwise session with the phone app), so
  board-to-board name propagation is not exercisable with only c1+c2.
- Dropdown self-listing (2026-12-14): both boards showed themselves as a chat (`@c1` on c1)
  because a relayed copy of our own announce upserts our own id into the mesh peer table.
  Fixed in `bitchat-node`: `peers()` filters out our own id. Host test
  `a_relayed_copy_of_our_own_announce_does_not_table_ourselves`; hardware-verified via a
  temporary room-list log — c1 shows `#PUBLIC, @anon3095, @c2, #D280`, c2 shows
  `#PUBLIC, @c1, @anon3095, #test, #D280, …` — neither lists itself.

## 6zh. Favourites on the NVS log (2026-12-14, #22 remainder)

`Key::Favourites` = 8, record count(1) + 4×8-byte peer ids (33 B), console `fav`/`unfav`/
`favs`, persisted on the status tick, marked "favourite" in the room list. Verified on c1:
`fav cb521c9d98e1dd6c` → `pinned favourite … persisted on the next status tick`, key=8
record with c2's id visible in a 0xD000 dump, and **reflash + boot logs
`favourites: loaded 1 from the NVS log`**. `unfav` writes a count=0 record (next boot:
`loaded 0`); c2, never pinned, boots with no favourites line and no panic. Message history
stays a capped RAM ring by design (05 §2.1 — no PSRAM, and a flash record would compact the
12 KiB log sector every ~30 messages), so no history record key; decision recorded in
STATUS.md.

## 6zi. Dropdown sorting, unread counts, chrome frames (2026-12-14, #29 + UI request)

- Room list sorts newest-activity-first (`#PUBLIC` pinned on top) via a monotonic
  last-activity stamp recorded in `ui_push`. Hardware-verified: c2 sent `pub #bench …`,
  `pub #zebra …`, `pub plain…`; c1's room list read
  `#PUBLIC, #ZEBRA(1), #BENCH(1), @anon3095, #D280` — newest room first, unread counts shown.
- Unread indicators are per-conversation counts in the dropdown (#29), not asterisks;
  `Item.unread` is now a `u8`. Header keeps the any-unread dot.
- The dropdown's 1 px ACCENT frame is now drawn on the header, the compose strip and every
  keyboard key (same `frame()` helper in cyd-ui), so the interactive chrome reads as one
  family. Visual — confirmed no repaint regressions on the bench (`ui: mark-only repaint`,
  `ui: log-only repaint`, no panics).
- Bug found by this test: `pub #tag text` panicked (`copy_from_slice` length mismatch) — the
  channel tag is `text[1..end]` (end-1 bytes) but was copied into `[..end]`. Off-by-one also
  made duplicate detection compare mismatched slices. Fixed in `ui_push`.

## 6zj. Header/compose centering, dropdown seam, own-post echo (2026-12-14)

- Header room name: baseline was hardcoded `header.y + 16` in a 22 px band with a 9 px glyph
  (ascent 7) — visibly low once the 1 px frame landed. Now centred:
  `y + (HEADER_H - BODY_H)/2 + BODY_ASCENT` (= y+13), and the left edge moved from 4 to
  `DROPDOWN_PAD + 6` (= 8), the same left padding as dropdown entries. Compose strip and the
  settings header use the same formula.
- Dropdown moved up 1 px (`dropdown_rect` y = HEADER_H - 1), so its frame line coincides with
  the header's bottom frame line: one 1 px separator when open, not two. Layout tests updated
  (panel may start 1 px into the header; the covered log rows are unaffected — that pixel is
  the header's, not a log row's).
- Own public post shown hashed on the sender: the wire carries only the SHA-256 digest
  (public rule), and the relayed copy of our own frame was pushed to the chat log as a 64-hex
  line next to the plaintext echo. The `Event::Public` handler now skips frames whose sender
  is our own peer id. Verified on c1+c2: `pub hello-plain-test` on c1 shows the plaintext echo
  only; the only digest in c1's log is the console send line; c2 receives the digest frame as
  designed. NOTE: the air payload stays a digest per the standing public-traffic rule
  (AGENTS.md §4) — "real posts unhashed" would be a deliberate change to that rule, not made
  here.

## 6zk. (active/total) user count in the header (2026-12-14)

The header title now carries `#ROOM (active/total)`: public/channel counts the mesh peer
table (active = announced within `PEER_TIMEOUT_MS` = 30 s; total includes stale entries until
the 10 s expire tick drops them), a DM counts the peer itself (1/1 or 0/1), and a group with
a stored roster counts fresh roster members / member count (key-only groups show no count).
New `bitchat-node` APIs `peer_counts` / `peer_active` / `group_counts`, host-tested by
`peer_counts_split_active_from_total` (39 node tests green). Note the count includes the
board itself (the raw table does; only the dropdown's chat list filters self). Hardware-
verified on c1: header read `#PUBLIC (3/3)` with c1+c2+phone around, then `(2/2)` after the
phone's announce aged past 30 s.

## 6zl. Header count was frozen at boot (2026-12-14)

Bench saw `#PUBLIC (0/0)` on the displays with c1+c2+phone in the room. The count itself was
correct (tick-time log read `(3/3)`, then `(2/2)` as the phone aged out) — but the header band
only repaints when `UI_GEN` changes (message/mark/invite), so the count stayed at its boot
value until a message arrived. Fix: the status tick now bumps `UI_GEN` (`ui_wake()`), a
mark-only repaint of header + open dropdown every 10 s — verified on c1: `ui: mark-only
repaint` now fires once per status tick (4 ticks / 4 repaints in a 45 s capture).

## 6zm. Peer lifetimes moved to the monotonic clock (2026-12-14)

Bench: the header `(active/total)` flapped — 3/3, then 2/2, then 0/0 — whenever the adopted
clock offset was re-adopted (c2 logged a 1.79e12 ms offset jump at sync). Cause: the mesh
stamped peer `last_seen` with `wall_ms()`, so a wall-clock jump made every entry look
instantly stale and the next expire tick wiped the table. Fix: `on_frame` now takes two
clocks — `wall_ms` for the ±120 s freshness check only, `mono_ms` (uptime) for dedup,
reassembly and peer `last_seen`; `expire_peers` and the header counts use `mono_ms`.
Regression test `a_wall_clock_jump_does_not_age_the_peer_table` (40 node tests green).
Hardware-verified: c2 adopted a 1.79e12 ms offset mid-run and its count stayed 2/2 — no
mass expiry; c1 climbed 1/1 → 2/2 → 3/3 and stayed. Related: the status tick now bumps
UI_GEN so the header repaints every 10 s (§6zl) — without that the count froze at boot.

## 6zn. Stash replay ordering fixed via arrival sequence (2026-12-14, #3)

Parked (no-session) 0x11 frames were replayed after newer frames that arrived meanwhile, so
an older message could draw below a newer one. Fix: every frame gets a monotonic arrival seq
when it enters `node_on_frame`; the stash stores that seq with the parked frame and the drain
replays under it (`PENDING_ARRIVAL` → `CURRENT_ARRIVAL`), and `conversation()` sorts the log
by seq instead of ring order. Local console echoes (no frame in progress) take a fresh seq.
Hardware check on c1+c2: DMs `first-dm`, `second-dm` from c2 arrived in order
(`pm: … text="first-dm"` before `second-dm`, sessions=1, no panic); the stash path itself
needs a mid-flight session drop (the phone's ~25–30 s drops, #16) to trigger — seq carriage
through push/drain is code-reviewed, display order on the bench confirms the sort.

## 6zo. Clock persisted to the NVS log + sends gated on synced clock (2026-12-14, #28)

The announce/frame timestamp was boot-relative until a peer clock was adopted, so frames
sent in that window were silently dropped by stock peers (±120 s freshness, research/03 §7
point 9 — the §6t handshake failure and likely contributor to #16). Fix, two parts:

- `Key::Clock` (9) in the log: wall_ms(8 LE) + boot_ms-at-save(8 LE), saved on every status
  tick while synced, restored at boot via the new `Clock::restore` (offset = wall −
  boot_at_save). Power-off time is not counted (no RTC): the estimate is stale by exactly the
  downtime, and the first peer sample beyond the 5 s jitter threshold corrects it. Host test
  `restore_reestablishes_the_real_time_line_after_a_reboot`; store test
  `clock_record_round_trips` (45 cyd-board tests green).
- Announces (`announce_frame`) and XX initiation (both `begin_handshake` sites) are now
  gated on `clock synced` — unsynced we listen but stay quiet, instead of sending frames the
  peer must drop.

Hardware-verified on c1: after one synced run, a reflash boots with
`nvs: clock restored from the log (wall=1797271325006, saved at uptime 50965 ms) — synced`
*before* any peer frame, and the next peer sample only trimmed the ~24 s of downtime
(offset 1797271274041 → 1797271349526). Long-term (RTC/SNTP over WiFi) remains the real fix
for long power-off; this closes the reboot case.

## 6zp. Bubble usernames/timestamps + read receipts (2026-12-14, #62)

- Bubbles now carry `@nick ` (public, others' messages) and a `HH:MM` stamp (from the frame's
  wall timestamp, or wall clock at arrival). `UiLine` keeps `ts: u32` (seconds) and a u64
  FNV hash of our own DM's message id — deliberately small: the first version with a 16-byte
  id per line grew UI_LOG past the DRAM/stack budget and crashed at boot with "write to the
  stack guard value on ProCpu" (the stash comment in p5.rs documents the same constraint).
- Read receipts (upstream inner 0x02 read / 0x03 delivered, body = message id): we track sent
  DMs (`SENT_STATUS`, 1=sent/2=delivered/3=read), bump on incoming receipts, send 0x02 when a
  DM arrives in the open conversation or when the conversation is opened from the dropdown
  (suppressed in stealth, like upstream). Our own bubbles render ✓/✓✓/ACCENT ✓✓ at the
  right edge (`Screen::draw_receipt`, polylines — the 5×7 font has no ✓ glyph).
- Hardware-verified on c1+c2: c2 `dmto` → queued, c1 logged the DM and its delivered receipt
  came back to c2 (`pm: from=[ed,13,…] delivered receipt for message id …`), note_receipt
  path exercised, no panic, sessions=1. Read-on-open needs a screen tap (bench-only).
- Harness note: after `espflash flash` the CH340 leaves the board in reset — a DTR low→high
  pulse boots it reliably (uart2.py updated).

## 6zq. Panel controller ID read (RDDID) — garbage on both boards; identified functionally as ST7789 (2026-12-14, #31)

`read_id()` now asserts CS low/high around the RDDID (0x04) exchange — the first attempt
omitted the CS toggling and read zeros. With CS handled, both boards still return
nonsense, never ST7789's expected `85 85 52`:

- c1: pre-init `00 0c 03`, post-init `02 01 c0`
- c2: `02 02 00`

MISO on these CYD clones is unreliable for the display, so the panel is identified
**functionally as ST7789** (the CYD2USB init sequence drives it correctly — P1 proved
RGB order, MADCTL and inversion behaviour). The `p5` boot log says this honestly instead
of printing a bogus ID. Panel selection for new boards stays a two-candidate sweep
(`05` R6); no panel-specific init is hard-coded from an ID read.

## 6zr. Phone↔board XX regression: the HW SHA wrapper dropped `update()` remainders (2026-12-14, #65)

**Symptom.** After the #35 HW-SHA session, no board could complete Noise XX with the
stock phone app: the app sent XX message 1 every ~15–30 s, the board answered with a
96-byte message 2, and the app never sent message 3 (`logs/relayK/L/M-c1.log`). At the
same time c1↔c2 XX still established — the fact that made the bug hard to see.

**Root cause.** `bitchat_proto::sha256::sha256_parts` (the `hw-sha` path added by #35,
commit `e88da7b` at 11:24 — after the last verified phone handshake on 12-13) called

```rust
let _ = nb::block!(digest.update(part));
```

but esp-hal 1.3.0's `ShaDigest::update` **returns the tail of the input that did not fit
the engine's 64-byte chunk**, and the caller must feed it back (esp-hal does exactly that
internally: `remaining = nb::block!(Self::update(self, remaining))` in a loop, sha.rs
`fn update(&mut self, mut remaining: &[u8])`). Discarding the tail truncated every hash
whose input crossed a chunk boundary inside one `update()` call. In the XX responder's
message 2 that is exactly `mix_hash` of the encrypted static key — `hash(h(32) || ct(48))`,
whose boundary falls inside the 48-byte part — so the transcript hash `h` was wrong from
there on and the message 2's final 16-byte tag (empty-payload AEAD over `AD = h`) was
wrong. A correct peer (the app) rejects message 2 and retries message 1 forever.

**Why c1↔c2 still worked.** Both boards run the same truncated hash, so each computes the
*identical* wrong `h` and the wrong tags cancel: two wrong implementations agree with each
other and disagree with the spec. The bench had no true cross-check of the handshake — the
stock app was the only correct reference. Announce signatures kept verifying throughout
because Ed25519 verify uses curve25519-dalek's own SHA-512, not this wrapper.

**Proof (host replay, no board needed).** c1 ran the dev-seed generation-3 identity, so
its Noise static key is derivable from the repo. Replaying all 22 message-2 transmissions
captured in `relayM-c1.log`: every on-wire message 2 matches a host `bitchat-noise` replay
for bytes 0..80 (ephemeral + encrypted static, tag included — proving the message-1
ephemeral, our ephemeral, the static key and the hash state to that point were all
correct) and diverges at exactly byte 80, the final tag. 22/22.

**Fix.** `sha256_parts` feeds `update`'s remainder back until the part is consumed. The
boot self-test gained a known-answer vector for the failing shape (32-byte + 48-byte
parts, boundary inside the second part, NIST-independent digest computed offline) — the
old "abc" vector (3 bytes, one part) cannot catch this class.

**Verified on hardware (2026-12-14 21:49–22:00).** Both boards flashed with the fix;
NVS identities preserved (c1 `ed13dfd8ce30ca6c`, c2 `cb521c9d98e1dd6c`):

- boot: `hw sha256 self-test ok (NIST abc + 32+48 chunk-boundary vectors)`;
- phone→c1 XX completed with **no cache clearing and no app restart**:
  `handshake link=peripheral0 step=2 ... established=yes sessions=1` and
  `SESSION UP: [e0, ab, ...] authenticated us (inner 0x21)`. This also disproves #65's
  stale-key hypothesis — the app re-learns a peer's new key from the announce, nothing to
  forget;
- a console DM from c1 reached the app, which answered with the delivered receipt
  (inner 0x03) — message round trip verified in both directions;
- c1↔c2 XX re-established post-flash (`sessions=1`, relay counters moving).

The NVS erase earlier that evening was a red herring for the handshake failure.

## 6zs. The phone-teardown session: a send livelock, a wedged scanner, an OOM panic — and mesh relay proven end to end (2026-12-15, #16)

One bench session with the phone in the room surfaced four stacked defects behind the
"phone terminates the board's link every ~25–30 s" behaviour (#16), fixed four of them,
and proved mesh relay (two-hop, both directions) with a software-forced topology. All
measurements are from the session logs: `logs/p5-test-c*.log` (initial), `logs/p5-fix*`,
`logs/p5-relaytest*.log` (the relay run).

### 6zs-a. The send livelock: the stash replay killed every fresh session

**Symptom.** Every DM the phone sent to c2 was refused (`failed: not delivered` on the
phone, nothing on c2), while phone↔c1 worked. c2's `sessions` counter oscillated 2→1→2.

**Mechanism, measured.** The phone keeps a Noise session per peer **across our reboots**
(same dev-seed identity keys, so its peer id never changes) and sprays its backlog the
moment a link comes up — *before* any handshake. Those frames are encrypted under the
session from a previous run, which a freshly booted board cannot open:

```
0x11 refused (NoSession) from e0ab — sessions=0 stash=1     ← backlog arrives, stashed
starting XX with e0ab                                        ← board re-handshakes
SESSION UP: e0ab … handshake completed on BOTH sides         ← fresh session, sessions=2
stash: retrying a 90 byte frame now that a session is up
0x11 refused (DecryptFailed) from e0ab — sessions=2 stash=1  ← replay fails: the frame
                                                               predates the session
0x11 refused (NoSession) from e0ab — sessions=1 stash=0      ← the handler DROPPED the
                                                               session it just built
```

The `DecryptFailed` recovery (`drop_session` + re-dial, §6y) could not tell "our session
is stale" from "this *frame* is older than the session". A stashed frame is by
construction older than the session it is replayed against, so its failure says nothing
about the session — but the handler dropped it, re-armed the handshake, whose drain
re-refused the next parked frame: a livelock that also burned the phone's handshake
budget (10/min per peer).

**Fix.** During a stash drain (`DRAINING`), a refused frame is dropped and the session is
kept. A genuinely stale session still trips the recovery on a *live* frame. The
instrumentation that exposed it — `Node::session_peer_ids()` plus a refusal log line
carrying sender, session table and stash depth — is part of the fix commit.

### 6zs-b. The queued-DM drops and jams

Two independent defects in the one-frame outbound queue (`OUTBOUND`):

1. **Dropped on link return.** A DM typed on c1 was sealed under the peer's session and
   queued for the central link; the phone tore the link down and it came back;
   `take_outbound` — finding the link's session slot still `None` (the handshake had not
   re-run yet) — dropped the frame it had just been waiting for:
   `queued a 76 byte DM → link up → dropped a queued frame … carries None`. The reply
   never left.
2. **Jammed by the relay case.** One link can carry *two* sessions — a handshake relayed
   through the peer establishes the remote peer's session over that link — but
   `SESSION_PEERS` holds **one peer per link**, named by whichever handshake completed
   last. The frame for the phone then waited forever on a strict slot match, jamming the
   single-frame queue: the next reply was refused with `a frame is already queued`
   *before it was sealed* — no bubble on the board's own screen, nothing on the phone.

**Fix.** The node's session table is the authority, not the per-link slot map: a queued
frame leaves on any up link when the node holds a session with its peer. If the link is
not the peer's own, the receiving peer **relays** the frame (directed frames are
relayable — that is the mesh working). A frame whose peer has no session anywhere is
undecryptable (its seal died with the session) and is dropped loudly, which unblocks the
queue. Known limit, documented in `take_outbound`: a re-handshake while a frame waits
leaves the seal stale; re-sealing at send time is the thorough fix.

### 6zs-c. The wedged scanner and the OOM panic (esp-radio 1.0.0-rc.0 — OPEN)

**Symptom.** After the phone terminated a board-dialed link (`Remote User Terminated
Connection`, the ~25–30 s teardown), the board went mute: no rescan, `adv_seen` frozen,
the phone (still advertising) never re-linked, the peer table expired to 0/0, and on one
cycle the board **panicked and halted**:

```
panicked at esp-radio-1.0.0-rc.0/src/ble/mod.rs:328:
BLE: out of memory, cannot allocate a received HCI packet of 31 bytes
     (2456 bytes of internal heap free)
```

**Measured.** The alloc heap climbs ~37 B/s across teardown cycles; the second
`scanner.scan()` call never returns after a remote teardown (`logs/p5-relaytest-c2`:
five consecutive `scan: no scan session after 30s` timeouts). This is an esp-radio
resource leak — public issue reports describe the same family (unbounded HCI receive
queues; panic-on-allocation-failure added in rc.0), **UNVERIFIED** against a specific
upstream issue number.

**Mitigation (this repo).** The scan start is raced with a 30 s timer; on timeout the
scanner future is dropped and the next iteration builds a fresh one, with a log line
naming the wedge. This *detects* the wedge every time but cannot always *clear* it — the
recovery succeeded in one run and stayed wedged in the next, so the leak keeps running
until the internal heap is gone and the panic fires. A permanent fix needs either an
esp-radio upgrade past rc.0 or a stack reinit on the OOM signature. Until then, a board
that goes silent (0/0, no log progress) is recovered by reflashing or power-cycling.

### 6zs-d. Bench recipe: forcing a mesh-only board (relay testing without moving hardware)

`BITCHAT_DIAL_ONLY=<efuse-mac>` makes a board treat one peer as its whole world:

- the dial side ignores every advertisement but that address;
- the **serve side hangs up** on every other peer's connection attempt
  (`adv: refusing … this build dials only …` — the phone cannot take a peripheral slot).

To make **c2 mesh-only** (all phone↔c2 traffic must relay through c1), build and flash it
with **c1's EFUSE MAC** (USB0 board, `espflash board-info`):

```sh
BITCHAT_DIAL_ONLY=ec:64:c9:90:f9:28 cargo +esp build --release --bin p5
espflash flash --monitor --port /dev/ttyUSB1 target/xtensa-esp32-none-elf/release/p5
```

Two gotchas, both fixed in the same session (see the `ble: DIAL_ONLY` commit):

- **The advertised address is not the EFUSE MAC.** The controller forces the two top bits
  of the last byte (static random): c1 answers as `ec:64:c9:90:f9:e8`, not `…:28`. The
  old bench MACs (`…:fc`, `…:ec`) already had those bits set, which is why the raw form
  used to work. `parse_mac` now derives the bit.
- **The discovery table bypassed the policy.** `pick_dialable()` read addresses recorded
  *before* the `DIAL_ONLY` check and dialled the phone straight out of the table. The
  filter now applies at table read as well.

With c2 mesh-only, the app shows it as **"reachable on mesh"** permanently, and a
phone↔c2 DM relays `phone → c1 → c2` (the relay cannot read it — the frame is sealed for
c2's session with the phone; c1 only forwards ciphertext).

### 6zs-e. What the session proved on air

With the fixes flashed (c1 normal build, c2 mesh-only build):

- **Relayed handshake:** c2's Noise session with the phone **established over the relay**
  (`handshake link=peripheral0 … peer=e0ab … established=yes` — the XX frames themselves
  travelled phone → c1 → c2). PR #43's "directed frames are relayable" was host-tested
  only; it is now hardware-proven.
- **Relayed DM, inbound:** `phone → c1 → relay → c2`, decrypted and displayed on c2
  (`pm: from=e0ab… text="test from phone via mesh"`).
- **Relayed DM and receipt, outbound:** the delivered receipt travelled
  `c2 → c1 → relay → phone` and the app showed the message delivered.
- **Announce relay:** c2 stayed "reachable on mesh" in the app continuously.
- **Teardown recovery:** after each phone-initiated teardown the boards re-dialled and
  re-established on their own (the scanner guard active).
- Relay **counters observed moving on real traffic** throughout (`relay(parked=N
  forwarded=M dropped=K)`), c1 forwarding between its phone and board links.

Still unverified: three-hop relay (two relays) — no third board exists on the bench.

## 6zt. The phone's read receipts are a privacy setting, not a given (2026-12-16, #106)

**Symptom.** After the checkmark arc (§6zp, PRs #90–#104) a board's outgoing DM mark went
dark grey (sent) → white (delivered ACK) on the phone but **never green (read)**, even though the
chat was opened on the phone and the blue circled checkmarks in the other direction (board sends
inner `0x02` READ when the message is viewed on the board) worked fine.

**Wire evidence.** A continuous `cat /dev/ttyUSB0` capture across a `YO3` send-and-open shows the
phone answering with exactly one receipt — the delivered ACK — and then only announces and `0x21`
sync requests. Across the whole day no `0x02` frame from the phone appears on either board: not
dropped, not decrypt-failed, never transmitted.

**Upstream reading** (pinned `669d5ea`, 2026-12-11; `docs/research/03` §8 last bullet, S49/S50/S74/S75):
the app *does* implement READ over BLE mesh for non-favourite peers — but only when the app is in
the foreground, the conversation is selected, a Noise session can carry it, **and** the phone's
Settings → **"Send Read Receipts"** toggle is on. That toggle defaults to on in **Everyday Mode**
and is **silently always off in Stealth Mode** (reads are recorded as withheld so they are not sent
retroactively either). The delivered ACK is not gated by the toggle — which is exactly the observed
asymmetry: `0x11`/`0x03` flows, `0x02` never does.

**Resolution.** The toggle was the cause: with "Send Read Receipts" on (Everyday Mode) on the phone,
the owner's retest went white → green on the board. No firmware change; `note_receipt`'s repaint
path (`ui_wake_full`, PR #103) was already correct. Recorded so nobody re-investigates this from
the board side: **a board mark that never turns green against a phone is a phone Settings question
first, a firmware question second.**

## 6zu. The advertise stall: a free peripheral slot with nobody advertising into it (2026-12-16, #109)

The owner toggled the phone's BT off and back on; c1 logged the disconnect (`Remote User Terminated
Connection`) and then **never advertised again** while c2 held the other peripheral link — no
`adv:` line, `adv_match` frozen, no reconnection, c1 offline in the app. Root cause was structural,
not radio: the peripheral task served slot 1 *inside* the task that was supposed to notice slot 0
dying, so once both slots were up, losing slot 0's peer buried the advertiser under slot 1's serve
until slot 1's link also ended (on the mesh-only build: effectively never). The central role could
not compensate — it dials only peers whose advertisement carries the service UUID, and a phone
acting as central does not advertise. Fix: `supervise_slot1` + `readvertise_slot0` (PR for #109) —
a serve is never dropped mid-link, and a free slot always has an advertiser.

Two hardware notes from the fix's first flash (`logs/flash-109-c1-*.log`):

- **The restructure tripped the stack guard on first boot** ("write to the stack guard value on
  ProCpu"): the role future now holds up to three serve states (slot 0, slot 1,
  `readvertise_slot0`'s slot 0), and three inline 1,360-byte buffer pairs exceeded the ~2 KiB the
  executor stack had left. The lever the `serve_peripheral_link` stack note already named came out:
  `frame`/`out` are heap boxes now (~3.4 KB off the stack, onto the heap; runtime use was
  ~15–19 KiB of 28 KiB). Boot after that is clean.
- **`espflash monitor` does not flash.** Resetting onto a stale binary reproduces old panics and
  old build-flag warnings (an unflagged binary warns the dev-seed is not opted in); check the
  flashed artefact's mtime against the newest commit before reading anything into a monitor run.

Verified so far: c1 boots clean with the fix, resumes advertising after its central link comes up,
and holds advertising while linked. The both-slots regression (phone on one slot, c2 on the other,
drop the phone, expect `adv: advertising for peripheral slot 0` while c2 is still up) needs the
phone on the bench.

## 6zv. Messages survive a reboot: the flash message log (#80 step 2 + #79, 2026-12-17)

**Verified on hardware (c1, 2026-12-17):** with messages shown, a reset comes back with
`msglog: mounted, 6 indexed / 6 verified, restored 6 lines` — the conversation and the
receipt states survive. The road there caught three bugs, all fixed in the same round:

- **The mounted log was dropped.** `msglog_init` mounted into a local, scanned it, and let
  it go: `MSG_LOG` stayed `None` and every append failed (`msglog: append failed (1)`,
  three strikes → persistence off for the session). The mount now lands in the static the
  appends use.
- **The boot restore tripped the stack guard**, twice. Everything shares one stack: the
  first draft held a ~5.6 KB scan frame, the second a 2.3 KB index copy on top of the scan
  plus 1.5 KB of new `.bss` — both tripped the guard at `node_init` ("write to the stack
  guard value on ProCpu"). Final shape: `MsgLog::index` sorts in place in the caller's
  buffer (a few dozen bytes of frame), `msglog_init` indexes straight into the resident
  static, the restore buffer is one record (307 B), and `HEAP_BYTES` went 28 → 26 KiB to
  give the stack 2 KiB back (runtime heap peaked at 17.4 KiB of 26.6, watch `heap_used=`).
- **Junk sectors.** The region was never erased; an append over old-image remnants through
  NOR's clear-only programming corrupts its own record. `mount` now erases record-free
  non-blank sectors once, at mount — a record-free sector is by definition not part of the
  valid ring.

Every line the screen shows (`ui_push_full`) is appended to `cyd-board::msglog` — a CRC'd,
two-phase-commit ring in the flash's last 64 KiB (`0x3F0000`, 16 sectors; the release app
image ends at `0xCE010`, checked with `espflash save-image`, so the tail is free). At boot,
`msglog_init` runs in `main` while the frame is shallow and restores the newest twelve lines
into `UI_LOG`, rebuilds our own DMs' receipt states into `SENT_STATUS` (keyed by the remote
peer from the `Target::Dm` field — #90's lesson), and resumes `ARRIVAL_SEQ` above everything
restored (#3's ordering across reboots). Receipt-state changes re-append the line's record;
the newest record per line wins. #79's scrollback reads history through a resident RAM index
(`MsgLog::index`/`read_at`, one ~520 B read per paint step) instead of rescanning.

Region decision recorded in `05` §2.1 with the owner's step-2 budget (2026-12-16): 64 KB
flash, ~100+ messages, coalesced through the ring — no per-message erase, the wrap erases
the oldest sector only.

## 6zw. The scrollback hardening arc: OOM, underflow, anchoring, and a page badge that tells the truth (2026-12-17, #117/#119/#123)

Five bench rounds on c1, each fixed on `fix/117-drag-oom` (PR #118) and re-flashed before
the next (`BITCHAT_UI=1 ALLOW_DEV_IDENTITY=1`, espflash 4.7.0, both CYD2USB boards on the
final build `51b3947`):

- **#117 (drag OOM):** the scrolled repaint collected `back + 24` heap `Talk`s per drag
  step → heap OOM → reboot at depth four. Fixed: window-only drawing, per-step heap is
  the RAM vec plus one `Talk` at a time; the flash history cache went stack-transient and
  the index shrank 96 → 64 slots.
- **#119 (index underflow):** `entries[rank - ram_matching]` underflowed `usize` when the
  band filled inside the RAM ring → index panic → reboot. Fixed with a `rank >=
  ram_matching` guard.
- **Over-scroll:** the window was anchored at its TOP, letting `back` run past the oldest
  message ("10 where 4 would be enough"). Fixed: bottom-anchored — the newest visible
  message sits `back` above the conversation's newest.
- **Scroll-chasing:** the cap was recomputed from the shrinking partial window ("after
  3/4 it goes to 1/3 then 1/4 then 1/5 and then up forever"). Fixed: the cap stopped
  being grown from partial windows.
- **#123 round 1 (badge vanishes):** after the first drag step the page badge disappeared
  completely. Root cause found in the log, not on the bench: the scroll cap's "no cap
  yet" state was a `usize::MAX` sentinel that every update only `max()`ed — no
  measurement could ever replace it — and the scrolled badge's `pages = cap + 1` wrapped
  to zero pages in release (no `overflow-checks`), which `draw_scroll_hint`'s
  `pages <= 1` guard silently swallowed. The badge at rest kept working because
  `draw_page_badge` computed its pages independently — hence "visible at rest, gone on
  the first drag". Fixed: the cap starts at 0 and is re-measured per paint.
- **#123 round 2 (page math):** the badge then skipped numbers — the bench saw 3/4 then
  1/4 with no 2/4, and one scroll step past the oldest message. The page was derived
  from the scrolled window's hidden-above count, which moves with the window's CONTENT
  (a shorter old message let one step absorb two), and the cap came from the tail-fit
  count, which underestimates the depth when the oldest messages are shorter than the
  newest. Fixed: the page geometry is measured from the FIRST page (the oldest messages
  that fill one band — same pixel budget, same whole-message rules as the scroll
  window, one shared `rank_talk` fetch), the deepest scroll is `total - first_page`
  computed fresh per paint, and the page counts POSITIONS (`pages - scroll`): the live
  tail is `pages/pages`, the oldest message `1/pages`, every step in between shows the
  next number.

Verified on c1 with the flash log's restored history: the badge walks every page, no
skips, and the drag clamps exactly at the oldest-message-at-top view. The page math is
host-tested (`crates/cyd-ui/tests/scroll_pages.rs`: every page visited, no skip, wrapped
inputs stay displayable). Operational notes from the session: two stale serial readers
(`cat /dev/ttyUSB*` from an earlier session) held both ports and blocked flashing —
`fuser /dev/ttyUSB*` before `espflash`; and a flash without `BITCHAT_UI=1` boots healthy
with a dark glass, which reads as "the flash failed" from the bench.

## 6zx. Every message exactly once, in the order it was written (2026-12-15, #120)

The #120 bench round (offline favourites and log recents in the room list) surfaced three
display bugs, all sharing one root: the flash message log's **record header seq** (the
msglog's own per-record counter, bumped by every append) versus the **payload seq** (the
UI line's arrival stamp, kept unchanged across re-appends). `msglog_repersist` re-appends
a line's record on every receipt bump (sent → delivered → read): three flash records, one
line. Everything that deduped or ordered by the header seq then misbehaved:

- **A sent DM showed three times after a reboot** (plus the live one: four on the glass).
  The boot restore walked the newest records first and deduped by header seq — unique per
  record, so no copy was ever dropped. The dedupe now keys on the decoded line's own seq;
  the newest record per line wins, which keeps the newest receipt state.
- **The scrollback was blind after every boot** (`seqs` console command, added this
  session, printed `flash index (0)` right after a boot that had logged "37 indexed"):
  `msglog_init` filled the resident index array but never published its count, and every
  reader reads `ix.0[..ix.1]`. One line: `ix.1 = n`.
- **The history ranks** skipped records by comparing a record's header seq against the
  RAM ring's oldest *payload* seq — a bumped copy's header seq had grown past the ring's
  oldest line, so copies passed the skip and lines whose record sat outside the ring were
  dropped. The ranks now decode first and dedupe on the payload seq against the ring's
  exact seqs.
- **A parked DM sorted where it arrived, not where it was written.** With the at-least-once
  outbox (§6zv's successor, #120), a DM that waited through a session gap drains when the
  session comes up — arrival seq after messages the peer wrote later. Received DMs are now
  stamped with the frame header's send time (fragments keep the original frame's stamp; the
  public path already did this), and the conversation and the history ranks order by
  (send time, seq).

Bench proof (c1/c2, `logs/monitor-120g-*.log`, `logs/monitor-120h-c1-*.log`): c1 held in
the serial download mode (BLE dead, the honest "offline"), a `dmto` from c2 parks
(`outbox: parked … retires on the delivered receipt`); the RTS reset releases c1, the
link and session come up, the session-up flush sends the parked DM
(`outbox: sent a 88 byte DM … peripheral0`), the delivered receipt retires the entry, and
c1 shows it exactly once with `read receipt deferred (chat not on screen) — noted unread`.
A fresh DM shows once; the restore holds no duplicate lines and the flash index reads back
full. Two session notes: the background serial monitors must be started detached
(`setsid nohup …`), or the tool call that spawned them takes them down when it ends; and
`console.py` toggles RTS on open — every console command **reboots the board it talks to**,
which is how one parked DM ("dedupe check one") was lost mid-test (the outbox is RAM-only;
a reboot of the SENDER drops it — accepted for #120, the retirement is receipt-driven).

## 6zy. #113 verified on the bench: the relay link no longer eats the phone's DM (2026-12-15)

Issue #113's race — `take_outbound`'s session-exists clause letting whichever link's tick
ran first consume a DM whose own link was up — was fixed in `96a04bd` (#80 step 1) with the
`own_link_up` guard the issue proposed (plus an `owed_elsewhere` check so a non-deliverable
link no longer drops an entry another live link is still owed). What the issue never got
was the bench proof. It ran today, on the exact geometry the bug needs — the phone direct
on c1's peripheral0 (mtu 251) while c2's link is **also up** on the same board:

```
P5 links: 2 up — central0=down(mtu=0) peripheral0=up(mtu=251) peripheral1=up(mtu=23)
P5 console: queued a 92 byte DM to [e0, ab, …] on the peripheral0 link; it leaves on the next tick
P5 console: sending a 92 byte frame on the peripheral0 link
P5 pm: from=[e0, ab, …] delivered receipt for message id …
P5 outbox: a DM to [e0, ab, …] was delivered — the entry retires (#120)
```

The frame left on the **phone's** link, not the relay's; the delivered receipt came back
and the at-least-once outbox copy retired. Before `96a04bd` this queue-then-send pair read
"queued … on the peripheral0 link" / "sending … on the peripheral1 link" and the DM burned
in c2's dead-end relay. Logged in `logs/monitor-113a-c1.log` (the run also introduced
`/tmp/monitor-in.py`, a stdin-forwarding serial monitor: one process holds the port
exclusively, commands go to its stdin, and — unlike `console.py`, whose RTS toggle resets
the board on every call — driving the console no longer reboots it, which is what made a
live-links race test possible at all).

## 6zz. #109 verified on the bench: the advertiser survives a slot-0 loss (2026-12-15)

Issue #109's fix landed in `83b883b` (`supervise_slot1` + `readvertise_slot0`); the issue's
own regression test — *phone on slot 0 + c2 on slot 1, drop the phone, an `adv:` line for
slot 0 must appear while c2 is still up* — ran today on c1, and the log holds the proof
several times over (the phone drops its link regularly and reconnects; each cycle repeats
it):

```
P5 link up:  role=peripheral slot=0 peer=…(the phone) links=1
P5 link up:  role=peripheral slot=1 peer=…(c2)        links=2
P5 link down: role=peripheral slot=0 … reason=Remote User Terminated Connection links=1
P5 adv: advertising for peripheral slot 0 (links=1 of 2, peripheral slots free=1)
```

The `links=1` on the advertising line is c2's link still being served — pre-`83b883b` the
advertiser stayed buried under slot 1's serve until that link died too, which on the
mesh-only build is effectively never. The phone then reconnects into the offered slot 0 and
the cycle repeats without manual recovery. Logged in `logs/monitor-113a-c1.log`.

## 6zz-2. #16 closed: the phone's link kills avoided by dial arbitration (2026-12-16)

The issue's 25–30 s ceiling on board↔phone links is retired by PR #133
(`fix/16-dial-arbitration-and-cadence`), built on three facts — two from upstream's source
at the pinned commit, one from the bench:

1. **CoreBluetooth's peripheral manager has no disconnect API.** The app cannot
   programmatically end a link it serves; `cancelStaleConnection`
   (`BLEConnectionScheduler.swift:138`) recycles only the app's own *central* connections
   when its scanner re-discovers a peer it is already connected to. So a board-dialled
   link (board central, phone peripheral) is killed by iOS itself or by the app's central
   manager acting on a same-device connection — never by the peripheral-manager link
   policy §6z blamed.
2. **Upstream announces at least every 10 s when there is recent traffic**
   (`BLEMaintenancePolicy.shouldSendAnnounce`); its connected bases are 15 s (sparse) and
   30 s (dense), and its weak-link/redundant cooldowns are 30 s — the numbers the kill
   rhythm matched. Our 30 s floor existed for a different reason (§6p: an announce can
   make a *sessionless* app mint a handshake initiation and burn its 10/min rate budget)
   — a sessioned announce mints nothing.
3. **The bench's one-sided fact, every run**: links the phone opened (phone as central)
   were never dropped; links we opened as central died in 15–30 s.

The fixes, one per fact: (a) `should_dial`'s lower-peer-id rule — upstream's own
handshake arbiter — now also gates the BLE dial (`dial_arbitrated_out`, applied in the
adv handler and `pick_dialable`; counted as `dial_arb_skips`): a known peer ranking below
us is theirs to dial, so the phone never sees a board-dialled link. Strangers and
freshly rotated addresses still dial, so discovery keeps working;
`remember_peer_addr` re-anchors on the next announce. (b) A sessioned link announces
every 10 s (`announce_period_for`); the 30 s floor stays for sessionless peers.

**Soak proof** (12 min, app in normal use, `logs/monitor-16-c*.log` — the filenames are
port-labelled and the ports swapped: `-c1` holds the c2 board): 2 phone-initiated drops
per board (1× Remote User Terminated, 1× Connection Timeout, 1× Connection Failed across
the pair — the screen-off/BT moments), each reconnected within 10 s into the next
peripheral slot; links=2 continuous otherwise; ~80 announces per board on the 10 s
cadence; the phone's 0x21 resync requests decoded and answered throughout (#108's
on-glass confirmation: `sync: request … p=7 m=640 data=6B`); a DM round trip with
delivered and read receipts, each message shown once. Zero mute time; zero
board-dialled phone links. `dial_arb_skips` stayed 0 — the phone's linked-state
advertisement carries no service UUID (`match=no`, 18 B), so the gate is armed for the
discoverable state but was not exercised; the soak closed on the symptom, not the gate.

## 6zz-3. The SD cards work: bit-banged SPI bring-up on both boards (2026-12-16, #138)

Both boards now carry a card; `probe21` (`feat/138-sd-probe`, the design is
`docs/research/10-sd-card.md`) bit-bangs SD SPI mode on CS 5 / CLK 18 / MOSI 23 /
MISO 19 — the slot's documented wiring (§4a candidate B), now electrically confirmed by
filling §4b's row. Results were identical on both boards, each with its own card:

```
P-SD CMD0 ok (r1=0x01) — card is idle in SPI mode
P-SD CMD8 ok — SD v2, echo 0xAA
P-SD ACMD41 ok — card ready
P-SD OCR [0xc0, 0xff, 0x80, 0x00] — addressing 512-byte blocks (SDHC/SDXC)
P-SD CID mid=0x05 name="asdfg\"" (no-name 8 GB cards; psn differs per card)
P-SD CSD v2 — capacity 7680 MiB
P-SD control read ok / minimal write + read-back ok
P-SD wrote+verified 8/512-byte blocks byte-identical        (phase A: no erase)
P-SD phase B ok — erase+write+verify all pass               (CMD32/33/38 + rewrite)
P-SD RESULT: OK
```

Logs: `logs/probe21i-c1.log` (USB1, green c1), `logs/probe21i-c2.log` (USB0, black c2).
The probe touches a 16-block test region 4 MiB in and never block 0, so any existing
filesystem survives; a real format is the storage layer's job (#139).

Three lessons the storage layer inherits, all measured here:

1. **CS stays LOW through the whole write-busy phase, and the card needs 8 extra clocks
   with CS LOW after busy ends.** Deselecting between the response token and the busy
   wait was the root cause of every write-path failure: the next command then hit a card
   that busy-asserted mid-response (read wait saw `0x00` then `0xFF` and no data token),
   or the write's data-response token came back bit-shifted (`0xC1` = `0x05` one bit
   early) — the card had already moved on.
2. **The bit-banged bus is only honest at the identification clock** (80 spin-loop
   iterations per half-bit, ~300-500 kbit/s at 240 MHz). At 8 spins (~5-10 MHz effective)
   every 512-byte read failed while CID/CSD at the slow clock always succeeded — the
   clone board's GPIO-matrix + card traces have no margin. Fine for a message log; the
   storage layer should not assume more without a scope.
3. **A card left mid-write by a board reset wedges until a real power cycle.** espflash
   resets the ESP32, never the card's 3.3 V rail; runs 2-4 of the probe saw cards that
   ignored CMD0 entirely (r1=0xff for seconds) after run 1 aborted mid-write. The probe
   now drains busy and deselects cleanly on every failure path; any SD user in this repo
   must do the same, and `fuser /dev/ttyUSB*`-style hygiene extends to the card.

## 6zz-4. The storage layer runs on the cards: `sdtest` passes on both boards (2026-12-16, #139)

Issue #139's decision, implemented: **`crates/cyd-sd`** — a dependency-free `no_std`
core (`sd.rs`: the SD SPI-mode protocol, generic over a byte-transfer trait so the
host tests drive it against a scripted mock card, `src/mock.rs`) plus the bit-banged
bus (`spi.rs`, behind the crate's `hardware` feature, `HALF_BIT_SPINS = 80` per the
bench measurement in §6zz-3) — and **`cyd_board::sd_flash::SdFlash`**, the adapter that
presents `store::Flash` semantics (byte addressing, erased reads 0xFF, erase = software
0xFF fill, never CMD38 — an SD card's post-erase state is implementation-defined) over
the card's blocks. The node's proven record log (`store.rs`, unchanged except a
`Region::into_inner` accessor) therefore runs on the card unmodified: the decision is
"raw blocks + the existing log format", not a filesystem (`docs/research/10-sd-card.md`
§4).

`sdtest` (`firmware/src/bin/sdtest.rs`) is the on-target acceptance — identical output
on both boards, `logs/sdtest-c{1,2}.log`:

```
SD-T card: sdhc=true capacity=7680 MiB mid=0x05 name="asdfg\""
SD-T store mounted in the window (2 sectors)
SD-T store round-trip ok (16 bytes)
SD-T store rewrite ok — newest record wins
SD-T remount ok — the record is on the card, not in RAM
SD-T RESULT: OK
```

The window is the probe's test region 4 MiB in, erased to 0xFF first; block 0 and any
existing filesystem are still untouched. Host suites: `cyd-sd` 12 mock-card tests
(init sequences, byte-budget timeouts, rejected writes, busy waits, CSD v1+v2 capacity
formulas) and `cyd-board` 6 adapter tests (straddling RMW, erase-neighbours,
out-of-range refusals, the store-log round-trip over a mock card).

## 6zz-5. The conversation moves onto the card: #140 on the bench (2026-12-17)

Issue #140's boot chain, measured on both boards (c2's full runs: `logs/boot-cap-c2-*.log`,
`logs/live-cap-c1*.log`; c1 the same lines):

- Boot: `P5 sd: card up, 7680 MiB — history on 512 KiB @ 0x800000, capture on 512 KiB @
  0xc00000`, then `P5 msglog: mounted, 41 indexed / 41 verified, restored 12 lines` —
  the history restored **from the card** across reflash + power-on reset. A one-time
  migration replays the flash tail's newest 64 records into the card when the card's
  log mounts empty (ran on the first SD boot; 41 records carried over).
- `capdump` (a `BITCHAT_CAP=1` build) prints capture records from all four funnels —
  `t` records are pre-fragmentation sends (link `255`), `r` records carry the
  receiving link's index — each with the WIRE length, the HELD byte count (so a
  >504-byte frame shows `…TRUNCATED` instead of silently short), the wall-clock second
  and the frame hex.
- Capture persists across reboot: after a reflash + reset, `capdump` still returns the
  records written before the reset (seq continuity over the gap in timestamps).
- `heap_used=` peaked at 18,752 / 24,576 across the live runs.

Three hardware lessons this round, all now encoded as comments at the site:

1. **Nothing may allocate before `heap_allocator!` runs.** `cap_init`'s
   `alloc::format!` — the first heap allocation in the boot chain — panicked with
   "memory allocation of 46 bytes failed" because `esp_alloc::heap_allocator!` executes
   later in `main`, after the whole shallow-init chain. `p5!`/`format_args!` prints
   without allocating, so all boot-path logging must stay on it.
2. **`NonReentrantMutex` nesting panics.** `cap_init` held `SD_CARD` while mounting a
   capture `Region` whose I/O goes through `SdGate` → `SD_CARD.with()` again: "lock is
   not reentrant". Check card presence first, mount outside the lock.
3. **`.stack` is the DRAM leftover; the SD statics pushed the boot chain over the
   guard.** `SD_CARD` (with its 512-byte block cache) + `CAP_STAGING` cost ~1.2 KiB of
   `.bss`, `.stack` shrank by exactly that, and the SD-backed restore chain sits deeper
   than the flash one — `node_init`'s 12 KiB `Node` temporary then tripped the stack
   guard on every boot (both builds, plain and CAP). Moving the restore scratch
   (12 × `UiLine` + record buffer, ~3.7 KiB) into statics changed nothing — a zero-sum
   trade, since `.bss` and `.stack` come out of the same segment; the fix was
   `HEAP_BYTES` 26 → 24 KiB (measured peak heap ~20.8 KiB, `heap_used=` in the status
   line watches it) which put `.stack` at 37,792 bytes — above the 36,384 the pre-SD
   build booted with. The flash→card migration also moved off the boot chain to
   `status_loop`'s first tick (`MIGRATE_PENDING`), trimming the deepest point further.

One thing the bench did NOT reproduce this round: a board-to-board noise SESSION (both
boards instead linked to the phone, and each heard the other only relayed through it,
so `dmto`'s XX request had no link to ride). The DM path itself is unchanged by #140
and was proven in earlier sessions; the capture funnels recorded announces and relayed
frames in both directions, which is what #140 adds.

## 6zz-6. The v0.2.0 release image, flashed and verified on both boards (2026-12-16)

The tagged release (`v0.2.0`, commit `e8e3119`) was flashed from the sandbox directly —
the first bench round driven end to end from here (the sandbox has both boards on
`/dev/ttyUSB0`/`/dev/ttyUSB1`; see `AGENTS.md` §2, "verify, never assume"). Method:
`espflash flash --port <p> --flash-size 4mb /tmp/p5-v0.2.0.elf` with the exact ELF the
published `.bin` asset was saved from, then a 30 s raw serial capture (a stdlib
termios+RTS reset reader, `/tmp/mon.py` — espflash's `--monitor` needs a TTY and dies
with "Failed to initialize input reader" under a piped sandbox shell; the flash itself
needs no TTY). Logs: `logs/flash-v020-c2-full.log`, `logs/monitor-v020-c2-raw.log`
(ttyUSB0 = c2, `c0:cd:d6:85:75:9c`), `logs/monitor-v020-c1-raw.log` (ttyUSB1 = c1,
`ec:64:c9:90:f9:28`).

Both boards boot the release image cleanly: `P5 board: mac=… firmware=v0.2.0` (the new
banner naming the release), hw-SHA known-answer test ok, identity/nickname/clock loaded
from the NVS log, `sdtest`-era cards up, msglog restored 12 lines on both, radio up,
c1↔c2 linked (c1 `peripheral0=up(mtu=251)` carrying c2's link, `clock=synced`, healthy
10 s status lines, heap 17,360 / 24,576 B).

**Expected, and the reason sessions/DMs are refused in this build:** both boards' NVS
still holds the public dev-seed identities, and the release build does not set
`ALLOW_DEV_IDENTITY=1` — `P5 nvs: WARNING the loaded identity is a public dev seed …
sessions/DMs will be refused (#23, #66)` fires on both. That is the #23 design working
as intended on a release build. Moving the bench to real identities means erasing the
NVS partition (`esptool.py erase_region 0x9000 0x6000`, the log's identity/group/favourite
records live there — first boot then generates a TRNG identity) — an owner decision,
since it changes both boards' peer IDs and the phone's contact history.

## 6zz-7. The rename: `bydchat` runs on the boards (2026-12-16, #152)

The product rename (`p5` → `bydchat`, #152) was flashed and verified on c2
(ttyUSB0, `c0:cd:d6:85:75:9c`): the banner reads `P5 bydchat` (the log macro keeps its
`p5!` name and `P5 ` prefix — historical continuity with every log line in this file and
the parsing habits around them) and the identity line carries
`board: mac=… nickname="c2" generation=4 firmware=v0.2.0` as before. The `p0` skeleton
bin (formerly `bitchat-cyd`, `main.rs`) is compile-checked, not flashed — it is the same
P0 demo. NVS identities survive the rename build untouched (same records, same log).

## 7. Notes and vendor claims (not yet verified)

- _silkscreen photo, vendor page URL, marketplace listing, forum post…_
