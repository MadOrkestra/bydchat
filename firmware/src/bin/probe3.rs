//! Throwaway P0.5 sweep (`probe3`): find the display wiring on a board whose panel
//! stays white even though the backlight works (2026-12-14, the green and black cases).
//!
//! Trick that makes this observable **without** the serial log: every candidate pin
//! set fills the panel with a DIFFERENT colour and then moves on. A wrong candidate
//! writes into the void; the right one paints the screen and that last colour stays.
//! The human reads one colour off the panel, and the log maps it back to a pin set.
//!
//! Peripherals are `steal()`ed per candidate on purpose: this binary is a one-shot
//! throwaway, never linked into a shipping image, and re-creating SPI2 on new pins
//! needs the peripheral back.

#![no_std]
#![no_main]

use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::main;
use esp_hal::peripherals::Peripherals;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::{Duration, Instant, Rate};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}

fn hold(ms: u32) {
    let start = Instant::now();
    let want = Duration::from_millis(ms as u64);
    while start.elapsed() < want {}
}

const PANEL_W: u16 = 240;
const PANEL_H: u16 = 320;

/// One candidate wiring: `rst` is an optional GPIO driven HIGH before init (a panel
/// held in reset shows exactly the white this sweep is chasing).
struct Cand {
    color: &'static str,
    rgb565: u16,
    sclk: u8,
    mosi: u8,
    cs: u8,
    dc: u8,
    rst: Option<u8>,
}

const CANDIDATES: &[Cand] = &[
    // The yellow board's confirmed map, as the control: RED.
    Cand {
        color: "RED",
        rgb565: 0xF800,
        sclk: 14,
        mosi: 13,
        cs: 15,
        dc: 2,
        rst: None,
    },
    // Same bus, but release a panel that may be held in reset on GPIO4 / GPIO5.
    Cand {
        color: "GREEN",
        rgb565: 0x07E0,
        sclk: 14,
        mosi: 13,
        cs: 15,
        dc: 2,
        rst: Some(4),
    },
    Cand {
        color: "BLUE",
        rgb565: 0x001F,
        sclk: 14,
        mosi: 13,
        cs: 15,
        dc: 2,
        rst: Some(5),
    },
    // VSPI defaults.
    Cand {
        color: "YELLOW",
        rgb565: 0xFFE0,
        sclk: 18,
        mosi: 23,
        cs: 15,
        dc: 2,
        rst: None,
    },
    Cand {
        color: "CYAN",
        rgb565: 0x07FF,
        sclk: 18,
        mosi: 23,
        cs: 5,
        dc: 4,
        rst: None,
    },
    // DC on 4, CS on 15 (some 2432S024 boards).
    Cand {
        color: "MAGENTA",
        rgb565: 0xF81F,
        sclk: 14,
        mosi: 13,
        cs: 15,
        dc: 4,
        rst: None,
    },
];

fn cmd(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, byte: u8) {
    dc.set_low();
    let _ = spi.write(&[byte]);
}

fn data(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, bytes: &[u8]) {
    dc.set_high();
    let _ = spi.write(bytes);
}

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

/// Generic ILI9341/ST7789 init. `inverted` picks INVON/INVOFF.
fn init(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, inverted: bool) {
    hold(20);
    cmd(spi, dc, 0x01);
    hold(120);
    cmd(spi, dc, 0x11);
    hold(120);
    cmd(spi, dc, 0x3A);
    data(spi, dc, &[0x55]);
    hold(10);
    cmd(spi, dc, 0x36);
    data(spi, dc, &[0x48]);
    cmd(spi, dc, if inverted { 0x21 } else { 0x20 });
    hold(10);
    cmd(spi, dc, 0x29);
    hold(40);
}

#[main]
fn main() -> ! {
    let _p = esp_hal::init(esp_hal::Config::default());

    // Light the panel first: both backlight candidates HIGH (the sweep is about the
    // bus, and a dark panel hides every answer).
    let mut bl21 = Output::new(dc_pin(21), Level::High, OutputConfig::default());
    let mut bl27 = Output::new(dc_pin(27), Level::High, OutputConfig::default());
    bl21.set_high();
    bl27.set_high();
    hold(300);

    for (i, c) in CANDIDATES.iter().enumerate() {
        unsafe {
            let p = Peripherals::steal();
            if let Some(rst) = c.rst {
                let mut r = Output::new(rst_pin(rst), Level::High, OutputConfig::default());
                r.set_high();
            }
            let mut dc = Output::new(dc_pin(c.dc), Level::Low, OutputConfig::default());
            let mut cs = Output::new(dc_pin(c.cs), Level::High, OutputConfig::default());
            let mut spi = match Spi::new(
                p.SPI2,
                SpiConfig::default().with_frequency(Rate::from_mhz(10)),
            ) {
                Ok(spi) => spi.with_sck(dc_pin(c.sclk)).with_mosi(dc_pin(c.mosi)),
                Err(_) => continue,
            };
            cs.set_low();
            init(&mut spi, &mut dc, false);
            fill(&mut spi, &mut dc, c.rgb565);
            cs.set_high();
            esp_println::println!(
                "PROBE3 step={i} told-you={} sclk={} mosi={} cs={} dc={} rst={:?}",
                c.color,
                c.sclk,
                c.mosi,
                c.cs,
                c.dc,
                c.rst
            );
        }
        hold(7000);
    }

    esp_println::println!("PROBE3 sweep done — the colour left on the panel names the pin set");
    loop {
        hold(1000);
    }
}

/// GPIO number → pin, for the handful this sweep can use.
fn rst_pin(n: u8) -> esp_hal::gpio::AnyPin<'static> {
    unsafe { esp_hal::gpio::AnyPin::steal(n) }
}
fn dc_pin(n: u8) -> esp_hal::gpio::AnyPin<'static> {
    unsafe { esp_hal::gpio::AnyPin::steal(n) }
}
