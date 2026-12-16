//! Interactive demo of the P7 chat UI (`ui_demo`): the two layouts, the keyboard-as-a-mode,
//! bubbles, tap handling and the redraw strategy, on the real panel, with no radio and no
//! protocol in the way.
//!
//! Why this binary exists: the P7 UI is being rebuilt on `embedded-graphics` and the
//! proportional U8g2 fonts, with all geometry in [`cyd_ui`]. The demo owns no coordinates:
//! it asks [`cyd_ui::Layout`] for every rect and [`cyd_ui::tap`] for every tap, so what is
//! drawn and what is tapped cannot disagree.
//!
//! Two modes, like a phone: the conversation fills the panel until you tap the input line,
//! which raises the keyboard and shrinks the log; tapping the conversation puts it away
//! again. Both layouts tile 320 px, so a mode change is a full repaint (rare, ~300 ms) while
//! typing and sending are regional (a key plus the compose strip).
//!
//! Build for the board in the yellow case as-is, or for the black/green CYD2USB units with
//! `BITCHAT_PANEL=cyd2usb BITCHAT_CAL="x_min,x_max,y_min,y_max"`.

#![no_std]
#![no_main]

use cyd_board::display::{Config as DisplayConfig, Display};
use cyd_board::touch::Calibration;
use cyd_board::xpt2046::Touch;
use cyd_ui::{
    BUBBLE_GAP, BUBBLE_MARGIN, Item, Key, Layout, Screen, Tap, bubble_height, caret_rect,
    dropdown_hit, tap,
};
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::main;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::{Duration, Instant, Rate};

esp_bootloader_esp_idf::esp_app_desc!();

/// Longest line the demo shows.
const LINE: usize = 44;
/// Messages kept per conversation. The chat layout shows the most
/// (`Layout::chat().log_lines()`), so the history keeps that many; each mode draws the tail
/// that fits.
const KEEP: usize = 13;
/// Conversations on this node: the public room, a direct chat and one group.
const ROOMS: usize = 3;
const ROOM_NAME: [&str; ROOMS] = ["#PUBLIC", "@c2", "=mesh-test"];
const ROOM_DETAIL: [&str; ROOMS] = ["3 peers", "direct", "group"];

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

/// Raw touch ranges for this board, `BITCHAT_CAL="x_min,x_max,y_min,y_max"`, as `p2`'s
/// calibration pass prints them. Defaults to the green CYD2USB board measured on 2026-12-14
/// (bringup-log §2).
fn panel_calibration() -> [u16; 4] {
    let text = match option_env!("BITCHAT_CAL") {
        Some(v) => v,
        None => return [608, 3494, 484, 3624],
    };
    let mut out = [0u16; 4];
    let mut n = 0;
    let mut acc: u32 = 0;
    let mut seen_digit = false;
    for b in text.bytes() {
        match b {
            b'0'..=b'9' => {
                acc = acc * 10 + (b - b'0') as u32;
                seen_digit = true;
            }
            b',' | b' ' => {
                if seen_digit && n < 4 {
                    out[n] = acc.min(u16::MAX as u32) as u16;
                    n += 1;
                }
                acc = 0;
                seen_digit = false;
            }
            _ => {}
        }
    }
    if seen_digit && n < 4 {
        out[n] = acc.min(u16::MAX as u32) as u16;
        n += 1;
    }
    if n == 4 { out } else { [608, 3494, 484, 3624] }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("UI panic: {info}");
    loop {}
}

fn hold(ms: u32) {
    let start = Instant::now();
    let want = Duration::from_millis(ms as u64);
    while start.elapsed() < want {}
}

/// A line buffer plus its length: no allocator, and `&str` only where it is drawn.
struct Line {
    buf: [u8; LINE],
    len: usize,
}

impl Line {
    const fn new() -> Self {
        Self {
            buf: [b' '; LINE],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }

    fn clear(&mut self) {
        self.len = 0;
    }

    /// Drop the last character (the backspace button).
    fn pop_back(&mut self) {
        if self.len > 0 {
            self.len -= 1;
        }
    }

    fn push(&mut self, c: char) {
        if self.len < LINE && c.is_ascii() {
            self.buf[self.len] = c as u8;
            self.len += 1;
        }
    }

    fn set(&mut self, text: &str) {
        self.clear();
        for c in text.chars() {
            self.push(c);
        }
    }
}

/// The conversation, oldest first, capped at [`KEEP`] lines.
struct Log {
    lines: [Line; KEEP],
    mine: [bool; KEEP],
    count: usize,
}

impl Log {
    const fn new() -> Self {
        Self {
            lines: [const { Line::new() }; KEEP],
            mine: [false; KEEP],
            count: 0,
        }
    }

    /// Append at the bottom; when full, the oldest line drops off the top.
    fn push(&mut self, text: &str, mine: bool) {
        if self.count == KEEP {
            for i in 1..KEEP {
                self.lines[i - 1] = core::mem::replace(&mut self.lines[i], Line::new());
                self.mine[i - 1] = self.mine[i];
            }
            self.count -= 1;
        }
        self.lines[self.count].set(text);
        self.mine[self.count] = mine;
        self.count += 1;
    }
}

/// The conversations as dropdown rows: name, and a short right-hand detail. The detail is
/// where unread counts and link state will go once the node feeds this screen.
fn items() -> [Item<'static>; ROOMS] {
    let mut out = [Item::new("", ""); ROOMS];
    let mut i = 0;
    while i < ROOMS {
        out[i] = Item::new(ROOM_NAME[i], ROOM_DETAIL[i]);
        i += 1;
    }
    out
}

/// Draw everything for `layout`, with the dropdown over it when `open`. Used at start-up,
/// on a mode change, and whenever the dropdown opens, closes or switches room.
fn paint_all(
    display: &mut Display<'static>,
    layout: &Layout,
    logs: &[Log; ROOMS],
    current: usize,
    compose: &str,
    open: bool,
) {
    Screen::clear(display);
    Screen::draw_header(display, layout, ROOM_NAME[current], None, current != 0);
    let log = &logs[current];
    // The tail that fits the band, top-down in flow position; one message per bubble.
    // The oldest visible message is the first whose slot still fits.
    let mut y = layout.log.y + BUBBLE_MARGIN;
    let mut first = 0usize;
    while first < log.count {
        let next = y + bubble_height(1) + BUBBLE_GAP;
        if next > layout.log.bottom() {
            break;
        }
        y = next;
        first += 1;
    }
    let mut y = layout.log.y + BUBBLE_MARGIN;
    for i in first..log.count {
        let line = log.lines[i].as_str();
        // Every demo message carries its stamp so both placements (ours: left edge,
        // theirs: right edge) are visible on the glass. One message per bubble: the demo
        // log does not wrap.
        Screen::draw_log_message(
            display,
            layout,
            y,
            cyd_ui::LogMessage {
                lines: &[line],
                mine: log.mine[i],
                status: 0,
                ts: "12:34",
                name: "",
            },
        );
        y += bubble_height(1) + BUBBLE_GAP;
    }
    // The caret blinks in both modes: it is the only cue that the strip is an input.
    Screen::draw_compose(display, layout, compose, true);
    Screen::draw_keyboard(display, layout);
    if open {
        Screen::draw_dropdown(display, &items(), current as i32);
    }
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());

    // cyd-ui allocates now (wrap_text builds `Vec`s of rows, #48), so the demo needs a
    // heap even though it runs no radio. Same allocator p3/bydchat use; small, because the
    // demo only wraps one log's worth of text at a time.
    use esp_alloc as _;
    esp_alloc::heap_allocator!(size: 24 * 1024);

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

    let t_cs = Output::new(p.GPIO33, Level::High, OutputConfig::default());
    let t_irq = Input::new(p.GPIO36, InputConfig::default().with_pull(Pull::Up));
    let t_spi = Spi::new(
        p.SPI3,
        SpiConfig::default().with_frequency(Rate::from_khz(1000)),
    )
    .expect("touch spi")
    .with_sck(p.GPIO25)
    .with_mosi(p.GPIO32)
    .with_miso(p.GPIO39);
    let mut touch = Touch::new(t_spi, t_cs, t_irq);

    // The anchors are the inset targets p2 draws (24/216 × 24/296), extended to the panel
    // edges — the panel has no dead zone (bringup-log §3).
    let [x_min, x_max, y_min, y_max] = panel_calibration();
    let cal = Calibration {
        x_min,
        x_max,
        y_min,
        y_max,
        x_at_min: 216,
        x_at_max: 24,
        y_at_min: 24,
        y_at_max: 296,
        swap: false,
        invert_x: true,
        invert_y: false,
    }
    .extend_to_edges(240, 320);

    let mut logs: [Log; ROOMS] = [const { Log::new() }; ROOMS];
    logs[0].push("C2 - the mesh is up", false);
    logs[0].push("2 links, digest only", true);
    logs[1].push("c2: session up", false);
    logs[2].push("mesh-test: 3 joined", false);
    let mut compose = Line::new();
    let mut current = 0usize;
    let mut open = false;
    let mut layout = Layout::chat();

    let t0 = Instant::now();
    paint_all(
        &mut display,
        &layout,
        &logs,
        current,
        compose.as_str(),
        open,
    );
    esp_println::println!("UI: full paint (chat) {} ms", t0.elapsed().as_millis());

    let mut was_pressed = false;
    let mut caret_on = true;
    let mut last_blink = Instant::now();
    loop {
        let pressed = touch.pressed();
        if pressed
            && !was_pressed
            && let Some((x, y)) = touch.read_panel(&cal)
        {
            let (x, y) = (i32::from(x), i32::from(y));
            let what = tap(&layout, x, y);
            esp_println::println!("UI: tap ({x},{y}) -> {:?}", what);
            let t = Instant::now();

            // With the dropdown open the whole screen belongs to it: a row switches room,
            // anything else closes it. Nothing leaks through to the keys underneath.
            if open {
                if let Some(row) = dropdown_hit(ROOMS, x, y) {
                    current = row;
                    compose.clear();
                    esp_println::println!(
                        "UI: room {} {}",
                        ROOM_NAME[current],
                        t.elapsed().as_millis()
                    );
                }
                open = false;
                layout = Layout::chat();
                paint_all(
                    &mut display,
                    &layout,
                    &logs,
                    current,
                    compose.as_str(),
                    open,
                );
                while touch.pressed() {
                    hold(20);
                }
                was_pressed = false;
                continue;
            }

            match what {
                Tap::Header => {
                    // The header is the control in both directions: it opens the dropdown.
                    open = true;
                    layout = Layout::chat();
                    paint_all(
                        &mut display,
                        &layout,
                        &logs,
                        current,
                        compose.as_str(),
                        open,
                    );
                    esp_println::println!("UI: dropdown {} ms", t.elapsed().as_millis());
                }
                Tap::Compose if layout.keys.is_none() => {
                    // Raise the keyboard: the layout changes, so this is a full repaint.
                    layout = Layout::typing();
                    paint_all(
                        &mut display,
                        &layout,
                        &logs,
                        current,
                        compose.as_str(),
                        open,
                    );
                    caret_on = true;
                    esp_println::println!("UI: raise keys {} ms", t.elapsed().as_millis());
                }
                Tap::Compose => {} // already typing
                Tap::Dismiss if layout.keys.is_some() => {
                    layout = Layout::chat();
                    paint_all(
                        &mut display,
                        &layout,
                        &logs,
                        current,
                        compose.as_str(),
                        open,
                    );
                    esp_println::println!("UI: drop keys {} ms", t.elapsed().as_millis());
                }
                Tap::Key(key) => match key {
                    Key::Char(..) | Key::Space => {
                        Screen::draw_key(&mut display, &layout, key, true);
                        if let Some(c) = key.ch() {
                            compose.push(c);
                        }
                        Screen::draw_compose(&mut display, &layout, compose.as_str(), true);
                        Screen::draw_key(&mut display, &layout, key, false);
                        caret_on = true;
                        esp_println::println!("UI: key {} us", t.elapsed().as_micros());
                    }
                    Key::Bksp => {
                        Screen::draw_key(&mut display, &layout, key, true);
                        compose.pop_back();
                        Screen::draw_compose(&mut display, &layout, compose.as_str(), true);
                        Screen::draw_key(&mut display, &layout, key, false);
                        caret_on = true;
                        esp_println::println!("UI: bksp {} us", t.elapsed().as_micros());
                    }
                    Key::Send => {
                        Screen::draw_key(&mut display, &layout, key, true);
                        if compose.len > 0 {
                            logs[current].push(compose.as_str(), true);
                            compose.clear();
                            // Send and get out of the way: on a 320 px panel the
                            // conversation is what you want to see after sending.
                            layout = Layout::chat();
                            paint_all(
                                &mut display,
                                &layout,
                                &logs,
                                current,
                                compose.as_str(),
                                open,
                            );
                            caret_on = true;
                        } else {
                            Screen::draw_key(&mut display, &layout, key, false);
                        }
                        esp_println::println!("UI: send {} ms", t.elapsed().as_millis());
                    }
                },
                _ => {}
            }
        }
        was_pressed = pressed;
        if pressed {
            // Wait for the finger to lift: one tap, one key, no key repeat.
            while touch.pressed() {
                hold(20);
            }
            was_pressed = false;
        }

        // Caret blink: a 2×14 block, the smallest sensible update. It blinks in chat mode
        // too, because the empty input line is otherwise indistinguishable from a divider.
        if last_blink.elapsed() >= Duration::from_millis(500) {
            last_blink = Instant::now();
            caret_on = !caret_on;
            let t = Instant::now();
            let r = caret_rect(&layout, compose.as_str());
            let colour = if caret_on {
                cyd_ui::ACCENT
            } else {
                cyd_ui::HEADER
            };
            Screen::fill_rect(&mut display, r, colour);
            esp_println::println!("UI: caret {} us", t.elapsed().as_micros());
        }

        hold(20);
    }
}
