//! The node: identity, Noise sessions, and the frames that carry them.
//!
//! Three crates already exist and each answers a question on its own —
//! `bitchat-proto` "what bytes are these", `bitchat-noise` "can these two talk
//! privately", `bitchat-mesh` "should I relay this, and who is it from". None of them
//! knew about the others, and that gap is the difference between "the codec is right"
//! and "two peers can chat". This crate is the glue, and nothing else: it invents no
//! primitive, no format and no policy, it only puts the three together in the order the
//! protocol requires.
//!
//! ```text
//!   received bytes
//!        │  frame::decode
//!        ├─ 0x01 announce ────────────► mesh: peer table (+ id and signature check)
//!        ├─ 0x10 handshake ───────────► Noise XX step, then Split() → Session
//!        ├─ 0x11 encrypted ───────────► Session: decrypt → inner type + body
//!        └─ 0x02 message / 0x20 frag ─► mesh: deliver or relay
//! ```
//!
//! Design rules, all consequences of the board having 4 MB of flash and no allocator:
//!
//! * **Every buffer belongs to the caller.** Methods write into slices the caller owns and
//!   return lengths; nothing here allocates or copies a payload it does not have to.
//! * **Events, not callbacks.** [`Node::on_frame`] returns one [`Event`] describing what
//!   happened and where the bytes are. A transport can then act without re-reading state.
//! * **Secrets are injected.** The X25519 static secret and the handshake ephemeral arrive
//!   as bytes (NVS and the TRNG are the caller's problem), so the whole crate is
//!   deterministic in tests — which is how two nodes are made to talk on the host.
//! * **One handshake at a time per direction.** A real mesh wants several; two slots cost
//!   2 × 128 bytes of state and are enough for one link per BLE connection, which is what
//!   this board has (see `docs/STATUS.md`).

#![no_std]

#[cfg(test)]
extern crate std;

pub mod clock;
pub mod group;
pub mod identity;
pub mod node;
pub mod public;
pub mod session;

pub use bitchat_mesh::node::Ignored;
pub use clock::Clock;
pub use group::{Group, TYPE_GROUP_MESSAGE};
pub use identity::{Identity, MAX_NICKNAME, Nickname};
pub use node::{Event, MAX_SESSIONS, Node, User, order_users};
pub use public::{Digest, NotADigest};
pub use session::{Error, Session};
