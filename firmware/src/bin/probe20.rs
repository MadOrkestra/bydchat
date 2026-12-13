//! Throwaway P0.5 probe (`probe20`): **touch test with visual feedback**.
//!
//! The panel part is settled (CYD2USB ST7789 init, confirmed on hardware 2026-12-14). This
//! probe draws a white dot wherever the finger is, so touch can be judged by eye, and logs
//! the raw XPT2046 values so the calibration can be computed afterwards:
//!
//!   - background black, an 8x8 white marker follows the touch point
//!   - `PROBE20 touch rawx=.. rawy=.. irq=low|high` on every accepted press
//!   - `PROBE20 idle rawx=.. rawy=.. irq=..` every 500 ms while nothing is pressed
//!
//! Pins: XPT2046 on SPI3 — SCLK 25, MOSI 32, MISO 39, CS 33, PENIRQ 36 (bringup-log §3).

#![no_std]
#![no_main]

use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::main;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::{Duration, Instant, Rate};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("PROBE20 panic: {info}");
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

fn rect(
    spi: &mut Spi<'_, esp_hal::Blocking>,
    dc: &mut Output<'_>,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    rgb565: u16,
) {
    let [hi, lo] = rgb565.to_be_bytes();
    let mut chunk = [0u8; 64];
    for px in chunk.as_chunks_mut::<2>().0 {
        px[0] = hi;
        px[1] = lo;
    }
    let (x1, y1) = (x + w - 1, y + h - 1);
    cmd(spi, dc, 0x2A);
    data(
        spi,
        dc,
        &[(x >> 8) as u8, x as u8, (x1 >> 8) as u8, x1 as u8],
    );
    cmd(spi, dc, 0x2B);
    data(
        spi,
        dc,
        &[(y >> 8) as u8, y as u8, (y1 >> 8) as u8, y1 as u8],
    );
    cmd(spi, dc, 0x2C);
    let total = w as u32 * h as u32 * 2;
    let mut written = 0;
    while written < total {
        let n = core::cmp::min(chunk.len() as u32, total - written) as usize;
        data(spi, dc, &chunk[..n]);
        written += n as u32;
    }
}

/// The CYD2USB ST7789 start-up (bringup-log §2).
fn init_cyd2usb(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>) {
    rect(spi, dc, 0, 0, PANEL_W, PANEL_H, 0xF800);
    cmd(spi, dc, 0x11);
    hold(120);
    cmd(spi, dc, 0x13);
    cmd(spi, dc, 0x36);
    data(spi, dc, &[0x08]);
    cmd(spi, dc, 0xB6);
    data(spi, dc, &[0x0A, 0x82]);
    cmd(spi, dc, 0xB0);
    data(spi, dc, &[0x00, 0xE0]);
    cmd(spi, dc, 0x3A);
    data(spi, dc, &[0x55]);
    hold(10);
    cmd(spi, dc, 0xB2);
    data(spi, dc, &[0x0C, 0x0C, 0x00, 0x33, 0x33]);
    cmd(spi, dc, 0xB7);
    data(spi, dc, &[0x35]);
    cmd(spi, dc, 0xBB);
    data(spi, dc, &[0x28]);
    cmd(spi, dc, 0xC0);
    data(spi, dc, &[0x0C]);
    cmd(spi, dc, 0xC2);
    data(spi, dc, &[0x01, 0xFF]);
    cmd(spi, dc, 0xC3);
    data(spi, dc, &[0x10]);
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
            0xD0, 0x00, 0x02, 0x07, 0x0A, 0x28, 0x32, 0x44, 0x42, 0x06, 0x0E, 0x12, 0x14, 0x17,
        ],
    );
    cmd(spi, dc, 0xE1);
    data(
        spi,
        dc,
        &[
            0xD0, 0x00, 0x02, 0x07, 0x0A, 0x28, 0x31, 0x54, 0x47, 0x0E, 0x1C, 0x17, 0x1B, 0x1E,
        ],
    );
    cmd(spi, dc, 0x20);
    cmd(spi, dc, 0x2A);
    data(spi, dc, &[0x00, 0x00, 0x00, 0xEF]);
    cmd(spi, dc, 0x2B);
    data(spi, dc, &[0x00, 0x00, 0x01, 0x3F]);
    hold(120);
    cmd(spi, dc, 0x29);
    hold(120);
}

/// XPT2046 sample: clock a control byte, read two bytes, keep the top 12 bits.
fn xpt(spi: &mut Spi<'_, esp_hal::Blocking>, cs: &mut Output<'_>, command: u8) -> u16 {
    let mut buf = [command, 0x00, 0x00];
    cs.set_low();
    let _ = spi.transfer(&mut buf);
    cs.set_high();
    (((buf[1] as u16) << 8 | buf[2] as u16) >> 3) & 0x0FFF
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());

    let mut bl = Output::new(p.GPIO21, Level::High, OutputConfig::default());
    bl.set_high();

    let mut dc = Output::new(p.GPIO2, Level::Low, OutputConfig::default());
    let mut cs = Output::new(p.GPIO15, Level::High, OutputConfig::default());
    let mut lcd = Spi::new(
        p.SPI2,
        SpiConfig::default().with_frequency(Rate::from_mhz(10)),
    )
    .unwrap()
    .with_sck(p.GPIO14)
    .with_mosi(p.GPIO13);

    cs.set_low();
    init_cyd2usb(&mut lcd, &mut dc);
    rect(&mut lcd, &mut dc, 0, 0, PANEL_W, PANEL_H, 0x0000); // black
    cs.set_high();

    // Touch bus and the pen IRQ.
    let mut t_cs = Output::new(p.GPIO33, Level::High, OutputConfig::default());
    let irq = Input::new(p.GPIO36, InputConfig::default().with_pull(Pull::Up));
    let mut t_spi = Spi::new(
        p.SPI3,
        SpiConfig::default().with_frequency(Rate::from_khz(1000)),
    )
    .unwrap()
    .with_sck(p.GPIO25)
    .with_mosi(p.GPIO32)
    .with_miso(p.GPIO39);

    esp_println::println!("PROBE20 touch test ready — touch the panel");

    let mut tick = 0u32;
    loop {
        // 0xD0 selects X, 0x90 selects Y, both 12-bit, in the XPT2046's own framing.
        let xr = xpt(&mut t_spi, &mut t_cs, 0xD0);
        let yr = xpt(&mut t_spi, &mut t_cs, 0x90);
        let irq_low = irq.is_low();

        // Plausible panel coordinates: neither axis pinned to a rail.
        let touched = irq_low || (xr > 150 && xr < 3950 && yr > 150 && yr < 3950);
        if touched {
            let x = ((xr as u32 * PANEL_W as u32) / 4096) as u16;
            let y = ((yr as u32 * PANEL_H as u32) / 4096) as u16;
            cs.set_low();
            rect(
                &mut lcd,
                &mut dc,
                x.saturating_sub(4),
                y.saturating_sub(4),
                8,
                8,
                0xFFFF,
            );
            cs.set_high();
            esp_println::println!(
                "PROBE20 touch rawx={xr} rawy={yr} irq={} -> ({x},{y})",
                if irq_low { "low" } else { "high" }
            );
        } else if tick.is_multiple_of(10) {
            esp_println::println!(
                "PROBE20 idle rawx={xr} rawy={yr} irq={}",
                if irq_low { "low" } else { "high" }
            );
        }
        tick = tick.wrapping_add(1);
        hold(50);
    }
}
