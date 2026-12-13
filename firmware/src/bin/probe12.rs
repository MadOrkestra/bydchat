//! Throwaway P0.5 probe (`probe12`): a **settings matrix** for the white-screen boards.
//!
//! Web search (2026-12-14) on `ESP32-2432S028` white screens: the dual-USB (micro-USB +
//! USB-C, "CYD2USB") revision ships an **ST7789** instead of the ILI9341, wants
//! `TFT_INVERSION_ON` and often `TFT_RGB_ORDER TFT_BGR`, and the backlight may be on
//! GPIO27 instead of GPIO21. SPI mode is also worth crossing off.
//!
//! Each variant fills one distinct colour (8 s), so one glance at the panel names the
//! working combination from this table:
//!   RED     ILI9341 init, SPI mode 0
//!   GREEN   ST7789 init, mode 0, INVON, BGR
//!   BLUE    ST7789 init, mode 3
//!   YELLOW  ILI9341 full init, mode 0
//!   CYAN    ST7789 init with a reset pulse on GPIO4
//!   MAGENTA ST7796 init
//! The backlight is driven on both GPIO21 and GPIO27 throughout, and the touch CS (33),
//! SD CS (5) are parked high so they cannot hold the bus.

#![no_std]
#![no_main]

use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::main;
use esp_hal::peripherals::Peripherals;
use esp_hal::spi::Mode;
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

const RED: u16 = 0xF800;
const GREEN: u16 = 0x07E0;
const BLUE: u16 = 0x001F;
const YELLOW: u16 = 0xFFE0;
const CYAN: u16 = 0x07FF;
const MAGENTA: u16 = 0xF81F;

fn pin(n: u8) -> esp_hal::gpio::AnyPin<'static> {
    unsafe { esp_hal::gpio::AnyPin::steal(n) }
}

fn cmd(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, byte: u8) {
    dc.set_low();
    let _ = spi.write(&[byte]);
}

fn data(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, bytes: &[u8]) {
    dc.set_high();
    let _ = spi.write(bytes);
}

fn init_ili9341_min(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>) {
    cmd(spi, dc, 0x01);
    hold(120);
    cmd(spi, dc, 0x11);
    hold(120);
    cmd(spi, dc, 0x3A);
    data(spi, dc, &[0x55]);
    cmd(spi, dc, 0x36);
    data(spi, dc, &[0x48]);
    cmd(spi, dc, 0x29);
    hold(40);
}

fn init_ili9341_full(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>) {
    cmd(spi, dc, 0x01);
    hold(120);
    cmd(spi, dc, 0xEF);
    data(spi, dc, &[0x03, 0x80, 0x02]);
    cmd(spi, dc, 0xCF);
    data(spi, dc, &[0x00, 0xC1, 0x30]);
    cmd(spi, dc, 0xED);
    data(spi, dc, &[0x64, 0x03, 0x12, 0x81]);
    cmd(spi, dc, 0xE8);
    data(spi, dc, &[0x85, 0x00, 0x78]);
    cmd(spi, dc, 0xCB);
    data(spi, dc, &[0x39, 0x2C, 0x00, 0x34, 0x02]);
    cmd(spi, dc, 0xF7);
    data(spi, dc, &[0x20]);
    cmd(spi, dc, 0xEA);
    data(spi, dc, &[0x00, 0x00]);
    cmd(spi, dc, 0xC0);
    data(spi, dc, &[0x23]);
    cmd(spi, dc, 0xC1);
    data(spi, dc, &[0x10]);
    cmd(spi, dc, 0xC5);
    data(spi, dc, &[0x3E, 0x28]);
    cmd(spi, dc, 0xC7);
    data(spi, dc, &[0x86]);
    cmd(spi, dc, 0x36);
    data(spi, dc, &[0x48]);
    cmd(spi, dc, 0x3A);
    data(spi, dc, &[0x55]);
    cmd(spi, dc, 0xB1);
    data(spi, dc, &[0x00, 0x13]);
    cmd(spi, dc, 0xB6);
    data(spi, dc, &[0x08, 0x82, 0x27]);
    cmd(spi, dc, 0x11);
    hold(120);
    cmd(spi, dc, 0x29);
    hold(40);
}

fn init_st7789(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>) {
    cmd(spi, dc, 0x01);
    hold(150);
    cmd(spi, dc, 0x11);
    hold(120);
    cmd(spi, dc, 0x3A);
    data(spi, dc, &[0x55]);
    cmd(spi, dc, 0x36);
    data(spi, dc, &[0x48]); // MX | BGR
    cmd(spi, dc, 0xB2);
    data(spi, dc, &[0x0C, 0x0C, 0x00, 0x33, 0x33]);
    cmd(spi, dc, 0xB7);
    data(spi, dc, &[0x35]);
    cmd(spi, dc, 0xBB);
    data(spi, dc, &[0x19]);
    cmd(spi, dc, 0xC0);
    data(spi, dc, &[0x2C]);
    cmd(spi, dc, 0xC2);
    data(spi, dc, &[0x01]);
    cmd(spi, dc, 0xC3);
    data(spi, dc, &[0x12]);
    cmd(spi, dc, 0xC4);
    data(spi, dc, &[0x20]);
    cmd(spi, dc, 0xC6);
    data(spi, dc, &[0x0F]);
    cmd(spi, dc, 0xD0);
    data(spi, dc, &[0xA4, 0xA1]);
    cmd(spi, dc, 0xE0);
    data(
        spi,
        dc,
        &[
            0xD0, 0x04, 0x0D, 0x11, 0x13, 0x2B, 0x3F, 0x54, 0x4C, 0x18, 0x0D, 0x0B, 0x1F, 0x23,
        ],
    );
    cmd(spi, dc, 0xE1);
    data(
        spi,
        dc,
        &[
            0xD0, 0x04, 0x0C, 0x11, 0x13, 0x2C, 0x3F, 0x44, 0x51, 0x2F, 0x1F, 0x1F, 0x20, 0x23,
        ],
    );
    cmd(spi, dc, 0x21); // INVON: the dual-USB CYD wants the display inverted
    hold(10);
    cmd(spi, dc, 0x29);
    hold(50);
}

fn init_st7796(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>) {
    cmd(spi, dc, 0x01);
    hold(120);
    cmd(spi, dc, 0xF0);
    data(spi, dc, &[0xC3]);
    cmd(spi, dc, 0xF0);
    data(spi, dc, &[0x96]);
    cmd(spi, dc, 0x36);
    data(spi, dc, &[0x48]);
    cmd(spi, dc, 0x3A);
    data(spi, dc, &[0x55]);
    cmd(spi, dc, 0xB4);
    data(spi, dc, &[0x01]);
    cmd(spi, dc, 0xB7);
    data(spi, dc, &[0xC6]);
    cmd(spi, dc, 0x11);
    hold(120);
    cmd(spi, dc, 0x29);
    hold(40);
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

#[main]
fn main() -> ! {
    let _p = esp_hal::init(esp_hal::Config::default());

    // Backlight on both candidate pins, touch + SD chip selects parked high.
    let mut bl21 = Output::new(pin(21), Level::High, OutputConfig::default());
    bl21.set_high();
    let mut bl27 = Output::new(pin(27), Level::High, OutputConfig::default());
    bl27.set_high();
    let mut tcs = Output::new(pin(33), Level::High, OutputConfig::default());
    tcs.set_high();
    let mut sdcs = Output::new(pin(5), Level::High, OutputConfig::default());
    sdcs.set_high();

    // (label, colour, mode, kind, rst)
    let variants = [
        ("RED ili9341-min mode0", RED, Mode::_0, 0u8, None),
        ("GREEN st7789 mode0 inv-bgr", GREEN, Mode::_0, 1, None),
        ("BLUE st7789 mode3", BLUE, Mode::_3, 1, None),
        ("YELLOW ili9341-full mode0", YELLOW, Mode::_0, 2, None),
        ("CYAN st7789 rst4", CYAN, Mode::_0, 1, Some(4u8)),
        ("MAGENTA st7796", MAGENTA, Mode::_0, 3, None),
    ];

    for (label, colour, mode, kind, rst) in variants {
        unsafe {
            let p = Peripherals::steal();
            if let Some(rst) = rst {
                let mut r = Output::new(pin(rst), Level::Low, OutputConfig::default());
                r.set_low();
                hold(20);
                r.set_high();
                hold(120);
            }
            let mut dc = Output::new(pin(2), Level::Low, OutputConfig::default());
            let mut cs = Output::new(pin(15), Level::High, OutputConfig::default());
            let mut spi = Spi::new(
                p.SPI2,
                SpiConfig::default()
                    .with_frequency(Rate::from_mhz(10))
                    .with_mode(mode),
            )
            .unwrap()
            .with_sck(pin(14))
            .with_mosi(pin(13))
            .with_miso(pin(12));

            cs.set_low();
            match kind {
                0 => init_ili9341_min(&mut spi, &mut dc),
                1 => init_st7789(&mut spi, &mut dc),
                2 => init_ili9341_full(&mut spi, &mut dc),
                _ => init_st7796(&mut spi, &mut dc),
            }
            fill(&mut spi, &mut dc, colour);
            cs.set_high();
            esp_println::println!("PROBE12 {label} done");
        }
        hold(8000);
    }

    esp_println::println!("PROBE12 done");
    loop {
        hold(1000);
    }
}
