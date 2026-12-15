//! The scrollback page badge's arithmetic (#123): [`cyd_ui::scroll_pages`] turns the
//! window's hidden-above count and the scroll cap into the `(page, pages)` pair the
//! badge draws. The invariants here are the ones the bench broke — a wrapped zero hid
//! the badge from the first drag step on, and a dropped clamp could show `8/7`.

#[test]
fn pages_is_the_cap_plus_one() {
    assert_eq!(cyd_ui::scroll_pages(5, 6), (6, 7));
    assert_eq!(cyd_ui::scroll_pages(0, 1), (1, 2));
}

#[test]
fn page_clamps_to_pages() {
    // The scrolled window can fit fewer messages than the live tail (taller bubbles),
    // which puts more messages above it than the cap counts: the page must clamp, not
    // read past the total.
    assert_eq!(cyd_ui::scroll_pages(100, 6), (7, 7));
}

#[test]
fn unmeasured_cap_hides_the_badge_rather_than_wrapping() {
    // The regression (#123): the cap's "not yet measured" state used to be a
    // `usize::MAX` sentinel, and `cap + 1` wrapped to zero pages in release —
    // `draw_scroll_hint`'s `pages <= 1` guard then silenced the badge on every
    // scrolled paint. Saturating arithmetic keeps the pair displayable even for an
    // input no caller should produce any more.
    let (page, pages) = cyd_ui::scroll_pages(0, usize::MAX);
    assert_eq!(pages, usize::MAX);
    assert!(page >= 1 && page <= pages);
}

#[test]
fn cap_zero_is_one_page_and_hides() {
    // An unmeasured cap (0) means one page: `draw_scroll_hint`'s `pages <= 1` guard
    // hides the badge, which is correct before the first measurement — and a wrapped
    // zero used to take exactly that path by accident.
    assert_eq!(cyd_ui::scroll_pages(0, 0), (1, 1));
}

#[test]
fn invariants_hold_across_the_input_space() {
    // page ∈ 1..=pages; pages depends only on the cap (constant for a static
    // conversation); pages > 1 whenever the cap measured history above.
    for cap in [0usize, 1, 2, 7, 100, usize::MAX / 2, usize::MAX] {
        let pages = cyd_ui::scroll_pages(0, cap).1;
        for above in [0usize, 1, 5, 100, usize::MAX] {
            let (page, pages) = cyd_ui::scroll_pages(above, cap);
            assert!(
                (1..=pages).contains(&page),
                "cap={cap} above={above}: {page}/{pages}"
            );
            assert_eq!(
                pages,
                cyd_ui::scroll_pages(0, cap).1,
                "pages moved with above"
            );
        }
        assert_eq!(pages > 1, cap >= 1, "cap={cap}");
    }
}
