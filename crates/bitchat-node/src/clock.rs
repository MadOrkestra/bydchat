//! The timestamp problem: bitchat frames carry milliseconds since the epoch and this board
//! has no clock.
//!
//! `docs/research/03-bitchat-protocol.md` §7 point 9 records the rule a stock peer applies to
//! what it receives: deduplicate on `sender-timestamp-type-payloaddigest` and **drop
//! timestamps more than ±120 s from its own local time** [S17][S26]. That makes the frame
//! timestamp a correctness requirement, not cosmetics — a board that stamps frames with its
//! uptime announces a moment in January 1970 and is ignored.
//!
//! There is no RTC and no network on this build, so the only time reference available is
//! another peer's stamps. [`Clock`] therefore does one thing: it learns the difference
//! between a peer's notion of "now" and our own `boot_ms`, and applies it. Every frame a
//! peer sends carries a timestamp (`frame.timestamp`, u64 ms), so one received announce is
//! enough to place our frames inside the window the peer will accept — and we receive
//! announces continuously from a stock app (research/03 §7 point 7: every ~4 s isolated,
//! 15–30 s connected).
//!
//! What this deliberately is **not**:
//!
//! * not a real clock — two boards with no peer in range still cannot stamp a frame
//!   correctly, and nothing here pretends otherwise ([`Clock::synced`] answers the question
//!   honestly and the transport logs it);
//! * not a time zone — it moves our milliseconds, it does not convert them for display;
//! * not authenticated. Any peer's stamp can move our offset, which is why [`Clock`] takes
//!   the *latest* stamp rather than an average: in a two-peer mesh (one board, one phone)
//!   there is exactly one correct answer and a wrong one is caught by the ±120 s window
//!   itself, i.e. the peer whose stamps we adopted keeps accepting our frames while a peer
//!   that lies only spoils its own pair.

/// How far a new sample may differ from the running offset before it is believed over it.
///
/// Peer stamps are `now` at the moment of transmission, so consecutive samples jitter by the
/// announce interval and by the link delay, not by the clock. A difference larger than this
/// means the peer's clock or our own offset actually changed (a peer restart, a board reboot
/// that reset `boot_ms`), not jitter, and the sample wins.
const RESYNC_MS: i64 = 5_000;

/// Learns "peer time minus boot time" from the frames a peer sends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Clock {
    /// `peer_ms - boot_ms` once a sample has been taken. `None` before the first sample.
    offset: Option<i64>,
}

impl Clock {
    /// A clock with no sample yet: [`now_ms`](Self::now_ms) returns its argument.
    pub const fn new() -> Self {
        Self { offset: None }
    }

    /// Whether a peer stamp has been adopted. False means our frames cannot be placed in
    /// the peer's ±120 s window and will probably be dropped by it.
    pub const fn synced(&self) -> bool {
        self.offset.is_some()
    }

    /// The adopted `peer_ms - boot_ms`, for a log line.
    pub const fn offset_ms(&self) -> Option<i64> {
        self.offset
    }

    /// Take one sample: a frame arrived that the sending peer stamped `peer_ms`, and it
    /// arrived `boot_ms` after we started.
    ///
    /// Returns `true` when the offset changed (first sample, or a forward difference above
    /// [`RESYNC_MS`]), which is what a caller wants to log. Samples that agree with the
    /// running offset are absorbed silently, so the offset does not wobble with the link
    /// delay. A sample that would move the offset **backward** beyond jitter is ignored:
    /// a peer re-sends stored packets (sync responses, queued messages) with their
    /// *original* stamps (`GossipSyncManager._handleRequestSync` re-sends the stored packet
    /// with only `ttl`/`isRSR` changed), and believing such a sample would stamp our frames in
    /// the past — which is exactly how a reply ends up sorting *above* the message it answers
    /// in the peer's UI (`docs/bringup-log.md` §6x). A real clock never runs backward, so a
    /// backward jump is always a stale frame, never a clock correction.
    pub fn observe(&mut self, peer_ms: u64, boot_ms: u64) -> bool {
        let candidate = saturating_i64(peer_ms).saturating_sub(saturating_i64(boot_ms));
        match self.offset {
            Some(current) => {
                let diff = candidate.saturating_sub(current);
                if diff.abs() < RESYNC_MS || diff < 0 {
                    // Jitter, or a stale re-sent frame: keep the running offset.
                    false
                } else {
                    self.offset = Some(candidate);
                    true
                }
            }
            None => {
                self.offset = Some(candidate);
                true
            }
        }
    }

    /// Our best estimate of the peer's clock, given how long we have been up.
    ///
    /// Unsynced, this is `boot_ms` unchanged: a frame stamped with uptime is wrong, but it is
    /// honestly wrong and visible in the log rather than silently zero.
    pub fn now_ms(&self, boot_ms: u64) -> u64 {
        match self.offset {
            Some(offset) => {
                let shifted = saturating_i64(boot_ms).saturating_add(offset);
                shifted.max(0) as u64
            }
            None => boot_ms,
        }
    }

    /// How old a peer's stamp is by our estimate. `None` while unsynced, because there is
    /// nothing to compare against.
    pub fn age_ms(&self, peer_ms: u64, boot_ms: u64) -> Option<i64> {
        self.offset
            .map(|_| saturating_i64(peer_ms).saturating_sub(saturating_i64(self.now_ms(boot_ms))))
    }

    /// Restore a persisted `(wall_ms, boot_ms_at_save)` pair after a reboot (#28): the offset
    /// becomes `wall - boot_at_save`, so `now_ms` continues the real-time line the last run
    /// was on. Power-off time is *not* counted (no RTC), so the estimate is stale by exactly
    /// the downtime — fine inside the peers' ±120 s window for short reboots, corrected by
    /// the first peer sample beyond that (see [`RESYNC_MS`]). Returns `true` when this makes
    /// the clock synced.
    pub fn restore(&mut self, wall_ms: u64, boot_ms_at_save: u64) -> bool {
        let candidate = saturating_i64(wall_ms).saturating_sub(saturating_i64(boot_ms_at_save));
        let was_synced = self.synced();
        self.offset = Some(candidate);
        !was_synced
    }
}

/// `u64 → i64` without the silent wrap: anything above `i64::MAX` (a quarter of a billion
/// years of milliseconds) saturates, which is the only sane answer for a radio value.
fn saturating_i64(value: u64) -> i64 {
    if value > i64::MAX as u64 {
        i64::MAX
    } else {
        value as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2025-12-13T00:00:00Z, the kind of value a phone stamps.
    const PEER_NOW: u64 = 1_766_000_000_000;

    #[test]
    fn an_unsynced_clock_reports_uptime_and_no_age() {
        let clock = Clock::new();
        assert!(!clock.synced());
        assert_eq!(clock.offset_ms(), None);
        assert_eq!(clock.now_ms(1_500), 1_500);
        assert_eq!(clock.age_ms(PEER_NOW, 1_500), None);
    }

    #[test]
    fn one_peer_stamp_places_our_frames_in_the_peers_window() {
        let mut clock = Clock::new();
        // The peer's announce arrives 4 s after we booted.
        assert!(clock.observe(PEER_NOW, 4_000));
        assert!(clock.synced());
        assert_eq!(clock.offset_ms(), Some((PEER_NOW - 4_000) as i64));
        // Ten seconds later our frames are stamped ten seconds after the peer's announce,
        // not ten seconds after the epoch.
        assert_eq!(clock.now_ms(14_000), PEER_NOW + 10_000);
        assert_eq!(clock.age_ms(PEER_NOW, 14_000), Some(-10_000));
    }

    #[test]
    fn jitter_does_not_move_the_offset() {
        let mut clock = Clock::new();
        clock.observe(PEER_NOW, 4_000);
        let offset = clock.offset_ms();
        // A second announce 4 s later, with 1.5 s of link delay on it: absorbed.
        assert!(!clock.observe(PEER_NOW + 4_000 + 1_500, 8_000 + 1_500));
        assert_eq!(clock.offset_ms(), offset);
    }

    #[test]
    fn a_stale_resent_frame_never_drags_the_offset_backward() {
        let mut clock = Clock::new();
        clock.observe(PEER_NOW, 4_000);
        let offset = clock.offset_ms();
        // The peer re-sends a stored packet (sync response, queued DM) stamped 40 s ago;
        // observing it now would move the offset back 40 s. It must not.
        assert!(!clock.observe(PEER_NOW - 40_000, 44_000));
        assert_eq!(clock.offset_ms(), offset);
        // 40 s of uptime have passed since the first sample, so we stamp 40 s after it —
        // not 40 s before it, which is what the stale frame would have caused.
        assert_eq!(clock.now_ms(44_000), PEER_NOW + 40_000);
        // A forward jump (peer restarted, clock ahead) is still adopted.
        assert!(clock.observe(PEER_NOW + 3_600_000, 45_000));
        assert_eq!(clock.now_ms(45_000), PEER_NOW + 3_600_000);
    }

    #[test]
    fn a_peer_clock_that_really_moved_is_believed() {
        let mut clock = Clock::new();
        clock.observe(PEER_NOW, 4_000);
        // The peer restarted its app and is now an hour ahead: adopt it, or every frame we
        // send would fall outside its ±120 s window.
        let moved = PEER_NOW + 3_600_000;
        assert!(clock.observe(moved, 8_000));
        assert_eq!(clock.now_ms(8_000), moved);
    }

    #[test]
    fn a_board_reboot_that_resets_uptime_is_absorbed() {
        let mut clock = Clock::new();
        clock.observe(PEER_NOW, 600_000);
        // A stamp from the same peer, seen by a caller whose uptime started over: the
        // candidate offset jumps by ten minutes, which is a real change, not jitter.
        assert!(clock.observe(PEER_NOW + 1_000, 2_000));
        assert_eq!(clock.now_ms(2_000), PEER_NOW + 1_000);
    }

    #[test]
    fn absurd_values_saturate_instead_of_wrapping() {
        let mut clock = Clock::new();
        clock.observe(u64::MAX, 0);
        assert_eq!(clock.offset_ms(), Some(i64::MAX));
        assert_eq!(clock.now_ms(1_000), i64::MAX as u64);

        let mut clock = Clock::new();
        clock.observe(0, u64::MAX);
        assert_eq!(clock.offset_ms(), Some(-(i64::MAX)));
        // Now the shift would go negative: clamp at zero rather than wrap into 1970.
        assert_eq!(clock.now_ms(0), 0);
        assert_eq!(clock.now_ms(1_000), 0);
    }

    #[test]
    fn a_stamp_before_our_boot_is_a_negative_offset() {
        let mut clock = Clock::new();
        // A peer whose stamp predates our uptime: offset negative, now_ms must not wrap.
        clock.observe(1_000, 5_000);
        assert_eq!(clock.offset_ms(), Some(-4_000));
        assert_eq!(clock.now_ms(5_000), 1_000);
        assert_eq!(clock.now_ms(9_000), 5_000);
    }
    #[test]
    fn restore_reestablishes_the_real_time_line_after_a_reboot() {
        let mut clock = Clock::new();
        assert!(!clock.synced());
        // Last run: synced at real time 1_700_000_000_000, saved when uptime was 60_000.
        assert!(clock.observe(1_700_000_000_000, 60_000));
        // Reboot: restore from the persisted pair, uptime starts at 0 again.
        let mut clock = Clock::new();
        assert!(
            clock.restore(1_700_000_000_000, 60_000),
            "restore marks the clock synced"
        );
        assert!(clock.synced());
        // 10 s after the reboot the estimate is real time + 10 s (downtime not counted).
        assert_eq!(clock.now_ms(10_000), 1_700_000_000_000 - 60_000 + 10_000);
        // A peer sample beyond jitter corrects the residual downtime error.
        let real_now = 1_700_000_000_000 - 60_000 + 10_000 + 3_600_000; // 1 h of downtime
        assert!(
            clock.observe(real_now, 10_000),
            "a large forward correction is accepted"
        );
        assert_eq!(clock.now_ms(10_000), real_now);
    }
}
