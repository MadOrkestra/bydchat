//! bitchat wire format.
//!
//! `#![no_std]` throughout, with two dependencies and no more: `sha2` (peer IDs *are* a
//! SHA-256 prefix) and `ed25519-dalek` (announces and public messages are signed). Every
//! claim this crate makes is about bytes, so it is proven on the host against upstream's
//! golden vectors (`tests/conformance.rs`, `tests/data/wire-format-test-vectors.json`,
//! taken from `permissionlesstech/bitchat` `docs/`).
//!
//! Two rules from `AGENTS.md` shape the code:
//!
//! 1. **Never trust a length from the wire.** `payload_len`, route hop counts and
//!    signature presence are all validated against the bytes actually received before
//!    anything is sliced. A frame that claims more than it carries is an error, not a
//!    panic and not a read past the buffer.
//! 2. **Unknown is data, not a failure.** Message types this port does not implement yet
//!    decode fine; callers count and ignore them. Only structurally impossible frames are
//!    rejected.

#![no_std]

// Unit tests are allowed to use `std`: they run on the host, where an allocator exists.
// The crate itself stays `no_std`, which the xtensa build checks.
#[cfg(test)]
extern crate std;

pub mod board;
pub mod courier;
pub mod ed25519;
pub mod file;
pub mod fragment;
pub mod frame;
pub mod inflate;
pub mod inner;
pub mod padding;
pub mod peer_id;
pub mod peer_state;
pub mod private_message;
pub mod request_sync;
#[cfg(feature = "selftest")]
pub mod selftest;
pub mod sha256;
pub mod signing;
pub mod tlv;

pub use frame::{Error, Flags, Frame, decode, encode};
pub use peer_id::{PeerId, fingerprint, peer_id};
