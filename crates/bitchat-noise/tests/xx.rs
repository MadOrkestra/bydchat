//! Host tests for the XX state machine and the transport.
//!
//! Everything here runs off-target, which is where protocol and crypto correctness is
//! proven for this port (`AGENTS.md` §4). The official transcript vectors live in
//! `tests/vectors.rs`.

use bitchat_noise::{DH_LEN, Error, HandshakeState, Role, TAG_LEN, XX_OVERHEAD};

const PROLOGUE: &[u8] = b"bitchat-noise host test";

fn initiator(prologue: &[u8]) -> HandshakeState {
    let mut state = HandshakeState::new(Role::Initiator, prologue, [0x11; 32]);
    state.set_ephemeral([0x12; 32]);
    state
}

fn responder(prologue: &[u8]) -> HandshakeState {
    let mut state = HandshakeState::new(Role::Responder, prologue, [0x21; 32]);
    state.set_ephemeral([0x22; 32]);
    state
}

/// Both halves after the three XX messages, plus the bytes that went over the wire.
struct Session {
    initiator: HandshakeState,
    responder: HandshakeState,
    messages: [Vec<u8>; 3],
}

/// Drives `-> e ; <- e, ee, s, es ; -> s, se`, checking that each payload survives the
/// round trip and that each side ends up knowing the other's static key.
fn establish(prologue: &[u8], payloads: [&[u8]; 3]) -> Session {
    let mut initiator = initiator(prologue);
    let mut responder = responder(prologue);
    let mut wire = [0u8; 1024];
    let mut plain = [0u8; 1024];
    let mut messages: [Vec<u8>; 3] = [Vec::new(), Vec::new(), Vec::new()];

    for (step, payload) in payloads.iter().enumerate() {
        let (sender, receiver) = if step % 2 == 0 {
            (&mut initiator, &mut responder)
        } else {
            (&mut responder, &mut initiator)
        };
        let len = sender.write_message(payload, &mut wire).expect("write");
        messages[step] = wire[..len].to_vec();
        let got = receiver
            .read_message(&messages[step], &mut plain)
            .expect("read");
        assert_eq!(&plain[..got], *payload, "payload {step} did not round-trip");
    }

    assert!(initiator.is_finished());
    assert!(responder.is_finished());
    assert_eq!(
        initiator.remote_static(),
        Some(responder.local_static_public())
    );
    assert_eq!(
        responder.remote_static(),
        Some(initiator.local_static_public())
    );
    assert_eq!(
        initiator.handshake_hash(),
        responder.handshake_hash(),
        "the transcript hash is a commitment to both sides' view"
    );

    Session {
        initiator,
        responder,
        messages,
    }
}

/// Proves the two parties agree on `Split()`'s keys: each side's send key is the
/// other's receive key, and the two directions differ.
#[test]
fn xx_completes_and_both_sides_derive_matching_transport_keys() {
    let session = establish(PROLOGUE, [&[], &[], &[]]);
    let initiator = session.initiator.into_transport().expect("transport");
    let responder = session.responder.into_transport().expect("transport");

    assert_eq!(initiator.send_key(), responder.recv_key());
    assert_eq!(responder.send_key(), initiator.recv_key());
    assert_ne!(
        initiator.send_key(),
        initiator.recv_key(),
        "Split() must derive a different key per direction"
    );
    assert_eq!(initiator.send_key().len(), 32);
    assert_eq!(initiator.send_nonce(), 0);
    assert_eq!(initiator.recv_nonce(), 0);
    assert_eq!(responder.send_nonce(), 0);
    assert_eq!(responder.recv_nonce(), 0);
}

/// The transport must bind associated data, reject tampering and wrong AD without
/// desynchronising, and reject a replayed ciphertext.
#[test]
fn transport_uses_associated_data_and_rejects_tamper_wrong_ad_and_replay() {
    let session = establish(PROLOGUE, [&[], &[], &[]]);
    let mut initiator = session.initiator.into_transport().expect("transport");
    let mut responder = session.responder.into_transport().expect("transport");

    const AD: &[u8] = b"peer-id:f47b5e2d";

    // 1. honest message in the initiator -> responder direction, with AD.
    let mut sealed = [0u8; 128];
    let mut opened = [0u8; 128];
    let len = initiator.encrypt(b"hello mesh", AD, &mut sealed).unwrap();
    assert_eq!(len, b"hello mesh".len() + TAG_LEN);
    let got = responder.decrypt(&sealed[..len], AD, &mut opened).unwrap();
    assert_eq!(&opened[..got], b"hello mesh");

    // 2. a tampered ciphertext fails, and the receive nonce does not advance.
    let len2 = initiator
        .encrypt(b"second message", AD, &mut sealed)
        .unwrap();
    let mut tampered = sealed[..len2].to_vec();
    tampered[0] ^= 0x80;
    let nonce_before = responder.recv_nonce();
    assert_eq!(
        responder.decrypt(&tampered, AD, &mut opened),
        Err(Error::DecryptFailed)
    );
    assert_eq!(
        responder.recv_nonce(),
        nonce_before,
        "a failed AEAD check must not consume a nonce"
    );
    // The untouched ciphertext still opens: the failure was authentication, not state.
    let got = responder.decrypt(&sealed[..len2], AD, &mut opened).unwrap();
    assert_eq!(&opened[..got], b"second message");

    // 3. wrong associated data fails the same way.
    let len3 = initiator
        .encrypt(b"third message", AD, &mut sealed)
        .unwrap();
    assert_eq!(
        responder.decrypt(&sealed[..len3], b"peer-id:00000000", &mut opened),
        Err(Error::DecryptFailed)
    );
    assert_eq!(responder.recv_nonce(), 2);
    let got = responder.decrypt(&sealed[..len3], AD, &mut opened).unwrap();
    assert_eq!(&opened[..got], b"third message");

    // 4. replaying a ciphertext that already authenticated fails: the nonce moved on.
    assert_eq!(
        responder.decrypt(&sealed[..len3], AD, &mut opened),
        Err(Error::DecryptFailed)
    );
    assert_eq!(responder.recv_nonce(), 3);

    // 5. the reverse direction uses the other key and also works.
    let len4 = responder.encrypt(b"reply", AD, &mut sealed).unwrap();
    let got = initiator.decrypt(&sealed[..len4], AD, &mut opened).unwrap();
    assert_eq!(&opened[..got], b"reply");

    // 6. the two directions use independent keys: a side cannot decrypt its own
    //    outbound ciphertext, because decrypting uses the opposite direction's key.
    let len5 = initiator.encrypt(b"one-way", AD, &mut sealed).unwrap();
    assert_eq!(
        initiator.decrypt(&sealed[..len5], AD, &mut opened),
        Err(Error::DecryptFailed),
        "a side must not decrypt its own outbound ciphertext"
    );
}

/// A prologue mismatch is fatal: message 1 is unauthenticated by design (nothing is
/// encrypted yet), message 2 then fails to authenticate because the handshake hash
/// differs, and no transport keys are ever produced.
#[test]
fn mismatched_prologue_is_rejected() {
    let mut alice = initiator(b"prologue-alpha");
    let mut bob = responder(b"prologue-beta");
    let mut wire = [0u8; 512];
    let mut plain = [0u8; 512];

    let n1 = alice.write_message(&[], &mut wire).unwrap();
    bob.read_message(&wire[..n1], &mut plain)
        .expect("message 1 is cleartext, so it parses even with the wrong prologue");
    let n2 = bob.write_message(&[], &mut wire).unwrap();
    assert_eq!(
        alice.read_message(&wire[..n2], &mut plain),
        Err(Error::DecryptFailed),
        "message 2's encrypted static key is bound to the handshake hash"
    );
    assert!(!alice.is_finished());
    assert!(
        matches!(alice.into_transport(), Err(Error::HandshakeIncomplete)),
        "a rejected handshake cannot yield transport keys"
    );
}

/// The message lengths are fixed by the pattern and the suite: `e` is a raw 32-byte
/// key, and every encrypted token adds a 16-byte tag.
///
/// No payload, so the payload contributes only its tag (and only once a key exists):
///
/// | message | tokens        | arithmetic              | bytes |
/// |---------|---------------|-------------------------|-------|
/// | 1 `->`  | `e`           | 32                      | 32    |
/// | 2 `<-`  | `e, ee, s, es`| 32 + (32 + 16) + 16     | 96    |
/// | 3 `->`  | `s, se`       | (32 + 16) + 16          | 64    |
///
/// Message 1's payload is *cleartext* (no key has been mixed in yet), message 2's and
/// message 3's are AEAD-sealed because `ee`/`es` have already produced keys.
#[test]
fn xx_handshake_message_lengths_match_the_pattern_arithmetic() {
    assert_eq!(XX_OVERHEAD, [32, 96, 64]);

    let empty = establish(PROLOGUE, [&[], &[], &[]]);
    let lengths = [
        empty.messages[0].len(),
        empty.messages[1].len(),
        empty.messages[2].len(),
    ];
    assert_eq!(lengths, [DH_LEN, 96, 64], "no-payload XX message lengths");
    assert_eq!(
        lengths,
        [
            DH_LEN,
            DH_LEN + (DH_LEN + TAG_LEN) + TAG_LEN,
            (DH_LEN + TAG_LEN) + TAG_LEN
        ],
        "same numbers, written as the arithmetic they come from"
    );

    // With payloads the lengths grow one-for-one, and the extra bytes land where the
    // pattern says: message 1's payload is visible on the wire, later ones are not.
    let payloads: [&[u8]; 3] = [b"m1-payload", b"m2-payload!", b"m3-payload??"];
    let with_payloads = establish(PROLOGUE, payloads);
    for (step, payload) in payloads.iter().enumerate() {
        assert_eq!(
            with_payloads.messages[step].len(),
            lengths[step] + payload.len(),
            "payload {step} must add exactly its length"
        );
    }
    assert!(
        with_payloads.messages[0].ends_with(payloads[0]),
        "XX message 1 has no key yet, so its payload is sent in the clear"
    );
    assert!(
        !with_payloads.messages[1]
            .windows(payloads[1].len())
            .any(|window| window == payloads[1]),
        "message 2's payload must be encrypted"
    );
    assert!(
        !with_payloads.messages[2]
            .windows(payloads[2].len())
            .any(|window| window == payloads[2]),
        "message 3's payload must be encrypted"
    );
}

#[test]
fn handshake_enforces_turns_and_lifecycle() {
    let mut alice = initiator(PROLOGUE);
    let mut bob = responder(PROLOGUE);
    let mut wire = [0u8; 512];
    let mut plain = [0u8; 512];

    // The responder must not write message 1, and the initiator must not read it as if
    // it were the peer's turn.
    assert_eq!(bob.write_message(&[], &mut wire), Err(Error::NotYourTurn));
    assert_eq!(alice.read_message(&[], &mut plain), Err(Error::NotYourTurn));

    let n1 = alice.write_message(&[], &mut wire).unwrap();
    // Second write before the peer answered: still not the initiator's turn.
    assert_eq!(alice.write_message(&[], &mut wire), Err(Error::NotYourTurn));
    // Nor can message 1 be replayed to the initiator as if it were message 2: it is
    // read on the right turn but is far too short for `e, ee, s, es`.
    assert_eq!(
        alice.read_message(&wire[..n1], &mut plain),
        Err(Error::UnexpectedMessage)
    );

    bob.read_message(&wire[..n1], &mut plain).unwrap();
    let n2 = bob.write_message(&[], &mut wire).unwrap();
    alice.read_message(&wire[..n2], &mut plain).unwrap();
    let n3 = alice.write_message(&[], &mut wire).unwrap();
    bob.read_message(&wire[..n3], &mut plain).unwrap();

    // The handshake is over: no fourth message in either direction.
    assert_eq!(
        alice.write_message(&[], &mut wire),
        Err(Error::HandshakeComplete)
    );
    assert_eq!(
        bob.read_message(&[], &mut plain),
        Err(Error::HandshakeComplete)
    );
    assert_eq!(
        bob.write_message(&[], &mut wire),
        Err(Error::HandshakeComplete)
    );

    // Both sides can now split into a transport, but only once.
    assert!(alice.into_transport().is_ok());
    assert!(bob.into_transport().is_ok());
}

#[test]
fn transport_is_unavailable_until_the_handshake_finishes() {
    let alice = initiator(PROLOGUE);
    assert!(matches!(
        alice.into_transport(),
        Err(Error::HandshakeIncomplete)
    ));
}

#[test]
fn missing_ephemeral_is_a_typed_error() {
    let mut alice = HandshakeState::new(Role::Initiator, PROLOGUE, [0x31; 32]);
    let mut wire = [0u8; 256];
    assert_eq!(
        alice.write_message(&[], &mut wire),
        Err(Error::MissingEphemeral)
    );
    alice.set_ephemeral([0x32; 32]);
    assert_eq!(alice.write_message(&[], &mut wire), Ok(DH_LEN));
}

#[test]
fn short_messages_are_rejected_and_leave_the_handshake_usable() {
    let mut alice = initiator(PROLOGUE);
    let mut bob = responder(PROLOGUE);
    let mut wire = [0u8; 512];
    let mut plain = [0u8; 512];

    // Message 1 needs the 32-byte `e` token; anything shorter is a typed error.
    for len in 0..DH_LEN {
        assert_eq!(
            bob.read_message(&vec![0xabu8; len], &mut plain),
            Err(Error::UnexpectedMessage),
            "message 1 of {len} bytes cannot carry an X25519 key"
        );
    }

    let n1 = alice.write_message(&[], &mut wire).unwrap();
    bob.read_message(&wire[..n1], &mut plain).unwrap();
    let n2 = bob.write_message(&[], &mut wire).unwrap();
    assert_eq!(n2, 96);

    // Message 2 is `e` + sealed `s` + sealed payload: 64, 95 and 0 bytes cannot be one.
    for len in [0, 40, 64, 95] {
        assert_eq!(
            alice.read_message(&wire[..len], &mut plain),
            Err(Error::UnexpectedMessage),
            "message 2 of {len} bytes is too short"
        );
    }

    // None of those failures moved the handshake: the real message 2 still opens.
    assert_eq!(alice.read_message(&wire[..n2], &mut plain), Ok(0));

    // A message 3 from a *different* session never authenticates. Build the other
    // session up to its message 2 first, then offer it our (fresh) message 3.
    let mut other_initiator = initiator(b"a different prologue");
    let mut other_responder = responder(b"a different prologue");
    let other1 = other_initiator.write_message(&[], &mut wire).unwrap();
    other_responder
        .read_message(&wire[..other1], &mut plain)
        .unwrap();
    other_responder.write_message(&[], &mut wire).unwrap();

    let mut alice2 = initiator(PROLOGUE);
    let mut bob2 = responder(PROLOGUE);
    let a1 = alice2.write_message(&[], &mut wire).unwrap();
    bob2.read_message(&wire[..a1], &mut plain).unwrap();
    let a2 = bob2.write_message(&[], &mut wire).unwrap();
    alice2.read_message(&wire[..a2], &mut plain).unwrap();
    let a3 = alice2.write_message(&[], &mut wire).unwrap();

    assert_eq!(
        other_responder.read_message(&wire[..a3], &mut plain),
        Err(Error::DecryptFailed),
        "message 3 must not authenticate outside its own handshake"
    );
    // ... and the failure left the other handshake at the same step, so its own
    // message 3 would still be accepted.
    assert!(!other_responder.is_finished());
}

#[test]
fn small_buffers_are_typed_errors_not_truncation() {
    // Writing: message 1 needs 32 bytes for `e` before the payload is even considered.
    let mut alice = initiator(PROLOGUE);
    let mut tiny = [0u8; 8];
    assert_eq!(
        alice.write_message(b"payload", &mut tiny),
        Err(Error::BufferTooSmall)
    );

    // Reading: a payload that does not fit the destination buffer.
    let mut alice = initiator(PROLOGUE);
    let mut bob = responder(PROLOGUE);
    let mut wire = [0u8; 256];
    let mut plain = [0u8; 256];
    let n1 = alice.write_message(&[], &mut wire).unwrap();
    bob.read_message(&wire[..n1], &mut plain).unwrap();
    let n2 = bob.write_message(b"hello", &mut wire).unwrap();
    let mut too_small = [0u8; 4];
    assert_eq!(
        alice.read_message(&wire[..n2], &mut too_small),
        Err(Error::BufferTooSmall)
    );
    let mut just_right = [0u8; 5];
    assert_eq!(alice.read_message(&wire[..n2], &mut just_right), Ok(5));
    assert_eq!(&just_right, b"hello");

    // Finish the handshake so the transport can be split.
    let n3 = alice.write_message(&[], &mut wire).unwrap();
    bob.read_message(&wire[..n3], &mut plain).unwrap();

    // Transport: the ciphertext needs plaintext + tag, and a truncated ciphertext is an
    // error rather than a short read.
    let mut transport = bob.into_transport().unwrap();
    let mut sealed = [0u8; 32];
    assert_eq!(
        transport.encrypt(b"too big", &[], &mut sealed[..8]),
        Err(Error::BufferTooSmall)
    );
    let len = transport.encrypt(b"ok", &[], &mut sealed).unwrap();
    let mut opened = [0u8; 32];
    assert_eq!(
        transport.decrypt(&sealed[..TAG_LEN - 1], &[], &mut opened),
        Err(Error::UnexpectedMessage),
        "a ciphertext shorter than its tag is not a message this suite made"
    );
    assert_eq!(
        transport.decrypt(&sealed[..len - 1], &[], &mut opened),
        Err(Error::DecryptFailed),
        "a truncated ciphertext fails authentication"
    );
}

/// Feeds pseudo-random bytes to each handshake step and asserts that the parser either
/// accepts or returns a typed error — it never panics and never reads past the slice.
#[test]
fn random_wire_bytes_never_panic() {
    let mut rng: u64 = 0x5eed_1234_abcd_0001;
    let next = |rng: &mut u64| -> u8 {
        *rng = rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*rng >> 33) as u8
    };

    let mut plain = [0u8; 1024];
    let mut wire = [0u8; 1024];
    for len in 0..=256usize {
        let junk: Vec<u8> = (0..len).map(|_| next(&mut rng)).collect();

        // Step 0: `e` is a raw key, so any 32-byte-or-longer message parses — unless the
        // random key is a low-order point, which must be a typed error.
        let mut bob = responder(PROLOGUE);
        match bob.read_message(&junk, &mut plain) {
            Ok(_) => assert!(len >= DH_LEN),
            Err(error) if len < DH_LEN => assert_eq!(error, Error::UnexpectedMessage),
            Err(error) => assert_eq!(error, Error::DegenerateDh),
        }

        // Step 1 (initiator reads `<e, ee, s, es>`): the sealed `s` cannot authenticate.
        let mut alice = initiator(PROLOGUE);
        assert!(alice.read_message(&junk, &mut plain).is_err());

        // Step 2 (responder reads `-> s, se`): likewise for a message 3.
        let mut bob = responder(PROLOGUE);
        let mut alice = initiator(PROLOGUE);
        let n1 = alice.write_message(&[], &mut wire).unwrap();
        bob.read_message(&wire[..n1], &mut plain).unwrap();
        bob.write_message(&[], &mut wire).unwrap();
        assert!(bob.read_message(&junk, &mut plain).is_err());
    }
}
