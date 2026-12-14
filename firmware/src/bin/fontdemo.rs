//! Font sheet (`fontdemo`): eight candidate bitmap fonts, each rendering the same sample
//! text at its natural size, so one can be chosen by eye on the real glass.
//!
//! Why: the P7 UI is now on proportional U8g2 fonts, and "which face" is a judgement that
//! cannot be made from metrics. Every candidate here is already checked to fit a 14 px log
//! row, so nothing on this sheet is disqualified on geometry — the only question left is
//! which one you want to read.
//!
//! Build for the board in the yellow case as-is, or with `BITCHAT_PANEL=cyd2usb` for the
//! black/green CYD2USB units.

#![no_std]
#![no_main]

use cyd_board::display::{Config as DisplayConfig, Display};
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle as EgRect};
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::main;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::Rate;
use u8g2_fonts::FontRenderer;
use u8g2_fonts::fonts::*;
use u8g2_fonts::types::{FontColor, VerticalPosition};

esp_bootloader_esp_idf::esp_app_desc!();

const PANEL: cyd_board::display::Panel = match option_env!("BITCHAT_PANEL") {
    Some(v) => {
        if matches!(v.as_bytes(), b"cyd2usb" | b"CYD2USB") {
            cyd_board::display::Panel::Cyd2Usb
        } else {
            cyd_board::display::Panel::Ili9341
        }
    }
    None => cyd_board::display::Panel::Ili9341,
};

const BG: Rgb565 = Rgb565::new(1, 3, 2);
const HEADER: Rgb565 = Rgb565::new(2, 6, 5);
const FG: Rgb565 = Rgb565::new(26, 52, 27);
const DIM: Rgb565 = Rgb565::new(12, 26, 13);

/// One row of the sheet: the sample text plus the name of the entry, both in the candidate
/// font so the name doubles as a specimen.
macro_rules! row {
    ($d:expr, $y:expr, $n:expr, $font:path, $name:expr) => {{
        let r = FontRenderer::<&'static [u8]>::new::<$font>();
        r.render(
            $name,
            Point::new(2, $y + 11),
            VerticalPosition::Baseline,
            FontColor::Transparent(DIM),
            $d,
        )
        .ok();
        r.render(
            "hello mesh 123",
            Point::new(2, $y + 24),
            VerticalPosition::Baseline,
            FontColor::Transparent(FG),
            $d,
        )
        .ok();
        esp_println::println!("sheet {} {}: {}", $n, $name, core::stringify!($font));
    }};
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("sheet panic: {info}");
    loop {}
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let _bl = Output::new(p.GPIO21, Level::High, OutputConfig::default());
    let dc = Output::new(p.GPIO2, Level::Low, OutputConfig::default());
    let cs = Output::new(p.GPIO15, Level::High, OutputConfig::default());
    let lcd_spi = Spi::new(
        p.SPI2,
        SpiConfig::default().with_frequency(Rate::from_hz(cyd_board::display::BUS_HZ)),
    )
    .expect("display spi")
    .with_sck(p.GPIO14)
    .with_mosi(p.GPIO13);
    let mut display = Display::new(lcd_spi, dc, cs);
    display.init(&DisplayConfig {
        panel: PANEL,
        ..DisplayConfig::default()
    });

    EgRect::new(Point::zero(), Size::new(240, 320))
        .into_styled(PrimitiveStyle::with_fill(BG))
        .draw(&mut display)
        .ok();
    EgRect::new(Point::zero(), Size::new(240, 20))
        .into_styled(PrimitiveStyle::with_fill(HEADER))
        .draw(&mut display)
        .ok();
    FontRenderer::<&'static [u8]>::new::<u8g2_font_helvB10_tf>()
        .render(
            "FONT SHEET 1-8",
            Point::new(4, 15),
            VerticalPosition::Baseline,
            FontColor::Transparent(FG),
            &mut display,
        )
        .ok();

    // Each row: the entry's name (top) and the same sample sentence (below), in that font.
    row!(
        &mut display,
        22,
        1,
        u8g2_font_helvR08_tf,
        "1 helvR08 regular"
    );
    row!(&mut display, 58, 2, u8g2_font_ncenR08_tf, "2 ncenR08 serif");
    row!(
        &mut display,
        94,
        3,
        u8g2_font_ncenB08_tf,
        "3 ncenB08 serif bold"
    );
    row!(
        &mut display,
        130,
        4,
        u8g2_font_lucasfont_alternate_tf,
        "4 lucasfont pixel"
    );
    row!(
        &mut display,
        166,
        5,
        u8g2_font_pixelpoiiz_tr,
        "5 pixelpoiiz"
    );
    row!(
        &mut display,
        202,
        6,
        u8g2_font_boutique_bitmap_9x9_tf,
        "6 boutique 9x9"
    );
    row!(
        &mut display,
        238,
        7,
        u8g2_font_mercutio_basic_nbp_tf,
        "7 mercutio"
    );
    row!(
        &mut display,
        274,
        8,
        u8g2_font_8bitclassic_tf,
        "8 8bitclassic"
    );

    esp_println::println!("sheet: drawn");
    // Nothing to do once it is drawn: the sheet is static, so park rather than spin hot.
    loop {
        core::hint::spin_loop();
    }
}
