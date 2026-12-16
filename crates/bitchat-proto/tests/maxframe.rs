//! The worst-case frame pinned to a number: `bydchat`'s `OUT_BUF`/`FRAME_BUF` are sized from this
//! (issue #37), so a change here must be a deliberate decision, not an accident.

/// The largest frame the wire format can carry: a v2 header with recipient, the longest route
/// the node accepts on rebuild (1 + 7*8 = 57... encoded as count + 7 hops), a signature and a
/// full `MAX_FRAME` (512-byte) payload. `bydchat` sizes `OUT_BUF` to 680 against this 673.
#[test]
fn max_frame_encoded_len_is_673() {
    use bitchat_proto::Flags;
    use bitchat_proto::frame::{Frame, ID_LEN, SIGNATURE_LEN, encode};
    let sender = [0x11u8; ID_LEN];
    let recipient = [0x22u8; ID_LEN];
    let route = [0x33u8; 64];
    let sig = [0x44u8; SIGNATURE_LEN];
    let payload = [0x55u8; 512]; // bitchat_mesh::reassembly::MAX_FRAME
    let f = Frame {
        version: 2,
        kind: 0x25,
        ttl: 7,
        timestamp: u64::MAX,
        flags: Flags::HAS_RECIPIENT | Flags::HAS_ROUTE | Flags::HAS_SIGNATURE,
        sender: &sender,
        recipient: Some(&recipient),
        route: Some(&route),
        payload: &payload,
        signature: Some(&sig),
        consumed: 0,
    };
    assert_eq!(
        f.encoded_len(),
        673,
        "16 hdr + 8 + 8 + 65 route + 64 sig + 512 payload"
    );
    let mut buf = [0u8; 673];
    assert_eq!(encode(&f, &mut buf).unwrap(), 673);
    // One byte short must fail, not truncate.
    let mut small = [0u8; 672];
    assert!(encode(&f, &mut small).is_err());
}
