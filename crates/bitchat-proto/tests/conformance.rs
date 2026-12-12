//! Conformance gate: upstream's golden vectors must decode and re-encode byte-identically.
//!
//! `AGENTS.md` §4: "any change to the codec runs the upstream golden vectors and must
//! round-trip byte-identically. A codec change without a vector test is not done."
//!
//! The vectors are vendored from `permissionlesstech/bitchat` `docs/` (public domain /
//! Unlicense, per the file headers upstream) so this gate runs offline and cannot drift
//! silently when the clone in `.research/` is refreshed.

use bitchat_proto::frame::{Frame, decode, encode};

const VECTORS: &str = include_str!("data/wire-format-test-vectors.json");

fn hex_to_bytes(hex: &str) -> Vec<u8> {
    assert!(hex.len().is_multiple_of(2), "odd-length hex: {hex}");
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex digit"))
        .collect()
}

#[test]
fn binary_protocol_frames_round_trip_byte_identically() {
    let vectors: serde_json::Value = serde_json::from_str(VECTORS).expect("vectors parse");
    let frames = vectors["binaryProtocol"]["frames"]
        .as_array()
        .expect("frames array");

    assert!(!frames.is_empty(), "no frames in the vector file");

    for case in frames {
        let name = case["name"].as_str().unwrap_or("<unnamed>");
        let unpadded_hex = case["unpaddedHex"].as_str().expect("unpaddedHex");
        let expected = hex_to_bytes(unpadded_hex);

        let frame = decode(&expected).unwrap_or_else(|e| panic!("{name}: decode failed: {e:?}"));

        // The decoded view must match the fields the vector states, so a frame that
        // happens to re-encode identically but parses wrongly cannot pass.
        assert_eq!(
            frame.version as u64,
            case["version"].as_u64().unwrap(),
            "{name} version"
        );
        assert_eq!(
            frame.kind as u64,
            case["type"].as_u64().unwrap(),
            "{name} type"
        );
        assert_eq!(
            frame.ttl as u64,
            case["ttl"].as_u64().unwrap(),
            "{name} ttl"
        );
        assert_eq!(
            frame.timestamp,
            case["timestampMillis"].as_u64().unwrap(),
            "{name} timestamp"
        );
        if let Some(sender) = case["senderID"].as_str() {
            assert_eq!(frame.sender, &hex_to_bytes(sender)[..], "{name} senderID");
        }
        if let Some(payload) = case["payloadHex"].as_str() {
            assert_eq!(frame.payload, &hex_to_bytes(payload)[..], "{name} payload");
        }
        assert_eq!(frame.consumed, expected.len(), "{name} consumed length");

        let mut out = vec![0u8; frame.encoded_len()];
        let written = encode(&frame, &mut out).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(
            &out[..written],
            &expected[..],
            "{name}: re-encoded frame differs from the upstream vector"
        );
    }
}

#[test]
fn decoded_frames_borrow_from_the_input() {
    // A zero-copy decode is the point: nothing here allocates, so the frame must point
    // into the buffer it was given.
    let vectors: serde_json::Value = serde_json::from_str(VECTORS).expect("vectors parse");
    let hex = vectors["binaryProtocol"]["frames"][0]["unpaddedHex"]
        .as_str()
        .expect("hex");
    let bytes = hex_to_bytes(hex);
    let frame: Frame<'_> = decode(&bytes).expect("decode");
    let base = bytes.as_ptr() as usize;
    let payload = frame.payload.as_ptr() as usize;
    assert!(
        payload >= base && payload < base + bytes.len(),
        "payload is not borrowed"
    );
}
