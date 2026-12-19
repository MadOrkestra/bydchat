#!/usr/bin/env python3
"""generate.py — the documentation's UI mock-ups and the logo, from one source.

Every screen in this directory is generated: the geometry, colours and behaviour
mirror `crates/cyd-ui` (the locked design system, `docs/design-ui.md`) and the
splash in `crates/cyd-ui/src/lib.rs`. Do not hand-edit the .svg/.png files —
edit this script and re-run it:

    uv venv .venv && uv pip install --python .venv/bin/python pillow
    .venv/bin/python docs/img/generate.py

Outputs (SVG, vector, plus a 2x PNG for fast-loading embeds):

    logo.svg / logo.png            — the project mark: speech bubble + radio arcs
    screen-splash.*                — boot splash with the version line (#171)
    screen-chat-public.*           — a public #channel, named senders, receipts
    screen-chat-dm.*               — a DM with the checkmark states
    screen-chat-group.*            — a group chat
    screen-dropdown.*              — the conversation list overlay
    screen-typing.*                — the on-screen keyboard
    screen-settings.*              — the settings rows

The conversations are invented (bench-flavoured handles); the layout maths is
the firmware's own constants, converted from RGB565 to RGB888.
"""

import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
PANEL_W, PANEL_H = 240, 320
SCALE = 2  # PNG raster scale

# ---- design tokens: crates/cyd-ui/src/lib.rs, RGB565 -> RGB888 -----------
def rgb565(r, g, b):
    return "#{:02X}{:02X}{:02X}".format(round(r * 255 / 31), round(g * 255 / 63), round(b * 255 / 31))

BG = rgb565(1, 3, 2)
HEADER = rgb565(2, 6, 5)
ACCENT = rgb565(3, 22, 8)
BUBBLE_THEM = rgb565(3, 7, 6)
BUBBLE_ME = rgb565(2, 14, 7)
KEY = rgb565(4, 9, 7)
KEY_DOWN = rgb565(2, 22, 10)
FG = rgb565(26, 52, 27)
DIM = rgb565(12, 26, 13)
RECEIPT_SENT = rgb565(6, 13, 7)
RECEIPT_READ = rgb565(9, 50, 14)

PIXELS = {
    # (baseline row from bitmap top, rows of '#'/'.') -- u8g2_font_boutique_bitmap_9x9_bold_tf
    "bydchat": (6, [
        "##.............##.......##...........##..",
        "##.............##.......##...........##..",
        "####..##.##..####..###..####...###..#####",
        "##.##.##.##.##.##.##.##.##.##....##..##..",
        "##.##.##.##.##.##.##....##.##..####..##..",
        "##.##.##.##.##.##.##....##.##.##.##..##..",
        "####...####..####..####.##.##..####...###",
        ".........##..............................",
        ".......###...............................",
    ]),
    # u8g2_font_boutique_bitmap_7x7_tf — the small version face (owner, 2026-12-19)
    "v0.4.0": (6, [
        ".....#......#....#.",
        "....#.#....##...#.#",
        "#.#.#.#...#.#...#.#",
        "#.#.#.#...#.#...#.#",
        "##..#.#...###...#.#",
        "#....#..#...#.#..#.",
    ]),
}

# ---- geometry: the firmware's constants ----------------------------------
HEADER_H, COMPOSE_H = 22, 22
BODY_H, BODY_ASCENT = 9, 7
BUBBLE_PAD, BUBBLE_GAP, BUBBLE_MARGIN = 4, 4, 4
BUBBLE_RADIUS = 4
LINE_IN = BODY_H + 2            # 11: line pitch inside a bubble / name rows
NAME_ROW_H, NAME_ROW_GAP = LINE_IN, BUBBLE_GAP
DROPDOWN_ROW, DROPDOWN_PAD = 22, 2
KEY_W, KEY_H = 24, 24
SPACE_W, BKSP_W = 7 * KEY_W, 34
KEY_ROWS = ["1234567890", "QWERTYUIOP", "ASDFGHJKL", "ZXCVBNM,."]

FONT_SANS = "ui-sans-serif, system-ui, 'Segoe UI', Helvetica, Arial, sans-serif"


# ---------------------------------------------------------------- primitives
class Shot:
    """One 240x320 frame as a list of primitives; two backends (SVG, PNG)."""

    def __init__(self):
        self.ops = []

    def rect(self, x, y, w, h, color):
        self.ops.append(("rect", x, y, w, h, color))

    def rrect(self, x, y, w, h, r, color):
        self.ops.append(("rrect", x, y, w, h, r, color))

    def line(self, pts, color):
        self.ops.append(("line", pts, color))

    def circle(self, cx, cy, r, color):
        self.ops.append(("circle", cx, cy, r, color))

    def arc(self, cx, cy, r, color):
        """Upper-right quarter circle, centred (cx, cy): the splash's radio arcs."""
        self.ops.append(("arc", cx, cy, r, color))

    def text(self, x, y_base, s, color, align="left", bold=False):
        self.ops.append(("text", x, y_base, s, color, align, bold))

    def text_width(self, s, bold=False):
        return measure(s, bold)

    def pixels(self, x0, y0, rows, color):
        """A bitmap-font glyph run: each '#' one device pixel, run-length merged."""
        self.ops.append(("pixels", x0, y0, rows, color))


# text measurement: Pillow's bundled font, at the 2x raster scale, halved back
# to logical px so SVG (textLength) and PNG agree.
from PIL import Image, ImageDraw, ImageFont  # noqa: E402

_F = {}
_FONTS = {}


def _font(px, bold):
    key = (px, bold)
    if key not in _FONTS:
        _FONTS[key] = ImageFont.load_default(size=px)
    return _FONTS[key]


def measure(s, bold=False):
    key = ("m", bold)
    if key not in _F:
        _F[key] = ImageFont.load_default(size=BODY_H * SCALE)
    f = _F[key]
    w = f.getlength(s)
    if bold:
        w += 0.5  # the stroke_width the PNG backend adds
    return w / SCALE


def _tw(s, bold=False):
    return measure(s, bold)


# ---------------------------------------------------------------- SVG backend
def to_svg(shot, path, w=PANEL_W, h=PANEL_H, display_scale=1):
    e = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w * display_scale}" '
        f'height="{h * display_scale}" viewBox="0 0 {w} {h}" '
        f'shape-rendering="crispEdges" font-family="{FONT_SANS}">',
        f'<rect width="{w}" height="{h}" fill="{BG}"/>',
    ]
    for op in shot.ops:
        k = op[0]
        if k == "rect":
            _, x, y, ww, hh, c = op
            e.append(f'<rect x="{x}" y="{y}" width="{ww}" height="{hh}" fill="{c}"/>')
        elif k == "rrect":
            _, x, y, ww, hh, r, c = op
            e.append(f'<rect x="{x}" y="{y}" width="{ww}" height="{hh}" rx="{r}" fill="{c}"/>')
        elif k == "line":
            _, pts, c = op
            d = " ".join(f"{p[0]},{p[1]}" for p in pts)
            e.append(f'<polyline points="{d}" fill="none" stroke="{c}" stroke-width="1"/>')
        elif k == "circle":
            _, cx, cy, r, c = op
            e.append(f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="{c}"/>')
        elif k == "arc":
            _, cx, cy, r, c = op
            e.append(
                f'<path d="M {cx + r},{cy} A {r},{r} 0 0 0 {cx},{cy - r}" '
                f'fill="none" stroke="{c}" stroke-width="1"/>'
            )
        elif k == "pixels":
            _, x0, y0, rows, c = op
            for ry, row in enumerate(rows):
                run = None
                for rx, ch in enumerate(row + "."):
                    if ch == "#" and run is None:
                        run = rx
                    elif ch != "#" and run is not None:
                        e.append(
                            f'<rect x="{x0 + run}" y="{y0 + ry}" width="{rx - run}" '
                            f'height="1" fill="{c}"/>'
                        )
                        run = None
        elif k == "text":
            _, x, yb, s, c, align, bold = op
            anchor = {"left": "start", "right": "end", "center": "middle"}[align]
            tl = _tw(s, bold)
            weight = ' font-weight="bold"' if bold else ""
            e.append(
                f'<text x="{x}" y="{yb}" fill="{c}" font-size="{BODY_H}"'
                f'{weight} text-anchor="{anchor}" '
                f'textLength="{tl}">{escape(s)}</text>'
            )
    e.append("</svg>")
    with open(path, "w") as f:
        f.write("\n".join(e) + "\n")


def escape(s):
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


# ---------------------------------------------------------------- PNG backend
def to_png(shot, path, w=PANEL_W, h=PANEL_H, scale=SCALE):
    img = Image.new("RGB", (w * scale, h * scale), _rgb(BG))
    d = ImageDraw.Draw(img)
    for op in shot.ops:
        k = op[0]
        if k == "rect":
            _, x, y, ww, hh, c = op
            d.rectangle([x * scale, y * scale, (x + ww) * scale - 1, (y + hh) * scale - 1], fill=_rgb(c))
        elif k == "rrect":
            _, x, y, ww, hh, r, c = op
            d.rounded_rectangle(
                [x * scale, y * scale, (x + ww) * scale - 1, (y + hh) * scale - 1],
                radius=r * scale, fill=_rgb(c),
            )
        elif k == "line":
            _, pts, c = op
            d.line([(p[0] * scale, p[1] * scale) for p in pts], fill=_rgb(c), width=scale)
        elif k == "circle":
            _, cx, cy, r, c = op
            d.ellipse([(cx - r) * scale, (cy - r) * scale, (cx + r) * scale, (cy + r) * scale], fill=_rgb(c))
        elif k == "arc":
            _, cx, cy, r, c = op
            d.arc([(cx - r) * scale, (cy - r) * scale, (cx + r) * scale, (cy + r) * scale],
                  start=270, end=360, fill=_rgb(c), width=scale)
        elif k == "pixels":
            _, x0, y0, rows, c = op
            for ry, row in enumerate(rows):
                run = None
                for rx, ch in enumerate(row + "."):
                    if ch == "#" and run is None:
                        run = rx
                    elif ch != "#" and run is not None:
                        d.rectangle(
                            [(x0 + run) * scale, (y0 + ry) * scale,
                             (x0 + rx) * scale - 1, (y0 + ry + 1) * scale - 1],
                            fill=_rgb(c),
                        )
                        run = None
        elif k == "text":
            _, x, yb, s, c, align, bold = op
            f = _font(BODY_H * scale, False)
            tw = f.getlength(s) + (scale if bold else 0)
            tx = {"left": x, "right": x - tw / scale, "center": x - tw / (2 * scale)}[align] * scale
            d.text((tx, yb * scale), s, font=f, fill=_rgb(c), anchor="ls",
                   stroke_width=1 if bold else 0, stroke_fill=_rgb(c))
    img.save(path)


def _rgb(hexstr):
    return tuple(int(hexstr[i:i + 2], 16) for i in (1, 3, 5))


# ------------------------------------------------------------ UI vocabulary
def frame(s, x, y, w, h, inner):
    """The 1 px ACCENT frame (header, compose, keys): ACCENT fill, inset inner."""
    s.rect(x, y, w, h, ACCENT)
    s.rect(x + 1, y + 1, w - 2, h - 2, inner)


def baseline(y0, h=HEADER_H):
    return y0 + (h - BODY_H) // 2 + BODY_ASCENT


def draw_header(s, name, count=None, unread=False):
    frame(s, 0, 0, PANEL_W, HEADER_H, HEADER)
    yb = baseline(0)
    count_str = f" ({count[0]}/{count[1]})" if count else ""
    cw = _tw(count_str)
    count_x = PANEL_W - 1 - 8 - cw
    mark_w = 15
    s.text(8, yb, name, FG, bold=True)
    if count_str:
        s.text(count_x, yb, count_str, FG)
    if unread:
        s.circle(0 + PANEL_W - 1 - 8 - cw - mark_w + mark_w // 2, HEADER_H // 2, 4, ACCENT)


def bubble_h(lines):
    return 2 * BUBBLE_PAD + (len(lines) - 1) * LINE_IN + BODY_H


def draw_log_messages(s, log, msgs):
    """msgs bottom-anchored, newest last. Each: dict(lines, mine, ts, status, name)."""
    total = 0
    for m in msgs:
        total += bubble_h(m["lines"]) + (NAME_ROW_H + NAME_ROW_GAP if m.get("name") else 0)
    total += BUBBLE_GAP * (len(msgs) - 1)
    while msgs and total > log[3] - 4:
        dropped = bubble_h(msgs[0]["lines"]) + (NAME_ROW_H + NAME_ROW_GAP if msgs[0].get("name") else 0) + BUBBLE_GAP
        total -= dropped
        msgs = msgs[1:]
    y = log[1] + log[3] - 4 - total
    for m in msgs:
        named = bool(m.get("name"))
        mine = m["mine"]
        lines = m["lines"]
        top = y
        if named:
            nyb = top + (NAME_ROW_H - BODY_H) // 2 + BODY_ASCENT
            stamp_w = (_tw(m["ts"]) + 3 + 6 + 6 if m.get("ts") else 0)
            if mine:
                s.text(log[0] + log[2] - BUBBLE_MARGIN, nyb, m["name"], DIM, align="right")
                if m.get("ts"):
                    s.text(log[0] + BUBBLE_MARGIN, nyb, m["ts"], DIM)
            else:
                s.text(log[0] + BUBBLE_MARGIN, nyb, m["name"], DIM)
                if m.get("ts"):
                    s.text(log[0] + log[2] - BUBBLE_MARGIN, nyb, m["ts"], DIM, align="right")
            y += NAME_ROW_H + NAME_ROW_GAP
        bh = bubble_h(lines)
        w = max(_tw(l, False) for l in lines) + 2 * BUBBLE_PAD
        bx = (log[0] + log[2] - BUBBLE_MARGIN - w) if mine else (log[0] + BUBBLE_MARGIN)
        s.rrect(bx, y, w, bh, BUBBLE_RADIUS, BUBBLE_ME if mine else BUBBLE_THEM)
        tyb = y + BUBBLE_PAD + BODY_ASCENT
        for l in lines:
            s.text(bx + BUBBLE_PAD, tyb, l, FG)
            tyb += LINE_IN
        if m.get("ts") and not named:
            # unnamed: stamp beside the bubble's first line, opposite edge
            syb = y + BUBBLE_PAD + BODY_ASCENT
            if mine:
                s.text(log[0] + BUBBLE_MARGIN, syb, m["ts"], DIM)
            else:
                s.text(log[0] + log[2] - BUBBLE_MARGIN, syb, m["ts"], DIM, align="right")
        if mine and m.get("status"):
            syb = top + (NAME_ROW_H - BODY_H) // 2 + BODY_ASCENT if named else y + BUBBLE_PAD + BODY_ASCENT
            mx = log[0] + BUBBLE_MARGIN + (_tw(m["ts"]) + 3 if m.get("ts") else 0)
            draw_receipt(s, mx, syb, m["status"])
        y += bh + BUBBLE_GAP


def draw_receipt(s, x, yb, status):
    c = {1: RECEIPT_SENT, 2: FG, 3: RECEIPT_READ}[status]
    s.line([(x, yb - 3), (x + 2, yb - 1), (x + 5, yb - 6)], c)


def draw_compose(s, y, text="", caret=False, bksp=False):
    frame(s, 0, y, PANEL_W, COMPOSE_H, HEADER)
    yb = baseline(y)
    s.text(5, yb, text, FG)
    if bksp:
        bx, by = PANEL_W - BKSP_W - 3, y + 3
        s.rect(bx, by, BKSP_W, 16, ACCENT)
        s.rrect(bx + 1, by + 1, BKSP_W - 2, 14, BUBBLE_RADIUS, KEY)
        s.text(bx + BKSP_W // 2, by + 3 + BODY_ASCENT, "DEL", FG, align="center")
    if caret:
        cx = 5 + _tw(text) + 1
        s.rect(cx, y + 6, 2, BODY_H, ACCENT)


def draw_key(s, x, y, label, pressed=False, w=KEY_W, h=KEY_H):
    s.rect(x, y, w, h, ACCENT)
    s.rrect(x + 1, y + 1, w - 2, h - 2, BUBBLE_RADIUS, KEY_DOWN if pressed else KEY)
    s.text(x + w // 2, y + (h - BODY_H) // 2 + BODY_ASCENT, label, FG, align="center")


def draw_keyboard(s, y, pressed=None):
    # pressed = (row, col)
    for r, keys in enumerate(KEY_ROWS):
        for c, ch in enumerate(keys):
            draw_key(s, c * KEY_W, y + r * KEY_H, ch, pressed==(r, c))
    bottom = y + 4 * KEY_H
    s.rect(0, bottom, PANEL_W, 38, BG)
    draw_key(s, 0, bottom, "SPACE", w=SPACE_W, h=38)
    draw_key(s, SPACE_W, bottom, "SEND", w=PANEL_W - SPACE_W, h=38)


def draw_dropdown(s, items, selected):
    """items: (name, detail, unread). Full-width panel from the header's bottom edge."""
    n = len(items)
    panel_h = n * DROPDOWN_ROW + 2 * DROPDOWN_PAD
    frame(s, 0, HEADER_H - 1, PANEL_W, panel_h, HEADER)
    for i, (name, detail, unread) in enumerate(items):
        ry = HEADER_H - 1 + DROPDOWN_PAD + i * DROPDOWN_ROW
        if i == selected:
            s.rect(2, ry + 1, PANEL_W - 4, DROPDOWN_ROW - 2, ACCENT)
        yb = ry + 15
        tx = 6
        if unread:
            s.text(tx, yb, str(unread), ACCENT if i != selected else BG)
            tx += _tw(str(unread)) + 3
        dw = _tw(detail) + 8 if detail else 0
        s.text(tx, yb, name, FG)
        if detail:
            s.text(PANEL_W - 6, yb, detail, DIM, align="right")


def splash_mark(s, cx, cy_top, lw=1, bw=30, bh=20, arcs=3):
    """The splash's speech-bubble mark with pulsing radio arcs, at 1x scale factor
    `lw` (line width multiplier for the logo)."""
    bx, by = cx - bw // 2, cy_top
    t = lw
    s.rect(bx + 2 * t, by, bw - 4 * t, t, FG)
    s.rect(bx + 2 * t, by + bh - t, bw - 4 * t, t, FG)
    s.rect(bx, by + 2 * t, t, bh - 4 * t, FG)
    s.rect(bx + bw - t, by + 2 * t, t, bh - 4 * t, FG)
    s.rect(bx + 6 * t, by + bh, t, t, FG)
    s.rect(bx + 5 * t, by + bh + t, t, t, FG)
    s.rect(cx - 1 - (t - 1), by + bh // 2 - t, 3 * t - (t - 1), 3 * t - (t - 1), FG)
    ox, oy = bx + bw, by
    for i in range(arcs):
        r = (6 + i * 5) * t
        s.arc(ox, oy, r, FG)


# ---------------------------------------------------------------- screens
def draw_splash_exact(s, rx, ry, version, frame=2):
    """The firmware's draw_splash_frame (fixed 2026-12-19), pixel for pixel: the
    splash region (120x56), the 1 px-outline bubble with staircase corners closed
    the same way on all four, the midpoint-circle arcs (radii 4/6/8 — smaller than
    the bubble, and clearing the region top unclipped), and the real Boutique
    bitmaps for the wordmark and the version."""
    r = (rx, ry, 120, 56)
    s.rect(*r, BG)
    cx = rx + 60
    bx, by, bw, bh = cx - 15, ry + 8, 30, 20
    for (x, y, w, h) in [
        (bx + 3, by, bw - 6, 1), (bx + 3, by + bh - 1, bw - 6, 1),
        (bx, by + 3, 1, bh - 6), (bx + bw - 1, by + 3, 1, bh - 6),
        (bx + 6, by + bh, 1, 1), (bx + 5, by + bh + 1, 1, 1),
        (cx - 1, by + bh // 2 - 1, 3, 3),
    ]:
        s.rect(x, y, w, h, FG)
    # the corners: the firmware's 2 px staircase (a little rounder), the same on all four
    for (x, y, dx, dy) in [
        (bx, by, 1, 1),
        (bx + bw - 1, by, -1, 1),
        (bx, by + bh - 1, 1, -1),
        (bx + bw - 1, by + bh - 1, -1, -1),
    ]:
        s.rect(x + 2 * dx, y, 1, 1, FG)
        s.rect(x + dx, y + dy, 1, 1, FG)
        s.rect(x, y + 2 * dy, 1, 1, FG)
    # the pulsing arcs: the firmware's midpoint-circle walk, verbatim
    phase = {0: 1, 1: 2, 5: 1, 4: 2}.get(frame % 6, 3)
    origin_x, origin_y = bx + bw, by
    for i in range(phase):
        radius = 4 + i * 2
        px, py, err = radius, 0, 1 - radius
        while px >= py:
            for (x, y) in [(origin_x + px, origin_y - py), (origin_x + py, origin_y - px)]:
                if rx <= x < rx + r[2] and ry <= y < ry + r[3]:
                    s.rect(x, y, 1, 1, FG)
            py += 1
            if err < 0:
                err += 2 * py + 1
            else:
                px -= 1
                err += 2 * (py - px) + 1
    # the wordmark: the real bitmap, centred as render_aligned does
    base, rows = PIXELS["bydchat"]
    s.pixels(cx - len(rows[0]) // 2, ry + 39 - base, rows, FG)
    # the version line: the SCREEN's bottom edge, 8 px margin (owner, 2026-12-19)
    base, rows = PIXELS[version]
    s.pixels(PANEL_W // 2 - len(rows[0]) // 2, PANEL_H - 8 - base, rows, DIM)


def screen_splash():
    s = Shot()
    draw_header(s, "bydchat")  # the first frame behind the splash region
    draw_splash_exact(s, 60, 132, "v0.4.0")
    return s


PUB = (0, HEADER_H, PANEL_W, PANEL_H - HEADER_H - COMPOSE_H)

def screen_public():
    s = Shot()
    draw_header(s, "#bluetooth", count=(3, 4))
    draw_log_messages(s, PUB, [
        dict(name="tess", ts="09:12", mine=False, lines=["the relay over the", "river drops fragments again"]),
        dict(name="mika", ts="09:13", mine=False, lines=["same here, c2 hears me,", "the phone doesn't"]),
        dict(name="anon3095", ts="09:14", mine=False, lines=["mine had ttl 1. fixed"]),
        dict(ts="09:15", mine=True, status=2, lines=["flashed v0.4.0 on both boards"]),
        dict(name="mika", ts="09:16", mine=False, lines=["does the splash show it now?"]),
        dict(ts="09:16", mine=True, status=3, lines=["yes: bottom of the boot screen"]),
    ])
    draw_compose(s, PANEL_H - COMPOSE_H)
    return s


def screen_dm():
    s = Shot()
    draw_header(s, "mika", count=(1, 1))
    draw_log_messages(s, PUB, [
        dict(ts="09:02", mine=False, lines=["did the nvs erase work?"]),
        dict(ts="09:03", mine=True, status=2, lines=["yes, fresh keys, sessions", "came straight up"]),
        dict(ts="09:04", mine=False, lines=["first boot still said dev seed here"]),
        dict(ts="09:04", mine=True, status=3, lines=["that frame predates the erase", "so it ages out"]),
        dict(ts="09:05", mine=False, lines=["bench at 19:00?"]),
        dict(ts="09:05", mine=True, status=3, lines=["bringing both boards"]),
    ])
    draw_compose(s, PANEL_H - COMPOSE_H)
    return s


def screen_group():
    s = Shot()
    draw_header(s, "#bydchat", count=(2, 3))
    draw_log_messages(s, PUB, [
        dict(name="relayfox", ts="09:21", mine=False, lines=["invite's pinned in #bluetooth"]),
        dict(name="tess", ts="09:22", mine=False, lines=["joined. key epoch is 11 now"]),
        dict(name="relayfox", ts="09:22", mine=False, lines=["roster caps at 6, heads up"]),
        dict(ts="09:23", mine=True, status=1, lines=["got it, keeping the headcount low"]),
        dict(name="tess", ts="09:24", mine=False, lines=["who's the creator signer?"]),
        dict(ts="09:24", mine=True, status=2, lines=["relayfox, pinned at invite"]),
    ])
    draw_compose(s, PANEL_H - COMPOSE_H)
    return s


def screen_dropdown():
    s = screen_public()  # the conversation stays visible behind the overlay
    draw_dropdown(s, [
        ("#PUBLIC", "pinned", 0),
        ("#bydchat", "group", 2),
        ("mika", "favourite", 1),
        ("tess", "recent", 0),
        ("relayfox", "offline", 0),
    ], selected=3)
    return s


def screen_typing():
    s = Shot()
    draw_header(s, "mika", count=(1, 1))
    log = (0, HEADER_H, PANEL_W, 142)
    draw_log_messages(s, log, [
        dict(ts="09:04", mine=False, lines=["first boot still said dev seed here"]),
        dict(ts="09:04", mine=True, status=3, lines=["that frame predates the erase", "so it ages out"]),
        dict(ts="09:05", mine=False, lines=["bench at 19:00?"]),
        dict(ts="09:05", mine=True, status=3, lines=["bringing both boards"]),
        dict(ts="09:06", mine=False, lines=["and the splash shows v0.4.0 now"]),
    ])
    compose_y = PANEL_H - (4 * KEY_H + 38) - COMPOSE_H
    draw_compose(s, compose_y, text="bench at 7?", caret=True, bksp=True)
    draw_keyboard(s, compose_y + COMPOSE_H, pressed=(1, 2))
    return s


def screen_settings():
    s = Shot()
    frame(s, 0, 0, PANEL_W, HEADER_H, HEADER)
    s.text(4, baseline(0), "< SETTINGS", FG)
    s.rect(0, HEADER_H, PANEL_W, PUB[3], BG)
    rows = [("NICK", "c1"), ("STEALTH", "off"), ("TTL", None)]
    for i, (label, value) in enumerate(rows):
        ry = HEADER_H + i * DROPDOWN_ROW
        s.rect(0, ry, PANEL_W, DROPDOWN_ROW, HEADER)
        yb = ry + 15
        s.text(6, yb, label, FG)
        if value is not None:
            s.text(PANEL_W - 6, yb, value, DIM, align="right")
    # TTL steppers: - value +, inside the row's right half
    ry = HEADER_H + 2 * DROPDOWN_ROW
    yb = ry + 15
    s.text(PANEL_W // 2 + 8, yb, "-", DIM)
    s.text(PANEL_W - 8, yb, "+", DIM, align="right")
    s.text(PANEL_W // 2 + PANEL_W // 4, yb, "7", FG, align="center")
    draw_compose(s, PANEL_H - COMPOSE_H, caret=True)
    return s


def logo():
    """The mark as a logo: the fixed splash's drawing, unclipped — staircase
    corners closed the same way on all four, the smaller arcs (radii 4/6/8, the
    owner's pick) as full symmetric quarter circles, the real Boutique bitmaps
    for the wordmark and version. 120x80 device pixels, shown at 4x.
    """
    s = Shot()
    W, H = 120, 80
    cx = W // 2
    bw, bh = 30, 20
    bx, by = cx - bw // 2, 16  # headroom for the largest arc (radius 8)
    for (x, y, w, h) in [
        (bx + 3, by, bw - 6, 1), (bx + 3, by + bh - 1, bw - 6, 1),
        (bx, by + 3, 1, bh - 6), (bx + bw - 1, by + 3, 1, bh - 6),
        (bx + 6, by + bh, 1, 1), (bx + 5, by + bh + 1, 1, 1),
        (cx - 1, by + bh // 2 - 1, 3, 3),
    ]:
        s.rect(x, y, w, h, FG)
    # closed corners: the 2 px staircase (a little rounder), the same on all four
    for (x, y, dx, dy) in [
        (bx, by, 1, 1),
        (bx + bw - 1, by, -1, 1),
        (bx, by + bh - 1, 1, -1),
        (bx + bw - 1, by + bh - 1, -1, -1),
    ]:
        s.rect(x + 2 * dx, y, 1, 1, FG)
        s.rect(x + dx, y + dy, 1, 1, FG)
        s.rect(x, y + 2 * dy, 1, 1, FG)
    # the arcs: the firmware's midpoint-circle walk, unclipped — symmetric quarters
    origin_x, origin_y = bx + bw, by
    for i in range(3):
        radius = 4 + i * 2
        px, py, err = radius, 0, 1 - radius
        while px >= py:
            for (x, y) in [(origin_x + px, origin_y - py), (origin_x + py, origin_y - px)]:
                if 0 <= x < W and 0 <= y < H:
                    s.rect(x, y, 1, 1, FG)
            py += 1
            if err < 0:
                err += 2 * py + 1
            else:
                px -= 1
                err += 2 * (py - px) + 1
    # the wordmark: the real Boutique bitmap, centred, a step lower than the splash's
    base, rows = PIXELS["bydchat"]
    s.pixels(cx - len(rows[0]) // 2, by + 34 - base, rows, FG)
    # the version: the canvas's bottom edge with the firmware's 8 px margin
    base, rows = PIXELS["v0.4.0"]
    s.pixels(cx - len(rows[0]) // 2, H - 8 - base, rows, DIM)
    return s


# ---------------------------------------------------------------- emit
def emit(name, shot, w=PANEL_W, h=PANEL_H, png_scale=SCALE, svg_scale=1):
    to_svg(shot, os.path.join(HERE, name + ".svg"), w, h, svg_scale)
    to_png(shot, os.path.join(HERE, name + ".png"), w, h, png_scale)
    print("wrote", name)


def main():
    emit("screen-splash", screen_splash())
    emit("screen-chat-public", screen_public())
    emit("screen-chat-dm", screen_dm())
    emit("screen-chat-group", screen_group())
    emit("screen-dropdown", screen_dropdown())
    emit("screen-typing", screen_typing())
    emit("screen-settings", screen_settings())
    emit("logo", logo(), 120, 80, png_scale=4, svg_scale=4)


if __name__ == "__main__":
    main()
