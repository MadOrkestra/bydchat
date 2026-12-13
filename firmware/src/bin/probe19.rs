//! Throwaway P0.5 probe (`probe19`): the **CYD2USB** configuration, transcribed exactly.
//!
//! Sources read 2026-12-14:
//!   - witnessmenow/ESP32-Cheap-Yellow-Display `DisplayConfig/CYD2USB/User_Setup.h`:
//!     `ST7789_DRIVER`, `TFT_RGB_ORDER TFT_BGR`, `TFT_INVERSION_OFF`, BL 21, MISO 12,
//!     MOSI 13, SCLK 14, CS 15, DC 2, RST -1, HSPI.
//!   - its decision tree: 2.8" + resistive touch + dual USB (not micro-USB-only) =
//!     "CYD, but CYD2USB flavor" — which is what these boards are.
//!   - Bodmer/TFT_eSPI `TFT_Drivers/ST7789_Init.h` + `ST7789_Defines.h` for the sequence.
//!
//! Differences from the ST7789 attempt in `probe7`/`probe12` (both white): the earlier one
//! used MADCTL 0x48 (MX|BGR), `0xB9`-style RAMCTRL by omission, inverted gamma lengths and
//! **inversion ON**. This one sends MADCTL 0x08 (BGR only), RAMCTRL 0xB0 = 00 E0, the
//! documented gamma tables, INVON followed by INVOFF, and explicit CASET/RASET.
//!
//! Colours: RED 8 s, GREEN 8 s, BLUE 8 s, WHITE 5 s, then MAGENTA/RED cycling.

#![no_std]
#![no_main]

use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::main;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::{Duration, Instant, Rate};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("PROBE19 panic: {info}");
    loop {}
}

fn hold(ms: u32) {
    let start = Instant::now();
    let want = Duration::from_millis(ms as u64);
    while start.elapsed() < want {}
}

const PANEL_W: u16 = 240;
const PANEL_H: u16 = 320;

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

/// TFT_eSPI's `ST7789_Init.h`, first branch, with CYD2USB's BGR / inversion-off settings.
fn init_cyd2usb(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>) {
    // The reference sequence paints red before anything else; keep that.
    fill(spi, dc, 0xF800);

    cmd(spi, dc, 0x11); // SLPOUT
    hold(120);
    cmd(spi, dc, 0x13); // NORON
    cmd(spi, dc, 0x36); // MADCTL: BGR only (TFT_RGB_ORDER TFT_BGR, no mirror)
    data(spi, dc, &[0x08]);
    cmd(spi, dc, 0xB6); // display function
    data(spi, dc, &[0x0A, 0x82]);
    cmd(spi, dc, 0xB0); // RAMCTRL
    data(spi, dc, &[0x00, 0xE0]);
    cmd(spi, dc, 0x3A); // COLMOD: 16 bit
    data(spi, dc, &[0x55]);
    hold(10);
    cmd(spi, dc, 0xB2); // PORCTRL
    data(spi, dc, &[0x0C, 0x0C, 0x00, 0x33, 0x33]);
    cmd(spi, dc, 0xB7); // GCTRL
    data(spi, dc, &[0x35]);
    cmd(spi, dc, 0xBB); // VCOMS
    data(spi, dc, &[0x28]);
    cmd(spi, dc, 0xC0); // LCMCTRL
    data(spi, dc, &[0x0C]);
    cmd(spi, dc, 0xC2); // VDVVRHEN
    data(spi, dc, &[0x01, 0xFF]);
    cmd(spi, dc, 0xC3); // VRHS
    data(spi, dc, &[0x10]);
    cmd(spi, dc, 0xC4); // VDVSET
    data(spi, dc, &[0x20]);
    cmd(spi, dc, 0xC6); // FRCTR2
    data(spi, dc, &[0x0F]);
    cmd(spi, dc, 0xD0); // PWCTRL1
    data(spi, dc, &[0xA4, 0xA1]);
    cmd(spi, dc, 0xE0); // positive gamma
    data(
        spi,
        dc,
        &[
            0xD0, 0x00, 0x02, 0x07, 0x0A, 0x28, 0x32, 0x44, 0x42, 0x06, 0x0E, 0x12, 0x14, 0x17,
        ],
    );
    cmd(spi, dc, 0xE1); // negative gamma
    data(
        spi,
        dc,
        &[
            0xD0, 0x00, 0x02, 0x07, 0x0A, 0x28, 0x31, 0x54, 0x47, 0x0E, 0x1C, 0x17, 0x1B, 0x1E,
        ],
    );
    cmd(spi, dc, 0x21); // INVON, then INVOFF: the config asks for inversion off
    cmd(spi, dc, 0x20);
    cmd(spi, dc, 0x2A); // CASET 0..239
    data(spi, dc, &[0x00, 0x00, 0x00, 0xEF]);
    cmd(spi, dc, 0x2B); // RASET 0..319
    data(spi, dc, &[0x00, 0x00, 0x01, 0x3F]);
    hold(120);
    cmd(spi, dc, 0x29); // DISPON
    hold(120);
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());

    let mut bl = Output::new(p.GPIO21, Level::High, OutputConfig::default());
    bl.set_high();

    let mut dc = Output::new(p.GPIO2, Level::Low, OutputConfig::default());
    let mut cs = Output::new(p.GPIO15, Level::High, OutputConfig::default());
    // HSPI (SPI2) at a conservative 10 MHz — the CYD2USB config uses 55 MHz, but a slow
    // clock cannot be the reason a panel stays blank.
    let mut spi = Spi::new(
        p.SPI2,
        SpiConfig::default().with_frequency(Rate::from_mhz(10)),
    )
    .unwrap()
    .with_sck(p.GPIO14)
    .with_mosi(p.GPIO13);

    esp_println::println!("PROBE19 CYD2USB ST7789 init starting");

    cs.set_low();
    init_cyd2usb(&mut spi, &mut dc);
    cs.set_high();

    for (label, colour, secs) in [
        ("RED", 0xF800u16, 8u32),
        ("GREEN", 0x07E0, 8),
        ("BLUE", 0x001F, 8),
        ("WHITE", 0xFFFF, 5),
    ] {
        cs.set_low();
        fill(&mut spi, &mut dc, colour);
        cs.set_high();
        esp_println::println!("PROBE19 filled {label}");
        hold(secs * 1000);
    }

    cs.set_low();
    loop {
        fill(&mut spi, &mut dc, 0xF81F);
        hold(2000);
        fill(&mut spi, &mut dc, 0xF800);
        hold(2000);
    }
}
