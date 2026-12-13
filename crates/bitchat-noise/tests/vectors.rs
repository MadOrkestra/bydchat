//! Byte-exact conformance with the official `Noise_XX_25519_ChaChaPoly_SHA256`
//! transcripts.
//!
//! These are the two community vector suites upstream bitchat also tests against:
//! **cacophony** (<https://github.com/haskell-cryptography/cacophony>,
//! `vectors/cacophony.txt`) and **snow** (<https://github.com/mcginty/snow>,
//! `tests/vectors/snow.txt`). The hex below is copied from
//! `permissionlesstech/bitchat`'s `bitchatTests/Noise/NoiseTestVectors.json`, which
//! embeds both; it is reproduced here so this port proves it agrees with the reference
//! transcripts byte for byte rather than only with itself.
//!
//! A pass pins `InitializeSymmetric` (protocol name and prologue), the XX token order,
//! every DH, the ChaChaPoly nonce encoding, the HKDF labels, `Split()` and the
//! directional key assignment: one wrong byte anywhere changes the ciphertexts.

use bitchat_noise::{HandshakeState, Role, TAG_LEN, XX_OVERHEAD};

struct Vector {
    source: &'static str,
    prologue: &'static str,
    initiator_static: &'static str,
    initiator_ephemeral: &'static str,
    responder_static: &'static str,
    responder_ephemeral: &'static str,
    /// Present in the cacophony suite; snow's `XX` entry omits it.
    handshake_hash: Option<&'static str>,
    /// `(payload, ciphertext)` per message in wire order: three handshake messages,
    /// then transport messages starting with responder -> initiator.
    messages: &'static [(&'static str, &'static str)],
}

/// `Noise_XX_25519_ChaChaPoly_SHA256` from the cacophony suite: 3 transport
/// messages after the 3-message handshake, with `handshake_hash`.
const CACOPHONY: Vector = Vector {
    source: "cacophony",
    prologue: "4a6f686e2047616c74",
    initiator_static: "e61ef9919cde45dd5f82166404bd08e38bceb5dfdfded0a34c8df7ed542214d1",
    initiator_ephemeral: "893e28b9dc6ca8d611ab664754b8ceb7bac5117349a4439a6b0569da977c464a",
    responder_static: "4a3acbfdb163dec651dfa3194dece676d437029c62a408b4c5ea9114246e4893",
    responder_ephemeral: "bbdb4cdbd309f1a1f2e1456967fe288cadd6f712d65dc7b7793d5e63da6b375b",
    handshake_hash: Some("c8e5f64e846193be2a834104c2a009868d6c9f3bd3c186299888b488b2f1f58e"),
    messages: &[
        (
            "4c756477696720766f6e204d69736573",
            "ca35def5ae56cec33dc2036731ab14896bc4c75dbb07a61f879f8e3afa4c79444c756477696720766f6e204d69736573",
        ),
        (
            "4d757272617920526f746862617264",
            "95ebc60d2b1fa672c1f46a8aa265ef51bfe38e7ccb39ec5be34069f14480884381cbad1f276e038c48378ffce2b65285e08d6b68aaa3629a5a8639392490e5b9bd5269c2f1e4f488ed8831161f19b7815528f8982ffe09be9b5c412f8a0db50f8814c7194e83f23dbd8d162c9326ad",
        ),
        (
            "462e20412e20486179656b",
            "c7195ffacac1307ff99046f219750fc47693e23c3cb08b89c2af808b444850a80ae475b9df0f169ae80a89be0865b57f58c9fea0d4ec82a286427402f113e4b6ae769a1d95941d49b25030",
        ),
        (
            "4361726c204d656e676572",
            "96763ed773f8e47bb3712f0e29b3060ffc956ffc146cee53d5e1df",
        ),
        (
            "4a65616e2d426170746973746520536179",
            "3e40f15f6f3a46ae446b253bf8b1d9ffb6ed9b174d272328ff91a7e2e5c79c07f5",
        ),
        (
            "457567656e2042f6686d20766f6e2042617765726b",
            "eb3f3515110702e047a6c9da4478b6ead94873c11c0f2d710ddb3f09fce024b3a58502ae3f",
        ),
    ],
};

/// `Noise_XX_25519_ChaChaPoly_SHA256` from the snow suite: 2 transport
/// messages after the 3-message handshake, without a published `handshake_hash`.
const SNOW: Vector = Vector {
    source: "snow",
    prologue: "5468657265206973206e6f20726967687420616e642077726f6e672e2054686572652773206f6e6c792066756e20616e6420626f72696e672e",
    initiator_static: "7dec208517a3b81a2861d7a71266d5d6dc944c5a8816634a86fe63198a0148ee",
    initiator_ephemeral: "a32daf21e93c0131495ce1d903181fde81cc46937daaeb990bae7c992709421e",
    responder_static: "4d0aed5098e3b4ef20357e9f686ce66204c792b358da2e475017d6c485304881",
    responder_ephemeral: "4eece0f195d026db035ff987597c429d3ad3bcc2944df37d649528951b2a27c5",
    handshake_hash: None,
    messages: &[
        (
            "d03c489139e645d0711a3c9e810d776b46a84912463fafa87b884eebf242dc34",
            "f9fa868ba97ab8a2686deccfaad5a484ee10a5bb85e3d1dce015a84797f92818d03c489139e645d0711a3c9e810d776b46a84912463fafa87b884eebf242dc34",
        ),
        (
            "d8190a92f7dc0c93dbea9118ba8055751fb7c6590c416ffbd419964132b99a85",
            "8c4e6fdb7d09d501a86f7eca5c234522751706ed409182c05cdf5f827d4dae47b81c6c5f43b025692c24391eefee725c17d8cb0fbe3e4abb8aedf42c4fd2592d4ea48ac08989d6ae8b4adae08b2c34087c808c7aa55a63c02b0fab9e930612336bd43eaea04d3c670a0a146691aa9cc9d357872320dc735dbc48580cffb553db",
        ),
        (
            "77891b19dcb92ef7c055b672c4a5aa7fdf1c84146b8b303459022729473ce254",
            "933ca6b5ed60df3df66121f0ab49a09e49efa45c613a86a3cecbf4c535cef2f83f72b42837b18e3572f2fdc2b74c331e2368a545cef54bdca081678ab0e9dd5348122459e0c034c851984d88ce610963d43cde6cfe73a67fbd5a63e8bfca96d0",
        ),
        (
            "d7efdf988072881941db045a42882433817555128fbf5663e56081712ec7d212",
            "54ef0ff0629e1aaa7685a2806ab111cba76b52331f2642276736f415868eacb69ab2577f3bda0cbf72f879685f6ed25f",
        ),
        (
            "dd7bf01a588bafb52c6cfba952e5d8fe35cc2b3f92b4730ae2474615157345ce",
            "356be70f110306d5c699bb834bb9d58d909e325924dfbec972e406e6f294dc63e1daebefe8a62a334facc8048ab4ad66",
        ),
    ],
};

fn hex(text: &str) -> Vec<u8> {
    let cleaned: Vec<u8> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    assert_eq!(cleaned.len() % 2, 0, "odd hex length");
    cleaned
        .chunks(2)
        .map(|pair| {
            let pair = core::str::from_utf8(pair).expect("ascii hex");
            u8::from_str_radix(pair, 16).expect("hex digit")
        })
        .collect()
}

fn key(text: &str) -> [u8; 32] {
    hex(text).try_into().expect("32-byte key")
}

fn run(vector: &Vector) {
    let prologue = hex(vector.prologue);
    let mut initiator =
        HandshakeState::new(Role::Initiator, &prologue, key(vector.initiator_static));
    initiator.set_ephemeral(key(vector.initiator_ephemeral));
    let mut responder =
        HandshakeState::new(Role::Responder, &prologue, key(vector.responder_static));
    responder.set_ephemeral(key(vector.responder_ephemeral));

    let mut wire = [0u8; 512];
    let mut plain = [0u8; 512];

    // The three XX messages, byte for byte.
    for (step, (payload, ciphertext)) in vector.messages[..3].iter().enumerate() {
        let payload = hex(payload);
        let expected = hex(ciphertext);
        assert_eq!(
            expected.len(),
            XX_OVERHEAD[step] + payload.len(),
            "{}: message {} length does not match the XX arithmetic",
            vector.source,
            step + 1,
        );

        let (sender, receiver) = if step % 2 == 0 {
            (&mut initiator, &mut responder)
        } else {
            (&mut responder, &mut initiator)
        };
        let len = sender.write_message(&payload, &mut wire).expect("write");
        assert_eq!(
            &wire[..len],
            expected.as_slice(),
            "{}: message {} ciphertext differs",
            vector.source,
            step + 1,
        );
        let got = receiver
            .read_message(&wire[..len], &mut plain)
            .expect("read");
        assert_eq!(&plain[..got], payload.as_slice());
    }

    // The transcript hash commits to everything above.
    assert_eq!(initiator.handshake_hash(), responder.handshake_hash());
    if let Some(expected) = vector.handshake_hash {
        assert_eq!(
            initiator.handshake_hash().as_slice(),
            hex(expected).as_slice(),
            "{}: handshake hash differs",
            vector.source,
        );
    }

    // Split() and the transport messages. The responder sends the first one because the
    // initiator wrote the last handshake message.
    let mut initiator = initiator.into_transport().expect("transport");
    let mut responder = responder.into_transport().expect("transport");
    assert_eq!(initiator.send_key(), responder.recv_key());
    assert_ne!(initiator.send_key(), initiator.recv_key());

    for (index, (payload, ciphertext)) in vector.messages[3..].iter().enumerate() {
        let payload = hex(payload);
        let expected = hex(ciphertext);
        assert_eq!(expected.len(), payload.len() + TAG_LEN);

        let (sender, receiver) = if index % 2 == 0 {
            (&mut responder, &mut initiator)
        } else {
            (&mut initiator, &mut responder)
        };
        let len = sender.encrypt(&payload, &[], &mut wire).expect("encrypt");
        assert_eq!(
            &wire[..len],
            expected.as_slice(),
            "{}: transport message {} ciphertext differs",
            vector.source,
            index + 1,
        );
        let got = receiver
            .decrypt(&wire[..len], &[], &mut plain)
            .expect("decrypt");
        assert_eq!(&plain[..got], payload.as_slice());
    }
}

#[test]
fn cacophony_xx_vector_matches_byte_for_byte() {
    run(&CACOPHONY);
}

#[test]
fn snow_xx_vector_matches_byte_for_byte() {
    run(&SNOW);
}

/// Run only the three XX handshake messages of `vector`, returning both states.
fn handshake_only(vector: &Vector) -> (HandshakeState, HandshakeState) {
    let prologue = hex(vector.prologue);
    let mut initiator =
        HandshakeState::new(Role::Initiator, &prologue, key(vector.initiator_static));
    initiator.set_ephemeral(key(vector.initiator_ephemeral));
    let mut responder =
        HandshakeState::new(Role::Responder, &prologue, key(vector.responder_static));
    responder.set_ephemeral(key(vector.responder_ephemeral));

    let mut wire = [0u8; 512];
    let mut plain = [0u8; 512];
    for (step, (payload, _)) in vector.messages[..3].iter().enumerate() {
        let payload = hex(payload);
        let (sender, receiver) = if step % 2 == 0 {
            (&mut initiator, &mut responder)
        } else {
            (&mut responder, &mut initiator)
        };
        let len = sender.write_message(&payload, &mut wire).expect("write");
        receiver
            .read_message(&wire[..len], &mut plain)
            .expect("read");
    }
    (initiator, responder)
}

/// bitchat's transport is the spec transport with a 4-byte big-endian nonce prefix:
/// same keys, same AEAD, same empty AD — only the framing differs. Proved against the
/// official cacophony transcript: for every transport message of the vector, the
/// bitchat-mode message must be `BE32(nonce) ++ <the vector's ciphertext>`, and the
/// peer's bitchat transport must open it. (A stock app builds its ciphers with
/// `useExtractedNonce: true`; upstream `NoiseProtocol.swift` at `669d5ea1`.)
#[test]
fn bitchat_transport_is_the_vector_ciphertext_with_a_nonce_prefix() {
    let (initiator, responder) = handshake_only(&CACOPHONY);
    let mut initiator = initiator.into_transport_bitchat().expect("transport");
    let mut responder = responder.into_transport_bitchat().expect("transport");

    let mut wire = [0u8; 512];
    let mut plain = [0u8; 512];
    for (index, (payload, ciphertext)) in CACOPHONY.messages[3..].iter().enumerate() {
        let payload = hex(payload);
        let expected = hex(ciphertext);
        let (sender, receiver) = if index % 2 == 0 {
            (&mut responder, &mut initiator)
        } else {
            (&mut initiator, &mut responder)
        };
        let nonce = (index / 2) as u32;
        let len = sender.encrypt(&payload, &[], &mut wire).expect("encrypt");
        assert_eq!(len, expected.len() + 4);
        assert_eq!(&wire[..4], &nonce.to_be_bytes(), "nonce prefix");
        assert_eq!(
            &wire[4..len],
            expected.as_slice(),
            "bitchat body must equal the spec ciphertext"
        );
        let got = receiver
            .decrypt(&wire[..len], &[], &mut plain)
            .expect("bitchat decrypt");
        assert_eq!(&plain[..got], payload.as_slice());
    }
}
