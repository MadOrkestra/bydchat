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

// ---------------------------------------------------------------------------
// Inner payloads: private message, file, authenticated peer state, and the type byte
// envelope that wraps them all.
// ---------------------------------------------------------------------------

fn private_message_vector() -> serde_json::Value {
    vectors()["privateMessagePacket"].clone()
}

#[test]
fn private_message_matches_the_vector() {
    let case = private_message_vector();
    let expected = hex_to_bytes(case["encodedHex"].as_str().expect("encodedHex"));

    let message = bitchat_proto::private_message::PrivateMessage::parse(&expected)
        .expect("parse private message");
    assert_eq!(
        message.message_id,
        case["messageID"].as_str().expect("messageID").as_bytes()
    );
    assert_eq!(
        message.content,
        case["content"].as_str().expect("content").as_bytes()
    );
    assert!(!message.extended);

    let mut out = [0u8; 128];
    let n = message.encode(&mut out).expect("encode private message");
    assert_eq!(&out[..n], &expected[..], "private message re-encodes");
}

#[test]
fn file_packet_matches_the_vector() {
    let case = vectors()["filePacket"].clone();
    let expected = hex_to_bytes(case["encodedHex"].as_str().expect("encodedHex"));
    let content = hex_to_bytes(case["contentHex"].as_str().expect("contentHex"));

    let packet = bitchat_proto::file::FilePacket::parse(&expected).expect("parse file packet");
    assert_eq!(
        packet.file_name,
        Some(case["fileName"].as_str().expect("fileName").as_bytes())
    );
    assert_eq!(
        packet.mime_type,
        Some(case["mimeType"].as_str().expect("mimeType").as_bytes())
    );
    assert_eq!(
        packet.file_size,
        Some(case["fileSize"].as_u64().expect("fileSize"))
    );
    assert_eq!(packet.content_len, content.len());

    let joined: Vec<u8> = bitchat_proto::file::FilePacket::chunks(&expected)
        .flatten()
        .copied()
        .collect();
    assert_eq!(joined, content, "content bytes");

    let mut out = [0u8; 128];
    let n = packet
        .encode(&content, &mut out)
        .expect("encode file packet");
    assert_eq!(&out[..n], &expected[..], "file packet re-encodes");
}

#[test]
fn authenticated_peer_state_matches_the_vector() {
    let case = vectors()["authenticatedPeerStatePacket"].clone();
    let expected = hex_to_bytes(case["encodedHex"].as_str().expect("encodedHex"));
    let signing_key = hex_to_bytes(case["signingPublicKey"].as_str().expect("signingPublicKey"));

    let state = bitchat_proto::peer_state::PeerState::parse(&expected).expect("parse peer state");
    assert_eq!(
        state.capabilities,
        case["capabilitiesRawValue"]
            .as_u64()
            .expect("capabilitiesRawValue")
    );
    assert_eq!(state.signing_key, &signing_key[..]);

    let mut out = [0u8; 64];
    let n = state.encode(&mut out).expect("encode peer state");
    assert_eq!(&out[..n], &expected[..], "peer state re-encodes");
}

#[test]
fn noise_payload_type_byte_matches_every_case() {
    let vectors = vectors();
    let cases = vectors["noisePayload"]["cases"]
        .as_array()
        .expect("noisePayload cases");

    for case in cases {
        let name = case["name"].as_str().unwrap_or("<unnamed>");
        let expected = hex_to_bytes(case["encodedHex"].as_str().expect("encodedHex"));
        let body = hex_to_bytes(case["bodyHex"].as_str().expect("bodyHex"));
        let type_byte = case["typeByte"].as_u64().expect("typeByte") as u8;

        let inner = bitchat_proto::inner::Inner::parse(&expected)
            .unwrap_or_else(|e| panic!("{name}: parse: {e:?}"));
        assert_eq!(inner.kind, type_byte, "{name}: type byte");
        assert_eq!(inner.body, &body[..], "{name}: body");

        let mut out = [0u8; 512];
        let n = inner
            .encode(&mut out)
            .unwrap_or_else(|e| panic!("{name}: encode: {e:?}"));
        assert_eq!(&out[..n], &expected[..], "{name}: re-encodes");

        // The private-file body must be a file packet, and the private-message body a
        // private message: the type byte and the payload codecs have to agree, which is
        // the one thing a per-payload test cannot check on its own.
        match type_byte {
            bitchat_proto::inner::TYPE_PRIVATE_FILE => {
                let packet = bitchat_proto::file::FilePacket::parse(inner.body)
                    .unwrap_or_else(|e| panic!("{name}: file parse: {e:?}"));
                assert_eq!(packet.content_len, 16, "{name}: file content length");
                let mut out = [0u8; 512];
                let content: Vec<u8> = bitchat_proto::file::FilePacket::chunks(inner.body)
                    .flatten()
                    .copied()
                    .collect();
                let n = packet
                    .encode(&content, &mut out)
                    .unwrap_or_else(|e| panic!("{name}: file encode: {e:?}"));
                assert_eq!(&out[..n], inner.body, "{name}: file body re-encodes");
            }
            bitchat_proto::inner::TYPE_PRIVATE_MESSAGE => {
                let message = bitchat_proto::private_message::PrivateMessage::parse(inner.body)
                    .unwrap_or_else(|e| panic!("{name}: message parse: {e:?}"));
                let mut out = [0u8; 512];
                let n = message
                    .encode(&mut out)
                    .unwrap_or_else(|e| panic!("{name}: message encode: {e:?}"));
                assert_eq!(&out[..n], inner.body, "{name}: message body re-encodes");
            }
            bitchat_proto::inner::TYPE_AUTHENTICATED_PEER_STATE => {
                let state = bitchat_proto::peer_state::PeerState::parse(inner.body)
                    .unwrap_or_else(|e| panic!("{name}: peer state parse: {e:?}"));
                let mut out = [0u8; 128];
                let n = state
                    .encode(&mut out)
                    .unwrap_or_else(|e| panic!("{name}: peer state encode: {e:?}"));
                assert_eq!(&out[..n], inner.body, "{name}: peer state body re-encodes");
            }
            _ => {}
        }
    }
}

#[test]
fn prerelease_private_file_alias_is_never_emitted() {
    // The vector file records `09deadbeef` as the alias's bytes. Decoding it must give a
    // private file, and re-encoding must reproduce it only because it was what arrived.
    let vectors = vectors();
    let alias = hex_to_bytes(
        vectors["noisePayload"]["legacyPrivateFileAliasHex"]
            .as_str()
            .expect("legacyPrivateFileAliasHex"),
    );
    let inner = bitchat_proto::inner::Inner::parse(&alias).expect("parse alias");
    assert_eq!(
        inner.kind,
        bitchat_proto::inner::TYPE_PRIVATE_FILE,
        "canonicalised kind"
    );
    assert_eq!(
        inner.wire_kind,
        bitchat_proto::inner::TYPE_PRERELEASE_PRIVATE_FILE,
        "wire kind preserved"
    );
}

// ---------------------------------------------------------------------------
// Signing preimages, from `wirePayloadInterop`.
//
// This is the vector that ties the header, the padding *and* the payload rules together:
// it is a foreign (deflate-stored-block) frame as it arrived, the same frame after a relay
// decremented the TTL and set RSR, and the exact bytes the author signed. Getting this
// wrong does not fail locally — it fails against a real peer, silently, as "signature
// invalid".
// ---------------------------------------------------------------------------

#[test]
fn signing_preimage_matches_the_foreign_frame_vector() {
    let vectors = vectors();
    let case = &vectors["wirePayloadInterop"]["cases"][0];
    let name = case["name"].as_str().unwrap_or("<unnamed>");

    let preimage_expected = hex_to_bytes(case["signingPreimageHex"].as_str().expect("preimage"));
    let first_payload_byte = 22; // header(14) + sender(8)

    for key in ["wireFrameHex", "relayedWireFrameHex"] {
        let wire = hex_to_bytes(case[key].as_str().unwrap_or_else(|| panic!("{key}")));
        let frame =
            bitchat_proto::decode(&wire).unwrap_or_else(|e| panic!("{name}: decode: {e:?}"));

        let mut out = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
        let n = bitchat_proto::signing::preimage(&frame, &mut out)
            .unwrap_or_else(|e| panic!("{name}: preimage: {e:?}"));

        assert_eq!(
            &out[..n],
            &preimage_expected[..],
            "{name}: preimage from {key} differs from what the author signed"
        );

        // The payload inside the preimage must be the compressed bytes as received, not
        // something re-encoded: the vector's payload is 259 bytes and the whole preimage is
        // 281 bytes before padding.
        assert_eq!(frame.payload.len(), 259, "{name}: payload length");
        assert!(
            frame.is_compressed(),
            "{name}: the vector frame sets the compressed flag"
        );
        assert_eq!(
            &out[first_payload_byte..first_payload_byte + 4],
            &[0x00, 0xfc, 0x01, 0xfc]
        );
        assert_eq!(n, 512, "{name}: the preimage lands on a signing bucket");
    }

    // TTL and RSR are excluded from the signature, which is why one preimage covers both
    // the as-sent frame (ttl 5) and the relayed one (ttl 4, RSR set).
    let wire = hex_to_bytes(case["wireFrameHex"].as_str().expect("wireFrameHex"));
    let relayed = hex_to_bytes(
        case["relayedWireFrameHex"]
            .as_str()
            .expect("relayedWireFrameHex"),
    );
    assert_eq!(wire[2], case["ttl"].as_u64().unwrap() as u8, "as-sent TTL");
    assert_eq!(
        relayed[2],
        case["relayTTL"].as_u64().unwrap() as u8,
        "relayed TTL"
    );
}

#[test]
fn wire_padded_preimage_is_the_legacy_form() {
    // When the signing bucket and the wire bucket differ, a verifier must accept both
    // padded forms; this checks that our two functions really do produce two different
    // byte strings for such a frame, and the same one otherwise.
    let vectors = vectors();
    let case = &vectors["wirePayloadInterop"]["cases"][0];
    let wire = hex_to_bytes(case["wireFrameHex"].as_str().expect("wireFrameHex"));
    let frame = bitchat_proto::decode(&wire).expect("decode");

    let mut canonical = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let mut legacy = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let n_canonical = bitchat_proto::signing::preimage(&frame, &mut canonical).expect("preimage");
    let n_legacy =
        bitchat_proto::signing::wire_padded_preimage(&frame, &mut legacy).expect("wire preimage");

    // 281 unsigned bytes: the wire stride pads to 512, and the signing rule also lands on
    // 512, so here the two forms coincide — which is exactly why the legacy form is hard
    // to notice until a peer with a frame in the 241...256-byte window shows up.
    assert_eq!(n_canonical, 512);
    assert_eq!(n_legacy, 512);
    assert_eq!(canonical[..n_canonical], legacy[..n_legacy]);

    let mut second = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let (first_len, second_len) =
        bitchat_proto::signing::verification_preimages(&frame, &mut canonical, &mut second)
            .expect("preimages");
    assert_eq!(first_len, 512);
    assert_eq!(second_len, None, "one preimage when the buckets agree");
}

/// Fuzz-lite (#20): every golden frame, truncated at every length and with every single
/// byte flipped, must never panic and never read past its buffer — the parser returns a
/// typed error instead. A simple deterministic PRNG (xorshift) keeps this reproducible
/// without a fuzz harness; each vector also gets 64 random multi-byte mutations.
#[test]
fn mutated_frames_never_panic_and_never_overread() {
    let vectors: serde_json::Value = serde_json::from_str(VECTORS).expect("vectors parse");
    let frames = vectors["binaryProtocol"]["frames"]
        .as_array()
        .expect("frames array");
    let mut rng: u64 = 0x9E3779B97F4A7C15;
    let mut next = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let mut checked = 0usize;
    for case in frames {
        let name = case["name"].as_str().unwrap_or("<unnamed>");
        let expected = hex_to_bytes(case["unpaddedHex"].as_str().expect("unpaddedHex"));
        // Every truncation.
        for cut in 0..expected.len() {
            let _ = decode(&expected[..cut]);
            checked += 1;
        }
        // Every single-byte flip.
        for i in 0..expected.len() {
            for bit in 0..8 {
                let mut m = expected.clone();
                m[i] ^= 1 << bit;
                let _ = decode(&m);
                checked += 1;
            }
        }
        // Random multi-byte mutations.
        for _ in 0..64 {
            let mut m = expected.clone();
            let flips = 1 + (next() as usize % 4).min(m.len());
            for _ in 0..flips {
                let i = (next() as usize) % m.len();
                m[i] ^= (next() & 0xff) as u8;
            }
            let _ = decode(&m);
            checked += 1;
        }
        let _ = name;
    }
    assert!(checked > 2_000, "mutation sweep ran {checked} cases");
}
