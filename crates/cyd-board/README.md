# crates/cyd-board

Board support for the **classic ESP32 CYD on the desk** (the board): the pin map, the
ILI9341-class panel, the 5×7 font, and the XPT2046 resistive touchscreen with the
calibration measured on that panel.

`docs/bringup-log.md` §4b is the authority for the pin numbers; this crate holds them as
constants so code and log cannot drift apart silently. Nothing here is bitchat-specific —
it would drive any 240×320 SPI panel with the same wiring.

| Module | Feature | State |
|---|---|---|
| `pins` | — | the confirmed map: LCD SCLK 14 / MOSI 13 / CS 15 / DC 2 / BL 21 (inferred), touch SCLK 25 / MOSI 32 / MISO 39 / CS 33 / IRQ 36, LED 4. No reset lines on either device |
| `geom` | — | `Rect` with const clipping (the panel takes commands, not writes, so every fill is clipped before it reaches the driver), glyph metrics (5×7, 6×9 advance), `CHUNK_PX = 64`, `fill_run` for building a colour run in a buffer |
| `font` | — | 5×7 ASCII, const-`fn` decoded into glyphs so a lookup costs a match, not a flash read |
| `store` | — | identity persistence in an append-only flash log: `Flash` trait (no `esp-storage` impl yet), `Store` for `NOISE_STATIC` / `SIGNING_SEED` / `NICKNAME`, two 4 KiB sectors, CRC-32/ISO-HDLC, commit-marker last. Host tests supply an in-memory array with real NOR semantics (erase → `0xFF`, write can only clear bits) |
| `touch` | — | `Raw`, rail rejection (`RAIL_MARGIN = 40` on either end — the probe saw x 0…2719 and y 1342…4095 in one window), median of `SAMPLES = 5`, `Calibration` from four tapped anchors, `worst_corner_error`, `approx_distance` |
| `display` | `hardware` | esp-hal SPI + DC/CS: SWRESET, SLPOUT, COLMOD 0x55, MADCTL 0x48, INVOFF, DISPON, then 0x2A/0x2B/0x2C. Chunked fills of 64 px rows: a full 240×320 16-bit framebuffer is 153.6 KB and this board has no PSRAM |
| `xpt2046` | `hardware` | SPI3 device: `CMD_X = 0xD0`, `CMD_Y = 0x90`, dummy clock, discard the first conversion, `pressed()` off PENIRQ, `read_panel()` = raw → median → calibration |

## Identity persistence is an append-only log

`store` keeps the two secrets and the nickname in flash without an allocator and without a
key-value store. Each write appends a record — `key u8 | len u8 | seq u32 | commit 0xA5 |
payload | crc32 u32` — and the commit byte is programmed *last*, so a power failure leaves a
record that fails its check instead of one that looks valid. The log spans two 4 KiB sectors;
when the active one fills, the live records are staged in RAM (at most 96 bytes), the other
sector is erased and they are rewritten there with fresh sequence numbers. Mounting takes the
newest record per key across both sectors, so an interrupted compaction is extra history, not
a lost key. The full argument, including the one window two sectors cannot close, is the
module documentation in `src/store.rs`.

The flash implementation over `esp-storage` is not written yet: it needs the partition table
and `esp-hal`, and it is one small `impl`. Until then the board has no way to persist its
identity, and `docs/STATUS.md` §5 keeps that as open work.

## The calibration is measured, not derived

Two runs on the board (2026-12-12) agree within ~90 raw counts:

```text
x_min=549 x_max=3519 y_min=495 y_max=3390  x_at=(216,24) y_at=(24,296)
swap=false invert_x=true invert_y=false
```

Two properties of that line are load-bearing, and both were bugs first:

- **The taps are anchors, not panel edges.** A tap aimed at pixel `(24,24)` must map to
  `(24,24)`, so the transform interpolates `x_min → x_at_min` … `x_max → x_at_max`.
  Treating the inset crosshairs as the panel's corners compressed the mapping and produced
  a systematic ~24 px inward error at every corner (32 px worst). Test:
  `board_c_measured_taps_land_within_ten_pixels`.
- **Raw x counts down to the right** (`x_min` is the *right* corner), which is what
  `invert_x` means here. `swap` is `false`: the controller's X axis is the panel's X axis.

Accuracy achieved with it: 12/12 taps on a 3×4 grid of 64 px buttons, worst offset from a
button centre 13 px. That is the criterion that matters — the controller resolves ~1/15 of
a pixel (15.3 counts/px horizontally, 11.1 vertically), so the fingertip is the only real
error source. Freehand drawing looks bad on this panel and always will; it is not a metric
worth optimising.

## Tests

`cargo +stable test -p cyd-board --target <host>`. **38 host tests** as of 2026-12-13; the
`hardware` feature is off for them, so `display`/`xpt2046` are not compiled and the tests
cover what they touch: geometry and clipping, big-endian RGB565 in `fill_run`, the
glyph table, rail rejection, the median's order independence and rail tolerance, the
measured calibration mapping its own taps within 10 px, swapped/inverted axis detection,
mis-aimed passes rejected by their own check, out-of-span readings clamped rather
than wrapped, and — in `store` — round trips per key across a remount, newest-wins,
tombstones for every key surviving a reboot and a compaction, a bad CRC skipped back to the
older good copy, a record that rots after mount reported corrupt, a torn record ignored (both
a missing commit marker and a lone key byte), compaction at the 256-byte minimum and at the
real 4 KiB geometry, a rejected wrong-length payload, region-too-small, a failing device
surfacing `Error::Flash` at each operation, a compaction cut in half leaving a usable store,
an interrupted compaction resolved per key, and the CRC's catalogue check value.

The hardware halves are only proven by flashing: P1 for the panel (colour order, MADCTL,
font legibility) and P2 for touch (calibration, 12/12 buttons).
