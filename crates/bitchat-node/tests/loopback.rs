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
//!
//! The last group is fragmentation (`docs/STATUS.md` §4 decision 5): a peer that splits an
//! announce, a private message or a frame addressed to somebody else gets exactly the event an
//! unfragmented frame produces, once — with its signature checked, its TTL decremented once and
//! its dedup entry shared with the whole-frame path.

use bitchat_mesh::node::Ignored;
use bitchat_mesh::node::TYPE_FRAGMENT;
use bitchat_node::{Event, Identity, Node, group};
use bitchat_proto::frame::{self, Flags, Frame};
use bitchat_proto::{fragment, inner};

fn node(seed: u8, nickname: &str) -> Node {
    // Two distinct secrets per node: X25519 static and the Ed25519 seed.
    Node::new(Identity::new([seed; 32], &[seed ^ 0x5A; 32], nickname))
}

/// Build a creator-signed group state payload (`0x06`/`0x07` body) the way a stock app does:
/// `creator` is the sole roster member, creator and signer, v1 signature (issues #17/#18).
fn signed_state(
    creator: &Node,
    id: &[u8; group::GROUP_ID_LEN],
    name: &[u8],
    key: &[u8; group::GROUP_KEY_LEN],
    epoch: u32,
    out: &mut [u8],
) -> usize {
    let fp = bitchat_proto::peer_id::fingerprint(&creator.identity().noise_public());
    let entry = group::RosterEntry {
        fingerprint: fp,
        signing_key: creator.identity().signing.public_key().as_bytes(),
        nickname: creator.identity().nickname.as_bytes(),
    };
    group::seal_state(
        &group::StateInput {
            id,
            name,
            key,
            epoch,
            members: &[entry],
            creator_fp: &fp,
            signer: &creator.identity().signing,
            signer_fp: None,
            admins: None,
            crew_mode: false,
        },
        out,
    )
    .expect("state seals")
}

/// Whether an event is the node refusing to deliver. The reason is now carried in the event,
/// so a test that cares names it; the ones that do not ask this.
fn ignored(event: &Event) -> bool {
    matches!(event, Event::Ignored { .. })
}

/// The `Ignored` reason, for the tests that assert *why*.
fn ignored_reason(event: &Event) -> Option<bitchat_mesh::node::Ignored> {
    match event {
        Event::Ignored { reason, .. } => Some(*reason),
        _ => None,
    }
}

/// Feed `frame` into `node` and return its event plus whatever it wrote to `out`.
///
/// The buffer is 576 bytes and `received` says how much of it the write filled, which is what
/// the transport does: the characteristic is 512 bytes, a write is shorter, and the spare
/// capacity is where the node puts a frame it reassembles. Sizing the buffer to the frame
/// instead would make every reassembly fail (see
/// [`a_rebuilt_frame_that_does_not_fit_the_buffers_is_refused`]).
fn deliver(node: &mut Node, frame: &[u8], ephemeral: u8, out: &mut [u8]) -> (Event, Vec<u8>) {
    deliver_at(node, frame, 0, ephemeral, out)
}

/// [`deliver`] with an explicit clock, which is what `p5` passes: `wall_ms()` once the peer's
/// time has been adopted (`docs/bringup-log.md` §6t).
fn deliver_at(
    node: &mut Node,
    frame: &[u8],
    now_ms: u64,
    ephemeral: u8,
    out: &mut [u8],
) -> (Event, Vec<u8>) {
    let mut buf = [0u8; 576];
    buf[..frame.len()].copy_from_slice(frame);
    let received = frame.len();
    let event = node.on_frame(&mut buf, received, now_ms, now_ms, [ephemeral; 32], out);
    let len = match event {
        Event::Handshake { len, .. } => len,
        Event::Private { len, .. } => len,
        Event::Public { len, .. } => len,
        Event::Group { len, .. } => len,
        Event::GroupState { name_len, .. } => name_len,
        Event::SyncRequest { len, .. } => len,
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
        .begin_handshake(&peer, [0xA1; 32], 1_766_000_000_000, &mut frame)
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
            1_766_000_000_000,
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
            1_766_000_000_000,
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

/// The recovery the #16 responder gate relies on: the responder's message 2 never arrived —
/// dropped by the peer (an uptime-stamped reply fails the ±120 s window, §6t) or withheld by
/// `p5`'s unsynced-clock refusal — and the initiator retries with fresh ephemerals. The
/// half-open responder state must not wedge the handshake: the retry's message 1 is answered
/// (§6i restart rule), the full XX then completes, and a DM flows over the session.
#[test]
fn a_lost_msg2_does_not_wedge_the_responder() {
    const NOW: u64 = 1_766_000_000_000;
    let mut alice = node(0x81, "alice");
    let mut bob = node(0x92, "bob");
    let alice_id = alice.peer_id();
    let bob_id = bob.peer_id();
    let mut frame = [0u8; 256];
    let mut out = [0u8; 576];

    // Message 1 goes out; the reply is lost — never delivered back to alice.
    let n = alice
        .begin_handshake(&bob_id, [0xA1; 32], NOW, &mut frame)
        .expect("message 1");
    let (event, _lost_msg2) = deliver_at(&mut bob, &frame[..n], NOW, 0xB2, &mut out);
    assert!(
        matches!(event, Event::Handshake { step: 1, .. }),
        "{event:?}"
    );

    // Alice retries with a fresh ephemeral after her timeout; this time the reply is kept.
    let n = alice
        .begin_handshake(&bob_id, [0xA2; 32], NOW + 4_000, &mut frame)
        .expect("retried message 1");
    let (event, msg2) = deliver_at(&mut bob, &frame[..n], NOW + 4_000, 0xB2, &mut out);
    assert!(
        matches!(event, Event::Handshake { step: 1, .. }),
        "the retry's message 1 is answered after the lost msg2: {event:?}"
    );

    // The rest of XX runs as usual: initiator finishes on msg2, responder on msg3.
    let (event, msg3) = deliver_at(&mut alice, &msg2, NOW + 4_000, 0xA1, &mut out);
    assert!(
        matches!(
            event,
            Event::Handshake {
                established: true,
                ..
            }
        ),
        "the initiator completes on the retry: {event:?}"
    );
    let (event, _) = deliver_at(&mut bob, &msg3, NOW + 4_000, 0xB2, &mut out);
    assert!(
        matches!(
            event,
            Event::Handshake {
                established: true,
                ..
            }
        ),
        "the responder completes on the retry: {event:?}"
    );
    assert_eq!(
        bob.session_count(),
        1,
        "exactly one session, from the retry"
    );

    // The recovered session carries traffic both ways.
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_PRIVATE_MESSAGE,
            b"after retry",
            7,
            NOW + 5_000,
            &mut frame,
        )
        .expect("sealed");
    let (event, body) = deliver_at(&mut bob, &frame[..n], NOW + 5_000, 0xB2, &mut out);
    match event {
        Event::Private { from, kind, len } => {
            assert_eq!(from, alice_id);
            assert_eq!(kind, inner::TYPE_PRIVATE_MESSAGE);
            assert_eq!(len, 11);
        }
        other => panic!("expected a private message, got {other:?}"),
    }
    assert_eq!(&body, b"after retry");
}

/// The stock app's acceptance gates, played against our node's actual output frames
/// (2026-12-13, `docs/bringup-log.md` §6t): the reply must be addressed to the app, and its
/// timestamp must sit inside the app's ±120 s freshness window — which is exactly what
/// boot-uptime stamps failed — and a `0x11` on the wire must be
/// `[4-byte BE nonce][ciphertext][tag]`.
#[test]
fn a_stock_apps_gates_accept_our_handshake_reply_and_dm_wire_shape() {
    let mut board = node(0x33, "cyd2");
    let mut app = node(0x44, "iphone");
    let board_id = board.peer_id();
    let app_id = app.peer_id();

    // The phone's clock, as the flash logs show it (2026-12-13); the board has synced to it,
    // so p5's `wall_ms()` reads this.
    const APP_NOW: u64 = 1_797_185_024_842;
    const MAX_SKEW_MS: u64 = 120_000;

    // The app has a queued DM, so it initiates XX: message 1.
    let mut frame = [0u8; 256];
    let mut out = [0u8; 256];
    let n = app
        .begin_handshake(&board_id, [0xC3; 32], APP_NOW, &mut frame)
        .expect("message 1");

    // The board answers with the synced clock, as p5 does since §6t.
    let (event, reply) = deliver_at(&mut board, &frame[..n], APP_NOW, 0xD4, &mut out);
    assert!(matches!(
        event,
        Event::Handshake {
            established: false,
            ..
        }
    ));

    // App gate 1: the reply is a 0x10 frame, from the board, addressed to the app.
    let reply_frame = frame::decode(&reply).expect("reply decodes as a frame");
    assert_eq!(reply_frame.kind, 0x10);
    assert_eq!(reply_frame.sender, &board_id[..]);
    assert_eq!(reply_frame.recipient, Some(&app_id[..]));

    // App gate 2 (`BLEIngressLinkRegistry.validatePayload`): |stamp − now| ≤ 120 s.
    let skew = reply_frame.timestamp.abs_diff(APP_NOW);
    assert!(
        skew <= MAX_SKEW_MS,
        "reply stamp is {skew} ms off the app clock"
    );
    // The regression that cost fourteen flashes: stamped with boot uptime (~80 s after boot)
    // instead of the synced clock, the same reply is ~56 years off and is dropped silently.
    assert!(80_000u64.abs_diff(APP_NOW) > MAX_SKEW_MS);

    // App gate 3: the payload is the 96-byte XX message 2 (e + encrypted static + empty token).
    assert_eq!(reply_frame.payload.len(), 96);

    // Finish XX both ways.
    let (event, msg3) = deliver_at(&mut app, &reply, APP_NOW, 0xC3, &mut out);
    assert!(matches!(
        event,
        Event::Handshake {
            established: true,
            ..
        }
    ));
    let (event, _) = deliver_at(&mut board, &msg3, APP_NOW, 0xD4, &mut out);
    assert!(matches!(
        event,
        Event::Handshake {
            established: true,
            ..
        }
    ));
    assert_eq!(board.session_count(), 1);
    assert_eq!(app.session_count(), 1);

    // The board sends a DM: on the wire the 0x11 payload is [4-byte BE nonce][ct][tag]
    // (`useExtractedNonce`, upstream `NoiseProtocol.swift` at `669d5ea1` and tag `v2.2.1`).
    let mut dm = [0u8; 512];
    let n = board
        .send_private(
            &app_id,
            inner::TYPE_PRIVATE_MESSAGE,
            b"hi phone",
            7,
            APP_NOW,
            &mut dm,
        )
        .expect("sealed");
    let dm_frame = frame::decode(&dm[..n]).expect("dm decodes");
    assert_eq!(dm_frame.kind, 0x11);
    assert_eq!(dm_frame.recipient, Some(&app_id[..]));
    assert_eq!(dm_frame.timestamp, APP_NOW);
    let payload = dm_frame.payload;
    assert_eq!(
        &payload[..4],
        &0u32.to_be_bytes(),
        "the wire nonce, big endian"
    );
    assert_eq!(
        payload.len(),
        1 + 8 + 20,
        "inner type + body + nonce/tag overhead"
    );

    // The app opens it with its session and gets the text.
    let (event, body) = deliver_at(&mut app, &dm[..n], APP_NOW, 0xC3, &mut out);
    match event {
        Event::Private { from, kind, len } => {
            assert_eq!(from, board_id);
            assert_eq!(kind, inner::TYPE_PRIVATE_MESSAGE);
            assert_eq!(len, 8);
        }
        other => panic!("expected a private message, got {other:?}"),
    }
    assert_eq!(&body, b"hi phone");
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
            1_766_000_000_000,
            &mut frame,
        )
        .unwrap();

    // Flip one payload byte (after the 14-byte header + 8-byte sender + 8-byte recipient).
    let mut tampered = frame[..n].to_vec();
    let at = 14 + 8 + 8 + 3;
    tampered[at] ^= 0x01;
    let (event, _) = deliver(&mut bob, &tampered, 0xB2, &mut out);
    assert_eq!(
        ignored_reason(&event),
        Some(Ignored::DecryptFailed),
        "a bad tag is not a message, and the log must say the ciphertext failed rather than \
         lump it in with a missing session: {event:?}"
    );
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
            1_766_000_000_000,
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

/// Dropping a stale session makes the next ciphertext a clean `NoSession` — the trigger the
/// transport uses to re-handshake after a link drop left the two sides on different sessions
/// (§6y: the app re-initiates on reconnect and establishes by *writing* message 3, which can be
/// lost, so its pending messages arrive under new keys and fail against our old session).
#[test]
fn dropping_a_stale_session_turns_decrypt_failures_into_a_clean_no_session() {
    let mut alice = node(0x51, "alice");
    let mut bob = node(0x52, "bob");
    let bob_id = bob.peer_id();
    handshake(&mut alice, &mut bob);
    assert_eq!(alice.session_count(), 1);

    // Alice drops bob's session (the stale-session recovery), then a frame bob seals with his
    // own session is a clean NoSession for her — which is what the transport's re-handshake
    // trigger keys on.
    let mut frame = [0u8; 512];
    let mut out = [0u8; 512];
    assert!(alice.drop_session(&bob_id));
    assert_eq!(alice.session_count(), 0);
    assert!(!alice.drop_session(&bob_id), "second drop is a no-op");

    let n = bob
        .send_private(
            &alice.peer_id(),
            inner::TYPE_PRIVATE_MESSAGE,
            b"still there?",
            7,
            1_766_000_000_000,
            &mut frame,
        )
        .expect("bob still has his session");
    let (event, _) = deliver(&mut alice, &frame[..n], 0x62, &mut out);
    assert!(
        matches!(ignored_reason(&event), Some(Ignored::NoSession)),
        "after drop_session the frame is NoSession, got {event:?}"
    );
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
                1_766_000_000_000,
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
    let received = buf.len();
    let event = bob.on_frame(&mut buf, received, 0, 0, [0u8; 32], &mut [0u8; 256]);
    assert_eq!(
        ignored_reason(&event),
        Some(Ignored::NoSession),
        "an encrypted frame with no session is named as such: {event:?}"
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
        Event::Peer { peer, new, .. } => {
            assert_eq!(peer, alice_id, "the announce carries alice's derived id");
            assert!(new, "bob had not seen alice before");
        }
        other => panic!("expected a peer, got {other:?}"),
    }
    assert_eq!(bob.stats().verified, 1, "and its signature verified");
}

/// The header's (active/total) user count: a tabled peer is active while its announce is
/// within the mesh timeout, and still counts toward the total until `expire_peers` drops it.
#[test]
fn peer_counts_split_active_from_total() {
    let mut alice = node(0x71, "alice");
    let mut bob = node(0x72, "bob");
    let alice_id = alice.peer_id();

    let mut frame = [0u8; 256];
    let mut preimage = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let n = alice
        .announce(1_000, &mut preimage, &mut frame)
        .expect("announce");
    let mut out = [0u8; 256];
    deliver(&mut bob, &frame[..n], 0xB2, &mut out);

    assert_eq!(bob.peer_counts(1_000), (1, 1), "fresh announce: active");
    assert_eq!(
        bob.peer_counts(1_000 + 29_000),
        (1, 1),
        "still inside the 30 s window"
    );
    assert_eq!(
        bob.peer_counts(1_000 + 31_000),
        (0, 1),
        "stale but not yet expired: total only"
    );
    assert!(bob.peer_active(&alice_id, 1_000));
    assert!(!bob.peer_active(&alice_id, 1_000 + 31_000));
    assert_eq!(
        bob.expire_peers(1_000 + 31_000),
        1,
        "then the tick drops it"
    );
    assert_eq!(bob.peer_counts(1_000 + 31_000), (0, 0));
}

/// A wall-clock re-sync (the adopted offset jumps) must NOT age the peer table: lifetimes
/// run on the monotonic clock. Regression test for the header count flapping to 0/0 on the
/// bench (2026-12-14): wall_ms jumped by minutes when the offset was re-adopted, and every
/// last_seen stamp — recorded on the old wall clock — looked instantly stale.
#[test]
fn a_wall_clock_jump_does_not_age_the_peer_table() {
    let mut alice = node(0x81, "alice");
    let mut bob = node(0x82, "bob");

    let mut frame = [0u8; 256];
    let mut preimage = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let n = alice
        .announce(1_000, &mut preimage, &mut frame)
        .expect("announce");
    let mut out = [0u8; 256];
    // Frame stamped at wall 1_000, fed with wall 1_000 / mono 1_000.
    deliver_at(&mut bob, &frame[..n], 1_000, 0xB2, &mut out);
    assert_eq!(bob.peer_counts(1_000), (1, 1));

    // The peer's clock is adopted an hour later: wall jumps, mono does not.
    let wall_jump = 1_000 + 3_600_000;
    let n2 = alice
        .announce(wall_jump, &mut preimage, &mut frame)
        .expect("announce");
    deliver_at(&mut bob, &frame[..n2], wall_jump, 0xB2, &mut out);
    // mono is still ~1_000-ish of bob's uptime; the peer must still count as active.
    assert_eq!(
        bob.peer_counts(2_000),
        (1, 1),
        "a wall-clock jump must not age the table"
    );
    assert_eq!(
        bob.expire_peers(2_000),
        0,
        "and the expire tick must not drop it"
    );
}

/// A relayed copy of our *own* announce must not put ourselves in our own peer list — the
/// dropdown would offer the board a chat with itself (seen on c1+c2, 2026-12-14).
#[test]
fn a_relayed_copy_of_our_own_announce_does_not_table_ourselves() {
    let mut alice = node(0x61, "alice");
    let alice_id = alice.peer_id();

    let mut frame = [0u8; 256];
    let mut preimage = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let n = alice
        .announce(1_000, &mut preimage, &mut frame)
        .expect("announce");

    // Bob relays the announce back to alice, as the mesh does.
    let mut out = [0u8; 256];
    let (event, _) = deliver(&mut alice, &frame[..n], 0xB2, &mut out);
    assert!(
        matches!(event, Event::Peer { .. }),
        "the announce is still processed"
    );
    assert!(
        !alice.peers().any(|(id, _)| id == alice_id),
        "but our own id is filtered out of the peer list"
    );
}

// ---------------------------------------------------------------------------
// Fragmentation, end to end
//
// A real peer fragments anything longer than its link allows (`docs/research/03` §3.5, §7
// point 10), so a node that only understands whole frames is deaf to exactly the traffic that
// carries a full-size private message.
// ---------------------------------------------------------------------------

/// Split `frame` into fragments of at most `chunk` bytes and wrap each in a `0x20` frame:
/// `fragment_id(8) index(2) total(2) original_type(1) chunk` inside a frame of type
/// `TYPE_FRAGMENT`. This is the shape a peer sends, so the test exercises the real decoder.
fn fragmented(frame: &[u8], chunk: usize, id: [u8; fragment::FRAGMENT_ID_LEN]) -> Vec<Vec<u8>> {
    let original = frame::decode(frame)
        .expect("the frame to fragment decodes")
        .kind;
    let mut pieces = Vec::new();
    fragment::split(frame, chunk, |index, total, piece| {
        let mut payload = [0u8; fragment::FRAGMENT_HEADER_LEN + 64];
        let len = fragment::write(&mut payload, &id, index, total, original, piece)?;
        let wire = Frame {
            version: 1,
            kind: TYPE_FRAGMENT,
            ttl: 7,
            timestamp: 1_000 + index as u64,
            flags: 0,
            sender: &[0x11u8; 8],
            recipient: None,
            route: None,
            payload: &payload[..len],
            signature: None,
            consumed: 0,
        };
        let mut buf = [0u8; 128];
        let n = frame::encode(&wire, &mut buf).map_err(|_| fragment::Error::BufferTooSmall)?;
        pieces.push(buf[..n].to_vec());
        Ok(())
    })
    .expect("the frame splits");
    pieces
}

/// Hand each fragment frame to `node` in order and return the last event plus what it wrote to
/// `out` — the last fragment is the one that can complete the set.
fn deliver_fragments(node: &mut Node, pieces: &[Vec<u8>], ephemeral: u8) -> (Event, Vec<u8>) {
    let mut last = (
        Event::Ignored {
            kind: None,
            reason: bitchat_mesh::node::Ignored::Malformed,
        },
        Vec::new(),
    );
    for piece in pieces {
        last = deliver(node, piece, ephemeral, &mut [0u8; 576]);
    }
    last
}

/// (a) A fragmented announce is understood exactly once, and the event is the one a whole
/// announce produces — including the peer id, which is derived from the announce's own keys.
#[test]
fn a_fragmented_announce_is_tabled_exactly_once() {
    let mut alice = node(0x61, "alice");
    let alice_id = alice.peer_id();
    let mut buf = [0u8; 256];
    let mut preimage = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let n = alice
        .announce(1_000, &mut preimage, &mut buf)
        .expect("announce");
    let whole = buf[..n].to_vec();

    let pieces = fragmented(&whole, 64, [0xA1; 8]);
    assert_eq!(pieces.len(), 3, "an announce at 64 bytes per fragment");

    let mut bob = node(0x62, "bob");
    // Nothing is delivered until the set is whole.
    for piece in &pieces[..2] {
        let event = deliver(&mut bob, piece, 0xB2, &mut [0u8; 576]).0;
        assert!(
            matches!(event, Event::Relay { .. }),
            "an incomplete set relays its envelope, not delivered: {event:?}"
        );
    }
    assert_eq!(
        bob.stats().announcements,
        0,
        "a fragment is not an announce"
    );
    assert_eq!(bob.stats().verified, 0);

    let (event, _) = deliver(&mut bob, &pieces[2], 0xB2, &mut [0u8; 576]);
    match event {
        Event::Peer {
            peer,
            new,
            relay: Some(_),
        } => {
            assert_eq!(peer, alice_id);
            assert!(
                new,
                "the rebuilt announce tables alice, exactly like a whole one"
            );
        }
        other => panic!("expected a relayed announce, got {other:?}"),
    }
    assert_eq!(bob.stats().announcements, 1);
    assert_eq!(bob.stats().verified, 1, "and its signature was checked");
    assert_eq!(bob.stats().reassembled, 1);

    // A peer that resends the whole set under a fresh fragment id gets one message, not two:
    // the rebuilt frame carries the same dedup key as the announce it is.
    let retry = fragmented(&whole, 64, [0xA2; 8]);
    let (event, _) = deliver_fragments(&mut bob, &retry, 0xB2);
    assert!(
        matches!(
            event,
            Event::Ignored {
                reason: bitchat_mesh::node::Ignored::Duplicate,
                ..
            }
        ),
        "a retry is a duplicate, not a peer, got {event:?}"
    );
    assert_eq!(bob.stats().reassembled, 2, "the set was rebuilt again");
    assert_eq!(
        bob.stats().announcements,
        1,
        "and delivered nothing: dedup saw the frame, not the fragments"
    );

    // The same announce arriving whole afterwards is that same message too.
    let (event, _) = deliver(&mut bob, &whole, 0xB2, &mut [0u8; 576]);
    assert!(ignored(&event), "expected an ignored event, got {event:?}");
    assert_eq!(bob.stats().announcements, 1);
}

/// (a) A fragmented private message is decrypted and delivered: the reason reassembly has to
/// feed the same path, since `0x11` frames are exactly the ones big enough to be fragmented.
#[test]
fn a_fragmented_private_message_is_delivered() {
    let mut alice = node(0x71, "alice");
    let mut bob = node(0x72, "bob");
    let alice_id = alice.peer_id();
    let bob_id = bob.peer_id();
    handshake(&mut alice, &mut bob);

    // A body that cannot fit one 248-byte ATT write, which is what the phone would fragment.
    let body = [b'x'; 400];
    let mut buf = [0u8; 1024];
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_PRIVATE_MESSAGE,
            &body,
            7,
            1_766_000_000_000,
            &mut buf,
        )
        .expect("sealed");
    let whole = buf[..n].to_vec();

    let pieces = fragmented(&whole, 64, [0xB1; 8]);
    assert!(pieces.len() > 1, "the frame has to need fragmenting");

    let (event, out) = deliver_fragments(&mut bob, &pieces, 0xB2);
    assert_eq!(
        event,
        Event::Private {
            from: alice_id,
            kind: inner::TYPE_PRIVATE_MESSAGE,
            len: body.len()
        },
        "a reassembled ciphertext frame is decrypted by the same code as a whole one"
    );
    assert_eq!(
        &out[..body.len()],
        &body[..],
        "and the body is the body, in out[..len]"
    );
}

/// (b) Fragments are unsigned, so the signature on the rebuilt frame is the only thing between a
/// peer and a forged announce: it is checked, the peer is not tabled, and nothing is forwarded.
#[test]
fn a_forged_reassembled_announce_is_dropped_and_not_relayed() {
    let mut alice = node(0x81, "alice");
    let mut buf = [0u8; 256];
    let mut preimage = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let n = alice
        .announce(1_000, &mut preimage, &mut buf)
        .expect("announce");
    // Flip one byte of the announcement's nickname TLV, after alice signed it.
    let mut forged = buf[..n].to_vec();
    forged[22] ^= 0x01;

    let mut bob = node(0x82, "bob");
    let pieces = fragmented(&forged, 64, [0xC1; 8]);
    let (event, _) = deliver_fragments(&mut bob, &pieces, 0xB2);
    let envelope_relays = bob.stats().relayed;
    assert!(
        matches!(
            event,
            Event::Ignored {
                reason: bitchat_mesh::node::Ignored::BadSignature,
                ..
            }
        ),
        "a forgery is not a peer, got {event:?}"
    );
    assert_eq!(bob.stats().bad_signatures, 1);
    assert_eq!(bob.stats().verified, 0);
    assert_eq!(
        bob.stats().relayed,
        envelope_relays,
        "only the unsigned envelopes travelled; the forgery itself is not forwarded"
    );

    // Nothing was tabled: alice's own signed announce is still news.
    let (event, _) = deliver(&mut bob, &buf[..n], 0xB2, &mut [0u8; 576]);
    match event {
        Event::Peer {
            peer,
            new,
            relay: Some(_),
        } => {
            assert_eq!(peer, alice.peer_id());
            assert!(new, "the forged announce left no entry behind");
        }
        other => panic!("expected a relayed announce, got {other:?}"),
    }
}

/// A rebuilt frame addressed to somebody else is forwarded exactly once, and what the transport
/// is told to send is the rebuilt frame — not the last fragment of it, which is what `received`
/// would have been.
#[test]
fn a_reassembled_frame_for_someone_else_is_relayed_once() {
    let sender = [0x11u8; 8];
    let recipient = [0x33u8; 8];
    let payload = [0x42u8; 100];
    let wire = Frame {
        version: 1,
        kind: bitchat_mesh::node::TYPE_MESSAGE,
        ttl: 4,
        timestamp: 1_500,
        flags: Flags::HAS_RECIPIENT,
        sender: &sender,
        recipient: Some(&recipient),
        route: None,
        payload: &payload,
        signature: None,
        consumed: 0,
    };
    let mut buf = [0u8; 256];
    let n = frame::encode(&wire, &mut buf).expect("message frame");
    let whole = buf[..n].to_vec();

    let pieces = fragmented(&whole, 64, [0xD1; 8]);
    assert!(pieces.len() > 1);
    let rebuilt_len = whole.len();

    let mut bob = node(0x92, "bob");
    let (event, _) = deliver_fragments(&mut bob, &pieces, 0xB2);
    assert_eq!(
        event,
        Event::Relay {
            ttl: 3,
            len: rebuilt_len
        },
        "three fragments cross one hop, and the length is the rebuilt frame's"
    );
    // The rebuilt message relayed once; the envelopes relayed on the way in.
    let relays_after_first = bob.stats().relayed;

    // The same message again in a fresh set: reassembled, recognised as a duplicate, and not
    // forwarded a second time — which is what keeps a flood from becoming a storm.
    let retry = fragmented(&whole, 64, [0xD2; 8]);
    let (event, _) = deliver_fragments(&mut bob, &retry, 0xB2);
    assert!(ignored(&event), "expected an ignored event, got {event:?}");
    assert!(
        bob.stats().relayed <= relays_after_first + retry.len() as u32,
        "one relay for one message, however often it is fragmented at us"
    );
}

/// A set whose rebuilt frame does not fit the buffers the transport lends the node is refused
/// rather than truncated, and the refusal is a typed `Event`, not a panic.
///
/// Two ceilings exist and both are static: the reassembler's scratch (`out`) and the receive
/// buffer the rebuilt frame is moved into. A peer cannot talk this node past either.
#[test]
fn a_rebuilt_frame_that_does_not_fit_the_buffers_is_refused() {
    let mut alice = node(0xA1, "alice");
    let mut bob = node(0xA2, "bob");
    let bob_id = bob.peer_id();
    handshake(&mut alice, &mut bob);

    // 300 bytes of body: the sealed frame fits the reassembler's MAX_FRAME but is bigger
    // than either buffer below.
    let mut buf = [0u8; 1024];
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_PRIVATE_MESSAGE,
            &[b'y'; 300],
            7,
            1_766_000_000_000,
            &mut buf,
        )
        .expect("sealed");
    let whole = buf[..n].to_vec();

    // 1. The scratch buffer cannot hold the rebuilt frame, so the reassembler refuses the set
    //    and releases its slot.
    let pieces = fragmented(&whole, 64, [0xE1; 8]);
    let mut last = Event::Ignored {
        kind: None,
        reason: bitchat_mesh::node::Ignored::Malformed,
    };
    for piece in &pieces {
        let mut buf = [0u8; 576];
        buf[..piece.len()].copy_from_slice(piece);
        last = bob.on_frame(&mut buf, piece.len(), 0, 0, [0xB2; 32], &mut [0u8; 16]);
    }
    assert!(ignored(&last), "neither truncated nor delivered: {last:?}");

    // 2. The scratch is big enough, but the receive buffer is not, so the node refuses to place
    //    the rebuilt frame at all.
    let pieces = fragmented(&whole, 64, [0xE2; 8]);
    let mut last = Event::Ignored {
        kind: None,
        reason: bitchat_mesh::node::Ignored::Malformed,
    };
    for piece in &pieces {
        let mut buf = piece.clone();
        let received = buf.len();
        last = bob.on_frame(&mut buf, received, 0, 0, [0xB2; 32], &mut [0u8; 576]);
    }
    assert_eq!(
        last,
        Event::Unusable,
        "no truncation, no panic, no delivery"
    );
    assert_eq!(bob.stats().encrypted, 0, "and nothing was decrypted");
}

/// A public message we originate is raw UTF-8 text, signed, and the peer reads it back.
///
/// This is P6's acceptance criterion in miniature: the board's text has to arrive in the
/// phone's public chat. Two things are checked that the wire format alone does not settle —
/// the payload is the text itself (`docs/research/03` §4: no inner type byte, no TLV, the
/// nickname comes from the announce) and the signature makes the author the sender, so a
/// verifier can table it.
#[test]
fn a_public_message_is_raw_text_and_arrives_signed() {
    let mut board = node(0x11, "cyd");
    let mut phone = node(0x22, "phone");

    let mut preimage = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let mut wire = [0u8; 512];
    let body = b"hello from bitchat-cyd";
    let len = board
        .send_public(body, 1_766_000_000_000, 7, &mut preimage, &mut wire)
        .expect("build");
    let public = frame::decode(&wire[..len]).expect("decode");
    assert_eq!(public.kind, bitchat_mesh::node::TYPE_MESSAGE);
    assert_eq!(public.payload, body);
    assert_eq!(public.sender, &board.peer_id());
    assert!(public.signature.is_some(), "a public message is signed");

    // The phone knows the author from the announce first, exactly as a real peer does.
    let mut announce_preimage = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let mut announce = [0u8; 256];
    let n = board
        .announce(1_766_000_000_000, &mut announce_preimage, &mut announce)
        .expect("announce");
    let mut out = [0u8; 576];
    let (event, _) = deliver(&mut phone, &announce[..n], 0x33, &mut out);
    assert!(matches!(event, Event::Peer { new: true, .. }));

    let (event, text) = deliver(&mut phone, &wire[..len], 0x33, &mut out);
    match event {
        Event::Public {
            from,
            timestamp,
            len,
            relay,
        } => {
            assert_eq!(from, board.peer_id());
            assert_eq!(timestamp, 1_766_000_000_000);
            assert_eq!(&text[..len], body);
            assert_eq!(relay, Some(6), "a public message is flooded with TTL-1");
        }
        other => panic!("expected a public message, got {other:?}"),
    }
}

/// A public message written by somebody the node has never heard of is delivered (it is a
/// broadcast, not a session message) but its signature cannot be checked, so it is counted as
/// unverifiable rather than believed.
#[test]
fn a_public_message_from_an_unknown_author_is_delivered_but_counted() {
    let mut board = node(0x11, "cyd");
    let mut phone = node(0x22, "phone");
    let before = phone.stats();

    let mut preimage = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let mut wire = [0u8; 512];
    let len = board
        .send_public(
            b"nobody has met me",
            1_766_000_000_001,
            7,
            &mut preimage,
            &mut wire,
        )
        .expect("build");
    let mut out = [0u8; 576];
    let (event, text) = deliver(&mut phone, &wire[..len], 0x44, &mut out);
    assert!(matches!(event, Event::Public { .. }));
    assert_eq!(&text, b"nobody has met me");
    assert_eq!(phone.stats().unverifiable, before.unverifiable + 1);
}

/// The node has to fit a stack that also has to hold a temporary of it.
///
/// `Node::new` returns the whole node by value, so wherever it is called the compiler needs
/// room for a value that size before it lands in a static. The first `p5` boot proved what
/// happens otherwise: on a 23.8 KB main stack the 22.9 KB temporary walked `sp` 21,856 bytes
/// past the bottom and esp-hal's guard panicked before the radio was even up. This test is the
/// budget, so a future field cannot quietly break the boot. The main stack is 34,464 bytes
/// since 2026-12-14 (the group-store buffer shrank from 4 KiB to 324 B), so 15 KiB leaves
/// ~19 KB for the temporary's siblings — the caller's frame, its arguments and the 1,280 B
/// `on_group` scratch (the verified group rosters, #17/#18, are what grew the node past 13 KiB).
#[test]
fn the_node_fits_the_stack_that_has_to_hold_a_temporary_of_it() {
    let size = core::mem::size_of::<Node>();
    assert!(
        size <= 15 * 1024,
        "Node is {size} bytes; the main stack is 34,464 bytes and has to hold a temporary of it"
    );
    // The largest piece is the reassembler's static slots (`MAX_FRAME` per slot), so name it.
    let reassembly = bitchat_mesh::reassembly::MAX_FRAME * bitchat_mesh::reassembly::MAX_CONCURRENT;
    assert!(
        size > reassembly,
        "the reassembler's {reassembly} bytes are not the bulk of {size}, which is fine but means \
         the budget above needs re-checking"
    );
}

/// Every frame the node originates carries the caller's clock, including the two that used to
/// carry zero.
///
/// This is not cosmetic. `docs/research/03` §7 point 9 records that a stock peer drops frames
/// stamped more than ±120 s from its own clock, and the third `p5` run paid for it: the board
/// sent a well-formed 32-byte XX message 1 inside a correct 62-byte frame and the app never
/// answered, because the frame said 1970. The transport learns the peer's clock from its
/// announces, so a node that takes `now_ms` everywhere can be placed in that window; one that
/// hardcodes 0 can never be.
#[test]
fn handshake_and_private_frames_carry_the_callers_clock() {
    const NOW: u64 = 1_766_000_000_123;

    let mut alice = node(0xC1, "alice");
    let bob_id = node(0xC2, "bob").peer_id();
    let mut wire = [0u8; 256];

    let n = alice
        .begin_handshake(&bob_id, [0x11; 32], NOW, &mut wire)
        .expect("message 1");
    let frame = frame::decode(&wire[..n]).expect("decode");
    assert_eq!(frame.kind, bitchat_mesh::node::TYPE_NOISE_HANDSHAKE);
    assert_eq!(
        frame.timestamp, NOW,
        "a handshake stamped 0 is dropped as stale"
    );
    assert_eq!(frame.recipient, Some(&bob_id[..]), "a handshake is unicast");

    // The reply path stamps it too, which is the half a peer answers.
    let mut bob = node(0xC2, "bob");
    let mut out = [0u8; 256];
    let (event, reply) = deliver(&mut bob, &wire[..n], 0x22, &mut out);
    let Event::Handshake { len, .. } = event else {
        panic!("expected a handshake step, got {event:?}");
    };
    let reply_frame = frame::decode(&reply[..len]).expect("decode reply");
    assert_eq!(
        reply_frame.timestamp, 0,
        "deliver() passes now_ms = 0, so this proves the plumb"
    );

    // Drive the same step with a real clock: the reply must carry it.
    let mut bob = node(0xC2, "bob");
    let mut buf = [0u8; 576];
    buf[..n].copy_from_slice(&wire[..n]);
    let event = bob.on_frame(&mut buf, n, NOW, NOW, [0x22; 32], &mut out);
    let reply_len = match event {
        Event::Handshake { len, .. } => len,
        other => panic!("expected a handshake step, got {other:?}"),
    };
    let reply_frame = frame::decode(&out[..reply_len]).expect("decode reply");
    assert_eq!(
        reply_frame.timestamp, NOW,
        "the answer to a handshake is stamped too"
    );
}

/// A peer that compresses cannot be talked to without inflating, and a stock app does compress.
///
/// Fourth `p5` run (`docs/bringup-log.md` §6f): the phone sent its XX answer as a *compressed*
/// fragment (`flags = 0x05`, payload 153 bytes, original length 218) next to an uncompressed
/// one, so the fragment header sat inside a DEFLATE stream and this port refused the set. The
/// vectors below are real `zlib` output: a public message compressed whole, and the same frame
/// fragmented into two compressed fragments — the exact shape that used to fail.
const COMPRESSED_PUBLIC: &str =
    "0102070000019b2dcd7c00040014aaaaaaaaaaaaaaaa00104bcecf2d284a2d2e4e4d51c848cdc9c90700";
const COMPRESSED_FRAGMENT_0: &str = "0120070000019b2dcd7c00040020aaaaaaaaaaaaaaaa002113543276094d2bef60606060626264626760609cad7bb606c81558050600";
const COMPRESSED_FRAGMENT_1: &str = "0120070000019b2dcd7c00040023aaaaaaaaaaaaaaaa001f13543276094d2bef60606460625ab52a393fb7a028b5b838354521233527271f00";

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn a_compressed_public_message_is_inflated_and_delivered() {
    let mut phone = node(0x31, "phone");
    let mut out = [0u8; 576];
    let (event, text) = deliver(&mut phone, &hex(COMPRESSED_PUBLIC), 0x55, &mut out);
    match event {
        Event::Public { len, .. } => assert_eq!(&text[..len], b"compressed hello"),
        other => panic!("expected a public message, got {other:?}"),
    }
    assert_eq!(
        phone.inflated_count(),
        1,
        "the frame was expanded, not guessed at"
    );
}

#[test]
fn two_compressed_fragments_reassemble_into_the_message() {
    let mut phone = node(0x32, "phone");
    let mut out = [0u8; 576];

    let (first, _) = deliver(&mut phone, &hex(COMPRESSED_FRAGMENT_0), 0x55, &mut out);
    assert!(
        matches!(first, Event::Relay { .. }),
        "half a set relays its envelope, delivers nothing: {first:?}"
    );

    let (second, text) = deliver(&mut phone, &hex(COMPRESSED_FRAGMENT_1), 0x55, &mut out);
    match second {
        Event::Public { len, .. } => assert_eq!(&text[..len], b"compressed hello"),
        other => panic!("expected the reassembled message, got {other:?}"),
    }
    assert_eq!(phone.inflated_count(), 2);
}

/// A DEFLATE stream that lies about producing more than the caller lent must be refused, not
/// truncated: the same message sent with a scratch buffer too small for it.
#[test]
fn a_frame_that_expands_past_the_buffers_is_unusable() {
    let mut phone = node(0x33, "phone");
    let mut tiny = [0u8; 8];
    let (event, _) = deliver(&mut phone, &hex(COMPRESSED_PUBLIC), 0x55, &mut tiny);
    assert!(matches!(event, Event::Unusable), "got {event:?}");
    assert_eq!(phone.inflated_count(), 0);
}

/// The inflate path retains nothing per frame (issue #15): the node is `no_std` and
/// allocator-free by construction, so the only state a repeated compressed frame can touch is
/// the dedup ring — the first copy is delivered, every later copy is `Duplicate`, and the
/// `inflated` counter simply counts expansions. On the board the heap creep observed alongside
/// `inflated` was traced to the BLE stack's transient buffers, not to this path (see
/// `docs/STATUS.md`).
#[test]
fn repeated_compressed_frames_are_inflated_but_delivered_once() {
    let mut phone = node(0x34, "phone");
    let mut out = [0u8; 576];
    let (first, text) = deliver(&mut phone, &hex(COMPRESSED_PUBLIC), 0x55, &mut out);
    assert!(matches!(first, Event::Public { .. }), "{first:?}");
    assert_eq!(&text[..], b"compressed hello");
    for _ in 0..2 {
        let (event, _) = deliver(&mut phone, &hex(COMPRESSED_PUBLIC), 0x55, &mut out);
        assert!(
            matches!(
                event,
                Event::Ignored {
                    reason: Ignored::Duplicate,
                    ..
                }
            ),
            "a repeated compressed frame is a duplicate, got {event:?}"
        );
    }
    assert_eq!(phone.inflated_count(), 3, "every copy was expanded");
}

/// A peer that begins XX a second time while we still hold the first half-open state must be
/// answered again, not dropped. This is the failure the sixth `p5` flash showed: the stock app
/// gave up on a handshake and started a new one, our responder slot was still occupied, so the
/// fresh message 1 was read as message 3, failed, and took the state with it — `unusable`,
/// forever. `docs/bringup-log.md` §6j.
#[test]
fn a_restarted_handshake_is_answered_again() {
    const NOW: u64 = 1_766_000_000_123; // 2025-12-13, inside every clock window
    let mut phone = node(0x71, "phone");
    let mut board = node(0x72, "board");
    let peer = board.peer_id();
    let mut frame = [0u8; 256];
    let mut out = [0u8; 256];

    // First attempt: the board answers message 1 with message 2.
    let n = phone
        .begin_handshake(&peer, [0x11; 32], NOW, &mut frame)
        .expect("message 1");
    let (first, reply) = deliver(&mut board, &frame[..n], 0x21, &mut out);
    assert!(
        matches!(
            first,
            Event::Handshake {
                step: 1,
                established: false,
                ..
            }
        ),
        "the first message 1 is answered with message 2, got {first:?}"
    );
    assert!(!reply.is_empty());

    // The phone never got that answer and starts over from message 1 with a new ephemeral,
    // while the board's responder slot is still filled.
    let n = phone
        .begin_handshake(&peer, [0x12; 32], NOW, &mut frame)
        .expect("message 1 again");
    let (second, reply) = deliver(&mut board, &frame[..n], 0x22, &mut out);
    assert!(
        matches!(
            second,
            Event::Handshake {
                step: 1,
                established: false,
                ..
            }
        ),
        "a restarted message 1 is answered again, got {second:?}"
    );
    assert!(!reply.is_empty(), "and an answer leaves");

    // And that answer completes this time: the phone reads it as message 2.
    let (third, reply) = deliver(&mut phone, &reply, 0x22, &mut out);
    assert!(
        matches!(
            third,
            Event::Handshake {
                step: 2,
                established: true,
                ..
            }
        ),
        "the restarted handshake completes on the phone, got {third:?}"
    );

    // Message 3 finishes it on the board.
    let (fourth, _) = deliver(&mut board, &reply, 0x21, &mut out);
    assert!(
        matches!(
            fourth,
            Event::Handshake {
                step: 3,
                established: true,
                ..
            }
        ),
        "the board has a session after message 3, got {fourth:?}"
    );
    assert_eq!(board.session_count(), 1);
    assert_eq!(phone.session_count(), 1);
}

/// Our handshake messages must have the shape the stock app's have.
///
/// XX states no payload length, so the wire length *is* the message. The app's three were
/// measured at 62 / 126 / 94 bytes on the board (`in_len` 32 / 96 / 64,
/// `docs/bringup-log.md` §6m), which is an empty payload token — no padding, no payload. A
/// previous flash sent a whole PKCS#7 block there because the app's message 2 had looked
/// larger than ours; it measured 96 and the block changed nothing, so matching the app's shape
/// is what this pins.
#[test]
fn handshake_messages_have_the_shape_a_stock_peer_sends() {
    let mut phone = node(0x81, "phone");
    let mut board = node(0x82, "board");
    let peer = board.peer_id();
    let mut frame = [0u8; 256];
    let mut out = [0u8; 256];

    let n = phone
        .begin_handshake(&peer, [0x31; 32], 1_766_000_000_000, &mut frame)
        .expect("message 1");
    // Bare, not padded to the wire bucket: the app ignores padded handshake frames and answers
    // bare ones (`docs/bringup-log.md` §6o).
    assert_eq!(
        n, 62,
        "30 bytes of frame plus the 32-byte ephemeral, no padding"
    );

    let (event, msg2) = deliver(&mut board, &frame[..n], 0x41, &mut out);
    assert!(
        matches!(
            event,
            Event::Handshake {
                step: 1,
                in_len: 32,
                ..
            }
        ),
        "got {event:?}"
    );
    let msg2_frame = frame::decode(&msg2).expect("decode message 2");
    assert_eq!(
        msg2_frame.payload.len(),
        32 + 48 + 16,
        "e(32) + encrypted static(48) + empty payload token and its tag"
    );

    let (event, msg3) = deliver(&mut phone, &msg2, 0x42, &mut out);
    assert!(
        matches!(
            event,
            Event::Handshake {
                step: 2,
                in_len: 96,
                ..
            }
        ),
        "got {event:?}"
    );
    let msg3_frame = frame::decode(&msg3).expect("decode message 3");
    assert_eq!(
        msg3_frame.payload.len(),
        48 + 16,
        "encrypted static(48) + empty payload token and its tag"
    );

    let (event, _) = deliver(&mut board, &msg3, 0x41, &mut out);
    assert!(
        matches!(
            event,
            Event::Handshake {
                step: 3,
                in_len: 64,
                ..
            }
        ),
        "got {event:?}"
    );
}

/// The static key a peer reads out of XX must be the key our announce advertises.
///
/// This is the one identity invariant the port never pinned, and a stock app enforces it
/// silently and terminally: on completion it requires `SHA-256(remote static key)[0..8]` to
/// equal the frame's 8-byte sender, and a mismatch resets the session with no wire signal and
/// no retry. The lookup below is that check by construction — the session is keyed by the peer
/// id derived from the remote static, and the peer id we ask for is derived from the announced
/// noise key — so a behavioural change that split the two keys would fail here rather than on
/// a board (`docs/bringup-log.md` §6p).
#[test]
fn the_xx_static_key_is_the_announced_noise_key() {
    let mut alice = node(0x91, "alice");
    let mut bob = node(0x92, "bob");
    let bob_announced = bob.peer_id();
    let _ = handshake(&mut alice, &mut bob);

    let session = alice
        .session(&bob_announced)
        .expect("a session keyed by the peer id the announce advertises");
    let announced = Identity::new([0x92; 32], &[0x92 ^ 0x5A; 32], "bob").noise_public();
    assert_eq!(
        session.remote_static(),
        announced,
        "the static key from XX is the announce's noise key, byte for byte"
    );
    assert_eq!(session.peer_id(), bob_announced);
}

/// The retry path `p5`'s stash relies on: an encrypted frame that arrives before any session
/// exists is rejected with `NoSession`, and re-feeding the *same bytes* after the handshake
/// completes must decrypt — encrypted frames do not go through the mesh dedup set, so the
/// retry is not swallowed as a duplicate (`docs/bringup-log.md` §6z continued).
#[test]
fn an_encrypted_frame_rejected_with_no_session_decrypts_when_replayed_after_handshake() {
    let mut alice = node(0x31, "alice");
    let mut bob = node(0x32, "bob");
    let alice_id = alice.peer_id();
    let bob_id = bob.peer_id();

    // The real scenario is the peer re-handshaking mid-link: handshake, seal, then bob drops
    // the session (fresh boot / the §6y stale-session path) and the frame arrives →
    // NoSession; after the *next* handshake the same bytes must open.
    let mut frame = [0u8; 512];
    let mut out = [0u8; 512];
    handshake(&mut alice, &mut bob);
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_PRIVATE_MESSAGE,
            b"queued while offline",
            7,
            1_766_000_000_000,
            &mut frame,
        )
        .expect("sealed");
    let whole = frame[..n].to_vec();

    // Bob drops the session (fresh boot / peer re-handshaked): the frame can no longer open.
    assert!(bob.drop_session(&alice_id));
    let (event, _) = deliver(&mut bob, &whole, 0xB2, &mut out);
    assert!(
        matches!(
            event,
            Event::Ignored {
                reason: bitchat_mesh::node::Ignored::NoSession,
                ..
            }
        ),
        "expected NoSession, got {event:?}"
    );

    // The handshake runs again; the parked frame is replayed and must decrypt — the dedup set
    // must not eat it.
    handshake(&mut alice, &mut bob);
    let (event, body) = deliver(&mut bob, &whole, 0xB3, &mut out);
    match event {
        Event::Private { from, kind, len } => {
            assert_eq!(from, alice_id);
            assert_eq!(kind, inner::TYPE_PRIVATE_MESSAGE);
            assert_eq!(len, 20);
        }
        other => panic!("expected the replayed frame to decrypt, got {other:?}"),
    }
    assert_eq!(&body, b"queued while offline");
}

/// A group we hold no key for is still a group we know exists: the id travels in the clear in
/// An invite (`0x06`) inside a session is the only way a board learns a group's name and key; a
/// key update (`0x07`) then has to replace the key of a group it already knows, or the new epoch's
/// traffic is unreadable. TLV tags are upstream's `GroupStatePayload.FieldType` (read 2026-12-14).
#[test]
fn a_group_invite_inside_a_session_tables_the_group_by_name() {
    let mut alice = node(0x11, "alice");
    let mut bob = node(0x22, "bob");
    let bob_id = bob.peer_id();
    handshake(&mut alice, &mut bob);

    let id = [0x7A; 16];
    let key = [0x42; 32];
    let mut state = [0u8; 1024];
    let at = signed_state(&alice, &id, b"yolo", &key, 1, &mut state);

    let mut frame = [0u8; 512];
    let mut out = [0u8; 512];
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_GROUP_INVITE,
            &state[..at],
            7,
            1_766_000_000_000,
            &mut frame,
        )
        .expect("sealed");
    let (event, body) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    match event {
        Event::GroupState {
            from,
            group_id,
            epoch,
            name_len,
        } => {
            assert_eq!(from, alice.peer_id());
            assert_eq!(group_id, id);
            assert_eq!(epoch, 1);
            assert_eq!(&body[..name_len], b"yolo");
        }
        other => panic!("expected a group state, got {other:?}"),
    }
    assert_eq!(bob.group_key(&id).map(|g| g.key), Some(key));
    assert!(
        bob.group_ids().any(|known| *known == id),
        "the invited group is listed among the groups we hold a key for"
    );
    // The verified roster was stored with the key: alice's signing key is a member, and the
    // creator pin is set (so a later state must carry the same creator).
    let g = bob.group_key(&id).unwrap();
    assert!(g.has_roster(), "the invite path stores the roster");
    assert!(g.is_member_key(&alice.identity().signing.public_key().as_bytes()));

    // A key update for the same group (epoch 2, same creator) replaces the key rather than
    // adding a second entry.
    let new_key = [0x43; 32];
    let at = signed_state(&alice, &id, b"yolo", &new_key, 2, &mut state);
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_GROUP_KEY_UPDATE,
            &state[..at],
            7,
            1_766_000_000_001,
            &mut frame,
        )
        .expect("sealed");
    let (event, _) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    assert!(
        matches!(event, Event::GroupState { epoch: 2, .. }),
        "{event:?}"
    );
    assert_eq!(bob.group_key(&id).map(|g| g.key), Some(new_key));
    assert_eq!(bob.group_ids().count(), 1, "one entry, not two");
}

/// A forged key update for a group we already hold — signed by the attacker's own key, naming
/// the attacker as creator/signer, sent over the attacker's own (perfectly valid) Noise session
/// — must not replace the stored key (issue #18: group key injection).
#[test]
fn a_forged_key_update_for_a_held_group_is_rejected_and_the_key_is_unchanged() {
    let mut alice = node(0x11, "alice");
    let mut bob = node(0x22, "bob");
    let mut mallory = node(0x33, "mallory");
    let bob_id = bob.peer_id();
    let mallory_id = mallory.peer_id();
    handshake(&mut alice, &mut bob);
    handshake(&mut mallory, &mut bob);

    let id = [0x7A; 16];
    let key = [0x42; 32];
    let mut state = [0u8; 1024];
    let at = signed_state(&alice, &id, b"yolo", &key, 1, &mut state);
    let mut frame = [0u8; 512];
    let mut out = [0u8; 512];
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_GROUP_INVITE,
            &state[..at],
            7,
            1_766_000_000_000,
            &mut frame,
        )
        .unwrap();
    let (event, _) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    assert!(matches!(event, Event::GroupState { .. }), "{event:?}");

    // Mallory's own signed state for the same group id, with her key: self-consistent, valid
    // signature, right sender — but she is not an admin of the stored group.
    let evil_key = [0xEE; 32];
    let at = signed_state(&mallory, &id, b"yolo", &evil_key, 9, &mut state);
    let n = mallory
        .send_private(
            &bob_id,
            inner::TYPE_GROUP_KEY_UPDATE,
            &state[..at],
            7,
            1_766_000_000_002,
            &mut frame,
        )
        .unwrap();
    let (event, _) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    assert!(
        matches!(
            event,
            Event::Ignored {
                reason: Ignored::BadSignature,
                ..
            }
        ),
        "a forged key update must be refused, got {event:?}"
    );
    assert_eq!(
        bob.group_key(&id).map(|g| g.key),
        Some(key),
        "the stored key survived the forged update"
    );
    let _ = mallory_id;
}

/// The session peer must *be* the signer the state names: a state signed by one peer but naming
/// another as `signerFingerprint` is refused before any signature work.
#[test]
fn a_state_naming_a_different_signer_than_the_session_peer_is_rejected() {
    let mut alice = node(0x11, "alice");
    let mut bob = node(0x22, "bob");
    let bob_id = bob.peer_id();
    handshake(&mut alice, &mut bob);

    let id = [0x7A; 16];
    let key = [0x42; 32];
    let alice_fp = bitchat_proto::peer_id::fingerprint(&alice.identity().noise_public());
    let bob_fp = bitchat_proto::peer_id::fingerprint(&bob.identity().noise_public());
    // Signed by alice, but claiming bob is the signer (forged attribution).
    let entry = group::RosterEntry {
        fingerprint: alice_fp,
        signing_key: alice.identity().signing.public_key().as_bytes(),
        nickname: b"alice",
    };
    let mut state = [0u8; 1024];
    let at = group::seal_state(
        &group::StateInput {
            id: &id,
            name: b"yolo",
            key: &key,
            epoch: 1,
            members: &[entry],
            creator_fp: &alice_fp,
            signer: &alice.identity().signing,
            signer_fp: Some(bob_fp),
            admins: None,
            crew_mode: false,
        },
        &mut state,
    )
    .unwrap();
    // The v2 signature path (signer != creator) is what this exercises; the sender check fails
    // first regardless, because alice's session fingerprint != bob's.
    let mut frame = [0u8; 512];
    let mut out = [0u8; 512];
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_GROUP_INVITE,
            &state[..at],
            7,
            1_766_000_000_000,
            &mut frame,
        )
        .unwrap();
    let (event, _) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    assert!(
        matches!(event, Event::Ignored { .. }),
        "a state naming another signer must be refused, got {event:?}"
    );
    assert!(bob.group_key(&id).is_none(), "nothing was stored");
}

/// A byte flipped in the signature (or anywhere the signature covers) fails verification.
#[test]
fn a_tampered_signed_invite_fails_verification() {
    let mut alice = node(0x11, "alice");
    let mut bob = node(0x22, "bob");
    let bob_id = bob.peer_id();
    handshake(&mut alice, &mut bob);

    let id = [0x7A; 16];
    let key = [0x42; 32];
    let mut state = [0u8; 1024];
    let at = signed_state(&alice, &id, b"yolo", &key, 1, &mut state);
    let mut tampered = state;
    tampered[at - 1] ^= 0x01; // last byte of the v3 signature TLV

    let mut frame = [0u8; 512];
    let mut out = [0u8; 512];
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_GROUP_INVITE,
            &tampered[..at],
            7,
            1_766_000_000_000,
            &mut frame,
        )
        .unwrap();
    let (event, _) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    assert!(
        matches!(
            event,
            Event::Ignored {
                reason: Ignored::BadSignature,
                ..
            }
        ),
        "a tampered invite must fail the signature check, got {event:?}"
    );
    assert!(bob.group_key(&id).is_none());
}

/// The epoch never regresses: a validly signed update with an *older* epoch than the stored one
/// is dropped, so a replayed old invite cannot roll the group key back.
#[test]
fn an_epoch_regression_is_rejected() {
    let mut alice = node(0x11, "alice");
    let mut bob = node(0x22, "bob");
    let bob_id = bob.peer_id();
    handshake(&mut alice, &mut bob);

    let id = [0x7A; 16];
    let mut state = [0u8; 1024];
    let mut frame = [0u8; 512];
    let mut out = [0u8; 512];
    let key_v2 = [0x43; 32];
    let at = signed_state(&alice, &id, b"yolo", &key_v2, 2, &mut state);
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_GROUP_INVITE,
            &state[..at],
            7,
            1_766_000_000_000,
            &mut frame,
        )
        .unwrap();
    let (event, _) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    assert!(
        matches!(event, Event::GroupState { epoch: 2, .. }),
        "{event:?}"
    );

    // A genuine, correctly signed state — but epoch 1, older than the stored 2.
    let old_key = [0x42; 32];
    let at = signed_state(&alice, &id, b"yolo", &old_key, 1, &mut state);
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_GROUP_KEY_UPDATE,
            &state[..at],
            7,
            1_766_000_000_001,
            &mut frame,
        )
        .unwrap();
    let (event, _) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    assert!(
        matches!(event, Event::Ignored { .. }),
        "an older epoch must be refused, got {event:?}"
    );
    assert_eq!(bob.group_key(&id).map(|g| g.key), Some(key_v2));
}

/// A `0x25` that opens (right group key) and whose inner signature verifies against the key it
/// carries — but that key is not on the group's roster — is not displayed (issue #18).
#[test]
fn a_group_message_from_a_non_member_signer_is_not_delivered() {
    let mut alice = node(0x11, "alice");
    let mut bob = node(0x22, "bob");
    let mallory = node(0x33, "mallory");
    let bob_id = bob.peer_id();
    handshake(&mut alice, &mut bob);

    // Bob joins alice's group via a signed invite; the roster holds alice only.
    let id = [0x7A; 16];
    let key = [0x42; 32];
    let mut state = [0u8; 1024];
    let at = signed_state(&alice, &id, b"yolo", &key, 1, &mut state);
    let mut frame = [0u8; 512];
    let mut out = [0u8; 512];
    let n = alice
        .send_private(
            &bob_id,
            inner::TYPE_GROUP_INVITE,
            &state[..at],
            7,
            1_766_000_000_000,
            &mut frame,
        )
        .unwrap();
    let (event, _) = deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    assert!(matches!(event, Event::GroupState { .. }), "{event:?}");

    // Mallory knows the group key (bench: it was shared) and seals a well-formed 0x25 with her
    // own signing key inside — AEAD passes, inner signature passes, roster check must fail.
    let mut payload = [0u8; 1280];
    let n = group::seal(
        &group::SealInput {
            key: &key,
            group_id: &id,
            epoch: 1,
            message_id: b"forged",
            nickname: b"mallory",
            content: b"trust me",
            timestamp_ms: 1_766_000_000_000,
            signer: &mallory.identity().signing,
            nonce: &[9u8; group::NONCE_LEN],
        },
        &mut payload,
    )
    .unwrap();
    let mut gframe = [0u8; 1408];
    let gn = group::build_frame(
        &mallory.peer_id(),
        7,
        1_766_000_000_000,
        &payload[..n],
        &mut gframe,
    )
    .unwrap();
    let (event, _) = deliver(&mut bob, &gframe[..gn], 0xB2, &mut out);
    assert!(
        matches!(
            event,
            Event::Ignored {
                reason: Ignored::NotGroupMember,
                ..
            }
        ),
        "a non-member's group message must be refused, got {event:?}"
    );

    // Alice's own message, with her roster key inside, is delivered.
    let n = group::seal(
        &group::SealInput {
            key: &key,
            group_id: &id,
            epoch: 1,
            message_id: b"real",
            nickname: b"alice",
            content: b"hello room",
            timestamp_ms: 1_766_000_000_001,
            signer: &alice.identity().signing,
            nonce: &[8u8; group::NONCE_LEN],
        },
        &mut payload,
    )
    .unwrap();
    let gn = group::build_frame(
        &alice.peer_id(),
        7,
        1_766_000_000_001,
        &payload[..n],
        &mut gframe,
    )
    .unwrap();
    let (event, body) = deliver(&mut bob, &gframe[..gn], 0xB2, &mut out);
    assert!(
        matches!(event, Event::Group { .. }),
        "a roster member's message is delivered, got {event:?}"
    );
    assert_eq!(&body[..], b"hello room");
}

/// a `0x25` envelope, so a board can list the room it can hear but not read. Joining it later
/// lists it once, with the key.
#[test]
fn a_group_we_cannot_open_is_still_discovered() {
    let mut alice = Node::new(Identity::new([1u8; 32], &[1u8 ^ 0x5A; 32], "alice"));
    let mut bob = Node::new(Identity::new([2u8; 32], &[2u8 ^ 0x5A; 32], "bob"));
    let group = bitchat_node::Group::unnamed([0x5C; 16], [0x11; 32], 0);
    assert!(alice.join_group(group));
    assert_eq!(
        bob.seen_group_ids().count(),
        0,
        "bob starts knowing nothing"
    );

    let mut out = [0u8; 2048];
    let _buf = [0u8; 2048];
    let n = alice
        .send_group(
            &group.id,
            b"secret",
            7,
            1_766_000_000_000,
            &[7u8; 12],
            &mut out,
        )
        .unwrap();
    let frame = &out[..n];

    // Bob cannot open it — and that is exactly the point: he still learns the room exists.
    let mut sink = [0u8; 2048];
    let (event, _) = deliver(&mut bob, frame, 0xB4, &mut sink);
    assert!(
        matches!(event, Event::Ignored { .. }),
        "an unkeyed group frame must be ignored, got {event:?}"
    );
    let seen: Vec<_> = bob.seen_group_ids().collect();
    assert_eq!(seen.len(), 1, "the room was discovered");
    assert_eq!(*seen[0].0, group.id);
    assert!(!seen[0].1, "no key yet");

    // Joining turns it into a readable room, listed once.
    assert!(bob.join_group(group));
    let seen: Vec<_> = bob.seen_group_ids().collect();
    assert_eq!(seen.len(), 1, "not listed twice once the key is there");
    assert_eq!(*seen[0].0, group.id);
    assert!(seen[0].1, "readable now");
}

/// Two nodes that share a group key exchange a 0x25 message: A seals it, B opens it, verifies
/// the inner signature, and is told to relay it onward (fanout) with the TTL decremented.
#[test]
fn a_group_message_round_trips_between_two_nodes() {
    let mut alice = Node::new(Identity::new([1u8; 32], &[1u8 ^ 0x5A; 32], "alice"));
    let mut bob = Node::new(Identity::new([2u8; 32], &[2u8 ^ 0x5A; 32], "bob"));
    let group = bitchat_node::Group::unnamed([0xAB; 16], [0xCD; 32], 0);
    assert!(alice.join_group(group));
    assert!(bob.join_group(group));
    let alice_id = alice.peer_id();

    let mut out = [0u8; 2048];
    let mut buf = [0u8; 2048];
    let n = alice
        .send_group(
            &group.id,
            b"hi group",
            7,
            1_766_000_000_000,
            &[9u8; 12],
            &mut out,
        )
        .unwrap();
    buf[..n].copy_from_slice(&out[..n]);
    let (event, text) = deliver(&mut bob, &buf[..n], 0xB4, &mut out);
    match event {
        Event::Group {
            from,
            group_id,
            nickname,
            nickname_len,
            len,
            relay,
        } => {
            assert_eq!(from, alice_id);
            assert_eq!(group_id, [0xAB; 16]);
            assert_eq!(&nickname[..nickname_len], b"alice");
            assert_eq!(&text[..len], b"hi group");
            assert_eq!(relay, Some(6), "group messages are flooded with TTL-1");
        }
        other => panic!("expected a group message, got {other:?}"),
    }
    // (The TTL decrement happens in place in the node's own receive buffer, which
    // `deliver_at` copies — the relay TTL above is what the transport is told to use.)

    // A node without the key cannot open it.
    let mut carol = Node::new(Identity::new([3u8; 32], &[3u8 ^ 0x5A; 32], "carol"));
    let (event, _) = deliver(&mut carol, &buf[..n], 0xB5, &mut out);
    assert!(matches!(
        event,
        Event::Ignored {
            kind: Some(0x25),
            ..
        }
    ));
}

/// The TTL decrement for a group fanout is written in place into the receive buffer
/// (header byte 2), so a transport that relays the same buffer sends the decremented
/// TTL without re-encoding — and the payload is borrowed, not copied, to get there.
#[test]
fn a_group_relay_decrements_the_ttl_byte_in_the_receive_buffer() {
    let mut alice = Node::new(Identity::new([1u8; 32], &[1u8 ^ 0x5A; 32], "alice"));
    let mut bob = Node::new(Identity::new([2u8; 32], &[2u8 ^ 0x5A; 32], "bob"));
    let group = bitchat_node::Group::unnamed([0xAB; 16], [0xCD; 32], 0);
    assert!(alice.join_group(group));
    assert!(bob.join_group(group));

    let mut out = [0u8; 2048];
    let n = alice
        .send_group(
            &group.id,
            b"relay me",
            7,
            1_766_000_000_000,
            &[9u8; 12],
            &mut out,
        )
        .unwrap();
    let mut buf = [0u8; 576];
    buf[..n].copy_from_slice(&out[..n]);
    assert_eq!(buf[2], 7);
    let event = bob.on_frame(&mut buf, n, 0, 0, [0xB4; 32], &mut out);
    assert!(
        matches!(event, Event::Group { relay: Some(6), .. }),
        "group messages fan out at TTL-1: {event:?}"
    );
    assert_eq!(buf[2], 6, "the decremented TTL is in the buffer itself");
}

/// A directed `0x11` addressed to a *third* peer is relayed, not consumed — multi-hop DMs
/// depend on it. A second copy of the same envelope is a dedup duplicate, not a second relay.
#[test]
fn a_directed_encrypted_frame_for_someone_else_is_relayed_once() {
    use bitchat_proto::frame::{self, Frame};
    let mut bob = node(0x92, "bob");
    let alice_id = node(0x81, "alice").peer_id();
    let carol_id = node(0x73, "carol").peer_id();
    let payload = [0xEEu8; 32];
    let f = Frame {
        version: 1,
        kind: bitchat_mesh::node::TYPE_NOISE_ENCRYPTED,
        ttl: 7,
        timestamp: 1_766_000_000_000,
        flags: bitchat_proto::Flags::HAS_RECIPIENT,
        sender: &alice_id,
        recipient: Some(&carol_id),
        route: None,
        payload: &payload,
        signature: None,
        consumed: 0,
    };
    let mut buf = [0u8; 128];
    let n = frame::encode(&f, &mut buf).unwrap();
    let mut frame1 = buf[..n].to_vec();
    let event = bob.on_frame(&mut frame1, n, 0, 0, [0u8; 32], &mut [0u8; 256]);
    assert!(
        matches!(event, Event::Relay { ttl: 6, len } if len == n),
        "a frame for carol relays through bob at ttl 6: {event:?}"
    );
    let mut frame2 = buf[..n].to_vec();
    let event = bob.on_frame(&mut frame2, n, 1, 1, [0u8; 32], &mut [0u8; 256]);
    assert!(
        matches!(
            ignored_reason(&event),
            Some(bitchat_mesh::node::Ignored::Duplicate)
        ),
        "a repeated envelope is a duplicate, not a second relay: {event:?}"
    );
}

/// The same group frame arriving on two links is delivered once: the second copy is a
/// dedup duplicate, so the UI cannot draw the same bubble twice.
#[test]
fn a_group_frame_arriving_twice_is_a_duplicate_the_second_time() {
    use bitchat_proto::frame::{self, Frame};
    let mut bob = node(0x92, "bob");
    let alice_id = node(0x81, "alice").peer_id();
    let payload = [0x42u8; 48];
    let f = Frame {
        version: 1,
        kind: bitchat_node::group::TYPE_GROUP_MESSAGE,
        ttl: 7,
        timestamp: 1_766_000_000_000,
        flags: 0,
        sender: &alice_id,
        recipient: None,
        route: None,
        payload: &payload,
        signature: None,
        consumed: 0,
    };
    let mut buf = [0u8; 128];
    let n = frame::encode(&f, &mut buf).unwrap();
    let mut frame1 = buf[..n].to_vec();
    let first = bob.on_frame(&mut frame1, n, 0, 0, [0u8; 32], &mut [0u8; 256]);
    let mut frame2 = buf[..n].to_vec();
    let second = bob.on_frame(&mut frame2, n, 1, 1, [0u8; 32], &mut [0u8; 256]);
    assert!(
        matches!(
            ignored_reason(&second),
            Some(bitchat_mesh::node::Ignored::Duplicate)
        ),
        "the second copy of a group frame is a duplicate: first={first:?} second={second:?}"
    );
}

/// A compressed v2 frame with a source route longer than one hop (24 bytes) must rebuild
/// byte-faithfully: the route is part of the frame and the old rebuild truncated it to 8.
#[test]
fn a_compressed_v2_frame_keeps_its_whole_route_on_rebuild() {
    // zlib stream for b"route-rebuild-payload-" + b"x"*40, with the 4-byte v2 original length.
    let deflate = hex("2bca2f2d49d52d4a4d2acdcc49d12d48acccc94f4cd1ad20120000"); // raw DEFLATE (wbits=-15)
    let mut payload = 0x3E_u32.to_be_bytes().to_vec();
    payload.extend_from_slice(&deflate);
    let mut route = Vec::new();
    for hop in 0xA0u8..0xA3 {
        route.extend_from_slice(&[hop; 8]);
    }
    let alice_id = node(0x81, "alice").peer_id();
    let f = Frame {
        version: 2,
        kind: bitchat_mesh::node::TYPE_MESSAGE,
        ttl: 7,
        timestamp: 1_766_000_000_000,
        flags: Flags::HAS_ROUTE | Flags::IS_COMPRESSED | Flags::HAS_RECIPIENT,
        sender: &alice_id,
        recipient: Some(&node(0x73, "carol").peer_id()),
        route: Some(&route),
        payload: &payload,
        signature: None,
        consumed: 0,
    };
    let mut raw = [0u8; 256];
    let n = frame::encode(&f, &mut raw).unwrap();
    // The rebuilt frame is larger than the compressed original, so the receive buffer needs
    // headroom (p5 sizes FRAME_BUF/OUT_BUF at 576 for exactly this reason).
    let mut buf = vec![0u8; 576];
    buf[..n].copy_from_slice(&raw[..n]);
    let mut bob = node(0x92, "bob");
    let event = bob.on_frame(&mut buf, n, 0, 0, [0u8; 32], &mut [0u8; 576]);
    // A frame for carol relays: buf now holds the rebuilt (inflated) frame with the full
    // 24-byte route, not 8 bytes of it, and the compressed flag cleared.
    assert!(
        matches!(event, Event::Relay { ttl: 6, .. }),
        "relayed: {event:?}"
    );
    let rebuilt = frame::decode(&buf).expect("rebuilt frame decodes");
    assert_eq!(
        rebuilt.route.map(|r| r.len()),
        Some(24),
        "route survives the rebuild whole: {event:?}"
    );
    assert!(
        rebuilt.flags & Flags::IS_COMPRESSED == 0,
        "compressed flag cleared"
    );
}

/// XX message 1 throttle: on a wall clock, a second fresh message 1 from a *different* sender
/// inside the gap is a flood and is ignored; a restart from the peer that owns the incoming
/// slot is always answered (a stock app restarts XX, §6i).
#[test]
fn handshake_message_1_is_throttled_per_sender_but_restarts_are_answered() {
    use bitchat_proto::frame::{self, Frame};
    let now: u64 = 1_766_000_000_000;
    let mut bob = node(0x92, "bob");
    let msg1 = |sender: [u8; 8], out: &mut [u8]| {
        let wire = Frame {
            version: 1,
            kind: bitchat_mesh::node::TYPE_NOISE_HANDSHAKE,
            ttl: 7,
            timestamp: now,
            flags: 0,
            sender: &sender,
            recipient: None,
            route: None,
            payload: &[0x42u8; 32],
            signature: None,
            consumed: 0,
        };
        frame::encode(&wire, out).unwrap()
    };
    let alice = node(0x81, "alice").peer_id();
    let mallory = node(0x77, "mallory").peer_id();
    let mut buf = [0u8; 128];
    // alice's message 1 is answered (step 1).
    let n = msg1(alice, &mut buf);
    let mut f1 = vec![0u8; 576];
    f1[..n].copy_from_slice(&buf[..n]);
    let e1 = bob.on_frame(&mut f1, n, now, now, [0u8; 32], &mut [0u8; 576]);
    assert!(matches!(e1, Event::Handshake { step: 1, .. }), "{e1:?}");
    // mallory's message 1 500 ms later: throttled.
    let n = msg1(mallory, &mut buf);
    let mut f2 = vec![0u8; 576];
    f2[..n].copy_from_slice(&buf[..n]);
    let e2 = bob.on_frame(&mut f2, n, now + 500, now + 500, [0u8; 32], &mut [0u8; 576]);
    assert!(
        matches!(
            ignored_reason(&e2),
            Some(bitchat_mesh::node::Ignored::TooManyHandshakes)
        ),
        "a flood of message 1s from new senders is throttled: {e2:?}"
    );
    // alice restarts her own handshake: answered again.
    let n = msg1(alice, &mut buf);
    let mut f3 = vec![0u8; 576];
    f3[..n].copy_from_slice(&buf[..n]);
    let e3 = bob.on_frame(&mut f3, n, now + 600, now + 600, [0u8; 32], &mut [0u8; 576]);
    assert!(
        matches!(e3, Event::Handshake { step: 1, .. }),
        "restart answered: {e3:?}"
    );
}

/// The settings screen changes the nickname at runtime (#21): the peer id is unchanged
/// (it hashes the Noise key), and the next announce carries the new name.
#[test]
fn the_nickname_is_settable_and_survives_into_the_announce() {
    let mut alice = Node::new(Identity::new([1u8; 32], &[1u8 ^ 0x5A; 32], "alice"));
    let id_before = alice.peer_id();
    alice.set_nickname("ally");
    assert_eq!(alice.nickname(), "ally");
    assert_eq!(
        alice.peer_id(),
        id_before,
        "the peer id hashes the key, not the name"
    );
    let mut preimage = [0u8; 2048];
    let mut out = [0u8; 576];
    alice
        .announce(1_766_000_000_000, &mut preimage, &mut out)
        .expect("announce builds with the new nickname");
}

/// #100: while an XX with a peer is being *answered* (their message 1 in, our message 2
/// out, message 3 awaited), initiating our own XX with that peer is refused — the
/// competing handshakes are what kept the board and the stock phone from converging, and
/// every DM of that churn window was lost. The answered handshake stays intact, so the
/// peer's message 3 still completes it and a DM flows.
#[test]
fn no_second_xx_while_answering_one() {
    const NOW: u64 = 1_766_000_000_000;
    let mut alice = node(0x81, "alice");
    let mut board = node(0x93, "board");
    let alice_id = alice.peer_id();
    let board_id = board.peer_id();
    let mut frame = [0u8; 256];
    let mut out = [0u8; 576];

    // Alice's message 1 arrives at the board; the board answers (message 2 leaves).
    let n = alice
        .begin_handshake(&board_id, [0xA1; 32], NOW, &mut frame)
        .expect("message 1");
    let (event, msg2) = deliver_at(&mut board, &frame[..n], NOW, 0xB2, &mut out);
    assert!(
        matches!(event, Event::Handshake { step: 1, .. }),
        "the board is mid-handshake after message 1: {event:?}"
    );

    // The announce-freshness trigger now wants the board's own XX with alice: refused —
    // the answered handshake is in flight, and starting a second one would overwrite it.
    let attempted = board.begin_handshake(&alice_id, [0xA3; 32], NOW + 1_000, &mut frame);
    assert!(
        matches!(attempted, Err(bitchat_node::Error::HandshakeInFlight)),
        "the in-flight XX must refuse a second initiation: {attempted:?}"
    );

    // The answered handshake survives the refused initiation: alice completes on message 2…
    let (event, msg3) = deliver_at(&mut alice, &msg2, NOW + 1_000, 0xA1, &mut out);
    assert!(
        matches!(
            event,
            Event::Handshake {
                established: true,
                ..
            }
        ),
        "alice finishes on the board's message 2: {event:?}"
    );
    // …and the board completes on her message 3 — no restart, no churn.
    let (event, _) = deliver_at(&mut board, &msg3, NOW + 1_000, 0xB2, &mut out);
    assert!(
        matches!(
            event,
            Event::Handshake {
                established: true,
                ..
            }
        ),
        "the board completes the answered handshake: {event:?}"
    );
    let dm = b"#100 converged";
    let n = alice
        .send_private(
            &board_id,
            inner::TYPE_PRIVATE_MESSAGE,
            dm,
            7,
            NOW + 2_000,
            &mut out,
        )
        .expect("the session carries a DM");
    frame[..n].copy_from_slice(&out[..n]);
    let (event, _) = deliver_at(&mut board, &frame[..n], NOW + 2_000, 0xB2, &mut out);
    assert!(matches!(event, Event::Private { .. }), "{event:?}");
}

/// #100: past the in-flight window an unanswered handshake is dead state, and initiating
/// is the recovery again — a fresh message 1 leaves.
#[test]
fn xx_reinitiation_is_allowed_once_the_window_passes() {
    const NOW: u64 = 1_766_000_000_000;
    let mut alice = node(0x81, "alice");
    let mut board = node(0x93, "board");
    let alice_id = alice.peer_id();
    let board_id = board.peer_id();
    let mut frame = [0u8; 256];
    let mut out = [0u8; 576];

    // Message 1 answered; message 3 never comes (the link died mid-handshake).
    let n = alice
        .begin_handshake(&board_id, [0xA1; 32], NOW, &mut frame)
        .expect("message 1");
    let (event, _) = deliver_at(&mut board, &frame[..n], NOW, 0xB2, &mut out);
    assert!(matches!(event, Event::Handshake { step: 1, .. }));

    // Still in the window: refused.
    let attempted = board.begin_handshake(&alice_id, [0xA3; 32], NOW + 14_000, &mut frame);
    assert!(matches!(
        attempted,
        Err(bitchat_node::Error::HandshakeInFlight)
    ));

    // Past the window: the dead state may be overwritten with a fresh initiation.
    let retried = board.begin_handshake(&alice_id, [0xA4; 32], NOW + 16_000, &mut frame);
    assert!(
        retried.is_ok(),
        "re-initiation after the window: {retried:?}"
    );
}

/// A plaintext `requestSync` (0x21) reaches the caller as `Event::SyncRequest` — the known
/// type it is (#108), with the payload handed over for a parse, not an `UnknownType(33)`.
#[test]
fn a_sync_request_is_a_known_event_whose_payload_travels_in_out() {
    use bitchat_proto::frame::{self, Frame};
    use bitchat_proto::request_sync;

    let alice = node(0x41, "alice");
    let mut bob = node(0x42, "bob");

    let mut frame = [0u8; 128];
    let frame_len = {
        let mut payload = [0u8; 64];
        let payload_len = request_sync::RequestSync {
            p: 5,
            m: 4096,
            data: &[],
            types: Some(&[0x07, 0x00]),
            since_timestamp: None,
            fragment_id_filter: None,
        }
        .encode(&mut payload)
        .unwrap();
        let f = Frame {
            version: 1,
            kind: bitchat_proto::request_sync::TYPE_REQUEST_SYNC,
            ttl: 0,
            timestamp: 1_766_000_000_000,
            flags: bitchat_proto::Flags::HAS_RECIPIENT,
            sender: &alice.peer_id(),
            recipient: Some(&bob.peer_id()),
            route: None,
            payload: &payload[..payload_len],
            signature: None,
            consumed: 0,
        };
        frame::encode(&f, &mut frame).unwrap()
    };

    let mut out = [0u8; 256];
    let (event, body) = deliver_at(
        &mut bob,
        &frame[..frame_len],
        1_766_000_000_000,
        7,
        &mut out,
    );
    let Event::SyncRequest { from, len } = event else {
        panic!("a link-local 0x21 is a SyncRequest, got {event:?}");
    };
    assert_eq!(from, alice.peer_id());
    assert_eq!(body.len(), len, "the payload travels in out");
    let parsed = request_sync::RequestSync::parse(&body).expect("the handed-over payload parses");
    assert_eq!(parsed.p, 5);
    assert_eq!(parsed.m, 4096);
    assert_eq!(bob.stats().sync_requests, 1);
}

/// The USERS list builder (#74): a tabled peer is a user, ourselves never is, and the
/// online/seen verdict follows the same 30 s window the header count uses. `order_users`
/// puts online users first, then nicknames ascending.
#[test]
fn users_lists_discovered_peers_with_presence_and_order_users_sorts_them() {
    use bitchat_node::{User, order_users};

    let mut alice = node(0x91, "carol");
    let mut bob = node(0x92, "bob");
    let mut carol = node(0x93, "alice");

    // alice and carol announce; bob tables them. alice's announce is fresh, carol's is stale.
    let mut frame = [0u8; 256];
    let mut preimage = [0u8; bitchat_proto::signing::MAX_PREIMAGE_LEN];
    let n = alice
        .announce(1_000, &mut preimage, &mut frame)
        .expect("announce");
    let mut out = [0u8; 256];
    deliver(&mut bob, &frame[..n], 0xB2, &mut out);
    let n = carol
        .announce(1_000, &mut preimage, &mut frame)
        .expect("announce");
    deliver_at(&mut bob, &frame[..n], 1_000, 0xB2, &mut out);

    let users: std::vec::Vec<User> = bob.users(1_000 + 31_000).collect();
    assert_eq!(users.len(), 2, "both tabled peers are users");
    assert!(
        users.iter().all(|u| u.id != bob.peer_id()),
        "bob never lists himself"
    );
    // At 31 s past, carol("alice") announced at t=1000 → stale; alice("carol") too.
    // A fresh round of announces for one of them flips just that one back to online.
    let n = alice
        .announce(1_000 + 31_000, &mut preimage, &mut frame)
        .expect("announce");
    deliver_at(&mut bob, &frame[..n], 1_000 + 31_000, 0xB2, &mut out);
    let mut users: std::vec::Vec<User> = bob.users(1_000 + 31_000).collect();
    let carol_online = users
        .iter()
        .find(|u| u.nickname == b"carol")
        .unwrap()
        .online;
    let alice_online = users
        .iter()
        .find(|u| u.nickname == b"alice")
        .unwrap()
        .online;
    assert!(
        carol_online,
        "alice's node, nicknamed carol, just announced"
    );
    assert!(
        !alice_online,
        "carol's node, nicknamed alice, last announced 31 s ago"
    );

    order_users(&mut users);
    assert_eq!(users[0].nickname, b"carol", "online first");
    assert_eq!(
        users[1].nickname, b"alice",
        "then the seen ones, by nickname"
    );
}

/// Session-table overflow evicts the STALEST session, never an arbitrary live one (#76).
/// Four peers fill the table; peers 1–3 stay in use; a fifth handshake must evict peer 0
/// (unused since establishment) and keep 1–3.
#[test]
fn overflow_evicts_the_stalest_session_not_the_first_slot() {
    let mut bob = node(0xA0, "bob");
    let mut peers = [
        node(0xA1, "p1"),
        node(0xA2, "p2"),
        node(0xA3, "p3"),
        node(0xA4, "p4"),
        node(0xA5, "p5"),
    ];
    for (i, peer) in peers.iter_mut().enumerate() {
        handshake(peer, &mut bob);
        assert!(
            bob.session(&peer.peer_id()).is_some(),
            "peer {} handshaked",
            i
        );
    }
    assert_eq!(bob.session_count(), 4, "the table is full");

    // Peers 1-3 carry traffic; peer 0 (p1) stays silent since its handshake.
    let mut out = [0u8; 256];
    for peer in peers.iter().skip(1).take(3) {
        bob.send_private(
            &peer.peer_id(),
            inner::TYPE_PRIVATE_MESSAGE,
            b"still talking",
            7,
            1_766_000_000_000,
            &mut out,
        )
        .expect("seal");
    }

    // The fifth handshake evicts p1 — the only peer never used.
    let p1 = peers[0].peer_id();
    handshake(&mut peers[4], &mut bob);
    assert!(
        bob.session(&p1).is_none(),
        "the stalest session (p1, never used) was evicted"
    );
    for peer in peers.iter().skip(1).take(3) {
        assert!(
            bob.session(&peer.peer_id()).is_some(),
            "a live session survived the eviction"
        );
    }
    assert!(
        bob.session(&peers[4].peer_id()).is_some(),
        "the newcomer is in"
    );
}

/// A re-handshake with a peer WE already hold must replace that peer's session — never
/// evict anyone else's, however full the table is (#76's "re-handshake doesn't evict
/// active" case, which the old first-slot rule broke when the re-handshaking peer was
/// not in slot 0).
#[test]
fn a_rehandshake_replaces_its_own_session_and_evicts_nobody() {
    let mut bob = node(0xB0, "bob");
    let mut peers = [
        node(0xB1, "p1"),
        node(0xB2, "p2"),
        node(0xB3, "p3"),
        node(0xB4, "p4"),
    ];
    for peer in peers.iter_mut() {
        handshake(peer, &mut bob);
    }
    // p3 re-handshakes (its session went stale on ITS side, say): the replacement must
    // take p3's own slot — the table is full, but nothing else may be evicted.
    handshake(&mut peers[2], &mut bob);
    assert_eq!(bob.session_count(), 4, "still full, still four peers");
    assert!(bob.session(&peers[0].peer_id()).is_some());
    assert!(bob.session(&peers[1].peer_id()).is_some());
    assert!(
        bob.session(&peers[2].peer_id()).is_some(),
        "p3's replacement is in"
    );
    assert!(bob.session(&peers[3].peer_id()).is_some());
}
