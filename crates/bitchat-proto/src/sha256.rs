//! The one SHA-256 entry point for the whole firmware.
//!
//! Every crate that needs a hash (`peer_id`, the mesh dedup tag, `public::Digest`, the
//! Noise HKDF) calls [`sha256`] / [`sha256_parts`] here instead of naming `sha2` directly,
//! so the implementation can be swapped per build:
//!
//! - **default (host tests, and any build without the feature):** the pure-Rust `sha2`
//!   crate. This is the path the upstream vectors pin.
//! - **`hw-sha` (firmware only):** the classic ESP32's hardware SHA-256 accelerator via
//!   esp-hal, serialised with a critical section (the ESP32 accelerator supports exactly
//!   one concurrent context; a second one would silently fall back to software inside
//!   esp-hal, which would keep `sha2` linked and defeat the point — see issue #35).
//!
//! The firmware calls [`init_hw`] once at boot with the `SHA` peripheral and then runs a
//! known-answer self-test against the published NIST vector before the radio is up.
//! With `hw-sha` on, `sha2` is not referenced anywhere in the workspace, so its code
//! (≈13 KB of `compress256`) is not linked into the image.

#[cfg(not(feature = "hw-sha"))]
mod imp {
    /// One-shot SHA-256.
    pub fn sha256_parts(parts: &[&[u8]]) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for part in parts {
            hasher.update(part);
        }
        hasher.finalize().into()
    }
}

#[cfg(feature = "hw-sha")]
mod imp {
    use esp_hal::peripherals::SHA;
    use esp_hal::sha::{Sha, Sha256};

    /// The single hardware context. Written once by [`super::init_hw`] before the radio
    /// is up; every hash takes it inside a critical section, so the accelerator's
    /// one-context limit is ours to manage rather than esp-hal's silent software fallback.
    static mut HW: Option<Sha<'static>> = None;

    pub fn init(sha: SHA<'static>) {
        critical_section::with(|_| unsafe {
            HW = Some(Sha::new(sha));
        });
    }

    pub fn sha256_parts(parts: &[&[u8]]) -> [u8; 32] {
        critical_section::with(|_| unsafe {
            let hw = (*core::ptr::addr_of_mut!(HW))
                .as_mut()
                .expect("bitchat_proto::sha256::init_hw was not called at boot");
            let mut digest = hw.start::<Sha256>();
            let mut out = [0u8; 32];
            for part in parts {
                // The engine can be busy between blocks; `block!` spins until the
                // (infallible) update lands. We hold the only context, so this cannot
                // deadlock against another hasher of ours.
                //
                // `update` returns the tail of `part` that did not fit the engine's
                // 64-byte chunk — the caller must feed it back, or the tail never
                // enters the hash. Dropping it corrupted every transcript hash whose
                // input crossed a chunk boundary (the Noise msg2/msg3 `mix_hash` of a
                // 48-byte ciphertext does, on every handshake) — our own boards
                // cancelled the error against each other, a stock app rightly refused
                // the handshake (#65). esp-hal feeds the remainder back the same way
                // (esp-hal sha.rs, `fn update(&mut self, mut remaining: &[u8])`).
                let mut remaining: &[u8] = part;
                while !remaining.is_empty() {
                    // nb 1.x `block!` still wraps in `Result`; the error type is
                    // `Infallible`, so the Err arm is unreachable.
                    match nb::block!(digest.update(remaining)) {
                        Ok(rest) => remaining = rest,
                        Err(e) => match e {},
                    }
                }
            }
            let _ = nb::block!(digest.finish(&mut out));
            out
        })
    }
}

/// SHA-256 over the concatenation of `parts`, without allocating.
pub fn sha256_parts(parts: &[&[u8]]) -> [u8; 32] {
    imp::sha256_parts(parts)
}

/// One-shot SHA-256 of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    imp::sha256_parts(&[data])
}

/// Hand the hardware SHA peripheral to the crate. Firmware-only (`hw-sha` feature);
/// a no-op otherwise. Must be called once before the first hash — the boot order in
/// `bydchat` guarantees it, and the boot self-test verifies the result before the radio
/// starts.
#[cfg(feature = "hw-sha")]
pub fn init_hw(sha: esp_hal::peripherals::SHA<'static>) {
    imp::init(sha);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NIST FIPS 180-4 example: SHA-256("abc").
    #[test]
    fn sha256_of_abc_matches_the_published_vector() {
        assert_eq!(
            sha256(b"abc"),
            [
                0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
                0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
                0xf2, 0x00, 0x15, 0xad
            ]
        );
    }

    #[test]
    fn parts_concatenate_like_one_slice() {
        let one = sha256(b"abc");
        assert_eq!(sha256_parts(&[b"a", b"b", b"c"]), one);
        assert_eq!(sha256_parts(&[b"abc"]), one);
        assert_eq!(sha256_parts(&[b"", b"abc", b""]), one);
    }

    #[test]
    fn empty_input_matches_the_published_vector() {
        assert_eq!(
            sha256(b""),
            [
                0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f,
                0xb9, 0x24, 0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b,
                0x78, 0x52, 0xb8, 0x55
            ]
        );
    }
}
