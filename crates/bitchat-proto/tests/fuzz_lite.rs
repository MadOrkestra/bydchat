//! Fuzz-lite for the wire decoders (#20, P8 hardening): mutated packets fed to every
//! `no_std` parser must never panic and never read past the buffer they arrive in — every
//! rejection is a typed `Err`, not a crash. Radio data is untrusted; this test is the
//! cheap, deterministic stand-in for a real fuzz harness (fixed-seed xorshift, no nightly
//! required, runs in CI as an ordinary test).
//!
//! Coverage: a v1 public frame, a v2 directed frame, a fragment envelope, an inner TLV
//! payload, a private-message TLV — each truncated at every length, every single byte
//! flipped, and 256 random multi-byte mutations. Group-state decoding lives in
//! `bitchat-node` and is covered by `bitchat-node/tests/fuzz_lite.rs` at the router level.

use bitchat_proto::fragment;
use bitchat_proto::frame::{self, Flags, Frame};
use bitchat_proto::inflate;
use bitchat_proto::inner;
use bitchat_proto::private_message;
use bitchat_proto::tlv;

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Well-formed seeds built with the crate's own encoders, so mutations start from valid
/// input; plus a few raw hostile shapes (oversized length fields, wrong version).
fn seed_payloads() -> Vec<Vec<u8>> {
    let mut seeds = Vec::new();

    let frame = Frame {
        version: 1,
        kind: 0x02,
        ttl: 7,
        timestamp: 1_766_000_000_000,
        flags: (Flags::HAS_SIGNATURE | Flags::IS_COMPRESSED) as u8,
        sender: &[0x11; 8],
        recipient: Some(&[0x22; 8]),
        route: None,
        payload: &[0xA5; 96],
        signature: Some(&[0x44; 64]),
        consumed: 0,
    };
    let mut buf = [0u8; 512];
    let n = frame::encode(&frame, &mut buf).expect("encode");
    seeds.push(buf[..n].to_vec());

    seeds.push(vec![
        0x20, 0x12, 0x34, 0x56, 0x78, 0x01, 0x02, 0x00, 0x00, 0xAA, 0xBB, 0xCC,
    ]);

    // Inner TLV: type 0x01 (private message) with a length, plus garbage type bytes.
    seeds.push(vec![0x01, 0x04, 0xDE, 0xAD, 0xBE, 0xEF, 0xFF, 0x00, 0x7F]);
    // Private-message TLV: 0x00 len id, 0x80 len timestamp, 0x01 len content, 0x02 len sig.
    seeds.push(vec![
        0x00, 0x02, b'a', b'b', 0x80, 0x08, 0, 0, 0, 0, 0, 0, 0, 0, 0x01, 0x03, b'h', b'i', 0x00,
    ]);
    // Hostile shapes: huge length fields, version 0/0xFF, all-ones.
    seeds.push(vec![0xFF; 32]);
    seeds.push(vec![0x00; 32]);
    seeds.push(vec![0x01, 0xFF, 0xFF, 0xFF, 0xFF]);
    seeds
}

/// Every decoder the radio can reach. Each gets `input`; none may panic.
fn decode_all(input: &[u8]) {
    let _ = frame::decode(input);
    if let Ok(f) = frame::decode(input) {
        let _ = f.payload.len();
        let _ = fragment::parse(f.payload);
        let _ = inner::Inner::parse(f.payload);
        let _ = private_message::PrivateMessage::parse(f.payload);
        let _ = tlv::Announce::parse(f.payload);
        let mut out = [0u8; 1024];
        let _ = inflate::inflate_into(f.payload, &mut out);
    }
    // Direct entry points too, with raw hostile input.
    let _ = fragment::parse(input);
    let _ = inner::Inner::parse(input);
    let _ = private_message::PrivateMessage::parse(input);
    let _ = tlv::Announce::parse(input);
    let mut r = tlv::Reader::new(input);
    while let Ok(Some(_)) = r.next() {}
    let mut r16 = tlv::Reader16::new(input);
    while let Ok(Some(_)) = r16.next(false) {}
    let _ = tlv::decode_capabilities(input);
    let mut out = [0u8; 1024];
    let _ = inflate::inflate_into(input, &mut out);
}

#[test]
fn mutated_packets_never_panic() {
    let mut rng = 0x243F_6A88_85A3_08D3u64;
    let seeds = seed_payloads();
    let mut checked = 0u64;

    for seed in &seeds {
        // Every truncation.
        for len in 0..seed.len() {
            decode_all(&seed[..len]);
            checked += 1;
        }
        // Every single-byte flip.
        for i in 0..seed.len() {
            let mut m = seed.clone();
            m[i] ^= 0xFF;
            decode_all(&m);
            checked += 1;
        }
        // Random multi-byte mutations.
        for _ in 0..256 {
            let mut m = seed.clone();
            let n_mut = 1 + (xorshift(&mut rng) as usize % 8).min(m.len());
            for _ in 0..n_mut {
                let i = (xorshift(&mut rng) as usize) % m.len();
                m[i] = xorshift(&mut rng) as u8;
            }
            decode_all(&m);
            checked += 1;
        }
    }
    assert!(checked > 2_000, "fuzz-lite ran {checked} cases");
}
