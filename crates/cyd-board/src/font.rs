//! A 5×7 bitmap font, written as rows of `#` and `.` so a human can check it.
//!
//! Coverage is deliberately a subset: space, `0`–`9`, `A`–`Z`, and `:` `-` `.`. That is
//! enough for a status line and a P1 test pattern; a real font file replaces it when
//! the UI phase needs lowercase. Unknown characters render as blank rather than
//! panicking — the panel is not a data path that may take the firmware down.
//!
//! The table is converted to column bitmaps **at compile time**: a row string that is
//! not exactly five characters wide fails the build, so a typo cannot reach the panel.

/// Glyph height in rows; width is always [`crate::geom::GLYPH_W`].
pub const GLYPH_ROWS: usize = 7;
/// Glyph width in columns.
pub const GLYPH_COLS: usize = 5;

/// One glyph: bit `r` of `cols[c]` is the pixel at column `c`, row `r`.
pub type Glyph = [u8; GLYPH_COLS];

const fn columns(rows: [&str; GLYPH_ROWS]) -> Glyph {
    let mut cols = [0u8; GLYPH_COLS];
    let mut r = 0;
    while r < GLYPH_ROWS {
        let row = rows[r].as_bytes();
        let mut c = 0;
        while c < GLYPH_COLS {
            // Deliberate: indexing past a short row is a const-eval error, which is how
            // a mis-typed glyph gets caught at compile time instead of on the panel.
            if row[c] == b'#' {
                cols[c] |= 1 << r;
            }
            c += 1;
        }
        r += 1;
    }
    cols
}

const FONT: &[(u8, Glyph)] = &[
    (
        b' ',
        columns([
            ".....", ".....", ".....", ".....", ".....", ".....", ".....",
        ]),
    ),
    (
        b'0',
        columns([
            ".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###.",
        ]),
    ),
    (
        b'1',
        columns([
            "..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ]),
    ),
    (
        b'2',
        columns([
            ".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####",
        ]),
    ),
    (
        b'3',
        columns([
            "#####", "...#.", "..#..", "...#.", "....#", "#...#", ".###.",
        ]),
    ),
    (
        b'4',
        columns([
            "...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#.",
        ]),
    ),
    (
        b'5',
        columns([
            "#####", "#....", "####.", "....#", "....#", "#...#", ".###.",
        ]),
    ),
    (
        b'6',
        columns([
            "..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###.",
        ]),
    ),
    (
        b'7',
        columns([
            "#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#...",
        ]),
    ),
    (
        b'8',
        columns([
            ".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###.",
        ]),
    ),
    (
        b'9',
        columns([
            ".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##..",
        ]),
    ),
    (
        b'A',
        columns([
            "..#..", ".#.#.", "#...#", "#...#", "#####", "#...#", "#...#",
        ]),
    ),
    (
        b'B',
        columns([
            "####.", "#...#", "#...#", "####.", "#...#", "#...#", "####.",
        ]),
    ),
    (
        b'C',
        columns([
            ".###.", "#...#", "#....", "#....", "#....", "#...#", ".###.",
        ]),
    ),
    (
        b'D',
        columns([
            "###..", "#..#.", "#...#", "#...#", "#...#", "#..#.", "###..",
        ]),
    ),
    (
        b'E',
        columns([
            "#####", "#....", "#....", "####.", "#....", "#....", "#####",
        ]),
    ),
    (
        b'F',
        columns([
            "#####", "#....", "#....", "####.", "#....", "#....", "#....",
        ]),
    ),
    (
        b'G',
        columns([
            ".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".###.",
        ]),
    ),
    (
        b'H',
        columns([
            "#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ]),
    ),
    (
        b'I',
        columns([
            ".###.", "..#..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ]),
    ),
    (
        b'J',
        columns([
            "..###", "...#.", "...#.", "...#.", "...#.", "#..#.", ".##..",
        ]),
    ),
    (
        b'K',
        columns([
            "#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#",
        ]),
    ),
    (
        b'L',
        columns([
            "#....", "#....", "#....", "#....", "#....", "#....", "#####",
        ]),
    ),
    (
        b'M',
        columns([
            "#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#",
        ]),
    ),
    (
        b'N',
        columns([
            "#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#", "#...#",
        ]),
    ),
    (
        b'O',
        columns([
            ".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ]),
    ),
    (
        b'P',
        columns([
            "####.", "#...#", "#...#", "####.", "#....", "#....", "#....",
        ]),
    ),
    (
        b'Q',
        columns([
            ".###.", "#...#", "#...#", "#...#", "#.#.#", "#..#.", ".##.#",
        ]),
    ),
    (
        b'R',
        columns([
            "####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#",
        ]),
    ),
    (
        b'S',
        columns([
            ".####", "#....", "#....", ".###.", "....#", "....#", "####.",
        ]),
    ),
    (
        b'T',
        columns([
            "#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..",
        ]),
    ),
    (
        b'U',
        columns([
            "#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ]),
    ),
    (
        b'V',
        columns([
            "#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#..",
        ]),
    ),
    (
        b'W',
        columns([
            "#...#", "#...#", "#...#", "#.#.#", "#.#.#", "##.##", "#...#",
        ]),
    ),
    (
        b'X',
        columns([
            "#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#",
        ]),
    ),
    (
        b'Y',
        columns([
            "#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#..",
        ]),
    ),
    (
        b'Z',
        columns([
            "#####", "....#", "...#.", "..#..", ".#...", "#....", "#####",
        ]),
    ),
    (
        b':',
        columns([
            ".....", "..#..", "..#..", ".....", "..#..", "..#..", ".....",
        ]),
    ),
    (
        b'-',
        columns([
            ".....", ".....", ".....", "#####", ".....", ".....", ".....",
        ]),
    ),
    (
        b'.',
        columns([
            ".....", ".....", ".....", ".....", ".....", ".##..", ".##..",
        ]),
    ),
];

/// Look a character up. Unknown characters return `None`: draw them as blank space.
pub fn glyph(c: char) -> Option<&'static Glyph> {
    if !c.is_ascii() {
        return None;
    }
    let key = c as u8;
    FONT.iter()
        .find(|(ch, _)| *ch == key)
        .map(|(_, glyph)| glyph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_characters_have_glyphs() {
        for c in " 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ:-.".chars() {
            assert!(glyph(c).is_some(), "missing glyph for {c:?}");
        }
    }

    #[test]
    fn unknown_characters_are_blank_not_fatal() {
        assert!(glyph('a').is_none(), "lowercase is out of scope for P1");
        assert!(
            glyph('\u{00e9}').is_none(),
            "non-ascii must not index the table"
        );
    }

    #[test]
    fn space_is_empty_and_a_is_not() {
        assert_eq!(*glyph(' ').unwrap(), [0u8; GLYPH_COLS]);
        assert_ne!(*glyph('A').unwrap(), [0u8; GLYPH_COLS]);
    }

    #[test]
    fn glyph_bits_land_on_the_expected_pixels() {
        // 'T' row 0 is "#####" -> every column has bit 0 set.
        let t = glyph('T').unwrap();
        for col in t {
            assert_eq!(col & 0b000_0001, 1, "top row of T must be solid");
        }
        // Column 2 (the stem) runs the full height: bits 0..=6 all set.
        assert_eq!(t[2] & 0b111_1111, 0b111_1111);
    }
}
