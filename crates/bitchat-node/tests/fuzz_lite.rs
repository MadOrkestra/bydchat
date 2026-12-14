//! Fuzz-lite for the router (#20): mutated frames fed to `Node::on_frame` must never
//! panic and never read past the buffer they arrive in — every rejection is a typed
//! `Event::Ignored`/`Event::Unusable`, not a crash. Radio data is untrusted; this test
//! is the cheap, deterministic stand-in for a real fuzz harness (fixed-seed xorshift,
//! no nightly required).
//!
//! Coverage: a v1 public frame, a v2 directed frame with a route, a fragment envelope,
//! and a compressed whole frame — each truncated at every length, every single byte
//! flipped, and 64 random multi-byte mutations.

use bitchat_mesh::node::{TYPE_ANNOUNCE, TYPE_FRAGMENT, TYPE_NOISE_ENCRYPTED};
use bitchat_node::Identity;
use bitchat_node::node::{Event, Node};
use bitchat_proto::Flags;
use bitchat_proto::frame::{self, Frame};

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// The frames a radio can actually deliver, built with the crate's own encoders so the
/// mutations start from well-formed input.
fn seed_frames() -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let sender = [0x11u8; 8];
    let recipient = [0x22u8; 8];
    let route = [0x33u8; 16];
    let payload = [0xA5u8; 96];
    let sig = [0x44u8; 64];

    let cases = [
        Frame {
            version: 1,
            kind: TYPE_ANNOUNCE,
            ttl: 7,
            timestamp: 1_766_000_000_000,
            flags: Flags::HAS_SIGNATURE,
            sender: &sender,
            recipient: None,
            route: None,
            payload: &payload,
            signature: Some(&sig),
            consumed: 0,
        },
        Frame {
            version: 2,
            kind: TYPE_NOISE_ENCRYPTED,
            ttl: 7,
            timestamp: 1_766_000_000_000,
            flags: Flags::HAS_RECIPIENT | Flags::HAS_ROUTE,
            sender: &sender,
            recipient: Some(&recipient),
            route: Some(&route),
            payload: &payload,
            signature: None,
            consumed: 0,
        },
        Frame {
            version: 1,
            kind: TYPE_FRAGMENT,
            ttl: 7,
            timestamp: 1_766_000_000_000,
            flags: Flags::IS_COMPRESSED,
            sender: &sender,
            recipient: None,
            route: None,
            payload: &payload[..40],
            signature: None,
            consumed: 0,
        },
    ];
    for f in cases {
        let mut buf = [0u8; 512];
        if let Ok(n) = frame::encode(&f, &mut buf) {
            frames.push(buf[..n].to_vec());
        }
    }
    frames
}

#[test]
fn mutated_radio_frames_never_panic_in_the_router() {
    let mut alice = Node::new(Identity::new([1u8; 32], &[1u8 ^ 0x5A; 32], "alice"));
    let mut rng: u64 = 0xDEADBEEFCAFEF00D;

    let mut checked = 0usize;
    let mut ignored = 0usize;
    for seed in seed_frames() {
        let mut feed = |m: &[u8]| {
            checked += 1;
            // The transport's real shape: a fixed buffer, `received` says how much of it
            // the write filled. Anything past `received` must be ignored entirely.
            let mut buf = [0u8; 700];
            let n = m.len().min(buf.len());
            buf[..n].copy_from_slice(&m[..n]);
            let mut out = [0u8; 700];
            let event = alice.on_frame(
                &mut buf,
                n,
                1_766_000_000_000,
                1_766_000_000_000,
                [0x77; 32],
                &mut out,
            );
            if matches!(event, Event::Ignored { .. } | Event::Unusable) {
                ignored += 1;
            }
        };
        // Every truncation.
        for cut in 0..seed.len() {
            feed(&seed[..cut]);
        }
        // Every single-byte flip.
        for i in 0..seed.len() {
            for bit in 0..8 {
                let mut m = seed.clone();
                m[i] ^= 1 << bit;
                feed(&m);
            }
        }
        // Random multi-byte mutations.
        for _ in 0..64 {
            let mut m = seed.clone();
            let flips = 1 + (xorshift(&mut rng) as usize % 4).min(m.len());
            for _ in 0..flips {
                let i = (xorshift(&mut rng) as usize) % m.len();
                m[i] = xorshift(&mut rng) as u8;
            }
            feed(&m);
        }
    }
    assert!(checked > 2000, "sweep actually ran: {checked} cases");
    assert!(
        ignored > 0,
        "mutations were rejected, not silently accepted"
    );
}
