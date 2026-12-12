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
| Silkscreen / model number | _to fill_ | photo of the back of the PCB |
| Magnetic/where bought, order date | _to fill_ | |
| PCB colour / size (mm) | _to fill_ | ruler |
| MCU module marking | _to fill_ (expect `ESP32-S3-WROOM-1-N16R8` or `-N4`, `-N8R2`, `-N16R8`) | silkscreen on the can |
| Flash size | _to fill_ | `espflash board-info`, `esptool.py flash_id` |
| PSRAM present? size, OPI or QSPI | _to fill_ | boot log line, or `espflash board-info` |
| USB: native USB-Serial-JTAG or bridge chip | _to fill_ (bridge marking: `CH340C`, `CP2102`, `CH343`) | `lsusb -v` VID/PID |
| USB connector type | _to fill_ (USB-C / micro-USB) | |
| Buttons | _to fill_ (BOOT on GPIO0? RESET?) | press + `espflash board-info` |
| Battery header / charger | _to fill_ | |
| Speaker / mic / codec | _to fill_ (e.g. ES8311, PAM8302) | |

## 1b. Known: board family

Confirmed from the owner, 2026-12-12: **Sunton `ESP32-2432S028`-style board with an
ESP32-S3 module, 2.8" 240×320 panel.** That narrows the candidates to two wiring
families; both are listed in §4 and neither is confirmed yet.

Run the probe (roadmap P0.5): `espflash board-info` for flash/PSRAM, `lsusb` for the
USB bridge, then the two candidate pin maps in §4 — the display either initialises
or it does not, and that plus an I²C scan settles it in one session.

Discriminators, cheapest first:

| Question | If yes | If no |
|---|---|---|
| Is the touch panel glass (fingernail taps work)? | capacitive, I²C — candidate A | resistive, XPT2046 on SPI — candidate B |
| Does `lsusb` show VID `303a`? | native USB-Serial-JTAG (S3) | bridge chip; still an S3, just a different reset path |
| Does `espflash board-info` report PSRAM? | `N16R8`-class octal PSRAM, GPIO33–37 unavailable | smaller part; check the module marking |
| Do GPIO 10/46/12/11/13 drive the panel? | candidate A (LCDWiki/Freenove-derived) | try candidate B (classic CYD numbering) |

## 2. Display

| Field | Value | How confirmed |
|---|---|---|
| Panel size / resolution | 2.8" 240×320 (as reported; confirm with a 1-px border test) | drawn test pattern |
| Controller | _to fill_ (ST7789 / ILI9341 / ST7796 / other) | §10 probe result (init sequence that produces correct colours) |
| Bus | _to fill_ (SPI 4-wire / 3-wire / RGB / QSPI) | visual + pin tracing |
| Colour order | _to fill_ (RGB vs BGR, inverted or not) | test pattern |
| Backlight control | _to fill_ (always-on / GPIO n / PWM) | |
| Pin map | see §4 | one row per signal, verified by test |

## 3. Touch

| Field | Value | How confirmed |
|---|---|---|
| Technology | _to fill_ (capacitive glass / resistive film) | touch the panel; resistive needs pressure |
| Controller | _to fill_ (XPT2046 / FT6x36 / CST816S / CST820 / CST328 / GT911) | I²C scan + register read, or SPI probe |
| Address / chip-select | _to fill_ (e.g. 0x38, 0x1A, 0x5D, 0x15) | I²C scan on the touch bus |
| Bus + pins (SDA/SCL/RST/INT or MOSI/MISO/CLK/CS/IRQ) | _to fill_ | |
| Multi-touch | _to fill_ (yes/no, max points) | driver test |
| Coordinate transform | _to fill_ (swap XY? invert X/Y?) | tap four corners, record raw values |

## 4. Pin map: candidates, then the confirmed table

### 4a. Candidates to try (vendor documents, NOT verified on this board)

**Candidate A — LCDWiki ES3C28P / Freenove FNK0104B wiring** (the only S3 2.8"
map published by two independent vendors that agree pin-for-pin): ILI9341 on SPI,
FT6336 capacitive touch on I²C.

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
| LCD SCLK | | |
| LCD MOSI | | |
| LCD MISO | | |
| LCD CS | | |
| LCD DC | | |
| LCD RST | | |
| LCD BL | | |
| Touch SDA / MOSI | | |
| Touch SCL / CLK | | |
| Touch RST | | |
| Touch INT / IRQ | | |
| SD CS / CLK / MOSI / MISO | | |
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
| | P0 | serial log over USB-Serial-JTAG | | |
| | P1 | display init, solid fills | | |
| | P2 | touch coordinates | | |
| | P3 | BLE advertise + connect | | |
| | P4 | codec vs upstream vectors | | |

## 7. Notes and vendor claims (not yet verified)

- _silkscreen photo, vendor page URL, marketplace listing, forum post…_
