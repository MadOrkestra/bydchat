//! Runs the board self-test on the host.
//!
//! `firmware/src/bin/p4.rs` calls exactly this function on the ESP32. Running it here too
//! means a typo in the shared vector constants fails a check somebody definitely runs,
//! rather than only failing when the board is next attached.

#![cfg(feature = "selftest")]

#[test]
fn every_board_selftest_case_passes_on_the_host() {
    let mut failures: Vec<(&'static str, bitchat_proto::selftest::Failure)> = Vec::new();
    let (passed, total) = bitchat_proto::selftest::run(|name, outcome| {
        if let Err(failure) = outcome {
            failures.push((name, failure));
        }
    });

    assert!(
        failures.is_empty(),
        "board self-test failures on host: {failures:?}"
    );
    assert_eq!(passed, total, "passed/total");
    assert_eq!(total, 11, "the board prints this count; keep them in step");
}
