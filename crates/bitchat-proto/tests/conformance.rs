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

// ---------------------------------------------------------------------------
// Announce TLVs, capabilities, peer IDs and fragmentation.
//
// These sections of the vector file are the difference between "we wrote a codec" and
// "our codec produces upstream's bytes". Each test below either encodes from the fields
// the vector states or decodes into them, then compares bytes.
// ---------------------------------------------------------------------------

fn vectors() -> serde_json::Value {
    serde_json::from_str(VECTORS).expect("vectors parse")
}

/// Build an [`Announce`] from a vector case's stated fields.
fn announce_from_case(case: &serde_json::Value) -> bitchat_proto::tlv::Announce<'static> {
    // The vector strings are only referenced through leaked slices so the borrow matches
    // `Announce`'s lifetime; a test process may leak.
    let owned: &'static serde_json::Value = Box::leak(Box::new(case.clone()));
    let nickname: Option<&'static [u8]> = owned["nickname"].as_str().map(|s| {
        let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
        leaked.as_bytes()
    });
    let noise_key = owned["noisePublicKey"].as_str().map(hex_to_bytes);
    let signing_key = owned["signingPublicKey"].as_str().map(hex_to_bytes);
    let neighbors = owned["directNeighbors"].as_array().map(|list| {
        let mut bytes = Vec::new();
        for entry in list {
            bytes.extend(hex_to_bytes(entry.as_str().expect("neighbour hex")));
        }
        bytes
    });
    let capabilities = owned["capabilitiesRawValue"].as_u64();
    let geohash: Option<&'static [u8]> = owned["bridgeGeohash"].as_str().map(|s| {
        let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
        leaked.as_bytes()
    });

    // Leak the key/neighbour buffers for the same reason.
    let leak = |v: Option<Vec<u8>>| -> Option<&'static [u8]> {
        v.map(|bytes| Box::leak(bytes.into_boxed_slice()) as &'static [u8])
    };

    bitchat_proto::tlv::Announce {
        nickname,
        noise_key: leak(noise_key),
        signing_key: leak(signing_key),
        direct_neighbors: leak(neighbors),
        capabilities,
        bridge_geohash: geohash,
    }
}

#[test]
fn announce_payloads_encode_byte_identically() {
    let vectors = vectors();
    let cases = vectors["announcementPacket"]["cases"]
        .as_array()
        .expect("announcement cases");

    for case in cases {
        let name = case["name"].as_str().unwrap_or("<unnamed>");
        let expected = hex_to_bytes(case["encodedHex"].as_str().expect("encodedHex"));

        let announce = announce_from_case(case);
        let mut out = [0u8; 128];
        let n = announce
            .encode(&mut out)
            .unwrap_or_else(|e| panic!("{name}: encode: {e:?}"));
        assert_eq!(
            &out[..n],
            &expected[..],
            "{name}: announce payload differs from upstream"
        );
    }
}

#[test]
fn announce_payloads_parse_into_the_stated_fields() {
    let vectors = vectors();
    let cases = vectors["announcementPacket"]["cases"]
        .as_array()
        .expect("announcement cases");

    for case in cases {
        let name = case["name"].as_str().unwrap_or("<unnamed>");
        let encoded = hex_to_bytes(case["encodedHex"].as_str().expect("encodedHex"));
        let announce = bitchat_proto::tlv::Announce::parse(&encoded)
            .unwrap_or_else(|e| panic!("{name}: parse: {e:?}"));

        if let Some(nickname) = case["nickname"].as_str() {
            assert_eq!(
                announce.nickname,
                Some(nickname.as_bytes()),
                "{name} nickname"
            );
        }
        let noise_key = hex_to_bytes(case["noisePublicKey"].as_str().expect("noisePublicKey"));
        assert_eq!(announce.noise_key, Some(&noise_key[..]), "{name} noise key");
        let signing_key =
            hex_to_bytes(case["signingPublicKey"].as_str().expect("signingPublicKey"));
        assert_eq!(
            announce.signing_key,
            Some(&signing_key[..]),
            "{name} signing key"
        );
        assert_eq!(
            announce.capabilities,
            case["capabilitiesRawValue"].as_u64(),
            "{name} capabilities"
        );
        if let Some(geohash) = case["bridgeGeohash"].as_str() {
            assert_eq!(
                announce.bridge_geohash,
                Some(geohash.as_bytes()),
                "{name} geohash"
            );
        }
        match case["directNeighbors"].as_array() {
            Some(list) => {
                let mut expected = Vec::new();
                for entry in list {
                    expected.extend(hex_to_bytes(entry.as_str().expect("neighbour hex")));
                }
                assert_eq!(
                    announce.direct_neighbors,
                    Some(&expected[..]),
                    "{name} neighbours"
                );
            }
            None => assert_eq!(announce.direct_neighbors, None, "{name} neighbours"),
        }
    }
}

#[test]
fn capabilities_use_minimal_little_endian() {
    let vectors = vectors();
    let cases = vectors["peerCapabilities"]["cases"]
        .as_array()
        .expect("capabilities cases");

    for case in cases {
        let name = case["name"].as_str().unwrap_or("<unnamed>");
        let raw = case["rawValue"].as_u64().expect("rawValue");
        let expected = hex_to_bytes(case["encodedHex"].as_str().expect("encodedHex"));

        let mut out = [0u8; 8];
        let n = bitchat_proto::tlv::encode_capabilities(raw, &mut out);
        assert_eq!(&out[..n], &expected[..], "{name}: capabilities encoding");
        assert_eq!(
            bitchat_proto::tlv::decode_capabilities(&expected),
            raw,
            "{name}: capabilities decoding"
        );
    }
}

#[test]
fn peer_id_is_sha256_of_the_public_key() {
    let vectors = vectors();
    let public_key = hex_to_bytes(
        vectors["peerID"]["publicKeyHex"]
            .as_str()
            .expect("publicKeyHex"),
    );
    let expected_id = hex_to_bytes(
        vectors["peerID"]["shortPeerID"]
            .as_str()
            .expect("shortPeerID"),
    );
    let expected_fingerprint = hex_to_bytes(
        vectors["peerID"]["fingerprintHex"]
            .as_str()
            .expect("fingerprintHex"),
    );

    let id = bitchat_proto::peer_id::peer_id(&public_key);
    assert_eq!(&id[..], &expected_id[..], "peer ID");

    let fingerprint = bitchat_proto::peer_id::fingerprint(&public_key);
    assert_eq!(&fingerprint[..], &expected_fingerprint[..], "fingerprint");
    assert_eq!(&fingerprint[..8], &expected_id[..], "peer ID is the prefix");
}

#[test]
fn fragments_match_the_golden_split() {
    let vectors = vectors();
    let section = &vectors["fragmentation"];
    let inner = hex_to_bytes(section["innerFrameHex"].as_str().expect("innerFrameHex"));
    let fragment_id = hex_to_bytes(section["fragmentIDHex"].as_str().expect("fragmentIDHex"));
    let chunk_size = section["chunkSize"].as_u64().expect("chunkSize") as usize;
    let original_type = section["originalType"].as_u64().expect("originalType") as u8;
    let expected: Vec<Vec<u8>> = section["fragmentPayloadsHex"]
        .as_array()
        .expect("fragmentPayloadsHex")
        .iter()
        .map(|hex| hex_to_bytes(hex.as_str().expect("fragment hex")))
        .collect();

    // Splitting the whole inner frame must reproduce upstream's fragments byte for byte.
    let mut produced: Vec<Vec<u8>> = Vec::new();
    let total = bitchat_proto::fragment::split(&inner, chunk_size, |index, total, chunk| {
        let mut buf = [0u8; 128];
        let n = bitchat_proto::fragment::write(
            &mut buf,
            &fragment_id,
            index,
            total,
            original_type,
            chunk,
        )?;
        produced.push(buf[..n].to_vec());
        Ok(())
    })
    .expect("split");

    assert_eq!(total, expected.len(), "fragment count");
    assert_eq!(produced.len(), expected.len(), "emitted fragments");
    for (i, (got, want)) in produced.iter().zip(expected.iter()).enumerate() {
        assert_eq!(got, want, "fragment {i} differs from upstream");
    }

    // And parsing them back must rebuild the inner frame.
    let mut rebuilt: Vec<u8> = Vec::new();
    for (i, payload) in expected.iter().enumerate() {
        let fragment = bitchat_proto::fragment::parse(payload).expect("parse fragment");
        assert_eq!(fragment.index as usize, i, "fragment {i} index");
        assert_eq!(
            fragment.total as usize,
            expected.len(),
            "fragment {i} total"
        );
        assert_eq!(fragment.original_type, original_type, "fragment {i} type");
        assert_eq!(fragment.id, &fragment_id[..], "fragment {i} id");
        rebuilt.extend_from_slice(fragment.chunk);
    }
    assert_eq!(rebuilt, inner, "reassembled inner frame");

    // The rebuilt bytes must also decode as the frame type the fragment header claims.
    let frame = bitchat_proto::decode(&rebuilt).expect("rebuilt frame decodes");
    assert_eq!(frame.kind, original_type, "rebuilt frame type");
}
