//! The scrollback page badge's arithmetic (#123): [`cyd_ui::scroll_pages`] turns the
//! scroll position and the scroll cap into the `(page, pages)` pair the badge draws.
//! The invariants here are the ones the bench broke — a wrapped zero hid the badge
//! entirely, and a page derived from the scrolled window's content skipped numbers
//! (3/4 then 1/4, no 2/4).

#[test]
fn pages_is_the_cap_plus_one() {
    assert_eq!(cyd_ui::scroll_pages(0, 6), (7, 7));
    assert_eq!(cyd_ui::scroll_pages(6, 6), (1, 7));
}

#[test]
fn every_page_is_visited() {
    // The regression (#123): the page used to be derived from the scrolled window's
    // hidden-above count, which jumps when the window's content changes — the bench saw
    // 3/4 then 1/4 with no 2/4. Counting positions, every step shows the next number.
    assert_eq!(cyd_ui::scroll_pages(0, 3), (4, 4));
    assert_eq!(cyd_ui::scroll_pages(1, 3), (3, 4));
    assert_eq!(cyd_ui::scroll_pages(2, 3), (2, 4));
    assert_eq!(cyd_ui::scroll_pages(3, 3), (1, 4));
}

#[test]
fn past_the_cap_clamps_to_page_one() {
    assert_eq!(cyd_ui::scroll_pages(100, 6), (1, 7));
}

#[test]
fn unmeasured_cap_is_one_page_and_hides() {
    // An unmeasured cap (0) means one page: `draw_scroll_hint`'s `pages <= 1` guard
    // hides the badge. The old sentinel made this path fire by accident — `usize::MAX
    // + 1` wrapped to zero pages in release and silenced the badge from the first drag
    // step on; saturating arithmetic keeps every input displayable.
    assert_eq!(cyd_ui::scroll_pages(0, 0), (1, 1));
    assert_eq!(cyd_ui::scroll_pages(5, 0), (1, 1));
    let (page, pages) = cyd_ui::scroll_pages(5, usize::MAX);
    assert_eq!(pages, usize::MAX);
    assert!(page >= 1 && page <= pages);
}

#[test]
fn invariants_hold_across_the_input_space() {
    // page ∈ 1..=pages; the page walks monotonically from `pages` down to 1 as the
    // scroll deepens, hitting every value; pages depends only on the cap.
    for cap in [0usize, 1, 2, 7, 100, usize::MAX / 2, usize::MAX] {
        let pages = cyd_ui::scroll_pages(0, cap).1;
        let mut previous = pages.saturating_add(1);
        for scroll in 0..=400usize {
            let (page, pages) = cyd_ui::scroll_pages(scroll, cap);
            assert!(
                (1..=pages).contains(&page),
                "cap={cap} scroll={scroll}: {page}/{pages}"
            );
            assert!(page <= previous, "page rose: cap={cap} scroll={scroll}");
            previous = page;
            assert_eq!(
                pages,
                cyd_ui::scroll_pages(0, cap).1,
                "pages moved with scroll"
            );
        }
        assert_eq!(pages > 1, cap >= 1, "cap={cap}");
    }
}
