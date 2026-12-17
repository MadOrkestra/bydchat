# The UI design system (`cyd-ui`)

**Status:** locked 2026-12-14. The rules here are enforced by host tests in
`crates/cyd-ui/src/lib.rs`; changing one without changing its test is a bug. Hardware notes
measurements (bringup-log §2/§6zd).

This document describes the screen on the ESP32 CYD: a 240×320 TFT with a resistive
touch panel, no framebuffer, no PSRAM, ~32 KiB of heap. Everything below is a consequence of
those four facts.

---

## 1. The problem this system solves

The first two versions of this UI were hand-drawn. Both failed the same way: the drawing code
placed a rectangle at one coordinate and the tap handler decided what it meant at another, so
the spacebar ended up *drawn* on the second letter row. The second version also scrambled the
whole panel, which turned out to be a driver bug rather than a layout one, but neither could be
diagnosed without reading two files at once.

The system's rule is therefore:

> **Geometry is data. Drawing and hit-testing read the same data.**

Nothing in the firmware computes a coordinate. `cyd_ui::Layout` holds every rect; `cyd_ui::tap`
answers what a tap means; `cyd_ui::Screen` paints. The firmware decides *what* and *when*,
never *where*.

---

## 2. Bands

The panel is divided into five horizontal bands. There are two layouts, and both tile all
320 px with no gaps and no overlaps — asserted by `both_modes_tile_the_panel`.

| band | chat | typing | contents |
|---|---|---|---|
| header | 22 px | 22 px | conversation name + chevron |
| log | 276 px (15 rows) | 142 px (7 rows) | message bubbles |
| input | 22 px | 22 px | compose text + caret |
| keys | — | 134 px | 4×24 px letter rows + 38 px space/send row |

`Layout::chat()` gives the conversation the panel. `Layout::typing()` is the keyboard mode.
The keyboard is *not* always on screen: on a 320 px panel it would cost 42 % of the height, and
a phone keyboard appears when you tap the input.

The dropdown is **not** a layout band. It is an overlay anchored at the header's bottom edge,
because the conversation must stay visible while choosing another one (§6).

---

## 3. Typography

`embedded-graphics` ships only fixed-advance `MonoFont`s; a chat UI set in one reads as a
serial console (an `i` as wide as an `m`). The system uses **U8g2 proportional bitmap fonts**
via the `u8g2-fonts` crate — bitmaps, no allocator, no rasteriser, no C toolchain.

| role | face | glyph box | line pitch |
|---|---|---|---|
| body, messages, input | Boutique Bitmap 9×9 | 9 px | 12 px |
| key caps, header | Boutique Bitmap 9×9 **bold** | 9 px | 12 px |

Rules that follow from proportional text:

* **Never derive a width from a character count.** `measure(text)` asks the font renderer.
  30 `W`s are 420 px; 30 `i`s are 120 px.
* **Elide by measurement, not by index.** `elide(text, max_w)` returns the longest prefix that
  fits plus a flag; the header and dropdown rows end an over-long name with `..`.
* **Trim to the tail, not the head.** `compose_shown(text)` and `bubble_shown()` keep the *end*
  of an over-long string, because that is where the caret and the newest words are.
* Text is drawn **transparent** (no background pixels): every region is filled before its text,
  so background pixels would be redundant traffic on a bus with no framebuffer.

Choosing the face was an on-glass decision, not a metrics one: `firmware/src/bin/fontdemo.rs`
renders eight candidates on the panel and the owner picked one.

---

## 4. Colour

Nine tokens, all in the panel's native RGB565. They are near-neutral dark greys with a slight
blue cast: the *text* carries contrast, the chrome stays out of the way.

| token | use |
|---|---|
| `BG` | panel background, log background |
| `HEADER` | header band, input band, dropdown body |
| `FG` | body text, key labels |
| `DIM` | secondary text: dropdown details, chevron |
| `ACCENT` | selection: open dropdown row, caret, send button |
| `BUBBLE_THEM` / `BUBBLE_ME` | incoming / outgoing message |
| `KEY` / `KEY_DOWN` | key at rest / key pressed |

**RGB565 is not RGB888.** The first palette was written by eye as "dark blue" and came out as
vivid blue bands: in RGB565 the blue channel is 5 bits, so `20` is 161/255 — bright, not dark.
Pick tokens from the rendered panel, not from a hex value in a design tool.

---

## 5. Messages

A bubble is **as wide as its text** plus padding, hung from the right edge if it is ours and
the left edge if it is theirs. A full-width strip behind "ok" reads as a selection, not a
message.

**Padding is one number, on all four sides.**

```
BODY_H      9    glyph box (measured)
BUBBLE_PAD  4    ← the only padding value
BUBBLE_H    17   = BODY_H + 2 × BUBBLE_PAD
BUBBLE_GAP  4    air between two bubbles
LINE        21   = BUBBLE_H + BUBBLE_GAP
```

Both the bubble height and the text baseline derive from `BUBBLE_PAD`, so the vertical and
horizontal padding cannot drift apart; `bubble_padding_is_symmetric` asserts all four are equal.

Order matters: **newest at the bottom**, and the log shows the tail that fits. A message longer
than the panel is trimmed (`bubble_shown`) rather than drawn past its own bubble edge.

### The sender-name row (#159, 2026-12-16)

In every **multi-party conversation** — public, channel, group — a message carries a **name
row** above its bubble: one body line pitch (`NAME_ROW_H = LINE_IN`, 11 px), the sender's
display name at the bubble's own edge in `DIM`, and the `HH:MM` stamp + receipt check on that
same line at the opposite edge. A DM has no name row: the conversation header already names the
peer, and the stamp stays beside the bubble's first line exactly as before.

Consequences, each owned by a test (§9):

* **The flow height is per-message and adjacency-free**: `message_height(lines, named)`. Every
  message in a multi-party room carries the row (no consecutive-sender grouping for now) —
  heights never depend on the neighbours, which keeps the scrolled window's height arithmetic
  (#123's fragile part) a pure function of one line. Grouping is a future optimisation.
* **A named bubble wraps at the full width** — stamp and check live on the name row, nothing
  shares the bubble's rows; a DM bubble keeps the stamp-capped budget (`wrap_limit(ts)`).
* **The name is resolved once per line at build time** (firmware: peer-name cache → live table
  → `=XXXX` short id form, the room list's shape for unnamed ids) and carried on the `Talk` —
  so the full paint, the scrolled window and the one-row append all show the same attribution
  from the same build. A group message's self-reported nickname (inner payload, signature
  verified) feeds the peer-name cache, so a two-hop sender resolves without its announce.
* **Capacity**: the 276 px chat band fits ~11 single-line named messages (was 13 in DMs).
  Accepted in #159.

### How a new message becomes visible

| situation | what you see |
|---|---|
| message arrives in the conversation on screen | repaint; the bubble appears at the bottom of the log |
| message arrives in another conversation | header dot appears; the dropdown shows `*` beside that conversation |
| several messages, same conversation | one mark, not a count — the log itself is the detail |
| you open that conversation | mark clears, its messages are drawn |

Nothing animates and nothing slides: without a framebuffer the log is redrawn, not scrolled.
A conversation never shows a message it did not hold when it was drawn — the same
`conversation()` feeds the full paint and any partial repaint (see §7).

---

## 6. Conversations: header, unread marker, dropdown

The header is the current conversation's name and nothing else — no product name, no status
text. It is also the control that changes conversations, which is why it needs no separate
button:

```
┌────────────────────────────┐
│ #PUBLIC                  ● │   tap anywhere on the header
├────────────────────────────┤
│ ▸ #PUBLIC           public │   the panel drops over the conversation
│ * #BLUETOOTH          room │   * = messages waiting in that conversation
│   @c1              direct  │
│   =A1B2             group  │
│   =C3D4            no key  │
└────────────────────────────┘
```

The right-hand slot has held a chevron and now holds the **unread dot**: a downward triangle
says "there is a list behind this", which is true of every row of every app; a filled dot says
"something is waiting", which is the only thing the user cannot infer. The marker's width is
reserved whether or not the dot is drawn, so the name never shifts when a message arrives.

Two levels of signal, in the order the eye needs them:

1. **The header dot** — *something* is waiting in some other conversation. It is also the hint
   that the header opens the list.
2. **The `*` in the dropdown** — *which* conversation, marked on the left where the eye starts.
   Names are pushed right by exactly the marker's width, so marked and unmarked rows align.

Opening a conversation clears its mark; that is what "seen" means here. There is no read state
on the wire and none is invented locally beyond this.

* The panel is **full width** — edge to edge. A narrower panel reads as a dialog floating over
  the conversation; full width, its rows are the same width as the messages they cover.
* Rows: 22 px tall, 2 px panel padding, open row highlighted, dimmed detail on the right.
* Anchored at the header's bottom edge so closing it is a **row range**, not a frame (§7).
* While it is open the whole screen belongs to it: a row switches, anything else closes, and
  nothing leaks through to the keys underneath.
* Opening always drops the keyboard first — with the keys up the log band is short and the list
  would cover the input line (`dropdown_capacity`).
* A `0x25` group envelope carries its ID in the clear, so a group the board cannot decrypt is
  still listed — as `no key`, and sending to it is refused with a log line rather than silently
  dropped.

---

## 7. Redraw strategy

There is no framebuffer: a full RGB565 frame is 153.6 KB. Every write is a window plus a
streamed run, so **what gets painted is a performance decision, and also a correctness one** —
any pixel not painted keeps whatever the panel RAM held (that is how the first `cyd-ui` boot
showed the unused log as white noise).

| change | what is repainted | measured |
|---|---|---|
| keypress | that key + the input line | µs-scale per region |
| caret blink | one 2×14 block | 58–72 µs |
| dropdown open | the panel rect only | small |
| dropdown close | the log rows it covered | a few rows |
| new message, mode change, room switch | the whole frame | 108–140 ms |
| unread dot toggling | the header band (part of the next frame) | — |

Rules:

1. **A region, not a frame** — unless every band moved.
2. **A partial repaint must be given the same inputs as a full one.** `conversation()` builds
   the message list once and both the full paint and the dropdown restore draw from it, so a
   restore cannot show a different tail than the frame it lands in.
3. **Anything outside a panel's own rect must be avoided**, or it needs its own restore path.
   The dropdown's outline is drawn *inside* the panel for this reason.
4. **Repaint only when something changed.** `dirty` is set by a tap that moved a band or a
   new message, never on a timer.

---

## 8. Input and the keyboard

* The input line is empty with a **blinking caret** and no placeholder text; the caret is the
  affordance.
* Tapping the input raises the keyboard; tapping the conversation drops it; SEND sends and
  drops it (on a 320 px panel the conversation is what you want to see after sending).
* Keys are 24 px squares in four rows of ten; the bottom row is SPACE (166 px) and SEND (74 px)
  side by side, occupying the full width, below every letter key. This is asserted.
* One tap, one key: the loop drains until the finger lifts.
* A tap in chat mode where a key *would* be resolves to `Dismiss`, not to that key — hit-testing
  is per mode, not per rect (`taps_match_the_drawn_rects`).

---

## 9. What the tests own

`crates/cyd-ui` is a pure crate: it draws into any `embedded-graphics` target, so all of this is
checked on the host, not on the glass.

| rule | test |
|---|---|
| both layouts tile 320 px exactly | `both_modes_tile_the_panel` |
| the keyboard exists only in typing mode | `keyboard_only_exists_while_typing` |
| keys don't overlap, fit their band | `keys_fit_and_do_not_overlap` |
| SPACE/SEND own the bottom row | `spacebar_and_send_share_the_bottom_row` |
| taps agree with drawn rects, per mode | `taps_match_the_drawn_rects` |
| bubbles inset, mirror, sized by text | `bubbles_have_a_margin_and_mirror` |
| padding equal on four sides | `bubble_padding_is_symmetric`, `bubble_baseline_centres_the_glyph` |
| caret stays inside the strip at any length | `caret_stays_inside_the_compose_strip` |
| the font is proportional and fits the geometry | `the_font_fits_the_geometry` |
| dropdown rows drawn where tapped, on-panel | `dropdown_rows_are_drawn_where_they_are_tapped` |
| dropdown restore is a row range | `dropdown_covers_whole_log_rows` |
| long names never reach the chevron | `long_names_are_elided_to_fit` |
| header is tappable in both modes | `the_header_is_tappable_in_both_modes` |
| the marker slot is fixed, dot never over the name | `the_header_marker_is_a_fixed_slot` |
| unread rows leave room for `*` and the detail | `unread_rows_leave_room_for_the_marker` |
| rows are read unless marked | `items_are_read_unless_marked` |
| the name row is one line pitch and the flow height follows | `message_height_adds_the_name_row` (#159) |
| named bubbles wrap at the full width | `named_bubbles_wrap_wider_than_stamp_capped_ones` (#159) |
| long sender names elide clear of the stamp | `long_sender_names_elide_clear_of_the_stamp` (#159) |
| the name row centres its glyph, bubble a gap below | `the_name_row_fits_above_the_bubble` (#159) |
| the splash's region stays inside the log band | `the_splash_lives_inside_the_log_band` (#160) |
| the splash is short and its frames bounded | `the_splash_is_short_and_every_frame_is_bounded` (#160) |
| the splash's version line fits the region | `the_splash_version_line_fits_the_region` (#171) |

---

## 10. The settings screen

Added 2026-12-14 (#21). The conversation dropdown's last row is `SETTINGS` — not a
conversation — and tapping it opens the settings screen in the chat layout: the headershows `< SETTINGS` and is the way back, and the log band carries three full-width 22 px
rows, the same pitch as dropdown rows:

```
┌────────────────────────────┐
│ < SETTINGS                 │   tap the header to go back
├────────────────────────────┤
│ NICK                    c1 │   tap → keyboard edits the compose line; SEND applies
│ STEALTH                  off│   tap → toggles (announces suppressed while on)
│ TTL               -    7  + │   left half of the row −, right half + (wraps 1..=7)
└────────────────────────────┘
```

Rules, same as everywhere else:

* **Geometry is data.** `settings_row(i)` is the only rect; `settings_hit` reads it, and the
  TTL row's hit test splits at the same midline the drawing uses. `settings_taps_match_the_drawn_rows`
  asserts the two agree, including the header being *not* a row.
* The settings screen owns the log band: while it is open, an arriving message orders a full
  frame repaint, never a one-row bubble over the rows.
* Editing the nickname reuses the compose strip and keyboard exactly like a message; SEND in
  that mode applies the name (and re-announces) instead of sending.
* Settings are runtime-only for now; NVS persistence is #22.

## 11. The boot splash (#160)

Added 2026-12-16; the dwell set to **5 s** by the owner the same day. A centred band (`splash_rect`, a
120×56 rect inside the log band) carries a hand-drawn speech-bubble mark whose arcs
pulse out of its corner and back (the Boutique face has no logo/arrow glyphs — the
glyph-probe test measured that — so the mark is drawn, like the scroll hint's pyramid),
over the wordmark `bydchat` in the title face. The firmware plays `SPLASH_FRAMES` (8)
frames 200 ms apart (25 frames = 5 s) while the radio comes up in the other task; **a tap ends it**, and
the normal loop's first full frame repaints the panel over it (`dirty` starts true —
the final state is byte-identical to a no-splash boot).

Rules: **the panel is cleared to `BG` and only then does the backlight come up** — the
backlight pin used to be driven high at init, before the panel was cleared, so boot
showed panel-RAM garbage around the splash's band (#160 bench, 2026-12-16); black
first, then light. One region repaint per frame, never the panel (§7); no heap, no
statics, integer-only maths (the arcs are the midpoint-circle recursion) — it runs in
the boot-adjacent stack budget #140's restore chain already pushed to the guard;
`BITCHAT_SPLASH=0` skips it for fast bench boots. Tests: §9's splash rows.

The splash carries the running **version** at the region's bottom line, in the body
face, DIM (#171, 2026-12-17): the firmware passes `concat!("v", env!("CARGO_PKG_VERSION"))`,
so the glass's splash always matches the boot banner's `firmware=v…` — the update
story's anchor (a board's running version is checkable without a console). A host test
owns the geometry: the version baseline stays inside the region, and a 12-character
version string (`v255.255.255`) still fits the width without eliding.

## 12. Deliberate non-goals

* **No framebuffer** and therefore no scrolling animation: the log redraws, it does not slide.
* **No word-wrap yet** — a message longer than the panel is elided. Real chat wants wrapping;
  it needs a height that is no longer one row, which is a change to `Layout::bubble`.
* **Single touch point**, no gestures: the XPT2046 reports one position and an IRQ.
* **No unread counts**, only a mark: a number in a 22 px row costs width that the name needs,
  and "3 waiting" versus "1 waiting" changes nothing about what the user does next.
* **No LVGL.** It builds for xtensa, but needs ~48 KB of heap against the 32 KiB available
  (measured 2026-12-14, research 05 §2).
