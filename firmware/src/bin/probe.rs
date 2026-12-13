//! Phase P0.5 throwaway probe: turn "a Sunton-style CYD" into a pin map.
//!
//! It is a **one-shot scripted sequence**, not a loop: every step prints
//! `PROBE t=<ms> step=N …`, names what it just did, and holds long enough to look at.
//! Run it once, read the steps off the serial log, report them. Nothing here is
//! bitchat and nothing ships: the roadmap deletes it once `docs/bringup-log.md`
//! §2–§4b are filled in.
//!
//! Why one-shot: an earlier looping version alternated inversion passes forever and
//! the human could not tell which pass was on screen. Steps are now fixed, timed and
//! monotonic in time.
//!
//! Answers, in order: backlight pin (dark gaps between candidates), colour order
//! (primaries), controller model (INVON flips white/black — unmistakable), and, when
//! added, touch.
//!
//! Library-free busy-wait on purpose: `esp_hal::delay` is behind esp-hal's
//! `unstable` feature, which this phase does not want to enable. Free DRAM is
//! deliberately not measured: it needs an allocator and belongs with the BLE heap at
//! P3 (docs/research/08 §3).

#![no_std]
#![no_main]

use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
use esp_hal::main;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::{Duration, Instant, Rate};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("PROBE panic: {info}");
    loop {}
}

/// Timestamped line: the human correlates the panel with the log by time, not memory.
macro_rules! plog {
    ($t0:expr, $($arg:tt)*) => {
        esp_println::println!(
            "PROBE t={}ms {}",
            $t0.elapsed().as_millis(),
            format_args!($($arg)*)
        )
    };
}

fn hold(ms: u32) {
    let start = Instant::now();
    let want = Duration::from_millis(ms as u64);
    while start.elapsed() < want {}
}

const PANEL_W: u16 = 240;
const PANEL_H: u16 = 320;

const WHITE: u16 = 0xFFFF;
const BLACK: u16 = 0x0000;
const RED: u16 = 0xF800;
const GREEN: u16 = 0x07E0;
const BLUE: u16 = 0x001F;
const MAGENTA: u16 = 0xF81F;

fn scan(sda: u8, scl: u8, i2c: &mut I2c<'_, esp_hal::Blocking>, t0: Instant) {
    let mut found = 0;
    for addr in 0x08u8..=0x77 {
        let mut scratch = [0u8; 1];
        if i2c.write_read(addr, &[0x00], &mut scratch).is_ok() {
            plog!(t0, "i2c sda={sda} scl={scl} addr=0x{addr:02x} ACK");
            found += 1;
        }
    }
    if found == 0 {
        plog!(t0, "i2c sda={sda} scl={scl} result=no-devices");
    }
}

fn cmd(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, byte: u8) {
    dc.set_low();
    let _ = spi.write(&[byte]);
}

fn data(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, bytes: &[u8]) {
    dc.set_high();
    let _ = spi.write(bytes);
}

/// Fill the whole panel with one RGB565 colour, 120 B at a time (no framebuffer:
/// there is no PSRAM to hold 153,600 B).
fn fill(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, rgb565: u16) {
    let [hi, lo] = rgb565.to_be_bytes();
    let mut chunk = [0u8; 120];
    for px in chunk.as_chunks_mut::<2>().0 {
        px[0] = hi;
        px[1] = lo;
    }

    let (x1, y1) = (PANEL_W - 1, PANEL_H - 1);
    cmd(spi, dc, 0x2A);
    data(spi, dc, &[0, 0, (x1 >> 8) as u8, x1 as u8]);
    cmd(spi, dc, 0x2B);
    data(spi, dc, &[0, 0, (y1 >> 8) as u8, y1 as u8]);
    cmd(spi, dc, 0x2C);

    let total = PANEL_W as u32 * PANEL_H as u32 * 2;
    let mut written = 0;
    while written < total {
        let n = core::cmp::min(chunk.len() as u32, total - written) as usize;
        data(spi, dc, &chunk[..n]);
        written += n as u32;
    }
}

/// Generic init accepted by both ILI9341 and ST7789. `inverted` selects INVON
/// (ST7789-IPS style) or INVOFF (ILI9341 style) — the two are told apart by whether
/// white and black swap.
fn init_panel(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, inverted: bool) {
    hold(20);
    cmd(spi, dc, 0x01); // software reset
    hold(150);
    cmd(spi, dc, 0x11); // sleep out
    hold(150);
    cmd(spi, dc, 0x3A); // pixel format: 16 bit/px
    data(spi, dc, &[0x55]);
    hold(10);
    cmd(spi, dc, 0x36); // MADCTL: MX | BGR
    data(spi, dc, &[0x48]);
    cmd(spi, dc, if inverted { 0x21 } else { 0x20 });
    hold(10);
    cmd(spi, dc, 0x29); // display on
    hold(50);
}

/// XPT2046 is an SPI ADC, not a register device: you clock a control byte and read
/// back two bytes whose top 12 bits are the sample. No chip means the MISO line
/// floats, which shows up as a constant 0x000 or 0xFFF instead of plausible,
/// slightly noisy values.
fn xpt_read(spi: &mut Spi<'_, esp_hal::Blocking>, cs: &mut Output<'_>, cmd: u8) -> u16 {
    let mut buf = [cmd, 0x00, 0x00];
    cs.set_low();
    let _ = spi.transfer(&mut buf);
    cs.set_high();
    (((buf[1] as u16) << 8 | buf[2] as u16) >> 3) & 0x0FFF
}

/// Read one axis `samples` times and return (min, max, last) so a caller can tell
/// "quiet ADC" from "no chip" without trusting a single reading.
fn xpt_axis(
    spi: &mut Spi<'_, esp_hal::Blocking>,
    cs: &mut Output<'_>,
    cmd: u8,
    samples: u32,
    gap_ms: u32,
) -> (u16, u16, u16) {
    let (mut min, mut max, mut last) = (0x0FFFu16, 0u16, 0u16);
    for _ in 0..samples {
        let v = xpt_read(spi, cs, cmd);
        min = min.min(v);
        max = max.max(v);
        last = v;
        hold(gap_ms);
    }
    (min, max, last)
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let t0 = Instant::now();

    esp_println::println!();
    esp_println::println!("PROBE start: one-shot script, classic-CYD pin candidates, this board");
    esp_println::println!(
        "PROBE report: read the step lines off this log and say what the panel did"
    );

    // --- step 0: dark baseline ------------------------------------------------
    // Both backlight candidates low. If the panel still glows now, the backlight is
    // hardwired and no firmware needs to drive it.
    let mut bl21 = Output::new(p.GPIO21, Level::Low, OutputConfig::default());
    let mut bl27 = Output::new(p.GPIO27, Level::Low, OutputConfig::default());
    plog!(
        t0,
        "step=0 both backlight candidates LOW for 5 s - is the panel DARK?"
    );
    hold(5000);

    // --- step 1: GPIO21 as backlight ------------------------------------------
    bl21.set_high();
    plog!(t0, "step=1 GPIO21 HIGH for 5 s - did the panel light up?");
    hold(5000);
    bl21.set_low();
    plog!(t0, "step=1 end GPIO21 LOW - should be dark again");
    hold(3000);

    // --- step 2: GPIO27 as backlight ------------------------------------------
    bl27.set_high();
    plog!(t0, "step=2 GPIO27 HIGH for 5 s - did the panel light up?");
    hold(5000);
    bl27.set_low();
    plog!(t0, "step=2 end GPIO27 LOW");
    hold(2000);

    // --- I²C scan, before the SPI pins are claimed ----------------------------
    {
        let mut i2c = match I2c::new(
            p.I2C0,
            I2cConfig::default().with_frequency(Rate::from_khz(100)),
        ) {
            Ok(bus) => bus,
            Err(e) => {
                plog!(t0, "i2c init failed: {e:?}");
                loop {
                    hold(1000);
                }
            }
        };
        i2c = i2c.with_sda(p.GPIO16).with_scl(p.GPIO17);
        scan(16, 17, &mut i2c, t0);
        let mut i2c2 = match I2c::new(
            p.I2C1,
            I2cConfig::default().with_frequency(Rate::from_khz(100)),
        ) {
            Ok(bus) => bus,
            Err(_) => {
                plog!(t0, "i2c1 unavailable");
                loop {
                    hold(1000);
                }
            }
        };
        i2c2 = i2c2.with_sda(p.GPIO22).with_scl(p.GPIO23);
        scan(22, 23, &mut i2c2, t0);
    }

    // --- from here the panel must be lit to be judged: drive BOTH candidates ---
    bl21.set_high();
    bl27.set_high();

    let mut dc = Output::new(p.GPIO2, Level::Low, OutputConfig::default());
    let mut cs = Output::new(p.GPIO15, Level::High, OutputConfig::default());
    let mut spi = match Spi::new(
        p.SPI2,
        SpiConfig::default().with_frequency(Rate::from_mhz(10)),
    ) {
        Ok(spi) => spi.with_sck(p.GPIO14).with_mosi(p.GPIO13),
        Err(e) => {
            plog!(t0, "spi init failed: {e:?}");
            loop {
                hold(1000);
            }
        }
    };

    // --- step 3: primaries with inversion OFF ---------------------------------
    plog!(
        t0,
        "step=3 init INVON=off, pins sclk=14 mosi=13 cs=15 dc=2; fills follow"
    );
    cs.set_low();
    init_panel(&mut spi, &mut dc, false);

    for (name, colour, secs) in [
        ("WHITE", WHITE, 4u32),
        ("RED", RED, 4),
        ("GREEN", GREEN, 4),
        ("BLUE", BLUE, 4),
        ("BLACK", BLACK, 4),
    ] {
        fill(&mut spi, &mut dc, colour);
        plog!(t0, "step=3 filled {name} for {secs} s (INVON=off)");
        hold(secs * 1000);
    }

    // --- step 4: same colours with inversion ON -------------------------------
    // The comparison is the point: if INVON is a no-op, the controller ignores it;
    // if white and black swap, it is honoured and this tells us which setting looks
    // right (ILI9341-like wants INVOFF, ST7789-IPS wants INVON).
    plog!(
        t0,
        "step=4 re-init INVON=on - watch WHITE and BLACK specifically"
    );
    init_panel(&mut spi, &mut dc, true);
    for (name, colour, secs) in [("WHITE", WHITE, 4u32), ("BLACK", BLACK, 4), ("RED", RED, 4)] {
        fill(&mut spi, &mut dc, colour);
        plog!(t0, "step=4 filled {name} for {secs} s (INVON=on)");
        hold(secs * 1000);
    }
    cs.set_high();

    // --- step=6: XPT2046 presence test on its own SPI -------------------------
    // Candidate B puts resistive touch on VSPI: SCLK 25, MOSI 32, MISO 39, CS 33,
    // PENIRQ 36. It gets its own bus (SPI3), which is what the CYD does too, so the
    // LCD keeps its pins.
    plog!(
        t0,
        "step=6 XPT2046 presence test: spi3 sclk=25 mosi=32 miso=39 cs=33 irq=36"
    );
    let mut t_cs = Output::new(p.GPIO33, Level::High, OutputConfig::default());
    let t_irq = Input::new(p.GPIO36, InputConfig::default().with_pull(Pull::Up));
    let mut t_spi = match Spi::new(
        p.SPI3,
        SpiConfig::default().with_frequency(Rate::from_khz(1000)),
    ) {
        Ok(spi) => spi
            .with_sck(p.GPIO25)
            .with_mosi(p.GPIO32)
            .with_miso(p.GPIO39),
        Err(e) => {
            plog!(t0, "step=6 touch spi init failed: {e:?}");
            loop {
                hold(1000);
            }
        }
    };

    // Baseline without touching: an XPT2046 at rest still returns plausible values,
    // whereas a missing chip returns a constant 0x000 or 0xFFF.
    let (xmin, xmax, xlast) = xpt_axis(&mut t_spi, &mut t_cs, 0xD0, 4, 200);
    let (ymin, ymax, ylast) = xpt_axis(&mut t_spi, &mut t_cs, 0x90, 4, 200);
    plog!(
        t0,
        "step=6 idle x={xlast} (min {xmin} max {xmax}) y={ylast} (min {ymin} max {ymax}) irq={}",
        if t_irq.is_high() { "high" } else { "low" }
    );
    if xlast == 0 && ylast == 0 {
        plog!(
            t0,
            "step=6 verdict=no-response: reads are 0x000, MISO is idle at this wiring"
        );
    } else if xlast == 0x0FFF && ylast == 0x0FFF {
        plog!(
            t0,
            "step=6 verdict=no-response: reads are 0xFFF, MISO floating high"
        );
    } else {
        plog!(
            t0,
            "step=6 verdict=plausible ADC values - pins look right, touch test follows"
        );
    }

    // --- step=7: touch it ----------------------------------------------------
    plog!(
        t0,
        "step=7 TOUCH THE PANEL NOW (move a finger or the stylus) for the next 10 s"
    );
    let (xmin_t, xmax_t, _) = xpt_axis(&mut t_spi, &mut t_cs, 0xD0, 20, 500);
    let (ymin_t, ymax_t, _) = xpt_axis(&mut t_spi, &mut t_cs, 0x90, 20, 500);
    let xspread = xmax_t.saturating_sub(xmin_t);
    let yspread = ymax_t.saturating_sub(ymin_t);
    plog!(
        t0,
        "step=7 while touched: xmin={xmin_t} xmax={xmax_t} spread={xspread}; ymin={ymin_t} ymax={ymax_t} spread={yspread}"
    );
    if xspread > 150 || yspread > 150 {
        plog!(
            t0,
            "step=7 verdict=XPT2046 present: values track the finger (spread {xspread}/{yspread})"
        );
    } else {
        plog!(
            t0,
            "step=7 verdict=no movement: either nothing touched, or this is not the touch bus"
        );
    }

    // --- step=8: PENIRQ line -------------------------------------------------
    // Open-drain, low while pressed. Polling instead of interrupts keeps the probe
    // dependency-free; what matters here is whether the line moves at all.
    plog!(
        t0,
        "step=8 polling PENIRQ GPIO36 with pull-up for 6 s - touch and release it"
    );
    let (mut lows, mut highs) = (0u32, 0u32);
    for _ in 0..600 {
        if t_irq.is_low() {
            lows += 1;
        } else {
            highs += 1;
        }
        hold(10);
    }
    plog!(
        t0,
        "step=8 PENIRQ samples: low={lows} high={highs} -> {}",
        if lows > 0 && highs > 0 {
            "line moves with touch, wiring plausible"
        } else if lows == 600 {
            "stuck low: either held down or not the IRQ pin"
        } else {
            "never low: no touch seen on this pin"
        }
    );

    // --- resting state --------------------------------------------------------
    plog!(
        t0,
        "step=5 done - resting here so the panel can be inspected; RESET to run again"
    );
    plog!(
        t0,
        "report: step0/1/2 = which pin lit the panel; step3 = primaries correct or swapped; step4 = did WHITE/BLACK swap?"
    );
    cs.set_low();
    init_panel(&mut spi, &mut dc, false);
    fill(&mut spi, &mut dc, MAGENTA);
    plog!(t0, "step=5 holding MAGENTA forever");
    loop {
        hold(1000);
    }
}
