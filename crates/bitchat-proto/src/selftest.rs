//! The board self-test: a vector subset replayed in one function so the *same* code can
//! run in a host test and on the ESP32.
//!
//! Why this exists rather than "the host tests are enough": the host is `std` on a 64-bit
//! little-endian CPU, the board is `no_std` on a 32-bit Xtensa. `u64` arithmetic, shifts,
//! big-endian `u16` fields and `usize` width are exactly what a host test cannot prove on
//! the target's behalf. Keeping the cases here (gated behind the `selftest` feature, which
//! only pulls in about 2 KB of constants) means the bytes checked on the board are the
//! bytes checked on the host — a typo in one place fails both, not just the one somebody
//! remembered to run.
//!
//! The vectors are copied from `tests/data/wire-format-test-vectors.json`; `tests/selftest.rs`
//! keeps them honest by running every case on the host.

/// What went wrong: the first differing byte, and what each side had there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Failure {
    pub offset: usize,
    pub got: u8,
    pub want: u8,
}

impl Failure {
    const fn new(offset: usize, got: u8, want: u8) -> Self {
        Self { offset, got, want }
    }
}

/// One case: a name and the check itself.
pub struct Case {
    pub name: &'static str,
    pub check: fn() -> Result<(), Failure>,
}

/// Run every case, calling `report` once per case with its name and outcome.
///
/// Returns `(passed, total)`. No allocation: the caller decides how to print, which keeps
/// this usable from `no_std` firmware and from a host test alike.
pub fn run(mut report: impl FnMut(&'static str, Result<(), Failure>)) -> (u32, u32) {
    let mut passed = 0;
    for case in CASES {
        let outcome = (case.check)();
        if outcome.is_ok() {
            passed += 1;
        }
        report(case.name, outcome);
    }
    (passed, CASES.len() as u32)
}

// --- Vendored vector subset -------------------------------------------------

/// `binaryProtocol.frames[0]` — v1 public message, `"hello mesh"`, ttl 7.
const FRAME_V1_PUBLIC: &str = "0102070000019ad20f280000000a112233445566778868656c6c6f206d657368";

/// `announcementPacket.cases[1]` — full announce with neighbours, capabilities, geohash.
const ANNOUNCE_FULL: &str = "0105616c6963650220a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b\
6b7b8b9babbbcbdbebf03202152f8d19b791d24453242e15f2eab6cb7cffa7b6a5ed30097960e06\
9881db120410aa01020304050607bb010203040506070502800306057534707275";
const ANNOUNCE_NOISE_KEY: &str = "a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebf";
const ANNOUNCE_SIGNING_KEY: &str =
    "2152f8d19b791d24453242e15f2eab6cb7cffa7b6a5ed30097960e069881db12";

/// `peerID.publicKeyHex` and `peerID.shortPeerID`.
const NOISE_PUBLIC_KEY: &str = "a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebf";
const NOISE_PEER_ID: &str = "00e988677eecf94c";

/// `fragmentation`: the whole inner frame, its ID, and the first fragment's header.
const FRAGMENT_INNER_FRAME: &str = "0102050000019ad20f28000000801122334455667788\
6b43fc37730dbd2bc289426b306a1059fe6f3fcfbf56cc201cc698a223103fc1\
a7683b420627a0e47bbf6367ab84830f3ea8769cc9f7e6b0327e775665ca3f0b7ffa9c5dbe2bd2d5\
36dcdb9ea8190f69b6394261ed26d4bd30f4b37dcca5ae307fb5429a2f47343b0e59\
d65b3870036c0926dfff3997079771e260c59e7bdca6";
const FRAGMENT_ID: &str = "0102030405060708";
const FRAGMENT_FIRST_HEADER: &str = "01020304050607080000000302";

/// RFC 8032 §7.1 TEST 1 seed, its public key, and a 64-byte signature over
/// [`ED25519_MESSAGE`] produced by **OpenSSL 3.5.10** (an implementation other than the
/// one under test). The board run of this case is the only proof that the curve arithmetic
/// works on Xtensa at all.
const ED25519_SEED: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
const ED25519_PUBLIC: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
const ED25519_MESSAGE: &[u8] = b"bitchat-cyd ed25519 vector";
const ED25519_SIGNATURE: &str = "4547e46a44cc84963957b03d41274013e20057ff1500252675a54b86edb87a79\
519dd1a750b35bacd61a0930d18c038c82cf2c95e8b5fbfc8f97639dd7aa0b0d";

/// `privateMessagePacket.encodedHex` — message ID plus `"hello from bitchat"`.
const PRIVATE_MESSAGE: &str =
    "000c6d73672d7665632d30303031011268656c6c6f2066726f6d2062697463686174";

/// `filePacket.encodedHex` — `photo.jpg`, `image/jpeg`, 16 bytes of JPEG header.
const FILE_PACKET: &str = "01000970686f746f2e6a70670200040000001003000a696d6167652f6a706567\
0400000010ffd8ffe000104a464946000101000001";

/// `authenticatedPeerStatePacket.encodedHex` — capabilities 896 and a 32-byte key.
const PEER_STATE: &str =
    "010102800302202152f8d19b791d24453242e15f2eab6cb7cffa7b6a5ed30097960e069881db12";

/// `noisePayload.cases[4]` (authenticated peer state) — the envelope case.
const INNER_PEER_STATE: &str =
    "21010102800302202152f8d19b791d24453242e15f2eab6cb7cffa7b6a5ed30097960e069881db12";

/// `noisePayload.legacyPrivateFileAliasHex`.
const INNER_ALIAS: &str = "09deadbeef";

/// `wirePayloadInterop.cases[0]`: a frame as it arrived, and the bytes its author signed.
const FOREIGN_WIRE_FRAME: &str = "0102050000019ad20f2800060103112233445566778800fc01fc0003ff746865\
206d657368206973207570206e65617220746865206e6f72746820676174653b\
2072656c61792072756e6e696e6720616c6c206576656e696e672e2074686520\
6d657368206973207570206e65617220746865206e6f72746820676174653b20\
72656c61792072756e6e696e6720616c6c206576656e696e672e20746865206d\
657368206973207570206e65617220746865206e6f72746820676174653b2072\
656c61792072756e6e696e6720616c6c206576656e696e672e20746865206d65\
7368206973207570206e65617220746865206e6f72746820676174653b207265\
6c61792072756e6e696e6720616c6c206576656e696e672e20ec11a4867cf7ac\
ff2923ae3c9edc2c20c83fe2ed3573df5617fab414004a8890677284569070a8\
61411c07f46a03e9bcbc5115cf73569bb19683a6b74822bf08";
const FOREIGN_SIGNING_PREIMAGE: &str = "0102000000019ad20f2800040103112233445566778800fc01fc0003ff746865\
206d657368206973207570206e65617220746865206e6f72746820676174653b\
2072656c61792072756e6e696e6720616c6c206576656e696e672e2074686520\
6d657368206973207570206e65617220746865206e6f72746820676174653b20\
72656c61792072756e6e696e6720616c6c206576656e696e672e20746865206d\
657368206973207570206e65617220746865206e6f72746820676174653b2072\
656c61792072756e6e696e6720616c6c206576656e696e672e20746865206d65\
7368206973207570206e65617220746865206e6f72746820676174653b207265\
6c61792072756e6e696e6720616c6c206576656e696e672e20e7e7e7e7e7e7e7\
e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7\
e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7\
e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7\
e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7\
e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7\
e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7\
e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7";

pub const CASES: &[Case] = &[
    Case {
        name: "frame_v1_public_round_trip",
        check: frame_v1_public_round_trip,
    },
    Case {
        name: "announce_full_round_trip",
        check: announce_full_round_trip,
    },
    Case {
        name: "peer_id_sha256",
        check: peer_id_sha256,
    },
    Case {
        name: "fragment_split_and_reassemble",
        check: fragment_split_and_reassemble,
    },
    Case {
        name: "private_message_round_trip",
        check: private_message_round_trip,
    },
    Case {
        name: "file_packet_round_trip",
        check: file_packet_round_trip,
    },
    Case {
        name: "peer_state_round_trip",
        check: peer_state_round_trip,
    },
    Case {
        name: "inner_envelope_and_alias",
        check: inner_envelope_and_alias,
    },
    Case {
        name: "capabilities_minimal_le",
        check: capabilities_minimal_le,
    },
    Case {
        name: "signing_preimage_foreign_frame",
        check: signing_preimage_foreign_frame,
    },
    Case {
        name: "ed25519_sign_and_verify",
        check: ed25519_sign_and_verify,
    },
];

// --- Helpers ----------------------------------------------------------------

/// Decode `hex` into `out`; returns the number of bytes written.
fn hex_decode(hex: &str, out: &mut [u8]) -> Option<usize> {
    let bytes = hex.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut written = 0;
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_digit(bytes[i])?;
        let lo = hex_digit(bytes[i + 1])?;
        if written >= out.len() {
            return None;
        }
        out[written] = (hi << 4) | lo;
        written += 1;
        i += 2;
    }
    Some(written)
}

const fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Compare byte slices, reporting the first difference instead of a bare `false`.
fn same(got: &[u8], want: &[u8]) -> Result<(), Failure> {
    for (i, (a, b)) in got.iter().zip(want.iter()).enumerate() {
        if a != b {
            return Err(Failure::new(i, *a, *b));
        }
    }
    if got.len() != want.len() {
        let at = if got.len() < want.len() {
            got.len()
        } else {
            want.len()
        };
        let got_byte = if at < got.len() { got[at] } else { 0 };
        let want_byte = if at < want.len() { want[at] } else { 0 };
        return Err(Failure::new(at, got_byte, want_byte));
    }
    Ok(())
}

/// Decode a hex string into a fixed 32-byte key.
fn key32(hex: &str) -> Option<[u8; 32]> {
    let mut key = [0u8; 32];
    let n = hex_decode(hex, &mut key)?;
    (n == 32).then_some(key)
}

// --- Cases ------------------------------------------------------------------

fn frame_v1_public_round_trip() -> Result<(), Failure> {
    let mut buf = [0u8; 128];
    let mut out = [0u8; 128];
    let n = hex_decode(FRAME_V1_PUBLIC, &mut buf).ok_or(Failure::new(0, 0, 0))?;
    let frame = crate::decode(&buf[..n]).map_err(|_| Failure::new(0, 0xFF, 0))?;
    if frame.version != 1 {
        return Err(Failure::new(0, frame.version, 1));
    }
    if frame.kind != 0x02 {
        return Err(Failure::new(1, frame.kind, 0x02));
    }
    if frame.ttl != 7 {
        return Err(Failure::new(2, frame.ttl, 7));
    }
    if frame.timestamp != 1_764_460_800_000 {
        return Err(Failure::new(3, frame.timestamp as u8, 0));
    }
    if frame.sender != [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88] {
        return Err(Failure::new(14, frame.sender[0], 0x11));
    }
    if frame.payload != b"hello mesh" {
        return Err(Failure::new(
            22,
            frame.payload.first().copied().unwrap_or(0),
            b'h',
        ));
    }
    let written = crate::encode(&frame, &mut out).map_err(|_| Failure::new(0, 0xFE, 0))?;
    same(&out[..written], &buf[..n])
}

fn announce_full_round_trip() -> Result<(), Failure> {
    let mut buf = [0u8; 160];
    let mut out = [0u8; 160];
    let n = hex_decode(ANNOUNCE_FULL, &mut buf).ok_or(Failure::new(0, 0, 0))?;
    let noise_key = key32(ANNOUNCE_NOISE_KEY).ok_or(Failure::new(0, 0, 0))?;
    let signing_key = key32(ANNOUNCE_SIGNING_KEY).ok_or(Failure::new(0, 0, 0))?;
    let neighbors = [
        0xaa, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0xbb, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06,
        0x07,
    ];

    let announce = crate::tlv::Announce {
        nickname: Some(&b"alice"[..]),
        noise_key: Some(&noise_key),
        signing_key: Some(&signing_key),
        direct_neighbors: Some(&neighbors),
        capabilities: Some(896),
        bridge_geohash: Some(&b"u4pru"[..]),
    };
    let written = announce
        .encode(&mut out)
        .map_err(|_| Failure::new(0, 0xFD, 0))?;
    same(&out[..written], &buf[..n])?;

    let parsed = crate::tlv::Announce::parse(&buf[..n]).map_err(|_| Failure::new(0, 0xFC, 0))?;
    if parsed.capabilities != Some(896) {
        return Err(Failure::new(
            0,
            parsed.capabilities.unwrap_or(0) as u8,
            0x80,
        ));
    }
    if parsed.bridge_geohash != Some(&b"u4pru"[..]) {
        return Err(Failure::new(0, 0xFB, 0));
    }
    Ok(())
}

fn peer_id_sha256() -> Result<(), Failure> {
    let key = key32(NOISE_PUBLIC_KEY).ok_or(Failure::new(0, 0, 0))?;
    let mut want = [0u8; 8];
    let n = hex_decode(NOISE_PEER_ID, &mut want).ok_or(Failure::new(0, 0, 0))?;
    same(&crate::peer_id::peer_id(&key), &want[..n])
}

fn fragment_split_and_reassemble() -> Result<(), Failure> {
    let mut buf = [0u8; 160];
    let mut out = [0u8; 16];
    let n = hex_decode(FRAGMENT_INNER_FRAME, &mut buf).ok_or(Failure::new(0, 0, 0))?;
    let mut id = [0u8; 8];
    hex_decode(FRAGMENT_ID, &mut id).ok_or(Failure::new(0, 0, 0))?;
    let want_header = hex_decode(FRAGMENT_FIRST_HEADER, &mut out).ok_or(Failure::new(0, 0, 0))?;

    let mut pieces = [[0u8; crate::fragment::FRAGMENT_HEADER_LEN + 64]; 3];
    let mut lens = [0usize; 3];
    let total = crate::fragment::split(&buf[..n], 64, |index, total, chunk| {
        let written =
            crate::fragment::write(&mut pieces[index as usize], &id, index, total, 2, chunk)?;
        lens[index as usize] = written;
        Ok(())
    })
    .map_err(|_| Failure::new(0, 0, 0))?;

    if total != 3 {
        return Err(Failure::new(0, total as u8, 3));
    }
    if lens.contains(&0) {
        return Err(Failure::new(1, 0, 1));
    }
    same(&pieces[0][..want_header], &out[..want_header])?;

    // Reassembling in index order has to give the original frame back, byte for byte.
    let mut rebuilt = [0u8; 160];
    let mut offset = 0;
    for i in 0..3 {
        let parsed =
            crate::fragment::parse(&pieces[i][..lens[i]]).map_err(|_| Failure::new(i, 0, 0))?;
        if parsed.index as usize != i {
            return Err(Failure::new(i, parsed.index as u8, i as u8));
        }
        if parsed.total != 3 {
            return Err(Failure::new(i, parsed.total as u8, 3));
        }
        rebuilt[offset..offset + parsed.chunk.len()].copy_from_slice(parsed.chunk);
        offset += parsed.chunk.len();
    }
    same(&rebuilt[..offset], &buf[..n])
}

fn private_message_round_trip() -> Result<(), Failure> {
    let mut buf = [0u8; 128];
    let mut out = [0u8; 128];
    let n = hex_decode(PRIVATE_MESSAGE, &mut buf).ok_or(Failure::new(0, 0, 0))?;
    let message = crate::private_message::PrivateMessage::parse(&buf[..n])
        .map_err(|_| Failure::new(0, 0xFB, 0))?;
    if message.message_id != b"msg-vec-0001" {
        return Err(Failure::new(
            2,
            message.message_id.first().copied().unwrap_or(0),
            b'm',
        ));
    }
    if message.content != b"hello from bitchat" {
        return Err(Failure::new(
            16,
            message.content.first().copied().unwrap_or(0),
            b'h',
        ));
    }
    let written = message
        .encode(&mut out)
        .map_err(|_| Failure::new(0, 0xFB, 0))?;
    same(&out[..written], &buf[..n])
}

fn file_packet_round_trip() -> Result<(), Failure> {
    let mut buf = [0u8; 128];
    let mut out = [0u8; 128];
    let n = hex_decode(FILE_PACKET, &mut buf).ok_or(Failure::new(0, 0, 0))?;
    let packet = crate::file::FilePacket::parse(&buf[..n]).map_err(|_| Failure::new(0, 0xFA, 0))?;
    if packet.file_name != Some(&b"photo.jpg"[..]) {
        return Err(Failure::new(
            3,
            packet.file_name.map_or(0, |name| name[0]),
            b'p',
        ));
    }
    if packet.mime_type != Some(&b"image/jpeg"[..]) {
        return Err(Failure::new(0, 0xFA, 0));
    }
    if packet.file_size != Some(16) {
        return Err(Failure::new(1, packet.file_size.unwrap_or(0) as u8, 16));
    }
    if packet.content_len != 16 {
        return Err(Failure::new(2, packet.content_len as u8, 16));
    }

    let mut content = [0u8; 32];
    let mut offset = 0;
    for chunk in crate::file::FilePacket::chunks(&buf[..n]) {
        content[offset..offset + chunk.len()].copy_from_slice(chunk);
        offset += chunk.len();
    }
    if offset != 16 {
        return Err(Failure::new(3, offset as u8, 16));
    }
    let written = packet
        .encode(&content[..offset], &mut out)
        .map_err(|_| Failure::new(0, 0xFA, 0))?;
    same(&out[..written], &buf[..n])
}

fn peer_state_round_trip() -> Result<(), Failure> {
    let mut buf = [0u8; 64];
    let mut out = [0u8; 64];
    let n = hex_decode(PEER_STATE, &mut buf).ok_or(Failure::new(0, 0, 0))?;
    let state =
        crate::peer_state::PeerState::parse(&buf[..n]).map_err(|_| Failure::new(0, 0xF9, 0))?;
    if state.capabilities != 896 {
        return Err(Failure::new(0, state.capabilities as u8, 0x80));
    }
    if state.signing_key.len() != 32 {
        return Err(Failure::new(0, state.signing_key.len() as u8, 32));
    }
    let written = state
        .encode(&mut out)
        .map_err(|_| Failure::new(0, 0xF9, 0))?;
    same(&out[..written], &buf[..n])
}

fn inner_envelope_and_alias() -> Result<(), Failure> {
    let mut buf = [0u8; 64];
    let mut out = [0u8; 64];
    let n = hex_decode(INNER_PEER_STATE, &mut buf).ok_or(Failure::new(0, 0, 0))?;
    let parsed = crate::inner::Inner::parse(&buf[..n]).map_err(|_| Failure::new(0, 0, 0))?;
    if parsed.kind != crate::inner::TYPE_AUTHENTICATED_PEER_STATE {
        return Err(Failure::new(
            0,
            parsed.kind,
            crate::inner::TYPE_AUTHENTICATED_PEER_STATE,
        ));
    }
    let written = parsed
        .encode(&mut out)
        .map_err(|_| Failure::new(0, 0xF8, 0))?;
    same(&out[..written], &buf[..n])?;

    // The prerelease file alias must be recognised as a private file but re-emitted with
    // the byte it arrived with, or a relay would silently rewrite other peers' packets.
    let mut alias = [0u8; 8];
    let alias_len = hex_decode(INNER_ALIAS, &mut alias).ok_or(Failure::new(0, 0, 0))?;
    let parsed =
        crate::inner::Inner::parse(&alias[..alias_len]).map_err(|_| Failure::new(0, 0, 0))?;
    if parsed.kind != crate::inner::TYPE_PRIVATE_FILE {
        return Err(Failure::new(
            0,
            parsed.kind,
            crate::inner::TYPE_PRIVATE_FILE,
        ));
    }
    if parsed.wire_kind != crate::inner::TYPE_PRERELEASE_PRIVATE_FILE {
        return Err(Failure::new(
            0,
            parsed.wire_kind,
            crate::inner::TYPE_PRERELEASE_PRIVATE_FILE,
        ));
    }
    let written = parsed
        .encode(&mut out)
        .map_err(|_| Failure::new(0, 0xF8, 0))?;
    same(&out[..written], &alias[..alias_len])
}

fn capabilities_minimal_le() -> Result<(), Failure> {
    let mut bytes = [0u8; 8];
    let len = crate::tlv::encode_capabilities(896, &mut bytes);
    same(&bytes[..len], &[0x80, 0x03])?;
    if crate::tlv::decode_capabilities(&bytes[..len]) != 896 {
        return Err(Failure::new(0, len as u8, 2));
    }
    let len = crate::tlv::encode_capabilities(256, &mut bytes);
    same(&bytes[..len], &[0x00, 0x01])?;
    let len = crate::tlv::encode_capabilities(0, &mut bytes);
    same(&bytes[..len], &[0x00])
}

/// The one case that exercises a `u64` timestamp, the flag mask, the signing-bucket padding
/// and "payload as received" together — and the one whose bug would surface as an
/// unexplained "signature invalid" from a real peer rather than as a failed test.
fn signing_preimage_foreign_frame() -> Result<(), Failure> {
    let mut buf = [0u8; 512];
    let mut out = [0u8; crate::signing::MAX_PREIMAGE_LEN];
    let mut want = [0u8; crate::signing::MAX_PREIMAGE_LEN];

    let wire_len = hex_decode(FOREIGN_WIRE_FRAME, &mut buf).ok_or(Failure::new(0, 0, 0))?;
    let want_len = hex_decode(FOREIGN_SIGNING_PREIMAGE, &mut want).ok_or(Failure::new(0, 0, 0))?;

    let frame = crate::decode(&buf[..wire_len]).map_err(|_| Failure::new(0, 0xF7, 0))?;
    if !frame.is_compressed() {
        return Err(Failure::new(11, frame.flags, 0x04));
    }
    if frame.timestamp != 1_764_460_800_000 {
        return Err(Failure::new(3, frame.timestamp as u8, 0));
    }
    let written =
        crate::signing::preimage(&frame, &mut out).map_err(|_| Failure::new(0, 0xF7, 0))?;
    same(&out[..written], &want[..want_len])
}

/// Ed25519 on the target: the RFC seed must produce the published public key, the
/// deterministic signature must match an OpenSSL-produced one, and a frame signed here must
/// verify after a round trip through the wire encoder.
///
/// Everything is computed on the board, so a wrong `u64`/`usize` width or a broken
/// endianness assumption in the curve code shows up here and nowhere else.
fn ed25519_sign_and_verify() -> Result<(), Failure> {
    use crate::ed25519::{KeyPair, with_signature};
    use crate::frame::{self, Frame};
    use crate::signing;

    let fail = |offset: usize| Failure::new(offset, 0xEE, 0x00);

    let seed = key32(ED25519_SEED).ok_or_else(|| fail(0))?;
    let keys = KeyPair::from_seed(&seed);

    let public = keys.public_key().as_bytes();
    same(&public, &key32(ED25519_PUBLIC).ok_or_else(|| fail(1))?)?;

    let mut signature = [0u8; 64];
    let n = hex_decode(ED25519_SIGNATURE, &mut signature).ok_or_else(|| fail(2))?;
    if n != 64 {
        return Err(fail(3));
    }

    // Deterministic signing: the same bytes OpenSSL produced.
    same(&keys.sign(ED25519_MESSAGE), &signature)?;

    // Verification of the foreign signature.
    keys.public_key()
        .verify(ED25519_MESSAGE, &signature)
        .map_err(|_| fail(4))?;

    // A tampered message must not verify.
    if keys
        .public_key()
        .verify(b"bitchat-cyd ed25519 vectoR", &signature)
        .is_ok()
    {
        return Err(fail(5));
    }

    // Frame level: sign the preimage, encode, decode, verify.
    let sender = [0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
    let payload = [0xABu8; 40];
    let unsigned = Frame {
        version: 1,
        kind: 0x02,
        ttl: 5,
        timestamp: 1_764_460_800_000,
        flags: 0,
        sender: &sender,
        recipient: None,
        route: None,
        payload: &payload,
        signature: None,
        consumed: 0,
    };

    let mut scratch = [0u8; signing::MAX_PREIMAGE_LEN];
    let frame_signature = keys
        .sign_frame(&unsigned, &mut scratch)
        .map_err(|_| fail(6))?;
    let wire = with_signature(&unsigned, &frame_signature);

    let mut buf = [0u8; 256];
    let len = frame::encode(&wire, &mut buf).map_err(|_| fail(7))?;
    if len != 14 + 8 + 40 + 64 {
        return Err(fail(8));
    }
    let received = frame::decode(&buf[..len]).map_err(|_| fail(9))?;

    // One scratch: verification rebuilds the legacy preimage into the same buffer.
    let mut scratch = [0u8; signing::MAX_PREIMAGE_LEN];
    keys.public_key()
        .verify_frame(&received, &mut scratch)
        .map_err(|_| fail(10))?;

    // A relay decrements the TTL; the author's signature must survive that.
    let relayed = Frame { ttl: 3, ..received };
    keys.public_key()
        .verify_frame(&relayed, &mut scratch)
        .map_err(|_| fail(11))?;

    Ok(())
}
