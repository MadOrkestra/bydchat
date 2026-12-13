# Hardware platform: "ESP32-S3 CYD with touchscreen"

> **Scope note (2026-12-12, extended 2026-12-13): the board this project develops on is a
> *classic* ESP32 CYD, not an S3.** Measured, not assumed — `espflash board-info` reports
> `esp32` (revision v3.1), 4 MB flash, no PSRAM, BLE 4.2, behind a CH340-class USB-serial
> bridge; three identical units exist, A `ec:64:c9:90:f9:28`, B `00:70:07:81:4b:ec`,
> C `6c:c8:40:5c:54:fc`, and **C is the only dev target** while A and B are interop peers
> ([bringup-log.md](../bringup-log.md) §1, 2026-12-12). All three enumerate as
> `/dev/cu.usbserial-21440`, so a port name cannot select a board.
>
> **Still valid:** §1–§2.1 (what "CYD" covers, and the classic-CYD family with its pins and
> its 4 MB/no-PSRAM envelope — now confirmed on the actual hardware), the classic rows of
> §3.3–§3.5, and §10's identification procedure, which was run and produced the confirmed
> map in [bringup-log.md](../bringup-log.md) §4b.
>
> **Not valid for this project:** every ESP32-S3 number — PSRAM sizes and the GPIO33–37
> loss, BLE 5 PHYs, strapping pins 45/46, 16 MB flash, native USB-Serial-JTAG — and §7's
> recommendation, which was written for a purchase and is void now that the boards are on
> the desk. Those sections stay as reference material for an S3 board; no line of the
> firmware uses them. Consequences of the retarget:
> [08-classic-esp32-retarget.md](08-classic-esp32-retarget.md).

Research note for the new open-source project: what "CYD" actually covers, which of those boards are ESP32-S3 (very few are), exact pin maps for the S3 boards that carry a touch panel, and what that implies for a BLE-heavy application.

**The canonical CYD is a classic ESP32 (ESP32-WROOM-32), not an ESP32-S3.** Everything below separates those cases explicitly. Unconfirmed items are marked UNVERIFIED and re-listed in §9.

---

## 1. What "CYD" means

"CYD" = **Cheap Yellow Display**, coined in the README of Brian Lough's (GitHub `witnessmenow`) repository:

> "There is an ESP32 with a built in 320 x 240 2.8" LCD display with a touch screen called the 'ESP32-2432S028R', since this doesn't roll of the tongue, I propose it should be renamed the 'Cheap Yellow Display' or CYD for short. This display is only about $15 delivered" [S1]

The board is made by **Sunton**; the model number is silkscreened in gold on the back of the PCB beside the speaker connector, and that silkscreen is the only reliable identification method [S1][S2]. As of this writing the repo has 4.7k stars, 485 forks, 396 commits, last commit 2026-09-18 [S1].

Why the name stuck:

- **It named a class, not a SKU.** "2432S028" encodes 240x320 / 2.8" and nothing else; "yellow ESP32 screen" is instantly recognisable in listing photos.
- **The repo became the documentation** — TFT_eSPI `User_Setup.h`, pinout page [S2], ESPHome examples, 3D cases, mods, project gallery — and was translated into French, German, Traditional Chinese, Russian, Portuguese and Spanish [S1].
- **Sellers adopted it**: listings now literally say "CYD" (eBay 306989287630, "ESP32-S3 ESP32 S3 Display CYD 2.8 Inch IPS Capacitive Touch Screen 240x320"; pinout UNVERIFIED).

Lough pushes back on over-broad use ("other boards with different sizes displays that look similar but **are not** a CYD"), and keeps a `Variants/` folder for "Yellow PCB with Display type devices that are not a CYD" [S5]. The market ignores that distinction — the root of most buying mistakes.

---

## 2. Family map: what is S3, what has touch

The suffix convention, used consistently in listings and in the most complete board-definition set [S6][S7]:

| Suffix | Touch |
|---|---|
| `R` | Resistive, XPT2046 on SPI |
| `C` | Capacitive (GT911, CST816S, CST820, FT6336 or CST328 depending on board) |
| `N` | No touch panel |

A market convention, not a datasheet guarantee — sellers mislabel, so verify against silkscreen or a vendor wiki.

### 2.1 Classic ESP32 (NOT S3) — the real CYD family

All ESP32-WROOM-32 class: 4 MB flash, **no PSRAM**, BLE 4.2 [S6][S7].

| Part number | Panel | Controller | Touch | Notes |
|---|---|---|---|---|
| **ESP32-2432S028R** | 2.8" 240x320 | ILI9341, SPI (v3 rev: ST7789) | XPT2046 | The CYD; 4x 1.25 mm connectors, CH340 micro-USB [S1][S2][S3] |
| ESP32-2432S028Rv2 | 2.8" 240x320 | ILI9341 | XPT2046 | "CYD2USB": adds USB-C; inverted colours; USB-C has **no CC resistors** [S3] |
| ESP32-2432S024R/C/N | 2.4" 240x320 | ILI9341 | XPT2046 / CST820 / none | Micro-USB, audio, discrete RGB LEDs [S7] |
| ESP32-3248S035R/C | 3.5" 320x480 | ST7796 | XPT2046 / GT911 | Popular "big CYD", still classic ESP32 [S7] |
| Guition JC2432W328C | 2.8" 240x320 | ST7789 | CST816S | Same footprint, different vendor, classic ESP32 [S6] |

Key data point: **in the exact CYD form factor (2.8", 240x320, ~$15, yellow PCB, 4x Molex PicoBlade connectors), every well-documented board is a classic ESP32 with 4 MB flash and no PSRAM** [S1][S6][S7]. Confirmed on the unit on the desk: `espflash board-info` says `esp32` rev v3.1, 4 MB flash, **no PSRAM line**, BLE 4.2, bridge-chip serial port ([bringup-log.md](../bringup-log.md) §1, 2026-12-12) — so the "CYD" label in a listing is a bet on this row, and it was the right bet.

### 2.2 ESP32-S3 boards with an integrated touch panel

These are where "ESP32-S3 CYD with touchscreen" actually lives — 16 MB flash / 8 MB PSRAM designs with capacitive touch, often battery charging, codec and IMU.

| Board (vendor) | Panel | Controller | Touch | Flash/PSRAM | Notes |
|---|---|---|---|---|---|
| **LCDWiki ES3C28P / ES3N28P** | 2.8" 240x320 IPS | ILI9341V, SPI | FT6336G, I2C 0x38 | 16/8 OPI | Closest to an "S3 CYD": 50x86 mm, 1.25 mm UART/I2C/speaker/battery, mic, RGB LED, TP4054 charger [S9] |
| **Freenove FNK0104B** (N = 3.5" ST77922 QSPI, S = 4.0" ST7796) | 2.8" 240x320 | ILI9341, SPI | FT6336U | 16/8 (UNVERIFIED) | Same map as ES3C28P; ES8311 codec, speaker, WS2812 [S10] |
| **Waveshare ESP32-S3-Touch-LCD-2.8** | 2.8" 240x320 | ST7789, SPI | CST328, I2C 0x1A | 16/8 | ESP32-S3R8, PCM5101 DAC, QMI8658 IMU, PCF85063 RTC, IPEX option, 73.06x50.54 mm [S8] |
| Sunton ESP32-1732S019C | 1.9" 170x320 | ST7789, SPI | GT911 | 16/8 | Smallest S3 Sunton [S6] |
| Sunton ESP32-4827S043C | 4.3" 480x272 | ST7262, **16-bit RGB** | GT911 | 16/8 | Framebuffer in PSRAM [S6] |
| Sunton ESP32-8048S043C / 050C / 070C | 4.3"/5"/7" 800x480 | ST7262, RGB | GT911 | 16/8 | The "smart panel" family [S6][S7] |
| Sunton ESP32-4848S040C (IY1/IY3) | 4.0" 480x480 | ST7701, RGB + 3-wire SPI | GT911 | 16/8 | Relay variants [S6] |
| Guition JC3248W535 | 3.5" 320x480 | AXS15231B, **QSPI** | integrated capacitive (UNVERIFIED) | 16/8 | DC GPIO8, CS GPIO45 [S6] |
| Guition JC4827W543C | 4.3" 480x272 | NV3041A, QSPI | capacitive | **4 MB**/8 | Cheap, but only 4 MB flash [S6] |

Gaps: Elecrow ships a 2.8" **classic ESP32** CrowPanel (resistive) [S21] plus an "Advance" S3 line with no primary 2.8" pin table found — UNVERIFIED. Makerfabs S3 modules not examined. The eBay/AliExpress "ESP32-S3 CYD 2.8 inch" listing is plausibly LCDWiki/Freenove-class hardware but has no primary document.

---

## 3. Subsystem detail for the S3 touch variants

### 3.1 MCU, flash, PSRAM — N4R8 vs N16R8

ESP32-S3-WROOM-1 ordering table (excerpt) [S12]:

| Module | Flash | PSRAM | Ambient rating |
|---|---|---|---|
| N4R8 | 4 MB (Quad SPI) | 8 MB (Octal SPI) | -40 ~ 65 °C |
| N8R8 | 8 MB | 8 MB (Octal SPI) | -40 ~ 65 °C |
| N16R8 | 16 MB | 8 MB (Octal SPI) | -40 ~ 65 °C |
| N8R2 | 8 MB | 2 MB (Quad SPI) | -40 ~ 85 °C |

Consequences: **every `R8` module loses GPIO33–GPIO37** — "pins IO35, IO36, and IO37 are connected to the Octal SPI PSRAM and are not available for other uses" [S12] — so a board routing display or touch to 35/36/37 has quad PSRAM or none. **`R8` parts are rated only to 65 °C ambient** (85 °C only with PSRAM ECC, costing 1/16 of PSRAM) [S12] — the limit that matters in a closed case with a 79 mA backlight. **N4R8 vs N16R8 is only flash size**; with dual-OTA plus fonts and assets 4 MB is not enough, so 16 MB (8 MB minimum) is the pick. Waveshare 2.8 = ESP32-S3**R8** + 16 MB [S8]; ES3C28P = "N16R8", 8 MB OPI PSRAM + 16 MB flash [S9].

### 3.2 Display controllers and buses

- **ILI9341 / ST7789, 240x320, 4-wire SPI**, ~40 MHz (classic CYD runs 55 MHz). Full frame = 153,600 B → ~31 ms at 40 MHz, i.e. 15–25 fps full-screen. ILI9341 here needs inversion + BGR, ST7789 inversion off and no useful MISO [S3][S10]; **ST7796** covers 320x480 SPI (Sunton 3248S035).
- **QSPI** — AXS15231B (JC3248W535), ST77922 (FNK0104N): 4 lanes, ~40 MHz, ~4x SPI bandwidth without RGB's pin cost.
- **16-bit RGB parallel** — ST7262 (4827S043/8048S043/050/070), ST7701 (4848S040): 12.5 MHz PCLK, DE/HSYNC/VSYNC/PCLK on GPIO40/39/41/42; an 800x480 framebuffer is 750 KB in PSRAM [S6][S7].

### 3.3 Touch controllers

| Controller | Type | Bus | Address | Pins on S3 boards |
|---|---|---|---|---|
| XPT2046 | resistive | SPI 2 MHz | n/a | classic CYD: CLK 25, MOSI 32, MISO 39, CS 33, IRQ 36 [S2] — **confirmed unchanged on board C** |
| FT6336G/U (FT6236-compatible) | capacitive, 1–2 pt | I2C 400 kHz | 0x38 | SDA 16, SCL 15, RST 18, INT 17 [S9][S10] |
| CST328 | capacitive, 5 pt | I2C 400 kHz | 0x1A | SDA 1, SCL 3, RST 2, INT 4 [S8][S6] |
| CST816S | capacitive | I2C | 0x15 | JC2432W328C [S6] |
| GT911 | capacitive, 5 pt | I2C 400 kHz | 0x5D (0x14 alt) | SDA 19, SCL 20, RST 38, INT 18 on 4827S043C/8048S043C [S6] |

XPT2046 is the biggest porting tax in CYD-land: per-unit calibration, no multi-touch, and on the classic CYD a **third** SPI bus, because display (HSPI), SD (VSPI) and touch cannot share one [S4]. All three taxes were paid on the board on the desk: XPT2046 confirmed on its own SPI controller (SPI3) with SCLK 25 / MOSI 32 / MISO 39 / CS 33 / PENIRQ 36 and no reset line, per-unit calibration measured (x 549…3519 counting *down* to the right, y 495…3390), and the resulting driver is `crates/cyd-board/src/{xpt2046,touch}.rs` — 23 host tests in that crate, 12/12 buttons on a 3×4 grid of 64 px targets ([bringup-log.md](../bringup-log.md) §3, 2026-12-12).

### 3.4 Audio

- **Classic CYD**: no codec — GPIO26 drives an onboard amp from the ESP32's internal 8-bit DAC (`i2s_set_dac_mode(I2S_DAC_CHANNEL_LEFT_EN)`), 2-pin speaker connector; a documented gain mod fixes poor stock audio [S2].
- **ES3C28P / FNK0104B**: ES8311 codec + FM8002E amp + MEMS mic; I2S MCLK 4, BCLK 5, LRCK/WS 7, ESP→codec 8, codec→ESP 6, PA enable 1 (active low) [S9][S10].
- **Waveshare 2.8**: PCM5101 I2S DAC + amp, BCK 48, LRCK 38, DIN 47 per the wiki [S8]; the board file disagrees (`I2S_BCK=18`, plus PDM pins 15/46) [S6] — see §9.

### 3.5 USB, LEDs, SD, buttons, free GPIO

- **USB**: classic CYD = **CH340** UART bridge [S3] — confirmed: the board enumerates as `/dev/cu.usbserial-21440` and flashes through it, and all three units share that one port name ([bringup-log.md](../bringup-log.md) §1). S3 boards use **native USB-Serial-JTAG** on GPIO19/20; Waveshare exposes D-/D+ on its header and notes "If the ESP32S3 mainboard only has a USB port, you need to enable USB CDC" [S8]. Board defs ship `ARDUINO_USB_CDC_ON_BOOT=0` [S6], i.e. `Serial` goes to UART0 (GPIO43/44) — the usual "silent serial monitor" trap.
- **RGB LED**: classic CYD uses **three discrete LEDs**, R=4, G=16, B=17, **active low** [S2] — not a WS2812, so "WS2812 on 4/8" guesses are wrong for the CYD. On board C only GPIO4 has been exercised (the P0 heartbeat blinked it at 1 Hz, owner-observed); which of the three channels it is was not recorded, so treat "R=4" as vendor-derived, not measured ([bringup-log.md](../bringup-log.md) §4b). S3 boards use a single addressable LED: **WS2812 on GPIO42** on ES3C28P [S9] and FNK0104B [S10]; GPIO40 on the 3.5" Freenove [S10].
- **microSD**: classic CYD SPI — CS 5, SCK 18, MISO 19, MOSI 23 [S2]. ES3C28P/Freenove **4-bit SDIO** — CLK 38, CMD 40, D0 39, D1 41, D2 48, D3 47 [S9]. Waveshare SPI — CS 21, MOSI 17, SCK 14, MISO 16 [S8]. Sunton RGB — CS 10, MOSI 11, SCK 12, MISO 13 [S6].
- **Buttons**: BOOT on GPIO0, RESET on EN/CHIP_PU on every board examined [S2][S9].
- **Free GPIO is scarce** on S3 boards: ES3C28P brings out IO2, IO3, IO14, IO21 plus UART0 (43/44) and an I2C header shared with the touch panel [S9]; Waveshare 2.8 exposes only IO18 and IO15 (plus 5V/3V3/GND, D±, UART) [S8].

---

## 4. Pinout tables

Classic CYD (ESP32-2432S028R) pins are given inline in §3.3–§3.5; the vendor authority is `PINS.md` [S2], and the authority for *this* board is [bringup-log.md](../bringup-log.md) §4b — that table wins over every vendor document, including the tables below.

### 4.1 S3 reference design, 2.8": LCDWiki ES3C28P vs Freenove FNK0104B

Two vendors, one wiring — the best-documented S3 2.8" target [S9][S10].

| Signal | LCDWiki ES3C28P | Freenove FNK0104B (`FNK0104AB_2P8_240x320_ILI9341`) |
|---|---|---|
| LCD CS / DC / SCK / MOSI / MISO | 10 / 46 / 12 / 11 / 13 | 10 / 46 / 12 / 11 / 13 |
| LCD RST | shared with EN | -1 (board reset) |
| Backlight | 45 | 45 |
| Touch SDA / SCL / RST / INT | 16 / 15 / 18 / 17 | 16 / 15 / 18 / 17 |
| WS2812 | 42 | 42 |
| Battery ADC | 9 | 9 |
| I2S MCLK / BCLK / LRCK / DOUT / DIN | 4 / 5 / 7 / 8 / 6 | 4 / 5 / 7 / 8 / 6 |
| Amp enable | 1 (active low) | via ES8311 path |
| SD (SDIO) CLK / CMD / D0-D3 | 38 / 40 / 39, 41, 48, 47 | SDMMC peripheral |
| Free / header | 2, 3, 14, 21 | — |
| UART0 | 43 TX / 44 RX | 43 / 44 |

Freenove's TFT_eSPI header is labelled `USER_SETUP_INFO "CYD"`: `ILI9341_2_DRIVER`, `TFT_RGB_ORDER TFT_BGR`, `TFT_INVERSION_ON`, `SPI_FREQUENCY 40000000`, `USE_HSPI_PORT` [S10].

### 4.2 Waveshare ESP32-S3-Touch-LCD-2.8 (ST7789 + CST328)

Waveshare wiki [S8]; cross-checked against the `esp32-s3touchlcd2p8` board definition [S6].

| Function | GPIO | Notes |
|---|---|---|
| LCD MOSI / SCLK / CS / DC / RST | 45 / 40 / 42 / 41 / 39 | MOSI sits on strapping pin GPIO45 |
| LCD MISO | — | not connected |
| Backlight | 5 | LEDC/PWM |
| Touch SDA / SCL / RST / INT | 1 / 3 / 2 / 4 | CST328 @ 0x1A |
| microSD CS / MOSI / SCLK / MISO | 21 / 17 / 14 / 16 | SPI |
| I2C bus SCL / SDA | 10 / 11 | QMI8658 @0x6B, PCF85063 @0x51, third device @0x7E |
| IMU INT1 / INT2, RTC INT | 13 / 12, 9 | |
| Audio BCK / LRCK / DIN | 48 / 38 / 47 | PCM5101 |
| Header free IO | 18, 15 | header also carries 5V, 3V3, GND, D-(19), D+(20), TXD(43), RXD(44) |

### 4.3 Sunton ESP32-8048S043C (4.3" 800x480 RGB + GT911)

From the board JSON [S6], consumed by `esp32-smartdisplay` [S7].

| Function | GPIO |
|---|---|
| RGB HSYNC / VSYNC / DE / PCLK | 39 / 41 / 40 / 42 |
| R0..R4 | 8, 3, 46, 9, 1 |
| G0..G5 | 5, 6, 7, 15, 16, 4 |
| B0..B4 | 45, 48, 47, 21, 14 |
| Backlight | 2 |
| GT911 SDA / SCL / RST / INT | 19 / 20 / 38 / 18 (0x5D) |
| SD CS / MOSI / SCK / MISO | 10 / 11 / 12 / 13 |

Siblings reuse the map: 4827S043C is 480x272 with identical sync/data/touch pins; 1732S019C is a 170x320 ST7789 (MOSI 13, SCK 12, CS 10, DC 11, RST 1, BL 14; GT911 SDA 9 / SCL 46 / RST 3 / INT 8 — touch SCL on strapping pin GPIO46) [S6]. Guition JC3248W535 QSPI: PCLK 47, D0 21, D1 48, D2 40, D3 39, CS 45, DC 8, BL 1 [S6].

---

## 5. Power, thermals, RF, failure modes

**Power budget.** ES3C28P: backlight 79 mA; "only display works" 140 mA; "display + speaker + charging" 560 mA; charge current 290 mA actual (500 mA max, TP4054), 4.24 V saturation [S9]. Waveshare uses an ME6217C33M5G LDO rated 800 mA [S8]. SoC peaks: BLE TX 176 mA @ 0 dBm, 193 mA @ 9 dBm, **335 mA @ 21 dBm**; BLE RX 93 mA; Wi-Fi 11b TX 340 mA @ 21 dBm [S11]. Peak SoC + backlight + a 2 W speaker on a weak USB port is a brownout: budget 5 V/2 A with bulk capacitance.

**PSRAM/framebuffer bandwidth.** RGB boards stream a 750 KB PSRAM framebuffer continuously (12.5 MHz x 16 bit ≈ 200 Mbit/s); SPI boards often place LVGL buffers in PSRAM (`MALLOC_CAP_SPIRAM` [S6]). Both compete with BLE/Wi-Fi for PSRAM and cache, and SPI DMA from PSRAM is slower than from internal SRAM.

**Thermals.** N16R8 is rated -40…65 °C ambient [S12]; a 800x480 panel with backlight in a closed box will exceed that margin. There is an on-die temperature sensor but no RF throttling.

**RF.** ESP32-S3 supports BLE 5 PHYs (1 Mbps / 2 Mbps / Coded 125, 500 kbps), LE Advertising Extensions, multiple advertising sets, simultaneous advertising+scanning, simultaneous central+peripheral connections, -97.5 dBm RX sensitivity @ 1 Mbps, TX up to +20 dBm [S11]. Wi-Fi and BLE share one radio and one antenna, so coexistence is time-division and connection-interval jitter is expected when Wi-Fi runs. Antenna is the module PCB antenna at the board edge (Waveshare adds a selectable IPEX Gen 1) [S8]; keep the display FPC and battery wiring away from it.

**Issues that actually bite:**

- **GPIO45 (VDD_SPI strapping)**: pull it high at reset and the flash rail goes 1.8 V → boot failure. Used as LCD **MOSI** (Waveshare) or **backlight** (ES3C28P/Freenove) [S11][S8][S9].
- **GPIO46 (boot-mode strapping)**: LCD **DC** on ES3C28P/Freenove; touch SCL on 1732S019C [S11][S9][S6].
- **GPIO3 (JTAG-source strapping)**: "no internal pull resistors … must be controlled by the external circuit" — yet ES3C28P exposes IO3 on the header and Waveshare uses it for touch SCL [S11][S9][S8].
- **GPIO33–37** gone with octal PSRAM [S12]; **USB CDC on boot** off in stock defs [S6][S8].
- Classic CYD: three devices on two SPI buses → bit-bang the touch [S4]; "Wrong boot mode (0x13)" → EN cap C4 (C5 on USB-C) 0.1 µF → 1–10 µF [S4]; CYD2USB missing CC resistors + inverted colours [S3]; GT911 defs disable internal I2C pull-ups [S6].

---

## 6. Ecosystem

- **ESPHome** (docs 2026.11.3) covers every controller here — `ili9xxx`/`st7789v`/`st7796`/`st7701s`, `xpt2046`, `gt911`, `cst328`, `cst816`, `lvgl`, plus `psram:` octal and `execute_from_psram` (code keeps running while flash is written during OTA) [S13]. Ready YAML for the classic CYD is in [S1].
- **Tasmota**: `tasmota32-lvgl` plus a published CYD template (backlight 21, buzzer 26, LDR 34, touch CS 33) [S14]. **openHASP** supports the Sunton S3 panels (8048S0xx, 4848S040) [S15][S16].
- **PlatformIO**: `platformio-espressif32-sunton` gives JSON board definitions (pins, PSRAM mode, LVGL buffers, touch config) for ~38 boards — the most useful machine-readable source here [S6]; `esp32-smartdisplay` wraps `esp_lcd`/LVGL on top [S7].
- **TFT_eSPI**: per-board `User_Setup` headers for the 2.8" S3 map in [S10], classic ones in [S1][S3]; **Arduino_GFX** covers the same panel classes [S19].
- **LVGL**: v8.4 pinned in Freenove's package [S10], v9 targeted by `esp_lvgl_port` [S20]; on RGB boards partial-render mode is the difference between usable and not.
- **Existing firmware**: `PROJECTS.md` lists 100+ CYD projects [S1]; Bruce firmware has an FNK0104B port — a second opinion on that pin map [S18].

---

## 7. Porting implications for a BLE-heavy app

> **This section is a purchase analysis and is void for this project (2026-12-12): the
> boards are already on the desk and the owner decided to develop for the classic ESP32 CYD
> only** ([08-classic-esp32-retarget.md](08-classic-esp32-retarget.md) §0). It is kept
> because the reasoning about bus choice, PSRAM and coexistence is still the reference for
> what a next-hardware decision would have to weigh — and because it is the clearest
> statement of why the classic CYD looked like the wrong board before it was identified as
> the right one.

**What matters, in order:** SRAM/PSRAM headroom so BLE buffers never fight LVGL; touch that needs neither calibration nor bit-banging; a display bus that doesn't monopolise DMA/PSRAM; flash for dual-OTA; strapping behaviour that still boots with a battery attached.

**Viable:**

- **SPI 240x320 + I2C capacitive touch** (Waveshare 2.8, LCDWiki ES3C28P, Freenove FNK0104B): ~150 KB/frame, ~20 ms at 40 MHz, easy to interleave with BLE connection events. The sweet spot.
- **QSPI 320x480** (JC3248W535, FNK0104N) if you need more pixels: 4x bus width for the same pin count.
- **RGB 480x272 / 800x480** (4827S043C, 8048S043C) only if the UI is the product and BLE traffic is light — continuous PSRAM scan-out plus rendering is the worst-case coexistence load.

**Avoid:** unverified "ESP32-S3 CYD" listings (2.8" yellow boards are overwhelmingly classic ESP32: 4 MB flash, no PSRAM, BLE 4.2); XPT2046 resistive boards (no multi-touch, calibration, third SPI bus); 4 MB-flash S3 boards such as JC4827W543C; boards without ≥2 free GPIOs and 5V/3V3/GND.

**Recommended: Waveshare ESP32-S3-Touch-LCD-2.8** — S3R8, 16 MB flash, 8 MB octal PSRAM, ST7789 240x320 @ 40 MHz, CST328 multi-touch at 0x1A with INT+RST, native USB, IPEX option, battery header + charger, QMI8658 IMU, PCF85063 RTC, audio out [S8]. Reasons: vendor publishes a full pin table and schematic; touch is on a bus that doesn't fight the display; octal PSRAM leaves room for LVGL + BLE; GPIO35–37 untouched; a PlatformIO board definition exists [S6].

**Runner-up if the envelope must be CYD-like** (2.8", battery, speaker, mic, 1.25 mm connectors): **LCDWiki ES3C28P or Freenove FNK0104B** — N16R8 [S9], ILI9341 + FT6336G @ 0x38, four free GPIOs, WS2812 on 42, battery ADC on 9, and *two vendors documenting the same pin map*, the strongest correctness signal available here [S9][S10]. Downsides: DC on strapping pin GPIO46, backlight on strapping pin GPIO45, Freenove flash/PSRAM size UNVERIFIED.

**Buying checklist:** photograph the silkscreen part number; confirm the ESP32-S3-**WROOM-1** marking (not just "S3" in the title); confirm `R8` if you need PSRAM; confirm the touch part (FT6336/CST328/GT911 vs XPT2046); confirm 5V/3V3/GND plus ≥2 GPIOs; confirm a schematic or vendor wiki exists; prefer vendors publishing both display and touch pin tables over photo-only listings.

---

## 8. Sources

| # | URL | Supports |
|---|---|---|
| S1 | https://github.com/witnessmenow/ESP32-Cheap-Yellow-Display | Name origin, $15 claim, features, repo stats, translations, PROJECTS.md |
| S2 | https://github.com/witnessmenow/ESP32-Cheap-Yellow-Display/blob/main/PINS.md | Classic CYD pinout |
| S3 | https://github.com/witnessmenow/ESP32-Cheap-Yellow-Display/blob/main/cyd.md | CYD2USB: inverted colours, missing CC resistors; TFT_eSPI pins |
| S4 | https://github.com/witnessmenow/ESP32-Cheap-Yellow-Display/blob/main/TROUBLESHOOTING.md | SPI sharing, C4/C5 EN cap, supply-related flicker |
| S5 | https://github.com/witnessmenow/ESP32-Cheap-Yellow-Display/blob/main/Variants/README.md | "Not a CYD" variants |
| S6 | https://github.com/rzeldent/platformio-espressif32-sunton | Board JSON: pins, PSRAM mode, touch, LVGL buffers, USB CDC flag |
| S7 | https://github.com/rzeldent/esp32-smartdisplay/blob/main/BOARD_MATRIX.md | Family matrix: MCU, driver, touch, flash/PSRAM |
| S8 | https://www.waveshare.com/wiki/ESP32-S3-Touch-LCD-2.8 | 2.8" specs and pin tables, CST328, PCM5101, QMI8658, RTC, USB CDC note |
| S9 | https://www.lcdwiki.com/2.8inch_ESP32-S3_Display | ES3C28P: N16R8, ILI9341V, FT6336G, full pin allocation, current figures |
| S10 | https://github.com/Freenove/Freenove_ESP32_S3_Display | FNK0104 models, TFT_eSPI setups, FT6336U/WS2812/battery/ES8311 pins |
| S11 | https://www.espressif.com/sites/default/files/documentation/esp32-s3_datasheet_en.pdf (v2.2, 2026-03-05) | Strapping, boot mode, VDD_SPI, JTAG source, GPIO33–37, BLE PHY, current, sensitivity |
| S12 | https://www.espressif.com/sites/default/files/documentation/esp32-s3-wroom-1_wroom-1u_datasheet_en.pdf | Ordering codes, octal-PSRAM IO35–37, ambient ratings |
| S13 | https://esphome.io/components/touchscreen/cst328/ ; https://esphome.io/components/esp32/ | ESPHome 2026.11.3, touch/display components, PSRAM octal + `execute_from_psram` |
| S14 | https://templates.blakadder.com/sunton_ESP32-2432S028.html | Tasmota template + `tasmota32-lvgl` |
| S15 | https://www.openhasp.com/0.7.0/hardware/sunton/esp32-8048s0xx/ | openHASP Sunton S3 support |
| S16 | https://github.com/HASwitchPlate/openHASP/blob/master/user_setups/esp32s3/esp32-s3-4848S040.ini | openHASP 4.0" S3 setup |
| S17 | https://github.com/lildev1979/esp32-display-pinouts | Secondary compiled dataset (cross-check only) |
| S18 | https://github.com/chinderdelis/bruce-freenove-fnk0104b | Third-party FNK0104B board support |
| S19 | https://github.com/moononournation/Arduino_GFX | Arduino_GFX panel/databus classes |
| S20 | https://github.com/lvgl/lvgl ; https://github.com/espressif/esp-bsp | LVGL, `esp_lvgl_port` |
| S21 | https://www.elecrow.com/wiki/esp32-display-282727-intelligent-touch-screen-wi-fi26ble-240320-hmi-display.html | Elecrow CrowPanel 2.8" (classic ESP32) |
| S22 | this repository: `docs/bringup-log.md` §1–§4b, §6 (board C, measured 2026-12-12) and `crates/cyd-board/src/pins.rs` | Every statement this document makes about *our* hardware: chip, flash, PSRAM, MACs, port name, LCD/touch pins, touch calibration, LED |

Everything this document asserts about the actual board comes from S22 [S22]; S1–S21 are vendor and
community documents about boards in the same family. Their content was read on 2026-12-12 and every
one of them still resolved when re-checked on 2026-12-13 (HTTP 200 with a browser user agent); their
*contents* have not been re-read since, so a vendor wiki that changed in between would not show up here.

---

## 9. UNVERIFIED / open questions

1. **Freenove FNK0104B flash/PSRAM size** — not stated in the repo; 16 MB/8 MB comes from third-party pages. Check with `esptool flash_id`.
2. **Freenove panel type per batch** — repo header says ILI9341 (BGR, inverted); recent revisions have been reported as ST7789.
3. **Waveshare 2.8 audio pins** — wiki says `I2S_BCK=48`; board file says 18 and lists PDM mic pins 15/46 the wiki omits. Likely a revision difference.
4. **Waveshare 2.8 microphones** — implied by the board file, absent from the wiki's onboard-resource list.
5. **Guition JC3248W535 touch** — community reports integrated capacitive touch; controller, address and INT/RST pins unconfirmed.
6. **"ESP32-S3 CYD 2.8 inch" marketplace listings** (eBay 306989287630, AliExpress 3256807167331410) — no primary pin table found; likely LCDWiki/Freenove-class hardware.
7. **Elecrow CrowPanel "Advance" S3 2.8"** and **Makerfabs S3 modules** — not verified from vendor documents; no pin claims made.
8. **Sunton `ESP32-2432S028C`** (capacitive classic CYD, CST820) — in a secondary dataset [S17] but not [S6]; unconfirmed.
9. **Prices** — only the 2023-era "~$15 delivered" [S1] is sourced; S3 boards cost more but no verified figure is given.

Items 1–9 are about S3 boards and are moot for this project (`08` §0); they stay because
they are the questions a future S3 purchase would have to answer. The open questions about
**this** board are these, and each is also a `_to fill_` row in `docs/bringup-log.md`:

10. **Panel controller** — ILI9341 vs ST7789 is still unresolved: the generic init + INVOFF draws correctly at 240×320 and no ID register was read. Nothing in the port needs the answer; a panel-specific init sequence would.
11. **Backlight pin** — 21 is *inferred* from a two-candidate sweep (21 lit the panel, 27 did not), not observed pin-by-pin. One targeted observation settles it.
12. **LCD MISO** — 12 is assumed from candidate B and never used: the display is write-only in this port, so nothing has verified it.
13. **Board identity paperwork** — silkscreen photo, module marking, PCB dimensions and current draw (steps 1, 2 and 11 of §10.1) were never done; `docs/bringup-log.md` §1 and §5 still carry empty rows for them.

---

## 10. You already own the board: identify it, do not buy

§2.2 ranks boards to *buy*. If the board is already on the desk, the purchase
ranking is irrelevant and the only question is **which reference design yours
matches** — clone sellers ship at least three different panels and four different
touch controllers under the same "ESP32-S3 CYD" label. Identify first, then write
pin constants once. Record everything in `docs/bringup-log.md`.

> **History, so nobody re-runs it from the wrong premise.** The owner described the board
> on 2026-12-12 as a "Sunton `ESP32-2432S028`-style S3 with a 2.8" 240×320 panel"; step 3
> the same day returned `esp32` rev v3.1, 4 MB flash, no PSRAM. So of the two candidate
> wirings pre-filled in `docs/bringup-log.md` §4a, candidate A (the LCDWiki/Freenove S3 map,
> capacitive on I²C) was **ruled out by the chip, not by a pin**, and candidate B (classic
> CYD numbering, resistive XPT2046) is the one that was confirmed electrically. Steps 3–10
> were then run on board C and their output is in `docs/bringup-log.md` §2–§4b and §6.

### 10.1 Procedure (about an hour, no soldering)

| # | Step | Command / method | What it settles |
|---|---|---|---|
| 1 | Photograph the back of the PCB | phone camera, good light | silkscreen model, module marking (`ESP32-S3-WROOM-1-N16R8`, `-N4R2`, `-N8R2`…), bridge chip marking |
| 2 | Measure the PCB and note connectors | ruler | 50×86 mm class (LCDWiki/Freenove style) vs 73×50 mm (Waveshare style) vs 4" square |
| 3 | Read the chip facts | `espflash board-info` | chip variant, flash size, MAC, crystal |
| 4 | Flash ID as a cross-check | `esptool.py --port <port> flash_id` | flash size/`manufacturer` when board-info is ambiguous. `<port>` is `/dev/cu.usbserial-*` or `/dev/ttyUSB0` on a bridge-chip board, `/dev/ttyACM0` only on a native USB-Serial-JTAG part — guessing ACM first is the usual "port not found" |
| 5 | USB topology | `lsusb` on Linux, `system_profiler SPUSBDataType` on macOS, or just the port name | VID `303a` = native USB-Serial-JTAG; `1a86`/`10c4`/`0403` = CH340/CP210x/FTDI bridge (different pins, different reset timing) |
| 6 | PSRAM | boot log line, or `espflash board-info` | `N16R8` = 16 MB flash + 8 MB **octal** PSRAM (loses GPIO33–37) |
| 7 | Which panel | draw a 1-px border in each candidate init (ST7789 → ILI9341 → ST7796); then a red/green/blue test card | controller family, resolution, colour order (RGB/BGR, inverted) |
| 8 | Which touch | press with a fingernail (glass = capacitive, film = resistive) | capacitive → I²C, resistive → SPI/XPT2046 |
| 9 | Touch address | I²C scan on the touch bus | address pins the controller (table below) |
| 10 | Map the pins | continuity from module pad to peripheral, or trial init per candidate pinout | final table in the bring-up log |
| 11 | Power | bench supply or USB meter, screen on + BLE advertising | whether a 5 V/2 A supply is required |

Step 7 is the one people skip and then lose a day to: a wrong controller still
produces *a* picture on some panels, so "it lit up" is not evidence. Correct
colour order and a sharp 1-px border are evidence.

**What the procedure returned on board C, 2026-12-12** (full detail and the owner's pasted
output: `docs/bringup-log.md` §1–§3, §4b, §6):

| Step | Outcome |
|---|---|
| 3 | `esp32` revision v3.1, 40 MHz crystal, **4 MB flash**, WiFi + BT dual core 240 MHz, MAC `6c:c8:40:5c:54:fc` |
| 4 | not run — `board-info` was unambiguous |
| 5 | bridge chip, not native USB: the port is `/dev/cu.usbserial-21440` |
| 6 | **no PSRAM line** → no PSRAM |
| 7 | panel works with the generic init + INVOFF, MADCTL 0x48, colour bars correct at 240×320; **model still unidentified** (no ID register read, not needed) |
| 8 | resistive film — a fingernail tap works and the panel flexes |
| 9 | nothing answered on the I²C candidate buses 16/17 and 22/23 → not a capacitive controller |
| 10 | classic-CYD numbering confirmed: LCD 14/13/15/2, BL 21, XPT2046 on SPI3 at 25/32/39/33 with PENIRQ 36 |
| 11 | not measured ([bringup-log.md](../bringup-log.md) §5 is still empty) |

Steps 1, 2 and 11 — silkscreen photo, PCB dimensions and current draw — are *still open* on
this board even though steps 3–10 are done, which is why §9 below keeps them on the list.

### 10.2 Touch controller → I²C address (capacitive)

| Controller | Typical address | Notes |
|---|---|---|
| FT6x36 (FT6236/FT6336) | `0x38` | most common on LCDWiki/Freenove S3 boards |
| CST816S | `0x15` | single-touch watches/small panels |
| CST820 | `0x15` | 2.8" capacitive CYD clones |
| CST328 | `0x1A` | Waveshare 2.8" |
| GT911 | `0x5D` or `0x14` (INT-strap dependent) | 3.5"/4"/7" panels |

If the scan shows nothing on the touch bus at all, the bus pins are wrong, not
the controller — trace SDA/SCL from the touch FPC connector before suspecting the
chip.

### 10.3 Symptom → likely cause (during identification)

| Symptom | Most likely |
|---|---|
| Whitescreen, backlight on | wrong init sequence (ILI9341 vs ST7789) or wrong DC/CS pin |
| Image but colours swapped (blue↔red) | BGR vs RGB colour order |
| Image inverted / mirrored | MADCTL / panel scan direction |
| Image shifted by a few pixels | wrong offset for the panel window (ST7789 240×320 needs x/y offsets) |
| Touch reports (0,0) always | wrong I²C address or RST never released |
| Touch works but rotated | coordinate transform missing |
| Board resets when the backlight comes on | 5 V supply droop / brownout, not software |
| Boots only with BOOT held | GPIO45/46 strapping pins driven by the panel at boot (backlight/DC) |
| Flash tool cannot connect | bridge-chip UART vs native USB-Serial-JTAG mismatch, or `brltty` holding the port |

### 10.4 Then encode it once

Pin numbers belong in `crates/cyd-board/src/pins.rs` as constants, copied from the verified
table in `docs/bringup-log.md` §4b — that file is annotated "nothing here may be changed
without a new measurement". There is no per-SKU feature flag and will not be one: this
project supports exactly one board (08 §0), so a flag would only invite a second unmeasured
map. The crate's single feature, `hardware`, gates `esp-hal` (display and XPT2046 drivers)
so the pure parts build and test on a host. Never hard-code pins in the UI or mesh code;
never set a pin from a vendor wiki without step 10 of the procedure.

### 10.5 Source note

§10 is procedure, not a datasheet claim: it is written from the vendor pin tables
and board variants in §2–§4 plus the ESP32-S3 strapping/PSRAM constraints in §3.
Where your board disagrees with every published table, the board wins and the
disagreement goes in `docs/bringup-log.md` §7 with a photo.
