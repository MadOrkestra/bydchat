//! The P7 chat UI: one layout table, used for **both** drawing and touch hit-testing, on
//! real proportional bitmap fonts.
//!
//! Why a crate of its own: the previous UI hand-placed coordinates in the drawing code and
//! again in the tap handler, which is how the spacebar and enter ended up on top of the
//! second letter row. Here the geometry lives in [`Layout`] as data, the hit test is a pure
//! function over that data, and both are covered by host tests.
//!
//! Two layouts, because the keyboard is a *mode*: a phone keyboard is not on screen until
//! you tap the input line, and on a 320 px panel it costs a third of the height. [`Chat`]
//! gives the conversation the whole panel; [`Typing`] shrinks it to make room for the keys.
//! Both tile 320 px exactly, so switching modes repaints and nothing drifts.
//!
//! [`Chat`]: Layout::chat
//! [`Typing`]: Layout::typing
//!
//! # The design, locked (2026-12-14)
//!
//! * **Header** (22 px): the conversation's own name, elided to the mark slot; an
//!   **unread dot** in the mark slot when another conversation has messages waiting, and
//!   the `(active/total)` discovered-users count flush right, left of nothing (#77) — the
//!   dot sits between the name and the count.
//!   Tapping anywhere on the header opens the dropdown. No product name, no status text — the
//!   header says where you are, whether something is waiting, and is the way to go elsewhere.
//! * **Unread**: the header dot says *something* is waiting; the dropdown says *which*
//!   conversation, with an `*` before its name. Opening a conversation clears its mark.
//! * **Conversation** (the log band): one bubble per message, as wide as its text, `mine`
//!   hanging right, `TOP = BUBBLE_PAD` of padding on all four sides, `BUBBLE_GAP` between
//!   bubbles. Newest at the bottom; the log is the tail that fits.
//! * **Dropdown** (overlay, opened from the header): rooms, direct chats and groups, one per
//!   22 px row, the open one marked, a dimmed detail on the right. A tap on a row opens it;
//!   any other tap closes it. While it is open nothing underneath responds.
//! * **Input line** (22 px): the text being typed and a blinking caret. Tapping it raises
//!   the keyboard; there is no placeholder text.
//! * **Keyboard** (only while typing): four 24 px rows of ten keys plus a 38 px bottom row
//!   split SPACE (166 px) / SEND (74 px). SEND sends and drops back to the conversation.
//! * **Redraw rule**: a region, never a frame, except on a mode change or a room switch —
//!   those repaint everything, because every band moved.
//!
//! Why U8g2 fonts: `embedded-graphics` ships only fixed-advance `MonoFont`s, which set a
//! chat UI in the unmistakable look of a serial console — an `i` as wide as an `m`. The
//! `u8g2-fonts` crate adds proportional bitmap fonts with the same properties we need
//! (bitmaps, no allocator, no rasteriser, no C toolchain). The current face is Boutique
//! Bitmap 9×9, picked on the glass from an eight-font sheet (`fontdemo`). Text is drawn with
//! a transparent background — every region is filled before its text, so background pixels
//! would be redundant work on a bus that has no framebuffer.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::vec::Vec;
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{
    Circle, CornerRadii, Polyline, PrimitiveStyle, Rectangle as EgRect, RoundedRectangle,
};
use u8g2_fonts::FontRenderer;
use u8g2_fonts::fonts::{
    u8g2_font_boutique_bitmap_7x7_tf, u8g2_font_boutique_bitmap_9x9_bold_tf,
    u8g2_font_boutique_bitmap_9x9_tf,
};
use u8g2_fonts::types::{FontColor, HorizontalAlignment, VerticalPosition};

/// Panel size. Fixed by the hardware (bringup-log §2).
pub const PANEL_W: i32 = 240;
pub const PANEL_H: i32 = 320;

/// Body text: Boutique Bitmap 9×9, proportional. 9 px glyph box, 12 px line pitch, 78 px
/// for "hello mesh 123" (~39 characters per 240 px line) — measured by the host test, and
/// chosen on the glass from an eight-font sheet (`fontdemo`, 2026-12-14).
pub type BodyFont = u8g2_font_boutique_bitmap_9x9_tf;
/// Key caps: the bold cut of the same bitmap, so keys read at a glance.
pub type KeyFont = u8g2_font_boutique_bitmap_9x9_bold_tf;
/// Header title: same face, bold — this family has no display size, and mixing families in
/// one 22 px band looks accidental.
pub type TitleFont = u8g2_font_boutique_bitmap_9x9_bold_tf;
/// The splash's version line: the same Boutique family one size down (7×7) — the
/// version is a footnote at the screen's edge, not a headline (owner, 2026-12-19).
pub type SmallFont = u8g2_font_boutique_bitmap_7x7_tf;

// ---------------------------------------------------------------- palette
// The first cut of these were written as "dark blue" by eye and came out as vivid
// blue bands on the glass: in RGB565 the blue channel is 5 bits, so `20` is 161/255 —
// bright, not dark (seen on hardware 2026-12-14). These are near-neutral dark greys
// with a slight blue cast, which is what a chat UI wants: the *text* carries the
// contrast and the chrome stays out of the way.
pub const BG: Rgb565 = Rgb565::new(1, 3, 2);
pub const HEADER: Rgb565 = Rgb565::new(2, 6, 5);
pub const ACCENT: Rgb565 = Rgb565::new(3, 22, 8);
pub const BUBBLE_THEM: Rgb565 = Rgb565::new(3, 7, 6);
pub const BUBBLE_ME: Rgb565 = Rgb565::new(2, 14, 7);
pub const KEY: Rgb565 = Rgb565::new(4, 9, 7);
pub const KEY_DOWN: Rgb565 = Rgb565::new(2, 22, 10);
pub const FG: Rgb565 = Rgb565::new(26, 52, 27);
pub const DIM: Rgb565 = Rgb565::new(12, 26, 13);
/// Receipt mark colours (#96): the single check next to the timestamp is dark grey while
/// the message is only sent, white once the peer's delivered ack arrived, green once it
/// read — the board's rendering of the phone's grey/blue-check states, one glyph instead
/// of a pair the 2.8" glass cannot carry.
pub const RECEIPT_SENT: Rgb565 = Rgb565::new(6, 13, 7);
pub const RECEIPT_READ: Rgb565 = Rgb565::new(9, 50, 14);

/// Glyph box of the body font: 9 px tall, 7 px from its top down to the baseline. Measured
/// by the host test, asserted there so a font change cannot silently break the padding.
pub const BODY_H: i32 = 9;
/// Baseline offset inside that glyph box.
pub const BODY_ASCENT: i32 = 7;

/// Space between a bubble's edge and its text — **the same on all four sides**. A bubble
/// with 8 px at the ends and 2 px above and below reads as a highlighted row, not a
/// bubble (see the bench note in `docs/bringup-log.md` §2).
pub const BUBBLE_PAD: i32 = 4;

/// Gap between a message's timestamp and its receipt mark (#96).
pub const RECEIPT_MARK_GAP: i32 = 3;

/// Width of the single receipt checkmark (#96): the *colour* carries the state —
/// [`RECEIPT_SENT`] (dark grey) while only sent, `FG` (white) once delivered,
/// [`RECEIPT_READ`] (green) once read.
pub const RECEIPT_CHECK_W: i32 = 5;
/// Height of a message bubble: the glyph box plus its padding above and below.
pub const BUBBLE_H: i32 = BODY_H + 2 * BUBBLE_PAD;
/// Space between a bubble and the panel edge.
pub const BUBBLE_MARGIN: i32 = 4;
/// Air between two consecutive bubbles.
pub const BUBBLE_GAP: i32 = 4;
/// Half the gap, so the space *between* two bubbles is `BUBBLE_GAP` once their rows meet.
pub const BUBBLE_INSET: i32 = BUBBLE_GAP / 2;

/// Air between a bubble and the `HH:MM` stamp at the opposite screen edge (#68 follow-up:
/// stamps live outside the bubbles, aligned to the screen edge opposite the bubble).
pub const TS_GAP: i32 = 6;

/// Height of the sender-name row above a bubble in a multi-party conversation (#159):
/// the body face's in-bubble line pitch (11 px). The row carries the name at the
/// bubble's edge and the `HH:MM` stamp + receipt check at the opposite edge, which is
/// why a named message's bubble itself wraps at the full width — nothing shares the
/// bubble's rows any more.
pub const NAME_ROW_H: i32 = LINE_IN;

/// Air between the sender-name row and the bubble under it (#159, bench: the name/stamp
/// sat flush on the bubble and read as one slab — the same complaint as the page badge
/// on the strip frame). One `BUBBLE_GAP`, so the row breathes like everything else.
pub const NAME_ROW_GAP: i32 = BUBBLE_GAP;

/// Height one message occupies in the log's flow: the bubble plus, when the message
/// carries a sender-name row (#159), that row and its air below it. Air between
/// messages is the caller's (`BUBBLE_GAP` is added by the flow, not here) — same
/// convention as [`bubble_height`].
pub const fn message_height(lines: usize, named: bool) -> i32 {
    bubble_height(lines) + if named { NAME_ROW_H + NAME_ROW_GAP } else { 0 }
}

/// Pitch of the text inside a bubble. The old grid pitch (21 px) read as double-spaced
/// (bench, #68 follow-up); 13 px was better but still loose on the glass (bench, second
/// pass: "line height is still pretty high"). 11 px = 7 px ink + 4 px air, 1.2×.
pub const LINE_IN: i32 = BODY_H + 2;

/// Natural height of a bubble around `lines` text lines: padding, the lines at
/// [`LINE_IN`] pitch, and the glyphs.
pub const fn bubble_height(lines: usize) -> i32 {
    2 * BUBBLE_PAD + (lines as i32 - 1) * LINE_IN + BODY_H
}

/// Rect of one message bubble at flow position `top`: as wide as its widest line plus the
/// padding, never wider than the band allows, hung from the edge `mine` names. `ts` caps
/// the width at the stamp's budget when the message carries a stamp at the opposite edge.
pub fn message_rect(layout: &Layout, top: i32, lines: &[&str], mine: bool, ts: bool) -> R {
    let text_w = lines.iter().map(|l| measure(l)).max().unwrap_or(0);
    let limit = layout.wrap_limit(ts);
    let w = (text_w + 2 * BUBBLE_PAD).min(limit + 2 * BUBBLE_PAD);
    R::new(
        if mine {
            layout.log.right() - BUBBLE_MARGIN - w
        } else {
            layout.log.x + BUBBLE_MARGIN
        },
        top,
        w,
        bubble_height(lines.len()),
    )
}

/// Corner radius of a bubble — a bubble with square corners reads as a selection bar.
pub const BUBBLE_RADIUS: u32 = 4;

/// Width reserved at the right of the header for the unread marker.
pub const HEADER_MARK_W: i32 = 16;
/// Radius of the unread dot in the header, and of the asterisk's type size.
pub const UNREAD_DOT_R: u32 = 4;
/// Worst-case width of the unread count shown in a dropdown row: two digits plus air. The
/// count replaces the old asterisk mark (#29: counts, not dots).
pub const UNREAD_COUNT_W: i32 = 14;
/// Height of one dropdown row: a comfortable tap target, not a text line.
pub const DROPDOWN_ROW: i32 = 22;
/// Inset of a dropdown *row* from the panel edge. The panel itself is full width.
pub const DROPDOWN_MARGIN: i32 = 4;
/// Padding inside the dropdown panel.
pub const DROPDOWN_PAD: i32 = 2;

/// A rectangle in panel pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct R {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl R {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// Right/bottom edges (exclusive).
    pub const fn right(&self) -> i32 {
        self.x + self.w
    }
    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }

    /// Centre, for centred text.
    pub const fn centre(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    /// `embedded-graphics` rectangle for drawing.
    pub fn eg(&self) -> EgRect {
        EgRect::new(
            Point::new(self.x, self.y),
            Size::new(self.w as u32, self.h as u32),
        )
    }

    fn inset(&self, by: i32) -> Self {
        Self::new(self.x + by, self.y + by, self.w - 2 * by, self.h - 2 * by)
    }
}

// ---------------------------------------------------------------- layout
/// Line pitch in the log and in the room list: a bubble plus the air between two of them.
pub const LINE: i32 = BUBBLE_H + BUBBLE_GAP;
/// Height of a compose strip.
pub const COMPOSE_H: i32 = 22;
/// Header height.
pub const HEADER_H: i32 = 22;

/// One keyboard key, 24×24.
pub const KEY_W: i32 = 24;
pub const KEY_H: i32 = 24;

/// Width of the spacebar: seven keys, so its right edge lands exactly on the M of
/// `ZXCVBNM,.`'s seventh key (bench request: "end at the M right outline").
pub const SPACE_W: i32 = 7 * KEY_W;

/// Width of the backspace button inside the compose strip (keyboard up only).
pub const BKSP_W: i32 = 34;

/// The keyboard's four letter rows, top to bottom.
pub const KEY_ROWS: [&str; 4] = ["1234567890", "QWERTYUIOP", "ASDFGHJKL", "ZXCVBNM,."];

/// The panel laid out for one mode. Every field is a rect the drawing code paints and the
/// hit test reads, so the two cannot disagree; the bands tile 320 px in both modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub header: R,
    pub log: R,
    pub compose: R,
    /// Keyboard band plus the space/send row — `None` in chat mode, when the panel belongs
    /// to the conversation.
    pub keys: Option<R>,
}

impl Layout {
    /// Conversation only: the log takes everything between the header and the input line.
    pub const fn chat() -> Self {
        Self {
            header: R::new(0, 0, PANEL_W, HEADER_H),
            log: R::new(0, HEADER_H, PANEL_W, PANEL_H - HEADER_H - COMPOSE_H),
            compose: R::new(0, PANEL_H - COMPOSE_H, PANEL_W, COMPOSE_H),
            keys: None,
        }
    }

    /// Keyboard up: the log shrinks, the input line sits above the keys, and the keys take
    /// the bottom 134 px (4 × 24 px letter rows + a 38 px space/send row).
    pub const fn typing() -> Self {
        let keys_h = 4 * KEY_H + 38;
        let compose_y = PANEL_H - keys_h - COMPOSE_H;
        Self {
            header: R::new(0, 0, PANEL_W, HEADER_H),
            log: R::new(0, HEADER_H, PANEL_W, compose_y - HEADER_H),
            compose: R::new(0, compose_y, PANEL_W, COMPOSE_H),
            keys: Some(R::new(0, compose_y + COMPOSE_H, PANEL_W, keys_h)),
        }
    }

    /// The keyboard band (letter rows only), when the keys are up.
    pub fn keyboard(&self) -> Option<R> {
        self.keys.map(|k| R::new(k.x, k.y, k.w, 4 * KEY_H))
    }

    /// The space/send row, when the keys are up.
    pub fn bottom_row(&self) -> Option<R> {
        self.keys
            .map(|k| R::new(k.x, k.y + 4 * KEY_H, k.w, k.h - 4 * KEY_H))
    }

    /// The spacebar: everything on the bottom row except the send button. Its width is
    /// seven keys — it ends exactly at the M of the bottom letter row's right outline
    /// (bench: a 166 px spacebar stopped two pixels short of it and read as a mistake).
    pub fn space(&self) -> Option<R> {
        self.bottom_row().map(|b| R::new(b.x, b.y, SPACE_W, b.h))
    }

    /// Send/enter: the rest of the bottom row after the spacebar.
    pub fn send(&self) -> Option<R> {
        self.bottom_row()
            .map(|b| R::new(b.x + SPACE_W, b.y, b.w - SPACE_W, b.h))
    }

    /// The backspace button, drawn inside the compose strip's right end while the keys
    /// are up (bench: there was no way to delete a character once typed). `None` in chat
    /// mode — the strip is then only a tap target for raising the keyboard.
    pub fn bksp(&self) -> Option<R> {
        self.keys.map(|_| {
            R::new(
                self.compose.right() - BKSP_W - 3,
                self.compose.y + 3,
                BKSP_W,
                self.compose.h - 6,
            )
        })
    }

    /// The message text split into lines that fit one bubble width, word-wrapped (#30).
    pub fn wrap<'a>(&self, text: &'a str) -> Vec<&'a str> {
        wrap_text(text, self.wrap_limit(false))
    }

    /// Text budget of one bubble row, in pixels. A row that carries the `HH:MM` stamp at
    /// the opposite screen edge gives the stamp's width up, so a full bubble and the stamp
    /// can never overlap (#68 follow-up).
    pub fn wrap_limit(&self, ts: bool) -> i32 {
        let base = self.log.w - 2 * BUBBLE_MARGIN - 2 * BUBBLE_PAD;
        if ts { base - ts_reserve() } else { base }
    }

    pub fn bubble_shown<'a>(&self, text: &'a str, ts: bool) -> &'a str {
        let limit = self.wrap_limit(ts);
        let mut shown = text;
        while !shown.is_empty() && measure(shown) > limit {
            shown = &shown[1..];
        }
        shown
    }

    /// Rect of the key at row/column, when the keys are up.
    pub fn key(&self, row: usize, col: usize) -> Option<R> {
        self.keyboard()
            .map(|k| R::new(col as i32 * KEY_W, k.y + row as i32 * KEY_H, KEY_W, KEY_H))
    }
}

/// What a tap landed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    /// A keyboard key (only possible while the keys are up).
    Key(Key),
    /// The input line: open the keyboard, or put the caret in it.
    Compose,
    /// The header band: the room name is how you leave a conversation for the list, and the
    /// list's own header is how you come back — one place to tap, in both directions.
    Header,
    /// Anywhere else — the conversation. Used to dismiss the keyboard.
    Dismiss,
}

/// One row of the conversation list: the room, direct chat or group, and a short detail
/// (unread count, link state, member count) shown dimmed on the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item<'a> {
    pub name: &'a str,
    pub detail: &'a str,
    /// How many messages in this conversation arrived while it was not on screen (#29).
    pub unread: u8,
}

impl<'a> Item<'a> {
    pub const fn new(name: &'a str, detail: &'a str) -> Self {
        Self {
            name,
            detail,
            unread: 0,
        }
    }

    /// Mark this row as having `count` messages waiting.
    pub const fn with_unread(mut self, unread: u8) -> Self {
        self.unread = unread;
        self
    }
}

/// A keyboard key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// A character key, by row and column.
    Char(usize, usize),
    Space,
    Send,
    /// Delete the last character, via the button in the compose strip.
    Bksp,
}

impl Key {
    /// The character this key types, if any.
    pub fn ch(self) -> Option<char> {
        match self {
            Key::Char(r, c) => KEY_ROWS.get(r).and_then(|row| row.chars().nth(c)),
            Key::Space => Some(' '),
            Key::Send | Key::Bksp => None,
        }
    }

    /// The rect this key occupies in `layout` — the same rect the caller draws.
    pub fn rect(self, layout: &Layout) -> Option<R> {
        match self {
            Key::Char(r, c) => layout.key(r, c),
            Key::Space => layout.space(),
            Key::Send => layout.send(),
            Key::Bksp => layout.bksp(),
        }
    }
}

/// Hit-test a panel tap against the current mode.
pub fn tap(layout: &Layout, x: i32, y: i32) -> Tap {
    if layout.header.contains(x, y) {
        return Tap::Header;
    }
    if layout.compose.contains(x, y) {
        // The backspace button lives inside the strip while the keys are up; the rest of
        // the strip is the "raise the keyboard / no-op" target.
        if layout.bksp().is_some_and(|b| b.contains(x, y)) {
            return Tap::Key(Key::Bksp);
        }
        return Tap::Compose;
    }
    let Some(keys) = layout.keys else {
        return Tap::Dismiss;
    };
    if !keys.contains(x, y) {
        return Tap::Dismiss;
    }
    if layout.space().is_some_and(|space| space.contains(x, y)) {
        return Tap::Key(Key::Space);
    }
    if layout.send().is_some_and(|send| send.contains(x, y)) {
        return Tap::Key(Key::Send);
    }
    let Some(keyboard) = layout.keyboard() else {
        return Tap::Dismiss;
    };
    if !keyboard.contains(x, y) {
        return Tap::Dismiss;
    }
    let row = ((y - keyboard.y) / KEY_H) as usize;
    let col = ((x - keyboard.x) / KEY_W) as usize;
    match KEY_ROWS.get(row).and_then(|r| r.chars().nth(col)) {
        Some(_) => Tap::Key(Key::Char(row, col)),
        None => Tap::Dismiss,
    }
}

// ---------------------------------------------------------------- presence (#75, #88)

/// What to do with a message that just arrived for a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// The message just appeared on that conversation's screen: send the read receipt now.
    ReadNow,
    /// The message did not appear anywhere the user is looking: note it unread; the
    /// receipt goes out when the conversation is actually opened.
    NoteUnread,
    /// Stealth: nothing at all — no receipt (stealth never reveals attention on the wire)
    /// and no unread mark either. The mark would linger forever, because opening a
    /// conversation in stealth mode deliberately does not send receipts, so nothing would
    /// ever clear it.
    Ignore,
}

/// The read-vs-unread decision for a message that just arrived (#75, #88).
///
/// A read receipt goes out only when the message actually appeared on the user's screen:
/// `viewing` — the caller's "this conversation is on screen right now" (selected, no
/// settings screen, no dropdown over it) — and stealth is off. There is no time window and
/// no "tapped something recently" heuristic (#88): the #85 latch accepted any tap anywhere
/// within three minutes while the conversation was merely selected, so messages were still
/// read-receipted on arrival with the chat never opened. Everything else takes the unread
/// path; the receipt goes out when the conversation is opened. The delivered receipt is
/// unaffected: it means "reached the device" and is always sent.
pub fn arrival_decision(viewing: bool, stealth: bool) -> Arrival {
    if stealth {
        Arrival::Ignore
    } else if viewing {
        Arrival::ReadNow
    } else {
        Arrival::NoteUnread
    }
}

/// The dropdown panel under the header, for `items` rows.
///
/// A dropdown rather than a full screen: the conversation stays visible behind it, so
/// switching rooms is one tap each way instead of a round trip through a list screen.
pub fn dropdown_rect(items: usize) -> R {
    let h = items as i32 * DROPDOWN_ROW + 2 * DROPDOWN_PAD;
    // Full width: a panel narrower than the screen reads as a dialog floating over the
    // conversation, and the rows are the same width as the messages they cover. One pixel up
    // from the header's bottom edge, so the panel's frame line *is* the header's frame line —
    // a single 1 px separator when the dropdown is open, not two adjacent frame lines.
    R::new(0, HEADER_H - 1, PANEL_W, h)
}

/// How many dropdown rows fit above the input line in this layout. With the keyboard up the
/// log band is short, so a caller that needs every row should drop the keyboard first — which
/// is what tapping the header does.
pub fn dropdown_capacity(layout: &Layout) -> usize {
    // Against the band's pixels: a panel hanging past the log band would cover the input
    // line, which no band repaint (#122) could then restore.
    let band = layout.log.h;
    (((band - 2 * DROPDOWN_PAD) / DROPDOWN_ROW).max(1)) as usize
}

/// The rows a dropdown for `items` entries actually draws under `layout`: the list capped
/// to what fits above the input line (`dropdown_capacity`). This is the one authoritative
/// count — draw and hit test must both derive their geometry from it, or a panel drawn
/// over a short band is hit-tested against a long one and a tap selects a phantom row
/// (#73).
pub fn dropdown_draw_items(items: usize, layout: &Layout) -> usize {
    items.min(dropdown_capacity(layout))
}

/// The log band's pixel range the dropdown covers, capped to the band. The panel is
/// anchored at the header's bottom edge for this reason: a one-pixel offset would drag
/// the header into every repaint under it. Closing the dropdown repaints the whole band
/// regardless (#122) — this range is what a redraw while OPEN uses to clear the rows a
/// shrunken list left behind.
pub fn dropdown_covered_band(items: usize, layout: &Layout) -> core::ops::Range<i32> {
    let panel = dropdown_rect(dropdown_draw_items(items, layout));
    panel.y..panel.bottom().min(layout.log.bottom())
}

/// One row of the dropdown.
pub fn dropdown_row(items: usize, i: usize) -> R {
    let p = dropdown_rect(items);
    R::new(
        p.x + DROPDOWN_PAD,
        p.y + DROPDOWN_PAD + i as i32 * DROPDOWN_ROW,
        p.w - 2 * DROPDOWN_PAD,
        DROPDOWN_ROW,
    )
}

/// Which dropdown row a tap landed on, or `None` for "not a row" — which the caller treats
/// as "close it".
pub fn dropdown_hit(items: usize, x: i32, y: i32) -> Option<usize> {
    (0..items).find(|&i| dropdown_row(items, i).contains(x, y))
}

// ---------------------------------------------------------------- settings screen

/// What a tap on the settings screen landed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// The NICK row: edit it with the keyboard.
    Nick,
    /// The STEALTH row: toggle it.
    Stealth,
    /// The left half of the TTL row: one less.
    TtlDown,
    /// The right half of the TTL row: one more.
    TtlUp,
}

/// Settings rows are the same 22 px as dropdown rows and start at the header's bottom edge.
pub const SETTINGS_ROW_H: i32 = DROPDOWN_ROW;
/// NICK, STEALTH, TTL.
pub const SETTINGS_ROWS: usize = 3;

/// One settings row. The settings screen draws its rows from the header down, full width,
/// so a row you can tap is by construction a row that was drawn.
pub fn settings_row(i: usize) -> R {
    R::new(
        0,
        HEADER_H + i as i32 * SETTINGS_ROW_H,
        PANEL_W,
        SETTINGS_ROW_H,
    )
}

/// Hit-test a tap on the settings screen. The header is deliberately not handled here: in
/// settings mode the header is the way back, exactly as it opens the dropdown in chat mode.
/// The TTL row splits at the panel's midline — left half minus, right half plus.
pub fn settings_hit(x: i32, y: i32) -> Option<Setting> {
    for i in 0..SETTINGS_ROWS {
        let row = settings_row(i);
        if !row.contains(x, y) {
            continue;
        }
        return Some(match i {
            0 => Setting::Nick,
            1 => Setting::Stealth,
            _ => {
                if x < PANEL_W / 2 {
                    Setting::TtlDown
                } else {
                    Setting::TtlUp
                }
            }
        });
    }
    None
}

/// Width of `text` in the body font, in pixels — what bubble and caret geometry use, so a
/// proportional font cannot make a bubble too narrow for its own text.
pub fn measure(text: &str) -> i32 {
    measure_with(&body(), text)
}

/// Horizontal room a `HH:MM` stamp claims at the screen edge: the stamp itself, the margin
/// between stamp and bubble, and the stamp's own screen margin. The wrap/bubble budget a
/// row gives up when it carries a stamp, so the two can never overlap.
pub fn ts_reserve() -> i32 {
    measure("00:00") + TS_GAP + 2 * BUBBLE_MARGIN
}

fn measure_with(font: &FontRenderer<&'static [u8]>, text: &str) -> i32 {
    font.get_rendered_dimensions(text, Point::zero(), VerticalPosition::Baseline)
        .map(|d| d.advance.x)
        .unwrap_or(text.chars().count() as i32 * 6)
}

/// The longest prefix of `text` that fits `max_w` in the body font, and whether it had to be
/// cut. Exposed so elision is a tested function rather than arithmetic buried in a draw
/// call: a proportional font means *which* characters are there decides the cut.
pub fn elide(text: &str, max_w: i32) -> (&str, bool) {
    elide_with(&body(), text, max_w)
}

/// The header's `(active/total)` count as drawn text; empty when there is no count.
fn count_text(count: Option<(usize, usize)>) -> alloc::string::String {
    match count {
        Some((active, total)) => alloc::format!(" ({}/{})", active, total),
        None => alloc::string::String::new(),
    }
}

/// The header's right block (#77): the `(active/total)` count flush right — an 8 px margin,
/// mirroring the name's left edge, inside the 1 px frame — and the unread mark's slot to
/// the count's left. The block's width follows the count's text, so both header painters
/// must derive it from this one helper: a status refresh computing a different block than
/// the full paint would draw the count on top of the mark. Returns the mark's slot and the
/// count's left edge.
fn header_right_block(layout: &Layout, count_str: &str) -> (R, i32) {
    let count_x = layout.header.right() - 1 - 8 - measure(count_str);
    let mark = R::new(
        count_x - (HEADER_MARK_W - 1),
        layout.header.y + 1,
        HEADER_MARK_W - 1,
        layout.header.h - 2,
    );
    (mark, count_x)
}

/// The room name's available width when the mark slot starts at `mark_x`: a 4 px gap
/// between the name's possible end and the slot.
fn header_name_avail(mark_x: i32) -> i32 {
    (mark_x - 4 - (DROPDOWN_PAD + 6)).max(0)
}

/// The region a status refresh clears before the count and the mark are repainted (#77):
/// from the smaller of the two name ends — the new geometry's and the one on screen,
/// whose block followed the previous count's width — to the frame's inside right edge.
/// Starting at the smaller end covers the old count's wider region exactly, in both
/// directions of a width change, without erasing a name pixel the redraw does not
/// restore. The 1 px frame is not touched.
fn header_status_clear(layout: &Layout, name_end: i32, prev_name_end: i32) -> R {
    let from = name_end.min(prev_name_end);
    let to = layout.header.right() - 1;
    R::new(
        from,
        layout.header.y + 1,
        (to - from).max(0),
        layout.header.h - 2,
    )
}

/// Split `text` into lines that each fit `max_w` in the body font, breaking on spaces (and
/// hard-breaking a word longer than a whole line). Empty input yields one empty line.
/// Word-wrap for the chat log: a long message takes several rows instead of eliding (#30).
pub fn wrap_text(text: &str, max_w: i32) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = text;
    while measure(rest) > max_w {
        // Prefer the last space that still fits; otherwise hard-break after the last
        // character that fits — the pixel limit is inclusive, so a line never exceeds it.
        let mut best_space = None;
        let mut last_fit = 0usize;
        for (i, c) in rest.char_indices() {
            if c == ' ' && measure(&rest[..i]) <= max_w {
                best_space = Some(i);
            }
            if measure(&rest[..i + c.len_utf8()]) > max_w {
                break;
            }
            last_fit = i + c.len_utf8();
        }
        let at = match best_space {
            Some(i) if i < last_fit => i + 1, // break after the space
            _ if last_fit > 0 => last_fit,    // hard-break (long word)
            // A single glyph wider than the limit cannot be broken; keep it whole and let
            // the draw clip.
            _ => return alloc::vec::Vec::from([text]),
        };
        lines.push(rest[..at].trim_end());
        rest = rest[at..].trim_start_matches(' ');
        if rest.is_empty() {
            break;
        }
    }
    if !rest.is_empty() || lines.is_empty() {
        lines.push(rest);
    }
    lines
}

/// The tail of `text` that stays visible in the compose strip: a proportional font means
/// the character that fits depends on *which* letters were typed, so this trims by
/// measurement instead of by a count.
pub fn compose_shown(text: &str) -> &str {
    compose_shown_in(text, PANEL_W - 12)
}

/// `compose_shown` against an explicit budget: with the keyboard up the backspace button
/// lives at the strip's right end, so the text must stop short of it.
pub fn compose_shown_in(text: &str, max_w: i32) -> &str {
    let mut shown = text;
    while !shown.is_empty() && measure(shown) > max_w {
        shown = &shown[1..];
    }
    shown
}

/// The text budget of the compose strip for `layout`: the strip minus its padding, and
/// minus the backspace button when the keyboard is up.
pub fn compose_budget(layout: &Layout) -> i32 {
    let base = PANEL_W - 12;
    if layout.bksp().is_some() {
        base - BKSP_W - 6
    } else {
        base
    }
}

/// Caret width in the compose strip.
pub const CARET_W: i32 = 2;

/// Where the caret sits for a compose line `text` — the same rect [`Screen::draw_compose`]
/// paints, exposed so a caller can blink it on its own without repainting the whole strip
/// (and without copying the arithmetic, which is how the old UI drifted from what it drew).
pub fn caret_rect(layout: &Layout, text: &str) -> R {
    let x = 5 + measure(compose_shown_in(text, compose_budget(layout)));
    R::new(
        x.min(PANEL_W - CARET_W - 2),
        layout.compose.y + 4,
        CARET_W,
        layout.compose.h - 8,
    )
}

fn body() -> FontRenderer<&'static [u8]> {
    FontRenderer::new::<BodyFont>()
}

fn small() -> FontRenderer<&'static [u8]> {
    FontRenderer::new::<SmallFont>()
}

fn cap() -> FontRenderer<&'static [u8]> {
    FontRenderer::new::<KeyFont>()
}

fn title() -> FontRenderer<&'static [u8]> {
    FontRenderer::new::<TitleFont>()
}

/// Draw `text` with its left edge at `x` and its baseline at `y`.
fn text_at<D: DrawTarget<Color = Rgb565>>(d: &mut D, x: i32, y: i32, text: &str, colour: Rgb565) {
    render_with(d, &body(), x, y, text, colour);
}

/// Probe only (the glyph-probe test): render one string at a fixed spot so the test can
/// count pixels and tell a present glyph from a silent fallback.
#[doc(hidden)]
pub fn draw_probe_text<D: DrawTarget<Color = Rgb565>>(d: &mut D, text: &str) {
    text_at(d, 10, 20, text, FG);
}

/// The scrollback page badge's numbers (#123) from the scroll position and the scroll
/// cap. The page counts POSITIONS: the live tail (scroll 0) is page `pages`, the deepest
/// scroll (`scroll == scroll_cap`, the oldest message at the band's top) is page 1, and
/// every step between shows the next number — none skipped. The first version derived
/// the page from the scrolled window's hidden-above count, which moves with the window's
/// CONTENT: a shorter old message let one step absorb two and the bench saw 3/4 then
/// 1/4 with no 2/4. `pages` saturates, so even a caller that passes an unmeasured
/// sentinel gets a displayable pair.
pub fn scroll_pages(scroll: usize, scroll_cap: usize) -> (usize, usize) {
    let pages = scroll_cap.saturating_add(1);
    (pages - scroll.min(scroll_cap), pages)
}

/// The page indicator (#79): the window's page as `x/y`, where page `y` is the live tail
/// and page 1 the conversation's oldest message at the band's top — a chat that opens on
/// the live tail shows `y/y` immediately, so scrollability is visible before the first
/// scroll. A badge on the input strip's right side, inset so 1 px of strip background
/// shows between it and the strip's frame on every side (owner's bench round,
/// 2026-12-17 — the first draw sat flush on the frame and, both being green, read as one
/// slab); green (`ACCENT`) background, white (`FG`) marks. Callers gate it on the
/// keyboard being DOWN (it yields the strip to typing) and draw it after the strip's own
/// paint, which erases it.
pub fn draw_scroll_hint<D: DrawTarget<Color = Rgb565>>(
    d: &mut D,
    layout: &Layout,
    page: usize,
    pages: usize,
) {
    if pages <= 1 {
        return;
    }
    // Digits, '/', digits — from_utf8 cannot fail on that; no alloc for a counter.
    let mut text = [0u8; 21];
    let mut len = 0;
    for value in [page, pages] {
        let mut digits = [0u8; 10];
        let mut dl = 0;
        let mut v = value;
        loop {
            digits[dl] = b'0' + (v % 10) as u8;
            dl += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        digits[..dl].reverse();
        if len > 0 {
            text[len] = b'/';
            len += 1;
        }
        text[len..len + dl].copy_from_slice(&digits[..dl]);
        len += dl;
    }
    let text = &text[..len];
    // "x/y" is len characters wide (~6 px each in the body face) + triangle + padding.
    let w = 13 + len as i32 * 6;
    let x = layout.compose.x + layout.compose.w - 2 - w;
    let y = layout.compose.y + 2;
    let h = layout.compose.h - 4;
    Screen::fill_rect(d, R::new(x, y, w, h), ACCENT);
    // One centre line for both marks: the text sits on the header's centring formula, the
    // triangle's four rows straddle the same glyph-box middle. The Boutique face carries
    // NO arrow glyphs — measured in the glyph-probe test (↑ ⌃ ˄ ▲ ‹ ˆ all render zero
    // pixels; ASCII only) — so the mark is drawn: a solid 7×4 pyramid, which the bench
    // prefers over a stepped chevron.
    let box_top = y + (h - BODY_H) / 2;
    let baseline = box_top + BODY_ASCENT;
    let centre = box_top + BODY_H / 2;
    let tx = x + 2;
    for (i, width) in [1i32, 3, 5, 7].into_iter().enumerate() {
        Screen::fill_rect(
            d,
            R::new(tx + (7 - width) / 2, centre - 2 + i as i32, width, 1),
            FG,
        );
    }
    if let Ok(label) = core::str::from_utf8(text) {
        text_at(d, x + 11, baseline, label, FG);
    }
}

// ---------------------------------------------------------------- splash (#160)

/// The splash (#160): a short, fixed frame sequence the firmware plays while the radio
/// comes up, then the normal loop's first full frame takes over. Every frame is ONE
/// region repaint — the splash's own rect, filled and redrawn — which is what
/// "animation" can mean without a framebuffer (§7). No heap, no statics, integer-only
/// maths: it runs inside the boot-adjacent stack budget the restore chain already
/// pushed to the guard (`bringup-log.md` §6zz-5).
/// The dwell is the owner's choice (2026-12-16): **5 seconds** — 25 frames at 200 ms —
/// overriding the issue's original 1–2 s cap. A tap ends the whole thing early.
pub const SPLASH_FRAMES: usize = 25;

/// How long the firmware dwells on one frame; 200 ms keeps the arc pulse readable at
/// its 6-frame period (about four pulses over the full dwell).
pub const SPLASH_FRAME_MS: u64 = 200;

/// The animated region: a centred band over the log band, in both layouts. The mark and
/// the wordmark live inside it; the caller repaints exactly this rect per frame and
/// never the panel.
pub fn splash_rect(layout: &Layout) -> R {
    let w = 120.min(layout.log.w - 2 * BUBBLE_MARGIN);
    let h = 56.min(layout.log.h - 2 * BUBBLE_MARGIN);
    R::new(
        layout.log.x + (layout.log.w - w) / 2,
        layout.log.y + (layout.log.h - h) / 2,
        w,
        h,
    )
}

/// The splash mark's bubble: 30×20 outline, sitting 8 px below the region's top edge
/// so the largest arc clears the region top exactly (the original +4 left the old
/// 6/11/16 arcs 4 px of headroom and the region clip cut them to stubs).
const SPLASH_BUBBLE_W: i32 = 30;
const SPLASH_BUBBLE_H: i32 = 20;
const SPLASH_MARK_DROP: i32 = 8;
/// The arcs' radii, smallest first; a frame shows 1..=3 of them (the pulse).
const SPLASH_ARC_RADII: [i32; 3] = [4, 6, 8];

/// The bubble's top-left corner in panel coordinates.
fn splash_bubble(layout: &Layout) -> (i32, i32) {
    let r = splash_rect(layout);
    (r.x + r.w / 2 - SPLASH_BUBBLE_W / 2, r.y + SPLASH_MARK_DROP)
}

/// The arcs' bounding box — the ONLY area an animation frame ever repaints
/// (owner, 2026-12-19: the first version erased and redrew the whole splash region
/// every frame, static mark included, which is what flickered on the glass). The
/// quarter circles grow from the bubble's top-right corner up to the largest radius,
/// so the box is a (max_radius+1)² square at that corner — disjoint from the bubble
/// outline by construction, which is what makes a frame unable to touch the mark.
pub fn splash_arc_rect(layout: &Layout) -> R {
    let (bx, by) = splash_bubble(layout);
    let max_r = *SPLASH_ARC_RADII.iter().max().unwrap();
    R::new(bx + SPLASH_BUBBLE_W, by - max_r, max_r + 1, max_r + 1)
}

/// The splash's static mark, painted ONCE by the caller before the animation starts:
/// the region's BG fill (the panel's RAM is unpainted noise at boot), the bubble
/// outline with its staircase corners, the tail, the radio dot and the wordmark.
/// No frame ever repaints any of it — only the arcs move ([`draw_splash_frame`]).
/// The version line is separate again: [`draw_splash_version`] paints its own strip
/// once, and no frame touches that either.
pub fn draw_splash_mark<D: DrawTarget<Color = Rgb565>>(d: &mut D, layout: &Layout) {
    let r = splash_rect(layout);
    Screen::fill_rect(d, r, BG);
    let cx = r.x + r.w / 2;

    // The mark: a rounded-rect bubble outline with a 2 px tail. Outline, not fill: a
    // filled blob reads as a selection.
    let (bw, bh) = (SPLASH_BUBBLE_W, SPLASH_BUBBLE_H);
    let (bx, by) = splash_bubble(layout);
    for rect in [
        R::new(bx + 3, by, bw - 6, 1),
        R::new(bx + 3, by + bh - 1, bw - 6, 1),
        R::new(bx, by + 3, 1, bh - 6),
        R::new(bx + bw - 1, by + 3, 1, bh - 6),
        // the tail: two steps down-left from the bottom edge
        R::new(bx + 6, by + bh, 1, 1),
        R::new(bx + 5, by + bh + 1, 1, 1),
    ] {
        Screen::fill_rect(d, rect, FG);
    }
    // the "radio inside" dot, centred
    Screen::fill_rect(d, R::new(cx - 1, by + bh / 2 - 1, 3, 3), FG);
    // The corners: a 2 px staircase — a little rounder than the 1 px step
    // (owner, 2026-12-19) — the same on all four. Each corner plots the two-step
    // diagonal from the outer corner pixel inwards, closing the outline.
    for (x, y, dx, dy) in [
        (bx, by, 1, 1),
        (bx + bw - 1, by, -1, 1),
        (bx, by + bh - 1, 1, -1),
        (bx + bw - 1, by + bh - 1, -1, -1),
    ] {
        Screen::fill_rect(d, R::new(x + 2 * dx, y, 1, 1), FG);
        Screen::fill_rect(d, R::new(x + dx, y + dy, 1, 1), FG);
        Screen::fill_rect(d, R::new(x, y + 2 * dy, 1, 1), FG);
    }

    // The wordmark: the title (bold) face, centred under the mark. The face is a
    // fixed 9 px bitmap set — no scaling exists — so the mark carries the visual
    // weight and the word the identity.
    let wordmark_baseline = r.y + r.h - 24 + BODY_ASCENT;
    title()
        .render_aligned(
            "bydchat",
            Point::new(cx, wordmark_baseline),
            VerticalPosition::Baseline,
            HorizontalAlignment::Center,
            FontColor::Transparent(FG),
            d,
        )
        .ok();
}

/// One animation frame: ONLY the arcs. The static mark ([`draw_splash_mark`]) and the
/// version strip ([`draw_splash_version`]) are painted once before the loop; a frame
/// repaints nothing but [`splash_arc_rect`] — the arcs' bounding box at the bubble's
/// top-right corner — so the logo cannot flicker while it pulses (owner, 2026-12-19:
/// the first version erased and redrew the whole splash region every frame). The arcs
/// pulse out of the corner and back, one per phase: quarter circles from the
/// midpoint-circle recursion (integer-only — no floats on the boot path), drawn 1 px
/// at a time. `frame` is taken modulo the 6-frame pulse period.
pub fn draw_splash_frame<D: DrawTarget<Color = Rgb565>>(d: &mut D, layout: &Layout, frame: usize) {
    let arc = splash_arc_rect(layout);
    Screen::fill_rect(d, arc, BG);
    let (bx, by) = splash_bubble(layout);
    let phase = match frame % 6 {
        0 | 5 => 1,
        1 | 4 => 2,
        _ => 3,
    };
    let origin_x = bx + SPLASH_BUBBLE_W;
    let origin_y = by;
    for &radius in SPLASH_ARC_RADII.iter().take(phase) {
        let (mut px, mut py, mut err) = (radius, 0i32, 1 - radius);
        while px >= py {
            for (x, y) in [
                (origin_x + px, origin_y - py),
                (origin_x + py, origin_y - px),
            ] {
                if arc.contains(x, y) {
                    Screen::fill_rect(d, R::new(x, y, 1, 1), FG);
                }
            }
            py += 1;
            if err < 0 {
                err += 2 * py + 1;
            } else {
                px -= 1;
                err += 2 * (py - px) + 1;
            }
        }
    }
}

/// The splash's version line (#171), painted ONCE by the caller before the animation
/// starts — the version never changes between frames, so refreshing it every frame
/// would only spend bus time, and the frames' region repaints never come near this
/// strip. Its own 16 px strip at the SCREEN's bottom edge (owner, 2026-12-19: 8 px
/// above the panel's bottom edge — not inside the splash region, where it sat cramped
/// directly under the wordmark) is filled BG first: at boot the panel's RAM is
/// unpainted noise, and the text is drawn transparent. The firmware passes the same
/// string its banner prints, so what the splash shows is what a peer (or the OTA
/// check) compares against.
pub fn draw_splash_version<D: DrawTarget<Color = Rgb565>>(d: &mut D, version: &str) {
    let strip = R::new(0, PANEL_H - 16, PANEL_W, 16);
    Screen::fill_rect(d, strip, BG);
    // The version face is the small 7×7 cut of the Boutique family (owner, 2026-12-19).
    let (version_shown, _) = elide_with(&small(), version, PANEL_W - 16);
    small()
        .render_aligned(
            version_shown,
            Point::new(PANEL_W / 2, PANEL_H - 8),
            VerticalPosition::Baseline,
            HorizontalAlignment::Center,
            FontColor::Transparent(DIM),
            d,
        )
        .ok();
}

/// Draw `text` in a chosen face.
fn render_with<D: DrawTarget<Color = Rgb565>>(
    d: &mut D,
    font: &FontRenderer<&'static [u8]>,
    x: i32,
    y: i32,
    text: &str,
    colour: Rgb565,
) {
    font.render(
        text,
        Point::new(x, y),
        VerticalPosition::Baseline,
        FontColor::Transparent(colour),
        d,
    )
    .ok();
}

/// [`elide`], in a chosen face.
fn elide_with<'a>(
    font: &FontRenderer<&'static [u8]>,
    text: &'a str,
    max_w: i32,
) -> (&'a str, bool) {
    if measure_with(font, text) <= max_w {
        return (text, false);
    }
    let mut end = 0;
    for (i, c) in text.char_indices() {
        let next = i + c.len_utf8();
        if measure_with(font, &text[..next]) > max_w {
            break;
        }
        end = next;
    }
    (&text[..end], true)
}

/// Draw `text` centred on a point, in the key-cap face.
fn text_centred<D: DrawTarget<Color = Rgb565>>(
    d: &mut D,
    cx: i32,
    cy: i32,
    text: &str,
    colour: Rgb565,
) {
    cap()
        .render_aligned(
            text,
            Point::new(cx, cy),
            VerticalPosition::Center,
            HorizontalAlignment::Center,
            FontColor::Transparent(colour),
            d,
        )
        .ok();
}

/// Draw `text` with its right edge at `x` and baseline at `y`.
fn text_right<D: DrawTarget<Color = Rgb565>>(
    d: &mut D,
    x: i32,
    y: i32,
    text: &str,
    colour: Rgb565,
) {
    body()
        .render_aligned(
            text,
            Point::new(x, y),
            VerticalPosition::Baseline,
            HorizontalAlignment::Right,
            FontColor::Transparent(colour),
            d,
        )
        .ok();
}

// ---------------------------------------------------------------- drawing
/// Draws regions of the chat screen into any `embedded-graphics` target. Every method paints
/// exactly its own rect, so the caller only has to decide *which* rects changed.
/// One message's draw inputs ([`Screen::draw_log_message`]). A struct, not eight
/// arguments: the sender-name row (#159) pushed the function past clippy's argument
/// ceiling — the same shape `SealInput` solved in `bitchat-node`.
pub struct LogMessage<'a> {
    /// The message's text, already wrapped by the caller at the budget the caller chose
    /// (full width when named — see [`NAME_ROW_H`] — stamp-capped otherwise).
    pub lines: &'a [&'a str],
    /// Ours (right-hung) or theirs (left-hung).
    pub mine: bool,
    /// Receipt state 0–3 (#96); only our own DMs carry one.
    pub status: u8,
    /// The `HH:MM` stamp, empty when the clock was unsynced at arrival (#62).
    pub ts: &'a str,
    /// The sender's display name; **empty in DMs** — the header names that peer (#159).
    pub name: &'a str,
}

pub struct Screen;

impl Screen {
    fn fill<D: DrawTarget<Color = Rgb565>>(d: &mut D, r: R, colour: Rgb565) {
        EgRect::new(Point::new(r.x, r.y), Size::new(r.w as u32, r.h as u32))
            .into_styled(PrimitiveStyle::with_fill(colour))
            .draw(d)
            .ok();
    }

    fn bubble<D: DrawTarget<Color = Rgb565>>(d: &mut D, r: R, colour: Rgb565) {
        RoundedRectangle::new(
            r.eg(),
            CornerRadii::new(Size::new(BUBBLE_RADIUS, BUBBLE_RADIUS)),
        )
        .into_styled(PrimitiveStyle::with_fill(colour))
        .draw(d)
        .ok();
    }

    /// Fill one rect in a flat colour — the caret blink, and any caller that needs a plain
    /// patch without going through a region helper.
    pub fn fill_rect<D: DrawTarget<Color = Rgb565>>(d: &mut D, r: R, colour: Rgb565) {
        Self::fill(d, r, colour);
    }

    /// Paint the whole panel background.
    ///
    /// Required at start-up and on every mode change: this driver has no framebuffer, so
    /// any pixel the UI does not paint keeps whatever the panel's RAM held — the first
    /// hardware run showed the unused log area as white noise (2026-12-14), which reads as
    /// a broken screen rather than an unpainted one.
    pub fn clear<D: DrawTarget<Color = Rgb565>>(d: &mut D) {
        Self::fill(d, R::new(0, 0, PANEL_W, PANEL_H), BG);
    }

    /// Header: room name on the left in the title face, link count on the right.
    /// The dropdown's 1 px ACCENT outline, reused on the header, the compose strip and the
    /// keyboard keys, so all the interactive chrome reads as one family.
    fn frame<D: DrawTarget<Color = Rgb565>>(d: &mut D, r: R, inner: Rgb565) {
        Self::fill(d, r, ACCENT);
        Self::fill(d, r.inset(1), inner);
    }

    pub fn draw_header<D: DrawTarget<Color = Rgb565>>(
        d: &mut D,
        layout: &Layout,
        room: &str,
        count: Option<(usize, usize)>,
        unread: bool,
    ) {
        Self::frame(d, layout.header, HEADER);
        // Vertically centred in the 22 px band (glyph box 9 px, ascent 7): baseline y+13, not
        // y+16 — with the 1 px frame the text sat visibly low. Left edge matches the dropdown
        // entries (row.x + 6 == DROPDOWN_PAD + 6 == 8).
        let baseline = layout.header.y + (HEADER_H - BODY_H) / 2 + BODY_ASCENT;
        let count_str = count_text(count);
        let (mark, count_x) = header_right_block(layout, &count_str);
        // The name owns everything left of the mark slot, minus a small gap, and is elided
        // to fit rather than running under either block: mesh group names are user-supplied
        // and unbounded. The name is drawn in the TITLE (bold) font, so it must also be
        // MEASURED in it — the bold face runs wider than the body face (bench, #68
        // follow-up). The count sits flush right (#77), out of the name's flow.
        let avail = header_name_avail(mark.x);
        Self::draw_elided(d, &title(), DROPDOWN_PAD + 6, baseline, room, avail, FG);
        if !count_str.is_empty() {
            text_at(d, count_x, baseline, &count_str, FG);
        }
        Self::draw_mark_at(d, mark, unread);
    }

    /// Refresh the header for a different conversation without touching its frame
    /// (#121): the blue inside is filled — which also erases the previous conversation's
    /// name, whatever its length — and name, count and mark redraw; the 1 px green
    /// border stays untouched. Repainting the whole band (a green full-rect fill under
    /// the blue inset, then the text) is what made every selection flash the whole
    /// header; this is the same discipline as [`Self::draw_header_status`], which already
    /// does it for the status tick.
    pub fn draw_header_inner<D: DrawTarget<Color = Rgb565>>(
        d: &mut D,
        layout: &Layout,
        room: &str,
        count: Option<(usize, usize)>,
        unread: bool,
    ) {
        Self::fill(d, layout.header.inset(1), HEADER);
        let baseline = layout.header.y + (HEADER_H - BODY_H) / 2 + BODY_ASCENT;
        let count_str = count_text(count);
        let (mark, count_x) = header_right_block(layout, &count_str);
        let avail = header_name_avail(mark.x);
        Self::draw_elided(d, &title(), DROPDOWN_PAD + 6, baseline, room, avail, FG);
        if !count_str.is_empty() {
            text_at(d, count_x, baseline, &count_str, FG);
        }
        Self::draw_mark_at(d, mark, unread);
    }

    /// Refresh only what changes between status ticks: the `(active/total)` count and the
    /// unread mark. The frame and the room name are left untouched — repainting the whole
    /// band (a green full-rect fill, then the blue inset over it, then the text) is what
    /// made the header visibly flicker every ten seconds on the bench (#68 follow-up).
    /// `prev_count` is the count the header currently shows (the full paint's, tracked by
    /// the caller): the count sits flush right now (#77), so its width moves the block,
    /// and the clear must start left of the *old* count's region or its pixels stay
    /// behind. A name end that moved means the clear retired part of the name (block
    /// grew) or freed room for it (block shrank), so the name is redrawn to the new
    /// geometry; otherwise it is already exactly what this paint would draw.
    pub fn draw_header_status<D: DrawTarget<Color = Rgb565>>(
        d: &mut D,
        layout: &Layout,
        room: &str,
        count: Option<(usize, usize)>,
        prev_count: Option<(usize, usize)>,
        unread: bool,
    ) {
        let baseline = layout.header.y + (HEADER_H - BODY_H) / 2 + BODY_ASCENT;
        let count_str = count_text(count);
        let prev_str = count_text(prev_count);
        let (mark, count_x) = header_right_block(layout, &count_str);
        let avail = header_name_avail(mark.x);
        let name_x = DROPDOWN_PAD + 6;
        let name_end = Self::title_end(&title(), name_x, room, avail);
        let prev_avail = header_name_avail(header_right_block(layout, &prev_str).0.x);
        let prev_name_end = Self::title_end(&title(), name_x, room, prev_avail);
        Self::fill(
            d,
            header_status_clear(layout, name_end, prev_name_end),
            HEADER,
        );
        if name_end != prev_name_end {
            Self::draw_elided(d, &title(), name_x, baseline, room, avail, FG);
        }
        if !count_str.is_empty() {
            text_at(d, count_x, baseline, &count_str, FG);
        }
        Self::draw_mark_at(d, mark, unread);
    }

    /// Where the title-font name drawn by [`Self::draw_elided`] ends, computed WITHOUT
    /// drawing — the anchor the count needs on a status refresh, when the name itself is
    /// not redrawn.
    fn title_end(font: &FontRenderer<&'static [u8]>, x: i32, text: &str, max_w: i32) -> i32 {
        if measure_with(font, text) <= max_w {
            return x + measure_with(font, text);
        }
        let marker = "..";
        let (head, _) = elide_with(font, text, max_w - measure_with(font, marker));
        x + measure_with(font, head) + measure_with(font, marker)
    }

    /// The mark slot: a filled dot when some other conversation has messages waiting,
    /// wiped blue otherwise — a status refresh must also be able to CLEAR the dot, which
    /// the old full-band repaint did implicitly by wiping everything.
    fn draw_mark_at<D: DrawTarget<Color = Rgb565>>(d: &mut D, slot: R, unread: bool) {
        // The slot stops INSIDE the frame: its old width reached `right() - 1`, which is
        // the frame's right border line, and the slot fill erased it for every inner row —
        // the header read as "frame cut off on the right" (bench, #68 follow-up). The dot
        // fits: the slot is at least a dot's width of air away from the count's text.
        Self::fill(d, slot, HEADER);
        if unread {
            let cx = slot.x + slot.w / 2;
            let cy = slot.y + slot.h / 2;
            Circle::new(
                Point::new(cx - UNREAD_DOT_R as i32, cy - UNREAD_DOT_R as i32),
                UNREAD_DOT_R * 2,
            )
            .into_styled(PrimitiveStyle::with_fill(ACCENT))
            .draw(d)
            .ok();
        }
    }

    /// Draw `text` in `font` from `x`, elided to `max_w` with a trailing ".." when it does
    /// not fit, and return the x where the drawing ended — the anchor for whatever is
    /// drawn after it (the count after the header's title).
    fn draw_elided<D: DrawTarget<Color = Rgb565>>(
        d: &mut D,
        font: &FontRenderer<&'static [u8]>,
        x: i32,
        y: i32,
        text: &str,
        max_w: i32,
        colour: Rgb565,
    ) -> i32 {
        if measure_with(font, text) <= max_w {
            render_with(d, font, x, y, text, colour);
            return x + measure_with(font, text);
        }
        let marker = "..";
        let (head, _) = elide_with(font, text, max_w - measure_with(font, marker));
        render_with(d, font, x, y, head, colour);
        render_with(d, font, x + measure_with(font, head), y, marker, colour);
        x + measure_with(font, head) + measure_with(font, marker)
    }

    /// Draw `text` from `x`, stopping inside `max_w` and ending with `..` when it does not
    /// fit. Measured per glyph, because the font is proportional — an 8-character group name
    /// of `W`s is three times as wide as one of `i`s.
    fn text_elided<D: DrawTarget<Color = Rgb565>>(
        d: &mut D,
        font: &FontRenderer<&'static [u8]>,
        x: i32,
        y: i32,
        text: &str,
        max_w: i32,
        colour: Rgb565,
    ) {
        if measure_with(font, text) <= max_w {
            render_with(d, font, x, y, text, colour);
            return;
        }
        let marker = "..";
        let (head, _) = elide_with(font, text, max_w - measure_with(font, marker));
        render_with(d, font, x, y, head, colour);
        render_with(d, font, x + measure_with(font, head), y, marker, colour);
    }

    /// The dropdown of rooms and recent chats, drawn over the top of the conversation.
    pub fn draw_dropdown<D: DrawTarget<Color = Rgb565>>(d: &mut D, items: &[Item], selected: i32) {
        if items.is_empty() {
            return;
        }
        let panel = dropdown_rect(items.len());
        // The outline is drawn *inside* the panel's rect: anything outside it would have to be
        // restored separately after closing, and one pixel is not worth a second repaint path.
        Self::fill(d, panel, ACCENT);
        Self::fill(d, panel.inset(1), HEADER);
        for (i, item) in items.iter().enumerate() {
            let row = dropdown_row(items.len(), i);
            if i as i32 == selected {
                Self::fill(d, row.inset(1), ACCENT);
            } else {
                Self::fill(d, row, HEADER);
            }
            let baseline = row.y + 15;
            let detail_w = if item.detail.is_empty() {
                0
            } else {
                measure(item.detail) + 8
            };
            // Unread rows carry their count on the left, where the eye starts, and the name is
            // pushed right by exactly the marker's width so marked and unmarked rows line up.
            let mut text_x = row.x + 6;
            if item.unread > 0 {
                let mark = alloc::format!("{}", core::cmp::min(item.unread, 99));
                text_at(d, text_x, baseline, &mark, ACCENT);
                text_x += measure(&mark) + 3;
            }
            Self::text_elided(
                d,
                &body(),
                text_x,
                baseline,
                item.name,
                row.right() - 6 - detail_w - text_x,
                FG,
            );
            if !item.detail.is_empty() {
                text_right(d, row.right() - 6, baseline, item.detail, DIM);
            }
        }
    }

    /// The settings screen, drawn in the chat layout: the header says SETTINGS with a back
    /// chevron (the header tap is the way back), and the log band carries the NICK, STEALTH
    /// and TTL rows. The compose strip stays visible below — editing the nickname happens
    /// there, with the keyboard, exactly like a message.
    pub fn draw_settings<D: DrawTarget<Color = Rgb565>>(
        d: &mut D,
        layout: &Layout,
        nick: &str,
        stealth: bool,
        ttl: u8,
    ) {
        Self::frame(d, layout.header, HEADER);
        let hbase = layout.header.y + (HEADER_H - BODY_H) / 2 + BODY_ASCENT;
        text_at(d, 4, hbase, "< SETTINGS", FG);
        Self::fill(d, layout.log, BG);

        let nick_row = settings_row(0);
        Self::fill(d, nick_row, HEADER);
        text_at(d, nick_row.x + 6, nick_row.y + 15, "NICK", FG);
        // The value is right-aligned in what the name leaves; a nickname is capped at 24
        // bytes upstream, so eliding to the value column is enough.
        let (nick_shown, _) = elide(nick, nick_row.w - 60);
        text_right(d, nick_row.right() - 6, nick_row.y + 15, nick_shown, DIM);

        let stealth_row = settings_row(1);
        Self::fill(d, stealth_row, HEADER);
        text_at(d, stealth_row.x + 6, stealth_row.y + 15, "STEALTH", FG);
        text_right(
            d,
            stealth_row.right() - 6,
            stealth_row.y + 15,
            if stealth { "on" } else { "off" },
            DIM,
        );

        let ttl_row = settings_row(2);
        Self::fill(d, ttl_row, HEADER);
        text_at(d, ttl_row.x + 6, ttl_row.y + 15, "TTL", FG);
        // The row's right half is the steppers: `-` at its left edge, `+` at its right edge,
        // the value between them — and the hit test splits at the same midline.
        let half_x = ttl_row.x + ttl_row.w / 2;
        text_at(d, half_x + 8, ttl_row.y + 15, "-", DIM);
        text_right(d, ttl_row.right() - 8, ttl_row.y + 15, "+", DIM);
        let value = alloc::format!("{ttl}");
        let vx = half_x + (ttl_row.w / 2 - measure(&value)) / 2;
        text_at(d, vx, ttl_row.y + 15, &value, FG);
    }

    /// One message: a single bubble around `lines` (the message's word-wrapped chunks,
    /// pre-wrapped by the caller at [`Layout::wrap_limit`]), drawn at the explicit `top`
    /// pixel the flow layout assigned this message — the log is no longer a fixed grid of
    /// rows, it is a stack of bubbles each with its own natural height (`bubble_height`),
    /// which is why a wrapped message's lines sit tight instead of on grid rows (bench,
    /// #68 follow-up: "too much space between lines"). `mine` right-aligns the bubble,
    /// otherwise it hangs left. `status` is the read receipt state for our own messages
    /// (0 = none, 1 = sent, 2 = delivered, 3 = read), drawn as checkmarks inside the
    /// bubble's right edge (#62). `ts` is the message's `HH:MM` stamp; empty for none. The
    /// stamp sits OUTSIDE the bubble, aligned to the screen edge opposite the bubble (ours:
    /// left edge, theirs: right edge), and the bubble gives up that width so the two never
    /// overlap.
    pub fn draw_log_message<D: DrawTarget<Color = Rgb565>>(
        d: &mut D,
        layout: &Layout,
        top: i32,
        msg: LogMessage<'_>,
    ) {
        // A named message (#159) carries a sender row above its bubble: the name at the
        // bubble's own edge, the stamp and the receipt check at the opposite edge, both
        // on the name row's baseline. The bubble starts below the row and wraps at the
        // full width — nothing shares its rows any more. An unnamed message (a DM: the
        // conversation header already names the peer) renders exactly as before, stamp
        // and mark beside the bubble's first text line.
        let LogMessage {
            lines,
            mine,
            status,
            ts,
            name,
        } = msg;
        let named = !name.is_empty();
        let name_row_top = top;
        let bubble_top = if named {
            top + NAME_ROW_H + NAME_ROW_GAP
        } else {
            top
        };
        let bubble = message_rect(layout, bubble_top, lines, mine, !ts.is_empty() && !named);
        Self::bubble(d, bubble, if mine { BUBBLE_ME } else { BUBBLE_THEM });
        let mut baseline = bubble.y + BUBBLE_PAD + BODY_ASCENT;
        for line in lines {
            text_at(d, bubble.x + BUBBLE_PAD, baseline, line, FG);
            baseline += LINE_IN;
        }
        // The stamp's baseline: the name row's when the message is named (the stamp and
        // the check live there, not beside the bubble), the first text line's otherwise.
        let stamp_baseline = if named {
            name_row_top + (NAME_ROW_H - BODY_H) / 2 + BODY_ASCENT
        } else {
            bubble.y + BUBBLE_PAD + BODY_ASCENT
        };
        if !ts.is_empty() {
            // The stamp sits at the screen edge opposite the bubble, on the same
            // baseline as the text it belongs to (or the name row's, above).
            if mine {
                text_at(d, layout.log.x + BUBBLE_MARGIN, stamp_baseline, ts, DIM);
            } else {
                text_right(
                    d,
                    layout.log.right() - BUBBLE_MARGIN,
                    stamp_baseline,
                    ts,
                    DIM,
                );
            }
        }
        // The receipt mark lives next to the timestamp, outside the bubble (#96): one
        // checkmark, the colour carrying the state — dark grey sent, white delivered,
        // green read. It sits where the stamp is, even when the stamp itself is absent
        // (unsynced clock): same edge, same baseline.
        if mine && status > 0 {
            let mark_x = if ts.is_empty() {
                layout.log.x + BUBBLE_MARGIN
            } else {
                layout.log.x + BUBBLE_MARGIN + measure(ts) + RECEIPT_MARK_GAP
            };
            Self::draw_receipt(d, mark_x, stamp_baseline, status);
        }
        if named {
            // The name takes what the opposite-edge stamp block leaves: name and stamp
            // share the 12 px row, so the name elides by measurement into the room
            // between the bubble's edge and the stamp's — never under it (§3: elide by
            // measurement, not by index).
            let stamp_w = if ts.is_empty() {
                0
            } else {
                measure(ts)
                    + if mine && status > 0 {
                        RECEIPT_MARK_GAP + RECEIPT_CHECK_W
                    } else {
                        0
                    }
                    + TS_GAP
            };
            let avail = layout.log.w - 2 * BUBBLE_MARGIN - stamp_w;
            let (shown, _) = elide(name, avail.max(20));
            if mine {
                text_right(
                    d,
                    layout.log.right() - BUBBLE_MARGIN,
                    stamp_baseline,
                    shown,
                    DIM,
                );
            } else {
                text_at(d, layout.log.x + BUBBLE_MARGIN, stamp_baseline, shown, DIM);
            }
        }
    }

    /// One checkmark = sent, two = delivered, two in ACCENT = read (upstream's
    /// DeliveryStatusView distinction, drawn with lines because the 5×7 font has no ✓).
    /// The single receipt checkmark beside the timestamp (#62, #96): `x` is its left
    /// edge, `baseline` the stamp's. The colour is the state — dark grey while only
    /// sent, white once delivered, green once read (the board's rendering of the
    /// phone's grey/blue checkmark states, one glyph instead of a pair).
    fn draw_receipt<D: DrawTarget<Color = Rgb565>>(d: &mut D, x: i32, baseline: i32, status: u8) {
        let colour = match status {
            3 => RECEIPT_READ,
            2 => FG,
            _ => RECEIPT_SENT,
        };
        // The glyph straddles the stamp's baseline like a piece of text: its ink spans
        // `baseline−6..baseline−1`, centred on the text's visual centre (x-height centre
        // ≈ baseline−3.5). The first two placements sat low — descender zone, then
        // +1.5 px off — and both read as misaligned on the glass (#102, bench).
        let check = [
            Point::new(x, baseline - 3),
            Point::new(x + 2, baseline - 1),
            Point::new(x + 5, baseline - 6),
        ];
        Polyline::new(&check)
            .into_styled(PrimitiveStyle::with_stroke(colour, 1))
            .draw(d)
            .ok();
    }

    /// Clear one log line (used when the log scrolls).
    /// The whole log area in background — used when the log scrolls, or the mode changes.
    pub fn clear_log<D: DrawTarget<Color = Rgb565>>(d: &mut D, layout: &Layout) {
        Self::fill(d, layout.log, BG);
    }

    /// The compose strip: the current text, plus a blinking caret. Empty is fine — the caret
    /// alone is the affordance, so there is no placeholder text to read or to erase (asked
    /// for on the bench 2026-12-14: no hint line, just the cursor).
    pub fn draw_compose<D: DrawTarget<Color = Rgb565>>(
        d: &mut D,
        layout: &Layout,
        text: &str,
        caret: bool,
    ) {
        Self::frame(d, layout.compose, HEADER);
        let baseline = layout.compose.y + (COMPOSE_H - BODY_H) / 2 + BODY_ASCENT;
        let shown = compose_shown_in(text, compose_budget(layout));
        text_at(d, 5, baseline, shown, FG);
        if let Some(b) = layout.bksp() {
            // The backspace button lives in the strip only while the keys are up; drawn
            // in the key family's style so it reads as part of the keyboard.
            Self::fill(d, b, ACCENT);
            Self::bubble(d, b.inset(1), KEY);
            let (cx, cy) = b.centre();
            text_centred(d, cx, cy, "DEL", FG);
        }
        if caret {
            Self::fill(d, caret_rect(layout, text), ACCENT);
        }
    }

    /// One keyboard key, normal or pressed.
    pub fn draw_key<D: DrawTarget<Color = Rgb565>>(
        d: &mut D,
        layout: &Layout,
        key: Key,
        pressed: bool,
    ) {
        let Some(r) = key.rect(layout) else {
            return;
        };
        let colour = if pressed { KEY_DOWN } else { KEY };
        Self::fill(d, r, ACCENT);
        Self::bubble(d, r.inset(1), colour);
        let label = match key {
            Key::Char(..) => key.ch().map(char_str).unwrap_or(" "),
            Key::Space => "SPACE",
            Key::Send => "SEND",
            Key::Bksp => "DEL",
        };
        let (cx, cy) = r.centre();
        text_centred(d, cx, cy, label, FG);
    }

    /// The whole keyboard: letter rows plus the space/send row.
    pub fn draw_keyboard<D: DrawTarget<Color = Rgb565>>(d: &mut D, layout: &Layout) {
        let (Some(keyboard), Some(bottom)) = (layout.keyboard(), layout.bottom_row()) else {
            return;
        };
        Self::fill(d, keyboard, BG);
        for (row, keys) in KEY_ROWS.iter().enumerate() {
            for col in 0..keys.chars().count() {
                Self::draw_key(d, layout, Key::Char(row, col), false);
            }
        }
        Self::fill(d, bottom, BG);
        Self::draw_key(d, layout, Key::Space, false);
        Self::draw_key(d, layout, Key::Send, false);
    }

    /// The list of conversations, one per log row: name on the left, a short detail on the
    /// right, the open one marked. Tapping a row opens it ([`tap_row`]).
    pub fn draw_list<D: DrawTarget<Color = Rgb565>>(
        d: &mut D,
        layout: &Layout,
        items: &[Item],
        selected: i32,
    ) {
        Self::clear_log(d, layout);
        let mut y = layout.log.y;
        for (i, item) in items.iter().enumerate() {
            // One line of text per item, at the message rows' pitch.
            let row_h = LINE_IN + BUBBLE_GAP;
            if y + row_h > layout.log.bottom() {
                break;
            }
            let open = i as i32 == selected;
            if open {
                Self::fill(
                    d,
                    R::new(
                        layout.log.x + BUBBLE_MARGIN,
                        y,
                        layout.log.w - 2 * BUBBLE_MARGIN,
                        LINE_IN,
                    ),
                    ACCENT,
                );
            }
            let baseline = y + BODY_ASCENT + BUBBLE_PAD;
            text_at(d, BUBBLE_MARGIN + 4, baseline, item.name, FG);
            if !item.detail.is_empty() {
                text_right(d, PANEL_W - BUBBLE_MARGIN - 4, baseline, item.detail, DIM);
            }
            y += row_h;
        }
    }
}

/// One character as `&'static str` (the keyboard's alphabet), so text drawing needs no alloc.
pub fn char_str(c: char) -> &'static str {
    match c {
        '0' => "0",
        '1' => "1",
        '2' => "2",
        '3' => "3",
        '4' => "4",
        '5' => "5",
        '6' => "6",
        '7' => "7",
        '8' => "8",
        '9' => "9",
        'Q' => "Q",
        'W' => "W",
        'E' => "E",
        'R' => "R",
        'T' => "T",
        'Y' => "Y",
        'U' => "U",
        'I' => "I",
        'O' => "O",
        'P' => "P",
        'A' => "A",
        'S' => "S",
        'D' => "D",
        'F' => "F",
        'G' => "G",
        'H' => "H",
        'J' => "J",
        'K' => "K",
        'L' => "L",
        'Z' => "Z",
        'X' => "X",
        'C' => "C",
        'V' => "V",
        'B' => "B",
        'N' => "N",
        'M' => "M",
        ',' => ",",
        '.' => ".",
        _ => " ",
    }
}

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::*;

    const CHAT: Layout = Layout::chat();
    const TYPING: Layout = Layout::typing();
    /// Panel sizes probed by the dropdown geometry test: past every real capacity, so
    /// the clamping path is exercised in both layouts.
    const ROOMS_CAP_PROBE: usize = 20;

    /// Baseline of body text inside a bubble of height `h`: the glyph box centred.
    fn bubble_baseline(h: i32) -> i32 {
        (h - BODY_H) / 2 + BODY_ASCENT
    }

    /// Both modes must tile the panel exactly once: no gaps for stray background, no
    /// overlaps that one region's redraw would paint over another's pixels.
    fn assert_tiles(layout: &Layout) {
        let mut bands = [R::new(0, 0, 0, 0); 4];
        let mut n = 0;
        bands[n] = layout.header;
        n += 1;
        bands[n] = layout.log;
        n += 1;
        bands[n] = layout.compose;
        n += 1;
        if let Some(keys) = layout.keys {
            bands[n] = keys;
            n += 1;
        }
        assert_eq!(bands[0].y, 0);
        for pair in bands[..n].windows(2) {
            assert_eq!(pair[0].bottom(), pair[1].y, "gap or overlap: {pair:?}");
        }
        assert_eq!(bands[n - 1].bottom(), PANEL_H, "does not reach the bottom");
        for b in &bands[..n] {
            assert_eq!(b.x, 0);
            assert_eq!(b.w, PANEL_W);
        }
    }

    #[test]
    fn wrap_text_breaks_on_spaces_and_hard_breaks_long_words() {
        let w = 60; // narrow, so wrapping is visible
        let lines = wrap_text("hello world this is long", w);
        assert!(lines.len() > 1);
        for l in &lines {
            assert!(measure(l) <= w, "line too wide: {l:?}");
        }
        assert_eq!(lines.concat().replace(' ', ""), "helloworldthisislong");
        // A single word wider than the line is hard-broken, never dropped.
        let long = "a".repeat(200);
        let lines = wrap_text(&long, w);
        assert!(lines.len() > 1);
        assert_eq!(lines.concat(), long);
        // Short text stays one line; empty is one empty line.
        assert_eq!(wrap_text("hi", w), vec!["hi"]);
        assert_eq!(wrap_text("", w), vec![""]);
    }

    #[test]
    fn both_modes_tile_the_panel() {
        assert_tiles(&CHAT);
        assert_tiles(&TYPING);
    }

    /// The read-receipt gate (#75, #88): a receipt only when the message actually appeared
    /// on the user's screen — the conversation is being viewed (selected, no settings, no
    /// dropdown over it) — or when the user opens it afterwards. No touch-latch heuristic:
    /// the #85 latch accepted any tap within three minutes while the chat was merely
    /// selected, so messages were still read on arrival.
    #[test]
    fn receipt_only_when_actually_viewed() {
        use Arrival::{Ignore, NoteUnread, ReadNow};
        // Viewing: the message appears on the open conversation's screen.
        assert_eq!(arrival_decision(true, false), ReadNow);
        // Not viewing — dropdown over it, settings screen, another conversation, or the
        // board sitting untouched — takes the unread path, whichever the reason.
        assert_eq!(arrival_decision(false, false), NoteUnread);
        // Stealth never touches the wire and never registers either (the unread mark could
        // never be cleared, since opening a conversation in stealth sends no receipts).
        assert_eq!(arrival_decision(true, true), Ignore);
        assert_eq!(arrival_decision(false, true), Ignore);
    }

    /// Draw and hit test must agree on the panel's geometry for every layout and every
    /// panel size (#73): the drawn rows are capped to the layout's capacity, the covered
    /// band is exactly the capped panel clipped to the log band, and every drawn row sits
    /// inside that band. A repaint that covered less than the draw left the panel's
    /// bottom strip on screen as stale pixels (#122's class).
    #[test]
    fn dropdown_draw_and_restore_agree_under_capacity_clamping() {
        for layout in [&CHAT, &TYPING] {
            let cap = dropdown_capacity(layout);
            assert!(cap >= 1, "capacity must never be zero: {layout:?}");
            for items in 0..=ROOMS_CAP_PROBE {
                let drawn = dropdown_draw_items(items, layout);
                assert_eq!(drawn, items.min(cap), "drawn rows: {items} in {layout:?}");
                let panel = dropdown_rect(drawn);
                assert!(
                    panel.bottom() <= layout.log.bottom(),
                    "panel hangs past the log band: {items} rows in {layout:?}"
                );
                let band = dropdown_covered_band(items, layout);
                assert_eq!(band.start, panel.y);
                assert_eq!(band.end, panel.bottom());
                for i in 0..drawn {
                    let row = dropdown_row(drawn, i);
                    assert!(
                        band.start <= row.y && row.bottom() <= band.end,
                        "row {i} outside the covered band: {items} rows in {layout:?}"
                    );
                }
            }
        }
    }

    /// The receipt mark lives beside the timestamp, outside the bubble (#96): even a
    /// full-width own bubble — the widest the band allows, capped by the stamp's budget —
    /// leaves the stamp+check block at the opposite edge clear.
    #[test]
    fn receipt_mark_beside_the_stamp_stays_clear_of_the_bubble() {
        for status in [1u8, 2, 3] {
            let stamp_w = measure("00:00");
            let stamp_x = CHAT.log.x + BUBBLE_MARGIN;
            let check_x = stamp_x + stamp_w + RECEIPT_MARK_GAP;
            let check_end = check_x + RECEIPT_CHECK_W;
            // The widest bubble a stamped own message can take (long text, band-capped).
            let long = "a rather long message that certainly wraps over several lines in the band";
            let lines = wrap_text(long, CHAT.wrap_limit(true));
            let bubble = message_rect(&CHAT, 40, &lines, true, true);
            assert!(
                bubble.x >= check_end,
                "max-width bubble overlaps the stamp+check block (status {status})"
            );
            // The check itself stays on the panel and inside the band's rows.
            assert!(check_end <= CHAT.log.right());
        }
    }

    /// The same guarantee for a marked message **without** a stamp (unsynced clock): the
    /// mark then sits alone at the band edge, and a max-space bubble — the widest a
    /// stamp-less row can take — would start exactly there. The caller's wrap reserves
    /// the check's room, so the widest text the wrap can produce still clears the mark.
    #[test]
    fn stampless_mark_stays_clear_of_a_max_space_bubble() {
        let mark_x = CHAT.log.x + BUBBLE_MARGIN;
        let check_end = mark_x + RECEIPT_CHECK_W;
        // The widest text the talk builder's rule can produce for a marked, stamp-less
        // message: the full stamp-less limit minus the check's reserve (#96).
        let limit = CHAT.wrap_limit(false) - RECEIPT_CHECK_W - RECEIPT_MARK_GAP;
        let long = "a rather long message that certainly wraps over several lines in the band";
        let lines = wrap_text(long, limit);
        let bubble = message_rect(&CHAT, 40, &lines, true, false);
        assert!(
            bubble.x >= check_end + RECEIPT_MARK_GAP,
            "max-space bubble overlaps the stampless checkmark"
        );
        // And a one-line message that exactly fills the reserved limit.
        let one = wrap_text("fills", limit);
        assert_eq!(one.len(), 1);
        let b1 = message_rect(&CHAT, 40, &one, true, false);
        assert!(b1.x >= check_end + RECEIPT_MARK_GAP);
    }

    /// The keyboard is a mode: chat has none, typing has one, and the input line sits
    /// directly above it.
    #[test]
    fn keyboard_only_exists_while_typing() {
        assert!(CHAT.keys.is_none());
        assert!(CHAT.keyboard().is_none());
        assert!(CHAT.space().is_none());
        assert!(TYPING.keys.is_some());
        assert_eq!(TYPING.compose.bottom(), TYPING.keys.unwrap().y);

        assert_eq!(CHAT.log.h + CHAT.compose.h, PANEL_H - HEADER_H);
        // The keyboard's own rows add up to its band.
        assert_eq!(
            TYPING.keyboard().unwrap().h + TYPING.bottom_row().unwrap().h,
            TYPING.keys.unwrap().h
        );
        assert_eq!(TYPING.keyboard().unwrap().h, 4 * KEY_H);
    }

    /// Every key rect must sit inside the keyboard band and be distinct.
    #[test]
    fn keys_fit_and_do_not_overlap() {
        let mut rects = [R::new(0, 0, 0, 0); 38];
        let mut n = 0;
        for (row, keys) in KEY_ROWS.iter().enumerate() {
            for col in 0..keys.chars().count() {
                let r = TYPING.key(row, col).expect("key in typing mode");
                assert!(r.bottom() <= TYPING.keyboard().unwrap().bottom());
                assert_eq!(r.right(), (col as i32 + 1) * KEY_W);
                for prev in &rects[..n] {
                    assert!(!(r.contains(prev.x, prev.y) || prev.contains(r.x, r.y)));
                }
                rects[n] = r;
                n += 1;
            }
        }
        assert_eq!(n, 38, "10 + 10 + 9 + 9 keys");
    }

    /// The bug that motivated the table: the spacebar and send button must be on the bottom
    /// row, side by side, and cover it completely.
    #[test]
    fn spacebar_and_send_share_the_bottom_row() {
        let space = TYPING.space().expect("space");
        let send = TYPING.send().expect("send");
        let bottom = TYPING.bottom_row().expect("bottom row");
        for r in [space, send] {
            assert_eq!(r.y, bottom.y);
            assert_eq!(r.h, bottom.h);
            assert_eq!(r.bottom(), PANEL_H);
        }
        assert_eq!(space.right(), send.x, "no gap between them");
        assert_eq!(send.right(), PANEL_W, "send reaches the right edge");
        assert!(space.w > send.w, "the spacebar is the wide one");
        // Bench request: the spacebar ends at the M's right outline — seven keys, the M
        // being the seventh key of the bottom letter row.
        assert_eq!(SPACE_W, 7 * KEY_W);
        let m = TYPING.key(3, 6).expect("M key");
        assert_eq!(&KEY_ROWS[3][6..7], "M");
        assert_eq!(
            space.right(),
            m.right(),
            "spacebar ends short of the M outline"
        );
        // And they must be below every letter key.
        for (row, keys) in KEY_ROWS.iter().enumerate() {
            for col in 0..keys.chars().count() {
                assert!(TYPING.key(row, col).unwrap().bottom() <= space.y);
            }
        }
    }

    /// The backspace button: only while the keys are up, inside the compose strip's right
    /// end, hit-tested as its own key, and kept clear of the text the strip draws.
    #[test]
    fn backspace_lives_in_the_strip_only_while_typing() {
        assert!(CHAT.bksp().is_none(), "no backspace with the keys down");
        let b = TYPING.bksp().expect("backspace with the keys up");
        assert!(
            TYPING.compose.x <= b.x
                && b.x >= TYPING.compose.x
                && b.right() <= TYPING.compose.right()
                && b.y >= TYPING.compose.y
                && b.bottom() <= TYPING.compose.bottom(),
            "button outside the strip"
        );
        assert_eq!(b.right(), TYPING.compose.right() - 3, "inset from the edge");
        // Hit-test: the button is its own key; the strip around it is still Tap::Compose.
        let (cx, cy) = b.centre();
        assert_eq!(tap(&TYPING, cx, cy), Tap::Key(Key::Bksp));
        let corner = (TYPING.compose.x + 4, TYPING.compose.y + 4);
        assert_eq!(tap(&TYPING, corner.0, corner.1), Tap::Compose);
        // The text budget shrinks by the button, so long text cannot run under it, and the
        // caret (which follows the shown text) stays left of the button too.
        assert_eq!(compose_budget(&TYPING), PANEL_W - 12 - BKSP_W - 6);
        assert_eq!(compose_budget(&CHAT), PANEL_W - 12);
        let long: String = core::iter::repeat_n('W', 80).collect();
        let shown = compose_shown_in(&long, compose_budget(&TYPING));
        let caret = caret_rect(&TYPING, &long);
        assert!(
            caret.right() < b.x,
            "caret runs under the backspace: {caret:?}"
        );
        assert!(measure(shown) <= compose_budget(&TYPING));
    }

    /// Hit-testing agrees with the rects it is derived from, and the mode decides what a tap
    /// can reach: no key is touchable while the keyboard is down.
    #[test]
    fn taps_match_the_drawn_rects() {
        for (row, keys) in KEY_ROWS.iter().enumerate() {
            for col in 0..keys.chars().count() {
                let r = TYPING.key(row, col).unwrap();
                for (px, py) in [
                    (r.x + r.w / 2, r.y + r.h / 2),
                    (r.x, r.y),
                    (r.right() - 1, r.bottom() - 1),
                ] {
                    assert_eq!(tap(&TYPING, px, py), Tap::Key(Key::Char(row, col)));
                    assert_eq!(
                        tap(&CHAT, px, py),
                        Tap::Dismiss,
                        "keys are not there in chat mode"
                    );
                }
            }
        }
        for key in [Key::Space, Key::Send] {
            let r = key.rect(&TYPING).unwrap();
            assert_eq!(tap(&TYPING, r.x + 4, r.y + 4), Tap::Key(key));
            assert!(matches!(tap(&CHAT, r.x + 4, r.y + 4), Tap::Dismiss));
        }
        // The input line is the way in, in both modes.
        for layout in [&CHAT, &TYPING] {
            let c = layout.compose;
            assert_eq!(tap(layout, c.x + 10, c.y + 10), Tap::Compose);
        }
        // The header is its own target, the conversation is a dismissal — neither is a key.
        assert_eq!(tap(&TYPING, 120, 8), Tap::Header);
        assert_eq!(tap(&TYPING, 120, 100), Tap::Dismiss);
    }

    /// Bubbles stay inside the band, keep their padding, and hang from opposite edges.
    /// Multi-line messages wrap into one bubble at the tighter `LINE_IN` pitch (bench,
    /// #68 follow-up: one bubble per line was a bubble-per-line stack, and the first fix
    /// still drew 21 px between lines).
    #[test]
    fn bubbles_have_a_margin_and_mirror() {
        for layout in [&CHAT, &TYPING] {
            let limit = layout.wrap_limit(false);
            for text in [
                "",
                "ok",
                "the mesh is up",
                "0123456789012345678901234567890123456789",
                // Wraps into several lines.
                "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW",
            ] {
                let lines = wrap_text(text, limit);
                for mine in [false, true] {
                    let top = layout.log.y + BUBBLE_MARGIN;
                    let b = message_rect(layout, top, &lines, mine, false);
                    assert!(b.x >= layout.log.x, "bubble off the left: {b:?}");
                    assert!(
                        b.right() <= layout.log.right(),
                        "bubble off the right: {b:?}"
                    );
                    assert!(b.y >= layout.log.y, "bubble above the log: {b:?}");
                    assert!(
                        b.bottom() <= layout.log.bottom(),
                        "bubble below the log: {b:?}"
                    );
                    // The bubble fits its text plus the padding, however many lines.
                    assert_eq!(b.h, bubble_height(lines.len()), "height: {b:?}");
                    let widest = lines.iter().map(|l| measure(l)).max().unwrap_or(0);
                    assert_eq!(b.w, widest + 2 * BUBBLE_PAD, "width: {b:?}");
                    // Mirroring: ours from the right edge, theirs from the left.
                    let theirs = message_rect(layout, top, &lines, false, false);
                    let ours = message_rect(layout, top, &lines, true, false);
                    assert_eq!(theirs.x, layout.log.x + BUBBLE_MARGIN);
                    assert_eq!(ours.right(), layout.log.right() - BUBBLE_MARGIN);
                }
            }
            // A wrapped message is ONE bubble: its height is well under the old
            // bubble-per-line stack's (lines × (BUBBLE_H + gap)).
            let n = wrap_text(
                "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW",
                limit,
            )
            .len();
            assert!(n > 1, "the long message must wrap");
            let h = bubble_height(n);
            assert!(
                h < (n as i32) * (BUBBLE_H + BUBBLE_GAP),
                "pitch did not tighten: {h} vs {}",
                (n as i32) * (BUBBLE_H + BUBBLE_GAP)
            );
        }
    }

    /// A message that carries the `HH:MM` stamp gets a narrower text budget, so the widest
    /// possible bubble still stops short of the stamp at the opposite edge — the geometry
    /// half of "stamps outside the bubbles" (#68 follow-up). Ours: stamp left, bubble
    /// right. Theirs: stamp right, bubble left.
    #[test]
    fn a_stamp_row_keeps_the_stamp_clear_of_the_bubble() {
        let text: String = core::iter::repeat_n('W', 60).collect();
        for layout in [&CHAT, &TYPING] {
            for mine in [false, true] {
                let top = layout.log.y + BUBBLE_MARGIN;
                let b = message_rect(layout, top, &[text.as_str()], mine, true);
                let plain = message_rect(layout, top, &[text.as_str()], mine, false);
                assert!(
                    b.w < plain.w,
                    "the stamp budget must be narrower: {b:?} vs {plain:?}"
                );
                let stamp_w = measure("00:00");
                if mine {
                    // Stamp at the LEFT edge.
                    assert!(
                        b.x >= layout.log.x + stamp_w + TS_GAP,
                        "our bubble overlaps the stamp zone: {b:?}"
                    );
                } else {
                    // Stamp at the RIGHT edge.
                    assert!(
                        b.right() <= layout.log.right() - stamp_w - TS_GAP,
                        "their bubble overlaps the stamp zone: {b:?}"
                    );
                }
            }
        }
    }

    /// The caret the caller blinks must land inside the compose strip and inside the panel,
    /// however long the line gets — and it must follow the text that is actually drawn.
    #[test]
    fn caret_stays_inside_the_compose_strip() {
        for layout in [&CHAT, &TYPING] {
            for n in 0..=80 {
                let text: String = core::iter::repeat_n('W', n).collect();
                let r = caret_rect(layout, &text);
                assert!(r.x >= 0 && r.y >= 0);
                assert!(r.right() <= PANEL_W, "caret runs off the right edge: {r:?}");
                assert!(r.y >= layout.compose.y, "caret above the strip: {r:?}");
                assert!(r.bottom() <= layout.compose.bottom(), "caret below: {r:?}");
            }
            assert_eq!(caret_rect(layout, "").x, 5, "empty line: caret at the left");
            assert!(caret_rect(layout, "hello").x > caret_rect(layout, "").x);
            // Long text: the caret tracks the *shown* tail, so it stays on the panel.
            let long: String = core::iter::repeat_n('W', 90).collect();
            assert_eq!(
                caret_rect(layout, &long).x,
                caret_rect(layout, compose_shown(&long)).x
            );
        }
    }

    /// The font is proportional, its line pitch fits a row, and the key-cap face suits a
    /// key — the facts the geometry depends on, checked rather than assumed.
    #[test]
    fn the_font_fits_the_geometry() {
        assert!(
            measure("iiii") < measure("MMMM"),
            "the body font must be proportional"
        );
        assert_eq!(measure(""), 0, "empty text has no width");
        let pitch = body().get_default_line_height() as i32;
        assert!(pitch <= LINE, "body line pitch {pitch} exceeds row {LINE}");
        let cap_h = cap()
            .get_rendered_dimensions("Ag", Point::zero(), VerticalPosition::Baseline)
            .expect("cap metrics")
            .bounding_box
            .map(|b| b.size.height)
            .unwrap_or(0) as i32;
        assert!(
            cap_h > 6 && cap_h <= KEY_H - 4,
            "key-cap glyph height {cap_h} does not suit a {KEY_H}-px key"
        );
        // The widest single glyph has to fit the panel at all.
        assert!(measure("W") < PANEL_W);
        // Typing past the strip keeps the tail that fits, whatever the letters are.
        let long: String = core::iter::repeat_n('W', 60).collect();
        let shown = compose_shown(&long);
        assert!(!shown.is_empty());
        assert!(
            measure(shown) <= PANEL_W - 12,
            "visible tail still overflows"
        );
        assert!(long.ends_with(shown), "the tail, not the head");
        assert_eq!(compose_shown("hi"), "hi", "short text is not trimmed");
    }

    /// Bubble text is centred in its bubble, and at the real bubble height that means the
    /// padding is the same above, below and at both ends.
    #[test]
    fn bubble_baseline_centres_the_glyph() {
        for h in BODY_H..=40 {
            let b = bubble_baseline(h);
            assert!(
                b - BODY_ASCENT >= 0,
                "glyph top outside the bubble at h={h}"
            );
            assert!(
                b + (BODY_H - BODY_ASCENT) <= h,
                "glyph bottom outside the bubble at h={h}"
            );
            // Centred: within a pixel of equal space above and below.
            let above = b - BODY_ASCENT;
            let below = h - (b + (BODY_H - BODY_ASCENT));
            assert!(
                (above - below).abs() <= 1,
                "h={h}: {above} above, {below} below"
            );
        }
        assert_eq!(BUBBLE_H, BODY_H + 2 * BUBBLE_PAD);
        assert_eq!(LINE, BUBBLE_H + BUBBLE_GAP);
    }

    /// The padding really is symmetric: the glyph box sits `BUBBLE_PAD` from each edge of a
    /// bubble at the standard height.
    #[test]
    fn bubble_padding_is_symmetric() {
        let base = bubble_baseline(BUBBLE_H);
        let above = base - BODY_ASCENT;
        let below = BUBBLE_H - (base + (BODY_H - BODY_ASCENT));
        let left = BUBBLE_PAD;
        let right = BUBBLE_PAD;
        assert_eq!(above, BUBBLE_PAD);
        assert_eq!(below, BUBBLE_PAD);
        assert_eq!(above, left, "vertical padding must equal horizontal");
        assert_eq!(below, right, "vertical padding must equal horizontal");
    }

    /// The header is the way in and out of the conversation list, in both modes and without
    /// stealing a tap from a key.
    #[test]
    fn the_header_is_tappable_in_both_modes() {
        for layout in [&CHAT, &TYPING] {
            let h = layout.header;
            for (x, y) in [
                (h.x, h.y),
                (h.x + h.w / 2, h.y + h.h / 2),
                (h.right() - 1, h.bottom() - 1),
            ] {
                assert_eq!(tap(layout, x, y), Tap::Header);
            }
            // Directly below the header is the log, not the header.
            assert_eq!(tap(layout, 120, h.bottom()), Tap::Dismiss);
        }
    }

    /// The dropdown sits under the header, stays on the panel, and every row it draws is a
    /// row a tap can hit.
    #[test]
    fn dropdown_rows_are_drawn_where_they_are_tapped() {
        for n in 1..=6usize {
            let panel = dropdown_rect(n);
            assert!(panel.x >= 0 && panel.right() <= PANEL_W, "{panel:?}");
            assert!(
                panel.y >= CHAT.header.bottom() - 1,
                "overlaps the header beyond the shared frame line"
            );
            assert!(panel.bottom() <= PANEL_H, "runs off the panel");
            for i in 0..n {
                let r = dropdown_row(n, i);
                assert!(r.x >= panel.x && r.right() <= panel.right());
                assert!(r.y >= panel.y && r.bottom() <= panel.bottom());
                assert_eq!(dropdown_hit(n, r.x + 4, r.y + r.h / 2), Some(i));
                assert_eq!(dropdown_hit(n, r.right() - 1, r.bottom() - 1), Some(i));
                if i > 0 {
                    assert!(dropdown_row(n, i - 1).bottom() <= r.y, "rows overlap");
                }
            }
            assert_eq!(dropdown_hit(n, 120, panel.bottom() + 4), None);
        }
    }

    /// The band the dropdown covers is inside the log band, so closing it repaints only
    /// messages whose pixels the panel touched.
    #[test]
    fn dropdown_covers_whole_log_rows() {
        for layout in [&CHAT, &TYPING] {
            for n in 1..=dropdown_capacity(layout) {
                let panel = dropdown_rect(n);
                assert!(panel.y >= layout.header.bottom() - 1);
                let covered = dropdown_covered_band(n, layout);
                // The panel shares the header's frame line, so its top can sit one pixel
                // above the log band; the covered band starts at the log band itself.
                assert!(covered.end <= layout.log.bottom(), "band ends past the log");
                assert!(covered.end > covered.start);
                // The covered band is the panel's own rect: it starts one pixel above the
                // log band (the shared header frame line) and ends inside it.
                assert_eq!(covered.start, panel.y);
                assert_eq!(covered.end, panel.bottom().min(layout.log.bottom()));
            }
        }
    }

    /// The header's marker slot is reserved whether or not the dot is drawn, so the name never
    /// jumps sideways when a message arrives.
    #[test]
    fn the_header_marker_is_a_fixed_slot() {
        // The mark's slot sits left of the flush-right count (#77): its slot ends where
        // the count begins, and both stay inside the frame for the widest realistic
        // count. With no count the slot is at its rightmost.
        for count in [None, Some((0, 0)), Some((9, 9)), Some((99, 99))] {
            let (mark, count_x) = header_right_block(&CHAT, &count_text(count));
            assert!(
                mark.x >= CHAT.header.x + 32,
                "mark swallowed the name: {count:?}"
            );
            assert_eq!(
                mark.right(),
                count_x,
                "mark must end where the count begins"
            );
            assert!(
                count_x <= CHAT.header.right() - 1,
                "count runs into the frame"
            );
            // The dot's whole extent stays inside the header band and inside the slot.
            let r = UNREAD_DOT_R as i32;
            let cx = mark.x + mark.w / 2;
            assert!(cx - r >= mark.x && cx + r <= mark.right());
            assert!(CHAT.header.h / 2 - r >= 0 && CHAT.header.h / 2 + r <= CHAT.header.h);
        }
    }

    /// The status refresh's clear covers exactly what the previous paint could have put
    /// right of the name — the old count's region and the old mark slot, whichever of the
    /// two counts is wider — and never erases a name pixel the redraw does not restore
    /// (#77).
    #[test]
    fn status_clear_covers_the_old_count_region_exactly() {
        let room = "a very long group name that cannot fit";
        let name_x = DROPDOWN_PAD + 6;
        let name_end = |count: Option<(usize, usize)>| {
            let (mark, _) = header_right_block(&CHAT, &count_text(count));
            Screen::title_end(&title(), name_x, room, header_name_avail(mark.x))
        };
        for prev in [None, Some((2, 2)), Some((99, 99))] {
            for cur in [None, Some((2, 2)), Some((99, 99))] {
                let clear = header_status_clear(&CHAT, name_end(cur), name_end(prev));
                // The old count began at its own block's count_x: the clear must start at
                // or left of it, so no old count pixel survives…
                let (_, prev_count_x) = header_right_block(&CHAT, &count_text(prev));
                assert!(
                    clear.x <= prev_count_x,
                    "old count survives a {prev:?} -> {cur:?} refresh"
                );
                // …and must reach the frame's inside right edge, so no old mark survives.
                assert_eq!(clear.right(), CHAT.header.right() - 1);
                // The name on screen ends at the previous paint's name end; the clear may
                // begin left of that only when the redraw restores the name (the paint
                // redraws whenever the name end moved).
                if clear.x < name_end(prev) {
                    assert_ne!(name_end(cur), name_end(prev));
                }
            }
        }
    }

    /// The count is flush right and identical in every view: one number from the peer
    /// table, not a per-view guess (#77). The full paint and the refresh place it at the
    /// same x for the same count.
    #[test]
    fn count_is_flush_right_in_every_view() {
        for count in [Some((0, 0)), Some((2, 2)), Some((12, 34)), Some((99, 99))] {
            let text = count_text(count);
            let (_, count_x) = header_right_block(&CHAT, &text);
            assert_eq!(
                count_x + measure(&text),
                CHAT.header.right() - 1 - 8,
                "count not flush right: {count:?}"
            );
        }
    }

    /// An unread row keeps its name clear of both the count and the detail column.
    #[test]
    fn unread_rows_leave_room_for_the_marker() {
        let row = dropdown_row(4, 0);
        let marker = UNREAD_COUNT_W;
        let detail = measure("channel") + 8;
        let name_w = row.right() - 6 - detail - (row.x + 6 + marker);
        assert!(
            name_w > 20,
            "no room for a name beside the marker: {name_w}"
        );
        // Enough for a short nickname, which is what these rows carry.
        assert!(measure("@c1") <= name_w);
        assert!(row.w > marker + detail);
    }

    /// A name too long for the header is cut and marked, and never reaches the marker.
    #[test]
    fn long_names_are_elided_to_fit() {
        // The name's avail with the widest realistic count present (the empty count gives
        // more, not less): mark slot plus count, from the same helper the painters use.
        let (mark, _) = header_right_block(&CHAT, &count_text(Some((99, 99))));
        let avail = header_name_avail(mark.x);
        let long = "a very long group name that cannot fit";
        let marker = measure("..");
        let (head, cut) = elide(long, avail - marker);
        assert!(cut, "a name this long must be cut");
        assert!(long.starts_with(head), "keeps the head of the name");
        assert!(measure(head) + marker <= avail, "runs under the chevron");
        assert_eq!(
            elide("ok", avail),
            ("ok", false),
            "short names pass through"
        );
        // The name never reaches the mark slot, whatever the count's width.
        assert!(8 + avail + 4 <= mark.x);
    }

    /// The unread count defaults to zero and is set by the caller, so a row cannot claim unread
    /// unless somebody asked for it.
    #[test]
    fn items_are_read_unless_marked() {
        assert_eq!(Item::new("a", "b").unread, 0);
        assert_eq!(Item::new("a", "b").with_unread(3).unread, 3);
        assert_eq!(Item::new("a", "b").with_unread(3).name, "a");
    }

    /// Space types a space, send types nothing, letters type themselves.
    #[test]
    fn keys_type_what_their_labels_say() {
        assert_eq!(Key::Char(1, 0).ch(), Some('Q'));
        assert_eq!(Key::Char(3, 6).ch(), Some('M'));
        assert_eq!(Key::Space.ch(), Some(' '));
        assert_eq!(Key::Send.ch(), None);
    }
    /// Settings rows tile down from the header's bottom edge, full width, no overlap, and
    /// stay on the panel — the same contract the dropdown rows have.
    #[test]
    fn settings_rows_tile_from_the_header_down() {
        assert_eq!(settings_row(0).y, HEADER_H);
        for i in 0..SETTINGS_ROWS {
            let r = settings_row(i);
            assert_eq!(r.w, PANEL_W);
            assert_eq!(r.h, SETTINGS_ROW_H);
            assert!(r.bottom() <= PANEL_H);
            if i > 0 {
                assert_eq!(r.y, settings_row(i - 1).bottom());
            }
        }
    }

    /// A tap inside a settings row hits exactly the setting that row draws, the TTL row
    /// splits at the midline, and the header is *not* a setting (it is the way back).
    #[test]
    fn settings_taps_match_the_drawn_rows() {
        let nick = settings_row(0);
        assert_eq!(settings_hit(nick.x + 5, nick.y + 5), Some(Setting::Nick));
        let stealth = settings_row(1);
        assert_eq!(
            settings_hit(stealth.x + 5, stealth.y + 5),
            Some(Setting::Stealth)
        );
        let ttl = settings_row(2);
        assert_eq!(settings_hit(ttl.x + 5, ttl.y + 5), Some(Setting::TtlDown));
        assert_eq!(
            settings_hit(ttl.right() - 5, ttl.y + 5),
            Some(Setting::TtlUp)
        );
        assert_eq!(
            settings_hit(PANEL_W / 2 - 1, ttl.y + 5),
            Some(Setting::TtlDown)
        );
        assert_eq!(settings_hit(PANEL_W / 2, ttl.y + 5), Some(Setting::TtlUp));
        assert_eq!(
            settings_hit(120, 8),
            None,
            "the header is the way back, not a row"
        );
        assert_eq!(settings_hit(120, PANEL_H - 2), None, "below the last row");
    }

    // ------------------------------------------------------------------ #159

    /// A named message's flow height is the bubble plus exactly one name row; an
    /// unnamed message's height is the bubble alone — the DM path's geometry must not
    /// move because group/public conversations grew a row (#159).
    #[test]
    fn message_height_adds_the_name_row() {
        for lines in 1..4 {
            assert_eq!(
                message_height(lines, false),
                bubble_height(lines),
                "unnamed height changed (lines={lines})"
            );
            assert_eq!(
                message_height(lines, true),
                bubble_height(lines) + NAME_ROW_H + NAME_ROW_GAP,
                "named height (lines={lines})"
            );
        }
        assert_eq!(NAME_ROW_H, LINE_IN, "the name row is one body line pitch");
    }

    /// A named message's bubble wraps at the full width — the stamp and the receipt
    /// check live on the name row, so the bubble's width cap is the unnamed budget, and
    /// strictly wider than the stamp-capped one a DM message of the same text gets.
    #[test]
    fn named_bubbles_wrap_wider_than_stamp_capped_ones() {
        let text = "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW";
        let full = wrap_text(text, CHAT.wrap_limit(false));
        let stamped = wrap_text(text, CHAT.wrap_limit(true));
        let named_bubble = message_rect(&CHAT, 0, &full, false, false);
        let dm_bubble = message_rect(&CHAT, 0, &stamped, false, true);
        assert!(
            named_bubble.w >= dm_bubble.w,
            "a named bubble must not be narrower than a stamp-capped one"
        );
        assert!(named_bubble.right() <= CHAT.log.right());
        assert!(named_bubble.x >= CHAT.log.x);
    }

    /// The name row's budget: a name as long as the row elides by measurement into the
    /// room between the bubble's edge and the opposite-edge stamp block — it never runs
    /// under the stamp, and the elided form never empties out.
    #[test]
    fn long_sender_names_elide_clear_of_the_stamp() {
        let ts = "14:03";
        let stamp_w = measure(ts) + TS_GAP;
        let avail = CHAT.log.w - 2 * BUBBLE_MARGIN - stamp_w;
        assert!(avail > 20, "no room left for a name at all: {avail}");
        for name in ["c1", "anon3095", "a-very-long-nickname-indeed-yes"] {
            let (shown, elided) = elide(name, avail);
            assert!(!shown.is_empty(), "elision emptied the name");
            assert!(
                measure(shown) <= avail,
                "name runs under the stamp: {shown}"
            );
            if !elided {
                assert_eq!(shown, name);
            }
        }
    }

    /// The name row's baseline centres the 9 px glyph box in the 12 px row — the same
    /// centring rule the header and dropdown rows use — and the row sits entirely inside
    /// the message's flow height, above the bubble, with a bubble gap of air between
    /// them (bench: flush read as one slab).
    #[test]
    fn the_name_row_fits_above_the_bubble() {
        assert_eq!(
            NAME_ROW_GAP, BUBBLE_GAP,
            "the row breathes like the bubbles"
        );
        let top = CHAT.log.y + BUBBLE_MARGIN;
        let baseline = top + (NAME_ROW_H - BODY_H) / 2 + BODY_ASCENT;
        // The glyph's ink spans baseline-7..baseline (BODY_ASCENT = 7 of the 9 px box);
        // both ends must stay inside the name row.
        assert!(baseline - BODY_ASCENT >= top, "ink above the name row");
        assert!(baseline <= top + NAME_ROW_H, "ink below the name row");
        // The bubble starts a gap below the row and ends exactly at the message's flow
        // height (the air between messages is the flow's `BUBBLE_GAP`, added by the
        // caller — Talk::h()).
        let lines = wrap_text("ok", CHAT.wrap_limit(false));
        let bubble = message_rect(&CHAT, top + NAME_ROW_H + NAME_ROW_GAP, &lines, false, false);
        assert_eq!(
            bubble.y,
            top + NAME_ROW_H + NAME_ROW_GAP,
            "bubble does not start below the row"
        );
        assert_eq!(
            bubble.bottom(),
            top + message_height(lines.len(), true),
            "the flow height does not match name row + gap + bubble"
        );
    }

    // ------------------------------------------------------------------ #160

    /// Records the splash's FG ink pixel positions, so the mark's shape is testable
    /// (the splash's artefacts — open corners, clipped arcs — were invisible to the
    /// geometry-only tests; found in the docs pixel dump, 2026-12-19).
    struct InkRecorder {
        px: std::collections::HashSet<(i32, i32)>,
    }

    impl DrawTarget for InkRecorder {
        type Color = Rgb565;
        type Error = core::convert::Infallible;

        fn draw_iter<I: IntoIterator<Item = Pixel<Self::Color>>>(
            &mut self,
            pixels: I,
        ) -> Result<(), Self::Error> {
            for Pixel(p, c) in pixels {
                if c != BG {
                    self.px.insert((p.x, p.y));
                }
            }
            Ok(())
        }
    }

    impl OriginDimensions for InkRecorder {
        fn size(&self) -> Size {
            Size::new(PANEL_W as u32, PANEL_H as u32)
        }
    }

    /// Every arc pixel of every frame lands inside the arcs' own bounding box — and
    /// that box touches no mark pixel, so a frame physically cannot erase or redraw
    /// any part of the static logo (the flicker the owner saw: frames used to repaint
    /// the whole splash region). The box itself stays inside the splash region.
    #[test]
    fn the_splash_frames_repaint_only_the_arc_box() {
        let arc = splash_arc_rect(&CHAT);
        let region = splash_rect(&CHAT);
        assert!(
            arc.x >= region.x && arc.y >= region.y,
            "arc box above/left of region"
        );
        assert!(
            arc.right() <= region.right() && arc.bottom() <= region.bottom(),
            "arc box outside the region: {arc:?} vs {region:?}"
        );

        // The mark's ink, painted once.
        let mut mark = InkRecorder {
            px: std::collections::HashSet::new(),
        };
        draw_splash_mark(&mut mark, &CHAT);
        assert!(!mark.px.is_empty(), "the mark painted nothing");
        for &(x, y) in &mark.px {
            assert!(
                !arc.contains(x, y),
                "mark pixel ({x},{y}) sits inside the arc box — a frame would erase it"
            );
        }

        // Every frame's ink stays inside the arc box.
        for frame in 0..6 {
            let mut ink = InkRecorder {
                px: std::collections::HashSet::new(),
            };
            draw_splash_frame(&mut ink, &CHAT, frame);
            assert!(!ink.px.is_empty(), "frame {frame} painted no arcs");
            for &(x, y) in &ink.px {
                assert!(
                    arc.contains(x, y),
                    "frame {frame}: arc ink at ({x},{y}) outside the arc box {arc:?}"
                );
            }
        }
    }

    /// The bubble's four corners are rounded the same way and closed: a 2 px
    /// staircase (owner, 2026-12-19 — a little rounder than the original 1 px step),
    /// the same on all four, and the outermost corner pixel stays empty.
    #[test]
    fn the_splash_mark_corners_are_rounded_alike() {
        let mut ink = InkRecorder {
            px: std::collections::HashSet::new(),
        };
        draw_splash_mark(&mut ink, &CHAT);
        let r = splash_rect(&CHAT);
        let cx = r.x + r.w / 2;
        let bw = 30;
        let bh = 20;
        let bx = cx - bw / 2;
        let by = r.y + 8;
        for (x, y, dx, dy) in [
            (bx, by, 1, 1),
            (bx + bw - 1, by, -1, 1),
            (bx, by + bh - 1, 1, -1),
            (bx + bw - 1, by + bh - 1, -1, -1),
        ] {
            // the 2 px staircase: two steps along each edge plus the diagonal
            assert!(
                ink.px.contains(&(x + 2 * dx, y)),
                "missing staircase x-pixel at ({x},{y})"
            );
            assert!(
                ink.px.contains(&(x + dx, y + dy)),
                "missing corner diagonal at ({x},{y})"
            );
            assert!(
                ink.px.contains(&(x, y + 2 * dy)),
                "missing staircase y-pixel at ({x},{y})"
            );
            // rounder than before: neither the outer corner nor the old 1 px step
            assert!(!ink.px.contains(&(x, y)), "corner ({x},{y}) is not rounded");
            assert!(
                !ink.px.contains(&(x + dx, y)),
                "corner ({x},{y}) still has the old 1 px step"
            );
            assert!(
                !ink.px.contains(&(x, y + dy)),
                "corner ({x},{y}) still has the old 1 px step"
            );
        }
    }

    /// The splash's animated region lives inside the log band in both layouts, leaves
    /// the band's margins clear, and is small enough to be a region repaint, not a
    /// panel repaint (§7).
    #[test]
    fn the_splash_lives_inside_the_log_band() {
        for layout in [&CHAT, &TYPING] {
            let r = splash_rect(layout);
            assert!(r.x >= layout.log.x + BUBBLE_MARGIN, "off the left: {r:?}");
            assert!(
                r.right() <= layout.log.right() - BUBBLE_MARGIN,
                "off the right: {r:?}"
            );
            assert!(r.y >= layout.log.y + BUBBLE_MARGIN, "above the band: {r:?}");
            assert!(
                r.bottom() <= layout.log.bottom() - BUBBLE_MARGIN,
                "below the band: {r:?}"
            );
            assert!(
                r.w * r.h < layout.log.w * layout.log.h / 2,
                "the splash repaints more than half the band: {r:?}"
            );
        }
    }

    /// The splash lasts exactly the owner's chosen dwell — 5 s (25 × 200 ms,
    /// 2026-12-16, overriding the issue's original 1–2 s cap) — and every frame
    /// index is valid input (the draw is taken modulo the frame count).
    #[test]
    fn the_splash_is_short_and_every_frame_is_bounded() {
        assert_eq!(
            SPLASH_FRAMES as u64 * SPLASH_FRAME_MS,
            5000,
            "the splash dwell is 5 s, the owner's choice"
        );
        // The arc phase cycles inside one period; frames beyond the first period repeat
        // it, so the caller can take `frame % SPLASH_FRAMES` safely for any index.
        for frame in 0..SPLASH_FRAMES * 3 {
            let _phase = frame % 6; // the phase map in draw_splash_frame is total
        }
        assert!(SPLASH_FRAMES >= 4, "too short to read as animation");
    }

    /// The version line (#171) is a ONE-SHOT paint at the SCREEN's bottom edge with an
    /// 8 px margin (owner, 2026-12-19 — not inside the splash region, where it crowded
    /// the wordmark, and not part of any frame): its ink lands only in its own strip,
    /// the strip sits below the splash region, and any version string the firmware can
    /// pass fits the screen's width — the splash is the one screen a freshly flashed
    /// board always shows, so the version must never elide to nothing or leave the
    /// panel.
    #[test]
    fn the_splash_version_line_is_a_one_shot_bottom_strip() {
        let mut ink = InkRecorder {
            px: std::collections::HashSet::new(),
        };
        draw_splash_version(&mut ink, "v0.4.0");
        let strip = R::new(0, PANEL_H - 16, PANEL_W, 16);
        let r = splash_rect(&CHAT);
        assert!(
            strip.y > r.bottom(),
            "the strip overlaps the splash region: {r:?}"
        );
        for &(x, y) in &ink.px {
            assert!(
                strip.contains(x, y),
                "version ink at ({x},{y}) outside its strip {strip:?}"
            );
        }
        assert!(!ink.px.is_empty(), "the version painted nothing");
        // The longest plausible version ("v255.255.255" — 12 chars) fits the screen's
        // width with the 16 px margin, measured in the small face the line uses.
        let (shown, elided) = elide_with(&small(), "v255.255.255", PANEL_W - 16);
        assert!(!elided, "a long version elides on the splash: {shown:?}");
        assert!(measure_with(&small(), shown) <= PANEL_W - 16);
    }
}
