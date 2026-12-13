//! Two nodes talking to each other on the host.
//!
//! This is the test that was missing from the project: the codec, the Noise crate and the
//! mesh rules were each proven, but nothing had ever put them in the order a conversation
//! needs. Here two [`Node`]s exchange frames through ordinary buffers — no radio, no
//! threads, no clock — which is exactly what P6 will do over BLE, minus the bytes on the air.
//!
//! What is proven: XX completes in three messages, both sides derive a session, an inner
//! private message round-trips, a tampered ciphertext is refused without desynchronising the
//! session, and a message with no session is refused rather than mishandled.

use bitchat_node::{Event, Identity, Node};
use bitchat_proto::inner;

fn node(seed: u8, nickname: &str) -> Node {
    // Two distinct secrets per node: X25519 static and the Ed25519 seed.
    Node::new(Identity::new([seed; 32], &[seed ^ 0x5A; 32], nickname))
}

/// Feed `frame` into `node` and return its event plus whatever it wrote to `out`.
fn deliver(node: &mut Node, frame: &[u8], ephemeral: u8, out: &mut [u8]) -> (Event, Vec<u8>) {
    let mut buf = frame.to_vec();
    let event = node.on_frame(&mut buf, 0, [ephemeral; 32], out);
    let len = match event {
        Event::Handshake { len, .. } => len,
        Event::Private { len, .. } => len,
        _ => 0,
    };
    (event, out[..len].to_vec())
}

/// Run XX to completion between `initiator` and `responder`.
fn handshake(initiator: &mut Node, responder: &mut Node) -> Vec<u8> {
    let peer = responder.peer_id();
    let mut frame = [0u8; 256];
    let mut out = [0u8; 256];

    // -> e
    let n = initiator
        .begin_handshake(&peer, [0xA1; 32], &mut frame)
        .expect("message 1");
    let (event, reply) = deliver(responder, &frame[..n], 0xB2, &mut out);
    assert!(
        matches!(
            event,
            Event::Handshake {
                established: false,
                ..
            }
        ),
        "the responder is mid-handshake after message 1, got {event:?}"
    );

    // <- e, ee, s, es
    let (event, reply) = deliver(initiator, &reply, 0xA1, &mut out);
    assert!(
        matches!(
            event,
            Event::Handshake {
                established: true,
                ..
            }
        ),
        "the initiator has a session after message 2, got {event:?}"
    );

    // -> s, se
    let (event, _) = deliver(responder, &reply, 0xB2, &mut out);
    assert!(
        matches!(
            event,
            Event::Handshake {
                established: true,
                ..
            }
        ),
        "the responder has a session after message 3, got {event:?}"
    );
    reply
}

#[test]
fn two_nodes_complete_xx_and_exchange_private_messages() {
    let mut alice = node(0x11, "alice");
    let mut bob = node(0x22, "bob");
    let alice_id = alice.peer_id();
    let bob_id = bob.peer_id();

    handshake(&mut alice, &mut bob);
    assert_eq!(alice.session_count(), 1, "alice has one session");
    assert_eq!(bob.session_count(), 1, "bob has one session");
    assert!(alice.session(&bob_id).is_some());
    assert!(bob.session(&alice_id).is_some());
    // The session is keyed on the static key the handshake authenticated, which is the id
    // the mesh keys peers on — the two agree, or nothing above them would work.
    assert_eq!(
        alice.session(&bob_id).unwrap().peer_id(),
        bob_id,
        "the session's peer id is the one the announce derives"
    );

    // Alice → Bob: an inner private message.
    let mut frame = [0u8; 512];
    let mut out = [0u8; 512];
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_PRIVATE_MESSAGE,
            b"hello bob",
            7,
            &mut frame,
        )
        .expect("sealed");
    let (event, body) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    match event {
        Event::Private { from, kind, len } => {
            assert_eq!(from, alice_id);
            assert_eq!(kind, inner::TYPE_PRIVATE_MESSAGE);
            assert_eq!(len, 9);
        }
        other => panic!("expected a private message, got {other:?}"),
    }
    assert_eq!(&body, b"hello bob");

    // Bob → Alice, to prove the split keys are the right way round.
    let n = bob
        .send_private(
            &alice_id,
            inner::TYPE_PRIVATE_MESSAGE,
            b"hi alice",
            7,
            &mut frame,
        )
        .expect("sealed");
    let (event, body) = deliver(&mut alice, &frame[..n], 0xA1, &mut out);
    match event {
        Event::Private { from, kind, .. } => {
            assert_eq!(from, bob_id);
            assert_eq!(kind, inner::TYPE_PRIVATE_MESSAGE);
        }
        other => panic!("expected a private message, got {other:?}"),
    }
    assert_eq!(&body, b"hi alice");
}

/// A tampered ciphertext is refused, and the receive nonce does **not** advance.
///
/// That pair of facts is the whole AEAD discipline: a forged frame cannot push the counter
/// forward (which is what would let an attacker desynchronise the session at will). The flip
/// side is honest and worth pinning: because the nonces are implicit, a frame that *was*
/// sealed but never arrived does desynchronise the two ends, and the recovery path is a new
/// handshake — which this test then performs and uses.
#[test]
fn a_tampered_ciphertext_is_refused_and_leaves_the_nonce_alone() {
    let mut alice = node(0x31, "alice");
    let mut bob = node(0x32, "bob");
    let alice_id = alice.peer_id();
    let bob_id = bob.peer_id();
    handshake(&mut alice, &mut bob);

    let mut frame = [0u8; 512];
    let mut out = [0u8; 512];
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_PRIVATE_MESSAGE,
            b"tamper me",
            7,
            &mut frame,
        )
        .unwrap();

    // Flip one payload byte (after the 14-byte header + 8-byte sender + 8-byte recipient).
    let mut tampered = frame[..n].to_vec();
    let at = 14 + 8 + 8 + 3;
    tampered[at] ^= 0x01;
    let (event, _) = deliver(&mut bob, &tampered, 0xB2, &mut out);
    assert_eq!(event, Event::Unusable, "a bad tag is not a message");
    assert_eq!(
        bob.session(&alice_id).unwrap().nonces().1,
        0,
        "a forged frame must not advance the receive nonce"
    );

    // Recovery: a fresh handshake replaces the stale session for the same peer...
    handshake(&mut alice, &mut bob);
    assert_eq!(
        bob.session_count(),
        1,
        "the re-handshake supersedes the old session instead of adding a second one"
    );
    // ...and the next message decrypts.
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_PRIVATE_MESSAGE,
            b"second try",
            7,
            &mut frame,
        )
        .unwrap();
    let (event, body) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    assert!(
        matches!(event, Event::Private { .. }),
        "after a re-handshake the session works again, got {event:?}"
    );
    assert_eq!(&body, b"second try");
}

#[test]
fn a_private_message_without_a_session_is_refused_not_misread() {
    let mut alice = node(0x41, "alice");
    let mut bob = node(0x42, "bob");
    assert_eq!(
        alice
            .send_private(
                &bob.peer_id(),
                inner::TYPE_PRIVATE_MESSAGE,
                b"nobody home",
                7,
                &mut [0u8; 256]
            )
            .unwrap_err(),
        bitchat_node::Error::NoSession
    );

    // And an encrypted frame that arrives with no session is Unusable, not a panic.
    let mut frame = [0u8; 64];
    let alice_id = alice.peer_id();
    let frame_bytes = {
        use bitchat_proto::frame::{self, Frame};
        let payload = [0xEEu8; 32];
        let f = Frame {
            version: 1,
            kind: bitchat_mesh::node::TYPE_NOISE_ENCRYPTED,
            ttl: 7,
            timestamp: 0,
            flags: bitchat_proto::Flags::HAS_RECIPIENT,
            sender: &alice_id,
            recipient: Some(&bob.peer_id()),
            route: None,
            payload: &payload,
            signature: None,
            consumed: 0,
        };
        frame::encode(&f, &mut frame).unwrap()
    };
    let mut buf = frame[..frame_bytes].to_vec();
    assert_eq!(
        bob.on_frame(&mut buf, 0, [0u8; 32], &mut [0u8; 256]),
        Event::Unusable
    );
}

/// An announce sent through the node reaches the mesh layer, is signature-checked, and the
/// peer id it reports is the one a session would be keyed on.
#[test]
fn an_announce_from_one_node_reaches_the_other() {
    let mut alice = node(0x51, "alice");
    let mut bob = node(0x52, "bob");
    let alice_id = alice.peer_id();

    let mut frame = [0u8; 256];
    let mut preimage = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let n = alice
        .announce(1_000, &mut preimage, &mut frame)
        .expect("announce");

    let mut out = [0u8; 256];
    let (event, _) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    match event {
        Event::Peer { peer, new } => {
            assert_eq!(peer, alice_id, "the announce carries alice's derived id");
            assert!(new, "bob had not seen alice before");
        }
        other => panic!("expected a peer, got {other:?}"),
    }
    assert_eq!(bob.stats().verified, 1, "and its signature verified");
}
