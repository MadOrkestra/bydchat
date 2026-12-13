//! The public channel carries **digests, never content**.
//!
//! A public frame is a broadcast: any peer in radio range receives it, and it is relayed by
//! anyone who hears it. That makes the public channel a place where our test traffic would be
//! readable by strangers — which is fine for the protocol and not fine for us, because the
//! bodies we invent while debugging tend to describe exactly what we are doing (device names,
//! message text, who is being tested against whom).
//!
//! So the rule (AGENTS.md §4, "Public traffic carries digests"): a body we put on the public
//! channel is `SHA-256(content)` in lowercase hex and nothing else. Sixty-four characters, a
//! fixed shape, no recoverable content. A peer who was told what to expect can still *verify*
//! it — that is the point of a hash — while anyone else learns only that some 32-byte value
//! was published.
//!
//! This type exists so the rule is enforced by the compiler rather than by remembering it.
//! [`Digest`] has no constructor that accepts a body without hashing it, so a plaintext body
//! cannot reach [`Node::send_public`](crate::Node::send_public) accidentally: you either call
//! [`Digest::of`] or you have to write `as_bytes()` next to a literal, which is exactly the
//! thing a reviewer must see.
//!
//! ```
//! use bitchat_node::Digest;
//!
//! let digest = Digest::of(b"");
//! assert_eq!(digest.as_str(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
//! let received = Digest::parse(digest.as_bytes()).expect("a digest parses");
//! assert_eq!(received, digest);
//! ```
//!
//! Note that this constrains *us*, not the peer: a stock app is free to publish whatever it
//! likes, and we still accept and display it. The rule governs what our boards emit.

use sha2::{Digest as _, Sha256};

/// Length of a published digest: `SHA-256` rendered as lowercase hex.
pub const DIGEST_LEN: usize = 64;

/// Why a byte string is not an acceptable public body.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotADigest {
    /// Not [`DIGEST_LEN`] bytes. A plaintext body almost always lands here.
    Length,
    /// Right length, but a character outside `0-9a-f`.
    Character,
}

/// `SHA-256(content)` as lowercase hex: the only shape a public body may take.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Digest {
    hex: [u8; DIGEST_LEN],
}

impl Digest {
    /// Hash `content`. This is the only way to make one, so a body is hashed by construction.
    pub fn of(content: &[u8]) -> Self {
        let digest = Sha256::digest(content);
        let mut hex = [0u8; DIGEST_LEN];
        for (at, byte) in digest.iter().enumerate() {
            hex[at * 2] = lower_hex(*byte >> 4);
            hex[at * 2 + 1] = lower_hex(*byte & 0x0F);
        }
        Self { hex }
    }

    /// The body to publish: 64 lowercase hex bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.hex
    }

    /// The same bytes as text, for a log line.
    pub fn as_str(&self) -> &str {
        // Safe by construction: `of` and `parse` only ever store [`lower_hex`] output.
        core::str::from_utf8(&self.hex).unwrap_or("")
    }

    /// Accept a received body only if it is exactly a digest.
    ///
    /// Uppercase hex is rejected on purpose: `SHA-256` has one canonical rendering here, so a
    /// peer that disagrees about case is a different question than "is this a digest", and
    /// silently accepting both would make the rule untestable.
    pub fn parse(body: &[u8]) -> Result<Self, NotADigest> {
        if body.len() != DIGEST_LEN {
            return Err(NotADigest::Length);
        }
        let mut hex = [0u8; DIGEST_LEN];
        for (at, byte) in body.iter().enumerate() {
            if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(byte) {
                return Err(NotADigest::Character);
            }
            hex[at] = *byte;
        }
        Ok(Self { hex })
    }
}

const fn lower_hex(nibble: u8) -> u8 {
    match nibble {
        0..=9 => b'0' + nibble,
        _ => b'a' + (nibble - 10),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The canonical vector, so a silent change of hash or rendering fails here.
    #[test]
    fn sha2_256_of_abc_matches_the_published_vector() {
        assert_eq!(
            Digest::of(b"abc").as_str(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// A digest is always 64 lowercase hex characters, whatever the content.
    #[test]
    fn a_digest_is_always_sixty_four_lowercase_hex() {
        for content in [
            &b""[..],
            &b"x"[..],
            &b"a much longer body, longer than 32 bytes for certain"[..],
        ] {
            let digest = Digest::of(content);
            assert_eq!(digest.as_bytes().len(), DIGEST_LEN);
            assert!(
                digest
                    .as_bytes()
                    .iter()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b)),
                "not lowercase hex: {}",
                digest.as_str()
            );
            // And what comes out cannot be fed back to recover what went in.
            assert_eq!(Digest::parse(digest.as_bytes()), Ok(digest));
        }
    }

    /// The whole point: none of the content survives in the published body.
    #[test]
    fn no_part_of_the_content_reaches_the_body() {
        let secret = b"c1 is testing a private message with a phone";
        let digest = Digest::of(secret);
        let body = digest.as_bytes();
        assert!(!body.windows(4).any(|w| secret.windows(4).any(|s| s == w)));
        assert!(
            !digest.as_str().contains("c1") && !digest.as_str().contains("phone"),
            "the body must not contain the text: {}",
            digest.as_str()
        );
    }

    /// Plaintext bodies are refused, with the reason named — the check a transport runs on an
    /// inbound frame before it treats the body as a digest.
    #[test]
    fn plaintext_is_refused_as_a_public_body() {
        assert_eq!(
            Digest::parse(b"hello, anybody there?"),
            Err(NotADigest::Length)
        );
        assert_eq!(Digest::parse(b""), Err(NotADigest::Length));
        // Exactly 64 bytes, but text: the length check passes and the character check must catch
        // it. Built rather than counted by hand, so the intent cannot drift from the length.
        let plaintext = [b'p'; DIGEST_LEN];
        assert_eq!(Digest::parse(&plaintext), Err(NotADigest::Character));
        // Uppercase hex is refused: one canonical rendering.
        let upper = b"BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        assert_eq!(Digest::parse(upper), Err(NotADigest::Character));
    }

    /// Two different bodies do not collide in the first many bytes, which is what makes a
    /// published digest usable to *verify* rather than merely to anonymise.
    #[test]
    fn different_content_gives_different_digests() {
        assert_ne!(Digest::of(b"a"), Digest::of(b"b"));
        assert_ne!(Digest::of(b"tester"), Digest::of(b"Tester"));
    }
}
