//! Persistence for the node's identity: the Noise static key, the signing seed and the
//! nickname, in an append-only log over a flash partition.
//!
//! `docs/STATUS.md` §5 puts those three in NVS; this is the part of that job that can be
//! proven on the host. [`Flash`] is the device: the real implementation over `esp-storage`
//! is deliberately absent, because it needs `esp-hal`, a partition table and a board. What
//! runs instead, in the tests, is an array that behaves like NOR flash — an erase sets bytes
//! to `0xFF` and a write can only clear bits. That second rule is the whole point: a write
//! cut short by a power failure leaves a record that is *wrong*, not merely missing, so the
//! tests can build the exact state the part produces when the supply drops mid-program.
//!
//! # Record format
//!
//! Records are appended, never rewritten, so recording a new value cannot damage the value
//! it replaces:
//!
//! ```text
//! offset  size  field
//!      0     1  key      Key::as_u8(); 0xFF is "erased slot", so no key uses it
//!      1     1  len      payload length; 0 is a tombstone, i.e. erase_key
//!      2     4  seq      u32 LE, monotonic per write; the newest record for a key wins
//!      6     1  commit   0xA5, programmed *last*
//!      7   len  payload
//!  7+len     4  crc32    u32 LE over bytes 0 .. 7+len, commit byte included
//! ```
//!
//! The commit byte is the torn-write detector. Header, payload and CRC are programmed first
//! and then one byte turns the bytes into a record; power lost before that byte lands leaves
//! it erased (`0xFF`), and power lost *during* it leaves any value except `0xA5` (a NOR cell
//! clears bits one at a time, so a cut programming is a subset of the intended bits). Either
//! way the record is refused. The CRC covers the commit byte too, so a record cannot carry a
//! torn payload behind a marker that happened to land clean.
//!
//! Why both a commit byte *and* a sequence number: the commit byte answers "is this record
//! complete", the sequence number answers "which sector holds the newer value". The second
//! question exists only because of compaction, below, and it is what makes an interrupted
//! compaction recoverable per key instead of all-or-nothing. Both stay inside the CRC.
//!
//! # CRC
//!
//! CRC-32/ISO-HDLC — reflected, polynomial `0xEDB88320`, initial value all ones, final XOR
//! all ones — the CRC zlib and Ethernet use (CRC catalogue, entry "CRC-32/ISO-HDLC", read
//! 2026-12-13 at <https://reveng.sourceforge.io/crc-catalogue/all.htm>). It is computed bit
//! by bit: the largest record is 43 bytes, so a 1 KiB table would buy a few hundred shifts
//! for a table that someone can mistype. Two tests pin it — the catalogue's check value, and
//! a payload with one flipped bit.
//!
//! # Capacity, and why two sectors
//!
//! [`SECTOR_LEN`] is 4096 bytes, the ESP32 erase block and the size of an ESP-IDF NVS sector.
//! The log uses [`SECTORS`] = 2 of them, because compaction needs somewhere to write. The
//! whole record set is 11+32 (Noise) + 11+32 (signing) + 11+24 (nickname) + 4×(11+77) (group
//! slots) + 11+33 (favourites) + 11+16 (clock) = 544 bytes, so a sector is ~87 % free for updates when the log
//! is mounted, and compaction happens roughly every 3.6 KB of appends.
//!
//! Compaction, in order:
//!
//! 1. every live payload is copied **into RAM** (three records, at most 96 bytes of payload).
//!    It has to be: the sector about to be erased can itself hold the newest record for a
//!    key, which is exactly the state an interrupted compaction leaves behind;
//! 2. the target sector is erased;
//! 3. the staged records are written back with fresh sequence numbers, and the store switches
//!    to the target.
//!
//! A power loss at any point leaves at least one complete copy of every value. During steps 1
//! and 2 the old sector is untouched; during step 3 the keys already copied carry a newer
//! sequence number in the new sector and the rest still live in the old one. [`mount`] takes
//! the newest record per key across *both* sectors, so a half-finished compaction is a log
//! with more history, not a lost key.
//!
//! [`mount`]: Store::mount
//!
//! The hole two sectors leave is a power loss *inside* the erase in step 2. Staging the values
//! means nothing is lost to the erase itself, but the copies do not exist yet, so a key whose
//! only record sat in the target comes back after the reboot as [`Error::Absent`], or as
//! [`Error::Corrupt`] if it was the erased record's tail — and, if an older record of that key
//! survives in the other sector, as that older value. What cannot happen is a *torn* value:
//! every record is CRC-checked on the way out. This state only arises when an interrupted
//! compaction left a key's newest record in the sector about to be erased, which is why a
//! compaction counts live records first and targets the emptier side. Closing it
//! completely needs a third sector or a journal.
//!
//! # What this module does not do
//!
//! - It does not generate keys. Like the Noise ephemerals, secrets are passed in; the board's
//!   TRNG fills them on first boot.
//! - It does not implement [`Flash`] over `esp-storage`. That is one `impl` over the partition
//!   driver; the half that carries the risk — what is written, and in which order — is here.
//! - It does not encrypt. Flash encryption and NVS key storage are partition/eFuse decisions
//!   made in the firmware, not in this crate.
//!
//! No allocator, no `unwrap`, and no reachable panic on bad flash contents: every read is
//! bounds-checked against the record layout and every length is validated before use.

use core::cmp::min;

/// Bytes in one erase block: the classic ESP32 flash sector, and the size ESP-IDF's NVS uses.
pub const SECTOR_LEN: usize = 4096;

/// Sectors the log spans. Two: one is appended to while the other is being rewritten, which is
/// the least that lets a compaction write before it destroys.
pub const SECTORS: usize = 2;

/// Smallest sector this log can run on, in bytes.
///
/// The arithmetic: everything except the payloads costs 11 bytes per record, so the worst case
/// record set is 121 bytes, and compaction must leave room for at least one more record (43
/// bytes) or it would compact forever without accepting a write. 256 leaves 135 bytes of slack
/// on top of that.
pub const MIN_SECTOR_LEN: usize = 256;

/// Payload length of [`Key::NoiseStatic`]. An X25519 secret.
pub const NOISE_STATIC_LEN: usize = 32;

/// Payload length of [`Key::SigningSeed`]. The Ed25519 seed.
pub const SIGNING_SEED_LEN: usize = 32;

/// Longest nickname kept, in bytes. Matches `bitchat_node::identity::MAX_NICKNAME`, which the
/// announce builder truncates to; this crate does not depend on that one, so the number is
/// repeated here and a test in `bitchat-node` is the place to keep them honest.
pub const MAX_NICKNAME: usize = 24;

/// Longest group name stored with a group, in bytes. Matches
/// `bitchat_node::group::MAX_GROUP_NAME` (same reason as above).
pub const MAX_GROUP_NAME: usize = 24;

/// How many group slots the log carries. A bench room never has more groups than that.
pub const GROUP_SLOTS: usize = 4;

/// One stored group record: id(16) + key(32) + epoch(4, LE) + name_len(1) + name(24).
pub const GROUP_RECORD_LEN: usize = 16 + 32 + 4 + 1 + MAX_GROUP_NAME;

/// How many favourite peer slots the log carries. A favourite is a peer id (8 bytes) the user
/// pinned; upstream uses favourites to decide who gets store-and-forward mail.
pub const FAVOURITE_SLOTS: usize = 4;

/// One stored favourites record: count(1) + up to [`FAVOURITE_SLOTS`] peer ids (8 each).
pub const FAVOURITE_RECORD_LEN: usize = 1 + FAVOURITE_SLOTS * 8;

/// One stored clock record: wall_ms(8, LE) + boot_ms at save(8, LE) — lets the board resume
/// the real-time line after a reboot (#28).
pub const CLOCK_RECORD_LEN: usize = 16;

/// How many peer names the log carries — one slot per peer the board has seen announced,
/// so a peer that went offline (or a board that rebooted) still has a name to show in the
/// conversation list (#120). The live peer table is presence-scoped and forgets in 30 s;
/// this cache is what outlives it. One key per slot (like the groups), so a record stays
/// at [`PEER_NAME_ENTRY_LEN`] and neither the write path's record buffer nor the
/// compaction's staged-array frame — both sized off [`MAX_PAYLOAD`] and living on a stack
/// that has tripped its guard twice (bringup-log §6zv) — grows with the cache.
pub const PEER_NAME_SLOTS: usize = 6;

/// One stored peer-name slot: peer id (8) + nickname ([`MAX_NICKNAME`], zero-padded).
pub const PEER_NAME_ENTRY_LEN: usize = 8 + MAX_NICKNAME;

/// Encode one peer-name slot: id(8) + nickname(24, zero-padded).
pub fn peer_name_entry_encode(
    id: &[u8; 8],
    nick: &[u8; MAX_NICKNAME],
) -> [u8; PEER_NAME_ENTRY_LEN] {
    let mut rec = [0u8; PEER_NAME_ENTRY_LEN];
    rec[..8].copy_from_slice(id);
    rec[8..].copy_from_slice(nick);
    rec
}

/// Decode one peer-name slot into `(id, nick, nick_len)` — the nickname's bytes live in
/// the fixed buffer, its length in `nick_len`. Allocation-free (this crate has no
/// allocator). Returns `None` for a payload of any other length — every byte is
/// untrusted flash, and a wrong-length slot is corruption, not an empty name.
pub fn peer_name_entry_decode(rec: &[u8]) -> Option<([u8; 8], [u8; MAX_NICKNAME], usize)> {
    if rec.len() != PEER_NAME_ENTRY_LEN {
        return None;
    }
    let mut id = [0u8; 8];
    id.copy_from_slice(&rec[..8]);
    let nick_len = rec[8..]
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(MAX_NICKNAME);
    let mut nick = [0u8; MAX_NICKNAME];
    nick[..nick_len].copy_from_slice(&rec[8..8 + nick_len]);
    Some((id, nick, nick_len))
}

/// Largest payload any key stores: the longest of the identity keys and a group record.
const MAX_PAYLOAD: usize = GROUP_RECORD_LEN;

const KEY_LEN: usize = 1;
const LEN_LEN: usize = 1;
const SEQ_LEN: usize = 4;
const COMMIT_LEN: usize = 1;

/// `key | len | seq | commit`.
const HEADER_LEN: usize = KEY_LEN + LEN_LEN + SEQ_LEN + COMMIT_LEN;
const CRC_LEN: usize = 4;

/// Bytes a record costs on top of its payload.
const RECORD_OVERHEAD: usize = HEADER_LEN + CRC_LEN;

/// Largest record, used for the scan buffer.
const RECORD_MAX: usize = RECORD_OVERHEAD + MAX_PAYLOAD;

/// Offset of the commit byte inside a record.
const COMMIT_AT: usize = KEY_LEN + LEN_LEN + SEQ_LEN;

/// The commit marker. Any value works; `0xA5` is neither all-ones nor all-zeros, so the two
/// failure modes of a cut programming (nothing programmed, everything programmed) both show
/// up as "not committed".
const COMMIT: u8 = 0xA5;

/// What an erased NOR cell reads as.
const ERASED: u8 = 0xFF;

/// A programming failure, as [`Flash`] reports it and as this module passes it on.
///
/// One variant for all three operations: the error text of interest is *which* operation
/// failed, and that is known to the caller — the store attempts a read, a write or an erase,
/// and the firmware logs the failure next to the call it made. Carrying a device-specific
/// code would mean this crate knows about `esp-storage`'s error type, which is the dependency
/// the [`Flash`] trait exists to avoid.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The device refused a read, write or erase.
    Flash,
    /// Nothing is stored for this key: never written, erased, or dropped by a torn write.
    Absent,
    /// The payload length is not one this key allows (see [`Key::fits`]).
    BadLength,
    /// The caller's buffer is smaller than the stored value.
    BufferTooSmall,
    /// A record's header, length or CRC no longer holds up.
    Corrupt,
    /// The flash region is too small for the record set (see [`MIN_SECTOR_LEN`]).
    RegionTooSmall,
}

/// The things worth keeping across a power cycle: the identity triple plus one slot per group
/// (a group record is fixed-width, [`GROUP_RECORD_LEN`], with the name length inside it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Key {
    /// Static X25519 secret, the Noise handshake's `s`.
    NoiseStatic = 1,
    /// Ed25519 signing seed; the public key is derived, never stored.
    SigningSeed = 2,
    /// Nickname shown in the announce, UTF-8, at most [`MAX_NICKNAME`] bytes.
    Nickname = 3,
    /// Group slot 0: id(16) + key(32) + epoch(4 LE) + name_len(1) + name(24).
    Group0 = 4,
    /// Group slot 1.
    Group1 = 5,
    /// Group slot 2.
    Group2 = 6,
    /// Group slot 3.
    Group3 = 7,
    /// Favourites: count(1) + up to [`FAVOURITE_SLOTS`] peer ids (8 bytes each).
    Favourites = 8,
    /// Clock: wall_ms(8 LE) + boot_ms at save(8 LE).
    Clock = 9,
    /// Peer-name cache slots (#120): id(8) + nickname(24, zero-padded) each — the name a
    /// peer announced, kept after it goes offline or the board reboots.
    PeerName0 = 10,
    PeerName1 = 11,
    PeerName2 = 12,
    PeerName3 = 13,
    PeerName4 = 14,
    PeerName5 = 15,
}

impl Key {
    /// Every key, in a fixed order so a scan or a compaction is deterministic.
    pub const ALL: [Key; 15] = [
        Key::NoiseStatic,
        Key::SigningSeed,
        Key::Nickname,
        Key::Group0,
        Key::Group1,
        Key::Group2,
        Key::Group3,
        Key::Favourites,
        Key::Clock,
        Key::PeerName0,
        Key::PeerName1,
        Key::PeerName2,
        Key::PeerName3,
        Key::PeerName4,
        Key::PeerName5,
    ];

    /// How many keys there are; the size of the in-RAM index.
    pub const COUNT: usize = 15;

    /// The group slots, in order — what a group-store migration iterates.
    pub const GROUPS: [Key; GROUP_SLOTS] = [Key::Group0, Key::Group1, Key::Group2, Key::Group3];

    /// The peer-name slots, in order — what the name cache loads and flushes iterate.
    pub const PEER_NAMES: [Key; PEER_NAME_SLOTS] = [
        Key::PeerName0,
        Key::PeerName1,
        Key::PeerName2,
        Key::PeerName3,
        Key::PeerName4,
        Key::PeerName5,
    ];

    /// The byte this key is stored as. Never `0xFF`, which is how a blank slot reads.
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// A key from its stored byte, or `None` for anything else — including `0xFF`, so a blank
    /// slot is not mistaken for a record.
    pub const fn from_u8(byte: u8) -> Option<Key> {
        match byte {
            1 => Some(Key::NoiseStatic),
            2 => Some(Key::SigningSeed),
            3 => Some(Key::Nickname),
            4 => Some(Key::Group0),
            5 => Some(Key::Group1),
            6 => Some(Key::Group2),
            7 => Some(Key::Group3),
            8 => Some(Key::Favourites),
            9 => Some(Key::Clock),
            10 => Some(Key::PeerName0),
            11 => Some(Key::PeerName1),
            12 => Some(Key::PeerName2),
            13 => Some(Key::PeerName3),
            14 => Some(Key::PeerName4),
            15 => Some(Key::PeerName5),
            _ => None,
        }
    }

    /// 0-based slot in the in-RAM index.
    pub const fn idx(self) -> usize {
        self.as_u8() as usize - 1
    }

    /// Name for a log line.
    pub const fn name(self) -> &'static str {
        match self {
            Key::NoiseStatic => "noise_static",
            Key::SigningSeed => "signing_seed",
            Key::Nickname => "nickname",
            Key::Group0 => "group0",
            Key::Group1 => "group1",
            Key::Group2 => "group2",
            Key::Group3 => "group3",
            Key::Favourites => "favourites",
            Key::Clock => "clock",
            Key::PeerName0 => "peer_name0",
            Key::PeerName1 => "peer_name1",
            Key::PeerName2 => "peer_name2",
            Key::PeerName3 => "peer_name3",
            Key::PeerName4 => "peer_name4",
            Key::PeerName5 => "peer_name5",
        }
    }

    /// May a record for this key carry `len` payload bytes on flash?
    ///
    /// `len == 0` is allowed for **every** key and means the tombstone [`Store::erase_key`]
    /// writes, so "erased" is a record like any other and survives a reboot and a compaction.
    /// That case is not a special case of the fixed lengths, it sits above them: a 32-byte key
    /// still has to be erasable. [`Store::write`] refuses an empty payload for exactly this
    /// reason — an empty nickname is stored as "absent" and the caller falls back to its
    /// default, rather than looking like an erase.
    pub const fn fits(self, len: usize) -> bool {
        if len == 0 {
            return true;
        }
        match self {
            Key::NoiseStatic => len == NOISE_STATIC_LEN,
            Key::SigningSeed => len == SIGNING_SEED_LEN,
            Key::Nickname => len <= MAX_NICKNAME,
            Key::Group0 | Key::Group1 | Key::Group2 | Key::Group3 => len == GROUP_RECORD_LEN,
            Key::Favourites => len == FAVOURITE_RECORD_LEN,
            Key::Clock => len == CLOCK_RECORD_LEN,
            Key::PeerName0
            | Key::PeerName1
            | Key::PeerName2
            | Key::PeerName3
            | Key::PeerName4
            | Key::PeerName5 => len == PEER_NAME_ENTRY_LEN,
        }
    }
}

/// A flash device the log can live on, addressed in bytes from the start of its region.
///
/// Offset and length are checked by the implementation, not here: this module only ever asks
/// for ranges inside `0 .. len()`, at sector granularity for the erase and record-sized for
/// the rest, and treats every refusal as [`Error::Flash`].
// No `is_empty` companion: [`Store::mount_with`] refuses a region shorter than two sectors, so
// a device that answers `len() == 0` is an error before it is ever read, not a state to ask
// about.
#[allow(clippy::len_without_is_empty)]
pub trait Flash {
    fn read(&mut self, offset: usize, buf: &mut [u8]) -> Result<(), Error>;
    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), Error>;
    fn erase(&mut self, offset: usize, len: usize) -> Result<(), Error>;
    fn len(&self) -> usize;
}

impl<T: Flash + ?Sized> Flash for &mut T {
    fn read(&mut self, offset: usize, buf: &mut [u8]) -> Result<(), Error> {
        (**self).read(offset, buf)
    }

    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), Error> {
        (**self).write(offset, data)
    }

    fn erase(&mut self, offset: usize, len: usize) -> Result<(), Error> {
        (**self).erase(offset, len)
    }

    fn len(&self) -> usize {
        (**self).len()
    }
}

/// A bounds-checked window onto a larger flash device.
///
/// The store's offsets are relative to `base`; anything whose end runs past `len` is refused
/// with [`Error::Flash`] *before* the device is touched, so a log that lives in two sectors of
/// a partition the firmware does not own outright (the tail of the `nvs` partition) can never
/// read, write or erase outside its window — a bug in the log's offset arithmetic becomes a
/// refused call, not a write into a neighbouring partition.
pub struct Region<F> {
    inner: F,
    base: usize,
    len: usize,
}

impl<F> Region<F> {
    /// Wrap `inner`, exposing `len` bytes starting at absolute offset `base`.
    pub fn new(inner: F, base: usize, len: usize) -> Self {
        Self { inner, base, len }
    }

    /// The wrapped device back (mirrors [`Store::into_inner`], e.g. to remount a log
    /// over the same device, or to size a window from something only the device knows).
    pub fn into_inner(self) -> F {
        self.inner
    }
}

impl<F: Flash> Flash for Region<F> {
    fn read(&mut self, offset: usize, buf: &mut [u8]) -> Result<(), Error> {
        let end = offset.checked_add(buf.len()).ok_or(Error::Flash)?;
        if end > self.len {
            return Err(Error::Flash);
        }
        self.inner.read(self.base + offset, buf)
    }

    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), Error> {
        let end = offset.checked_add(data.len()).ok_or(Error::Flash)?;
        if end > self.len {
            return Err(Error::Flash);
        }
        self.inner.write(self.base + offset, data)
    }

    fn erase(&mut self, offset: usize, len: usize) -> Result<(), Error> {
        let end = offset.checked_add(len).ok_or(Error::Flash)?;
        if end > self.len {
            return Err(Error::Flash);
        }
        self.inner.erase(self.base + offset, len)
    }

    fn len(&self) -> usize {
        self.len
    }
}

/// One key's newest record, as found at mount.
#[derive(Clone, Copy)]
struct Slot {
    sector: u8,
    offset: usize,
    /// Payload bytes; 0 is the tombstone, so this slot means "known absent".
    len: u8,
    seq: u32,
}

/// What one sector's scan found.
#[derive(Clone, Copy)]
struct SectorState {
    /// Offset one past the last valid record: where the next append goes.
    top: usize,
    /// Whether the byte at `top` is still erased, i.e. whether appending there is safe.
    clean: bool,
}

/// What [`decode`] made of one record slot.
enum Step {
    /// A committed, CRC-clean record for a key this module knows.
    Record { key: Key, len: usize, seq: u32 },
    /// Unusable, but the declared length is plausible enough to step over.
    Skip(usize),
    /// Unusable and unsteppable: this sector's log ends here.
    Stop,
}

/// A value lifted into RAM for a compaction.
#[derive(Clone, Copy)]
enum Staged {
    Live {
        len: u8,
        payload: [u8; MAX_PAYLOAD],
    },
    /// Nothing stored, or a record that no longer verifies.
    Gone,
}

/// The identity log.
pub struct Store<F: Flash> {
    flash: F,
    sector_len: usize,
    /// Sector the next append goes to.
    active: u8,
    /// Offset of the next record inside `active`.
    append: usize,
    /// Whether the bytes at `append` are still erased. False means a torn write sits there and
    /// nothing may be appended until a compaction moves the log to the other sector.
    clean: bool,
    /// Sequence number the next record will carry; always above every number on flash.
    next_seq: u32,
    /// Newest record per key. `None` means no record at all; a slot with `len == 0` means the
    /// newest record is a tombstone.
    index: [Option<Slot>; Key::COUNT],
}

impl<F: Flash> Store<F> {
    /// Mount over a device using the default geometry: [`SECTORS`] blocks of [`SECTOR_LEN`],
    /// so the device must be at least 8 KiB.
    pub fn mount(flash: F) -> Result<Self, Error> {
        Self::mount_with(flash, SECTOR_LEN)
    }

    /// Mount over `flash` using `sector_len`-byte erase blocks, two of them from offset 0.
    ///
    /// This is the knob the firmware turns when its partition is not 8 KiB: pass the
    /// partition size divided by [`SECTORS`]. A test turns it the other way to reach a full
    /// log in a few dozen writes instead of a few thousand. Anything past
    /// `SECTORS * sector_len` is left alone, so the same device can carry other data.
    pub fn mount_with(flash: F, sector_len: usize) -> Result<Self, Error> {
        if sector_len < MIN_SECTOR_LEN || flash.len() < sector_len.saturating_mul(SECTORS) {
            return Err(Error::RegionTooSmall);
        }
        let mut store = Self {
            flash,
            sector_len,
            active: 0,
            append: 0,
            clean: true,
            next_seq: 1,
            index: [None; Key::COUNT],
        };
        let mut states = [SectorState {
            top: 0,
            clean: true,
        }; SECTORS];
        for (sector, state) in states.iter_mut().enumerate() {
            *state = store.scan_sector(sector as u8)?;
        }
        // Append where there is the most room, and to sector 0 on a tie. The rule needs no
        // state on flash, and after a compaction it picks the freshly written sector because
        // the other one is still full — so the next append costs nothing and the log keeps
        // filling the same side until it is full again.
        let free = |s: &SectorState| if s.clean { sector_len - s.top } else { 0 };
        let active = usize::from(free(&states[1]) > free(&states[0]));
        store.active = active as u8;
        store.append = states[active].top;
        store.clean = states[active].clean;
        Ok(store)
    }

    /// Read a stored value into `buf`, returning its length.
    ///
    /// The record's CRC is checked again here rather than trusted from mount: the index was
    /// built at boot and flash contents can rot behind it. A record that no longer verifies is
    /// [`Error::Corrupt`], never a truncated value.
    pub fn read_into(&mut self, key: Key, buf: &mut [u8]) -> Result<usize, Error> {
        let slot = match self.index[key.idx()] {
            Some(slot) => slot,
            None => return Err(Error::Absent),
        };
        // A tombstone needs no flash access: "erased" is a fact the scan already established.
        if slot.len == 0 {
            return Err(Error::Absent);
        }
        if buf.len() < slot.len as usize {
            return Err(Error::BufferTooSmall);
        }
        let mut payload = [0u8; MAX_PAYLOAD];
        let len = self.read_payload(key, &slot, &mut payload)?;
        buf[..len].copy_from_slice(&payload[..len]);
        Ok(len)
    }

    /// Record `data` as the new value for `key`.
    ///
    /// Nothing is mutated on flash until the new record's commit marker lands, so a failure
    /// here leaves the previous value readable.
    pub fn write(&mut self, key: Key, data: &[u8]) -> Result<(), Error> {
        if data.is_empty() || !key.fits(data.len()) {
            return Err(Error::BadLength);
        }
        self.append(key, data)
    }

    /// Erase a key by appending a tombstone, so the erase survives a reboot and a compaction
    /// instead of resurrecting the old value.
    pub fn erase_key(&mut self, key: Key) -> Result<(), Error> {
        self.append(key, &[])
    }

    /// Is there a value for `key` in the index? Cheap and RAM-only, so it answers "did this key
    /// survive the last boot", not "is the record readable" — [`Self::read_into`] answers that.
    pub fn contains(&self, key: Key) -> bool {
        matches!(self.index[key.idx()], Some(slot) if slot.len > 0)
    }

    /// The device, for the firmware's own bookkeeping (`len`, statistics, a second partition).
    ///
    /// Bytes changed through this handle are not re-indexed, and that is exactly why every
    /// [`Self::read_into`] re-checks its record's CRC instead of trusting the index built at
    /// mount: a value that rotted behind the index comes back as [`Error::Corrupt`], never as
    /// a truncated or stale one.
    pub fn flash_mut(&mut self) -> &mut F {
        &mut self.flash
    }

    /// Take the device back, e.g. to hand it to the partition driver for something else.
    pub fn into_inner(self) -> F {
        self.flash
    }

    /// Append one record, compacting first when the active sector has no room or a torn write
    /// at its tail.
    fn append(&mut self, key: Key, payload: &[u8]) -> Result<(), Error> {
        let need = RECORD_OVERHEAD + payload.len();
        if !self.clean || need > self.sector_len - self.append {
            self.compact()?;
        }
        if need > self.sector_len - self.append {
            // Compaction always rewrites the whole record set, so reaching this means even an
            // empty sector cannot take the record: the geometry is unusable.
            return Err(Error::RegionTooSmall);
        }
        // Burn the sequence number before programming: a record that lands but reports a
        // failure must not share its number with the next one, or newest-wins would depend on
        // which sector the scan reached first.
        let seq = self.alloc_seq();
        let (sector, offset) = (self.active, self.append);
        if let Err(e) = self.write_record(sector, offset, key, seq, payload) {
            // Part of the record may be on flash now. Never append over it: one clean
            // compaction is cheaper than a tail nobody can trust.
            self.clean = false;
            return Err(e);
        }
        self.index[key.idx()] = Some(Slot {
            sector,
            offset,
            len: payload.len() as u8,
            seq,
        });
        self.append = offset + need;
        Ok(())
    }

    /// Rewrite the log into one sector: stage the newest value of every key in RAM, erase the
    /// target, write the staged records back with fresh sequence numbers.
    fn compact(&mut self) -> Result<(), Error> {
        // The target is the sector holding fewer newest records. After a clean compaction that
        // is the stale sector, so the erase never touches live data; it is only non-empty when
        // an earlier compaction was interrupted, and then the staged copy below is what saves
        // the values.
        let mut live = [0usize; SECTORS];
        for key in Key::ALL {
            if let Some(slot) = self.index[key.idx()] {
                live[slot.sector as usize] += 1;
            }
        }
        let target = if live[0] < live[1] {
            0
        } else if live[1] < live[0] {
            1
        } else {
            usize::from(self.active ^ 1)
        } as u8;

        let mut staged = [Staged::Gone; Key::COUNT];
        for key in Key::ALL {
            let slot = match self.index[key.idx()] {
                Some(slot) => slot,
                None => continue,
            };
            let mut payload = [0u8; MAX_PAYLOAD];
            match self.read_payload(key, &slot, &mut payload) {
                Ok(len) => {
                    staged[key.idx()] = Staged::Live {
                        len: len as u8,
                        payload,
                    }
                }
                // Unrecoverable. Leave the index entry alone so `read_into` keeps reporting
                // Corrupt instead of pretending the key was never stored, and copy nothing:
                // the record is not going to verify in the target either.
                Err(Error::Corrupt) => {}
                Err(e) => return Err(e),
            }
        }

        self.flash
            .erase(target as usize * self.sector_len, self.sector_len)?;

        let mut offset = 0;
        for key in Key::ALL {
            let (len, payload) = match staged[key.idx()] {
                Staged::Live { len, payload } => (len, payload),
                Staged::Gone => continue,
            };
            let seq = self.alloc_seq();
            if let Err(e) = self.write_record(target, offset, key, seq, &payload[..len as usize]) {
                // The target is half rewritten and may be the sector `append` points into, so
                // the position in RAM no longer describes the sectors. Mark it unknown: the
                // next write compacts, which rebuilds the position from flash, before it
                // programs anything. Without that, a later append could land at a stale offset
                // and read back fine until the next boot, whose scan would stop at the hole
                // and never reach it.
                self.clean = false;
                return Err(e);
            }
            self.index[key.idx()] = Some(Slot {
                sector: target,
                offset,
                len,
                seq,
            });
            offset += RECORD_OVERHEAD + len as usize;
        }
        self.active = target;
        self.append = offset;
        self.clean = true;
        Ok(())
    }

    /// Walk one sector, recording the newest record per key, and report where its log ends.
    fn scan_sector(&mut self, sector: u8) -> Result<SectorState, Error> {
        let base = sector as usize * self.sector_len;
        let mut pos = 0;
        let mut top = 0;
        let mut buf = [ERASED; RECORD_MAX];
        while self.sector_len - pos >= RECORD_OVERHEAD {
            let n = min(self.sector_len - pos, RECORD_MAX);
            self.flash.read(base + pos, &mut buf[..n])?;
            match decode(&buf[..n]) {
                Step::Record { key, len, seq } => {
                    if self.index[key.idx()].is_none_or(|slot| seq > slot.seq) {
                        self.index[key.idx()] = Some(Slot {
                            sector,
                            offset: pos,
                            len: len as u8,
                            seq,
                        });
                    }
                    // Keep the counter above everything on flash, so a new record always wins
                    // against what it replaces, in either sector.
                    self.next_seq = self.next_seq.max(seq.saturating_add(1));
                    pos += RECORD_OVERHEAD + len;
                    top = pos;
                }
                // A damaged record is stepped over rather than ending the scan: an older value
                // behind it is still the newest good copy of that key, which is the whole
                // reason the log keeps history.
                Step::Skip(len) => pos += RECORD_OVERHEAD + len,
                Step::Stop => break,
            }
        }
        // One byte decides whether the next append is safe: `write_record` programs the key
        // byte first, so a torn record always dirties the byte at `top`, and a clean `0xFF`
        // there means everything this writer could have touched is untouched.
        let clean = if self.sector_len - top < RECORD_OVERHEAD {
            false
        } else {
            let mut byte = [ERASED; 1];
            self.flash.read(base + top, &mut byte)?;
            byte[0] == ERASED
        };
        Ok(SectorState { top, clean })
    }

    /// Program one record: body first, the one-byte commit marker last.
    ///
    /// Three writes rather than one, because the marker must be the last thing that reaches
    /// flash. The second write starts after the marker slot so the marker is not programmed
    /// together with the payload.
    fn write_record(
        &mut self,
        sector: u8,
        offset: usize,
        key: Key,
        seq: u32,
        payload: &[u8],
    ) -> Result<(), Error> {
        let len = payload.len();
        if !key.fits(len) || len > MAX_PAYLOAD {
            return Err(Error::BadLength);
        }
        if offset + RECORD_OVERHEAD + len > self.sector_len {
            // Not a payload problem but a geometry one: the record does not fit where it would
            // go, and a compaction would not help.
            return Err(Error::RegionTooSmall);
        }
        let mut record = [ERASED; RECORD_MAX];
        record[..KEY_LEN].copy_from_slice(&[key.as_u8()]);
        record[KEY_LEN..KEY_LEN + LEN_LEN].copy_from_slice(&[len as u8]);
        record[KEY_LEN + LEN_LEN..COMMIT_AT].copy_from_slice(&seq.to_le_bytes());
        record[COMMIT_AT..COMMIT_AT + COMMIT_LEN].copy_from_slice(&[COMMIT]);
        record[HEADER_LEN..HEADER_LEN + len].copy_from_slice(payload);
        let body = HEADER_LEN + len;
        let crc = crc32(&record[..body]);
        record[body..body + CRC_LEN].copy_from_slice(&crc.to_le_bytes());

        let base = sector as usize * self.sector_len + offset;
        self.flash.write(base, &record[..COMMIT_AT])?;
        self.flash.write(
            base + COMMIT_AT + COMMIT_LEN,
            &record[COMMIT_AT + COMMIT_LEN..body + CRC_LEN],
        )?;
        self.flash
            .write(base + COMMIT_AT, &record[COMMIT_AT..COMMIT_AT + COMMIT_LEN])?;
        Ok(())
    }

    /// Read a slot's payload, re-checking key, length, sequence number and CRC.
    fn read_payload(
        &mut self,
        key: Key,
        slot: &Slot,
        out: &mut [u8; MAX_PAYLOAD],
    ) -> Result<usize, Error> {
        let len = slot.len as usize;
        let total = RECORD_OVERHEAD + len;
        if len > MAX_PAYLOAD || slot.offset + total > self.sector_len {
            // Slots come from this module, so these are invariants rather than untrusted input;
            // checking them keeps a future caller of `Slot` from reading into the next sector.
            return Err(Error::Corrupt);
        }
        let base = slot.sector as usize * self.sector_len + slot.offset;
        let mut record = [ERASED; RECORD_MAX];
        self.flash.read(base, &mut record[..total])?;
        match decode(&record[..total]) {
            Step::Record {
                key: found_key,
                len: found_len,
                seq,
            } if found_key == key && found_len == len && seq == slot.seq => {
                out[..len].copy_from_slice(&record[HEADER_LEN..HEADER_LEN + len]);
                Ok(len)
            }
            _ => Err(Error::Corrupt),
        }
    }

    /// Hands out the next sequence number. Saturates at `u32::MAX`, which is 4.29 billion
    /// record writes away — 136 years at one per second — and the only place where "newest
    /// wins" would stop being able to tell two records apart.
    fn alloc_seq(&mut self) -> u32 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        seq
    }
}

/// Parse and verify one record slot from `chunk`, which holds the bytes the device returned
/// starting at that slot.
fn decode(chunk: &[u8]) -> Step {
    if chunk.len() < RECORD_OVERHEAD {
        return Step::Stop;
    }
    let len = chunk[KEY_LEN] as usize;
    if len > MAX_PAYLOAD || RECORD_OVERHEAD + len > chunk.len() {
        // The length byte itself is unusable, so the next record cannot be found.
        return Step::Stop;
    }
    let key = match Key::from_u8(chunk[0]) {
        Some(key) if key.fits(len) && chunk[COMMIT_AT] == COMMIT => key,
        // Erased slot, unknown key, wrong length for the key, or no commit marker: all of them
        // mean "not a record", and all of them leave the length byte as the only hint about
        // where the next one would start.
        _ => return Step::Skip(len),
    };
    let body = HEADER_LEN + len;
    let stored = u32::from_le_bytes([
        chunk[body],
        chunk[body + 1],
        chunk[body + 2],
        chunk[body + 3],
    ]);
    if crc32(&chunk[..body]) != stored {
        return Step::Skip(len);
    }
    let seq = u32::from_le_bytes([chunk[2], chunk[3], chunk[4], chunk[5]]);
    Step::Record { key, len, seq }
}

/// CRC-32/ISO-HDLC, the reflected polynomial `0xEDB88320` with all-ones init and final XOR.
///
/// Bit by bit on purpose: records are at most 43 bytes, so the largest possible saving is a
/// few hundred shift-and-xor steps, and the alternative is a 1 KiB table in flash that someone
/// can mistype. `the_crc_matches_the_catalogue_check_value` pins it against the published
/// value, which is what makes "no table" the safer choice rather than the lazier one.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            // Branchless: `mask` is all ones when the low bit is set, zero otherwise.
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOISE_A: [u8; 32] = [0x11; 32];
    const NOISE_B: [u8; 32] = [0x12; 32];
    const SEED_A: [u8; 32] = [0x21; 32];
    const SEED_B: [u8; 32] = [0x22; 32];

    /// Which operation a [`MemFlash`] should refuse.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Op {
        Read,
        Write,
        Erase,
    }

    /// NOR flash small enough to live on the stack.
    ///
    /// It enforces the two rules that make the tests mean something: an erase reads `0xFF`,
    /// and a write can only clear bits (`&=`) — so programming over programming is lossy in
    /// exactly the way a real part is lossy, and a half-finished record cannot be "fixed" by
    /// writing it again.
    struct MemFlash<const N: usize> {
        mem: [u8; N],
        /// Refuse this operation, to prove the store reports it instead of panicking.
        fail: Option<Op>,
        /// Fail every write once this many have succeeded, to cut a compaction in half.
        fail_after: Option<usize>,
        writes: usize,
        erases: usize,
    }

    impl<const N: usize> MemFlash<N> {
        const fn erased() -> Self {
            Self {
                mem: [ERASED; N],
                fail: None,
                fail_after: None,
                writes: 0,
                erases: 0,
            }
        }

        /// Flip bits at `offset`. Bit rot is not bound by the programming rule — a stuck cell
        /// can go either way — so this reaches into the array instead of using `Flash::write`.
        fn rot(&mut self, offset: usize, mask: u8) {
            self.mem[offset] ^= mask;
        }
    }

    impl<const N: usize> Flash for MemFlash<N> {
        fn read(&mut self, offset: usize, buf: &mut [u8]) -> Result<(), Error> {
            if self.fail == Some(Op::Read) {
                return Err(Error::Flash);
            }
            let end = offset.checked_add(buf.len()).ok_or(Error::Flash)?;
            let src = self.mem.get(offset..end).ok_or(Error::Flash)?;
            buf.copy_from_slice(src);
            Ok(())
        }

        fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), Error> {
            if self.fail == Some(Op::Write) || self.fail_after.is_some_and(|n| self.writes >= n) {
                return Err(Error::Flash);
            }
            let end = offset.checked_add(data.len()).ok_or(Error::Flash)?;
            if end > self.mem.len() {
                return Err(Error::Flash);
            }
            for (i, &byte) in data.iter().enumerate() {
                // The rule that matters: a write clears bits, it never sets them.
                self.mem[offset + i] &= byte;
            }
            self.writes += 1;
            Ok(())
        }

        fn erase(&mut self, offset: usize, len: usize) -> Result<(), Error> {
            if self.fail == Some(Op::Erase) {
                return Err(Error::Flash);
            }
            let end = offset.checked_add(len).ok_or(Error::Flash)?;
            let dst = self.mem.get_mut(offset..end).ok_or(Error::Flash)?;
            dst.fill(ERASED);
            self.erases += 1;
            Ok(())
        }

        fn len(&self) -> usize {
            N
        }
    }

    /// A record laid out exactly as `write_record` lays it out, so a test can plant one.
    fn record_bytes(key: Key, seq: u32, payload: &[u8]) -> ([u8; RECORD_MAX], usize) {
        let mut record = [ERASED; RECORD_MAX];
        record[0] = key.as_u8();
        record[1] = payload.len() as u8;
        record[2..6].copy_from_slice(&seq.to_le_bytes());
        record[6] = COMMIT;
        record[HEADER_LEN..HEADER_LEN + payload.len()].copy_from_slice(payload);
        let body = HEADER_LEN + payload.len();
        let crc = crc32(&record[..body]);
        record[body..body + CRC_LEN].copy_from_slice(&crc.to_le_bytes());
        (record, RECORD_OVERHEAD + payload.len())
    }

    /// Program a complete record, as the store would.
    fn plant<const N: usize>(
        flash: &mut MemFlash<N>,
        offset: usize,
        key: Key,
        seq: u32,
        payload: &[u8],
    ) {
        let (record, len) = record_bytes(key, seq, payload);
        flash.write(offset, &record[..len]).expect("plant");
    }

    fn read32<F: Flash>(store: &mut Store<F>, key: Key) -> Result<[u8; 32], Error> {
        let mut buf = [0u8; 32];
        let len = store.read_into(key, &mut buf)?;
        buf[..len].try_into().map_err(|_| Error::Absent)
    }

    #[test]
    fn every_key_round_trips_and_survives_a_remount() {
        let mut store = Store::mount(MemFlash::<8192>::erased()).expect("mount");
        assert!(!store.contains(Key::NoiseStatic));

        store.write(Key::NoiseStatic, &NOISE_A).expect("noise");
        store.write(Key::SigningSeed, &SEED_A).expect("seed");
        store.write(Key::Nickname, b"cyd").expect("nickname");

        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));
        let mut nick = [0u8; MAX_NICKNAME];
        assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(3));
        assert_eq!(&nick[..3], b"cyd");

        // A caller buffer smaller than the value is an error, not a truncated copy.
        let mut tiny = [0u8; 4];
        assert_eq!(
            store.read_into(Key::NoiseStatic, &mut tiny),
            Err(Error::BufferTooSmall)
        );

        // Everything must survive the boot that matters: a fresh mount over the same bytes.
        let mut store = Store::mount(store.into_inner()).expect("remount");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));
        assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(3));
        assert_eq!(&nick[..3], b"cyd");
        assert!(store.contains(Key::Nickname));
    }

    #[test]
    fn the_newest_record_wins() {
        let mut store = Store::mount(MemFlash::<8192>::erased()).expect("mount");
        store.write(Key::NoiseStatic, &NOISE_A).expect("first");
        store.write(Key::SigningSeed, &SEED_A).expect("seed");
        store.write(Key::NoiseStatic, &NOISE_B).expect("second");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_B));

        // The old record is still on flash, and must stay out of the way after a remount.
        let mut store = Store::mount(store.into_inner()).expect("remount");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_B));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));
    }

    #[test]
    fn erase_key_covers_every_key_and_survives_a_compaction() {
        let mut store =
            Store::mount_with(MemFlash::<512>::erased(), MIN_SECTOR_LEN).expect("mount");
        store.write(Key::NoiseStatic, &NOISE_A).expect("noise");
        store.write(Key::SigningSeed, &SEED_A).expect("seed");
        store.erase_key(Key::NoiseStatic).expect("erase noise");

        assert!(!store.contains(Key::NoiseStatic));
        assert_eq!(read32(&mut store, Key::NoiseStatic), Err(Error::Absent));
        // Only the asked-for key goes.
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));

        // Fill the log so a compaction has to move the tombstone along with everything else.
        for i in 0..20u8 {
            let text = [b'a' + i; MAX_NICKNAME];
            store.write(Key::Nickname, &text).expect("nickname");
        }
        let flash = store.into_inner();
        assert!(
            flash.erases >= 1,
            "24 records cannot fit one 256-byte sector, so compaction must have run"
        );

        let mut store = Store::mount_with(flash, MIN_SECTOR_LEN).expect("remount");
        assert_eq!(
            read32(&mut store, Key::NoiseStatic),
            Err(Error::Absent),
            "a compaction must carry the tombstone over, or the erase resurrects"
        );
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));

        // And the erased key is usable again.
        store.write(Key::NoiseStatic, &NOISE_B).expect("rewrite");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_B));
    }

    #[test]
    fn erase_key_hides_the_value_and_survives_a_remount() {
        let mut store = Store::mount(MemFlash::<8192>::erased()).expect("mount");
        store.write(Key::NoiseStatic, &NOISE_A).expect("noise");
        store.write(Key::Nickname, b"cyd").expect("nickname");
        store.erase_key(Key::Nickname).expect("erase");

        assert!(!store.contains(Key::Nickname));
        let mut nick = [0u8; MAX_NICKNAME];
        assert_eq!(
            store.read_into(Key::Nickname, &mut nick),
            Err(Error::Absent)
        );
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));

        // The tombstone has to outlive the boot, or an erase would resurrect the old value.
        let mut store = Store::mount(store.into_inner()).expect("remount");
        assert!(!store.contains(Key::Nickname));
        assert_eq!(
            store.read_into(Key::Nickname, &mut nick),
            Err(Error::Absent)
        );

        // And the key is usable again afterwards.
        store.write(Key::Nickname, b"again").expect("rewrite");
        assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(5));
        assert_eq!(&nick[..5], b"again");
    }

    #[test]
    fn a_corrupted_record_is_skipped_and_the_older_value_remains() {
        let mut store = Store::mount(MemFlash::<8192>::erased()).expect("mount");
        store.write(Key::NoiseStatic, &NOISE_A).expect("first");
        store.write(Key::NoiseStatic, &NOISE_B).expect("second");

        // Flip one bit of the second record's payload: the CRC must catch it. One bit is the
        // minimum a rotting cell produces and the hardest case for a checksum to see.
        let mut flash = store.into_inner();
        let second = RECORD_OVERHEAD + NOISE_STATIC_LEN; // one record after the first
        flash.rot(second + HEADER_LEN, 0x01);

        let mut store = Store::mount(flash).expect("remount");
        assert_eq!(
            read32(&mut store, Key::NoiseStatic),
            Ok(NOISE_A),
            "a skipped record must fall back to the older good copy, not read as absent"
        );

        // Writing again still works: the damaged record stays behind in the log.
        store.write(Key::NoiseStatic, &NOISE_B).expect("third");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_B));
    }

    #[test]
    fn a_torn_record_is_ignored_and_does_not_block_the_next_write() {
        let mut store = Store::mount(MemFlash::<8192>::erased()).expect("mount");
        store.write(Key::NoiseStatic, &NOISE_A).expect("noise");
        let mut flash = store.into_inner();

        // A power failure between programming the body and programming the commit marker: the
        // header, payload and CRC are on flash, the marker is still erased.
        let tail = RECORD_OVERHEAD + NOISE_STATIC_LEN;
        let (record, len) = record_bytes(Key::SigningSeed, 9, &SEED_B);
        flash.write(tail, &record[..COMMIT_AT]).expect("body");
        flash
            .write(
                tail + COMMIT_AT + COMMIT_LEN,
                &record[COMMIT_AT + COMMIT_LEN..len],
            )
            .expect("payload");

        let mut store = Store::mount(flash).expect("remount");
        assert_eq!(
            read32(&mut store, Key::SigningSeed),
            Err(Error::Absent),
            "an uncommitted record must never be read back"
        );
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));

        // The dirty tail must not be appended to: the store moves the log instead. Programming
        // over the tear would AND the new payload with the old bits, and the value below would
        // come back as neither.
        store.write(Key::SigningSeed, &SEED_A).expect("write");
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));
        let mut store = Store::mount(store.into_inner()).expect("remount");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));

        // The earliest tear: only the key byte reached flash. The length byte is still 0xFF,
        // which is an unusable length, so the scan must stop at the record before it rather
        // than guess where it ends.
        let mut store = Store::mount(MemFlash::<8192>::erased()).expect("mount");
        store.write(Key::NoiseStatic, &NOISE_A).expect("noise");
        let mut flash = store.into_inner();
        flash
            .write(
                RECORD_OVERHEAD + NOISE_STATIC_LEN,
                &[Key::SigningSeed.as_u8()],
            )
            .expect("key byte");
        let mut store = Store::mount(flash).expect("remount");
        assert_eq!(read32(&mut store, Key::SigningSeed), Err(Error::Absent));
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
        store.write(Key::SigningSeed, &SEED_A).expect("write");
        let mut store = Store::mount(store.into_inner()).expect("remount");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));
    }

    #[test]
    fn a_record_that_rots_after_mount_is_corrupt_not_stale() {
        // The index is built once at boot, so a value can rot between the mount and the read
        // that uses it. That read must fail loudly instead of returning damaged bytes.
        let mut store = Store::mount(MemFlash::<8192>::erased()).expect("mount");
        store.write(Key::NoiseStatic, &NOISE_A).expect("first");
        store.write(Key::NoiseStatic, &NOISE_B).expect("second");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_B));

        // Damage the record the index points at, through the device handle.
        let damaged = RECORD_OVERHEAD + NOISE_STATIC_LEN + HEADER_LEN;
        store.flash_mut().rot(damaged, 0x02);
        assert_eq!(
            read32(&mut store, Key::NoiseStatic),
            Err(Error::Corrupt),
            "a rotted record must not read as the older value it replaced"
        );
        // Writing repairs the key: the new record is appended, never programmed over the rot.
        store.write(Key::NoiseStatic, &NOISE_A).expect("repair");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
    }

    #[test]
    fn a_full_log_compacts_and_keeps_the_newest_values() {
        // 256-byte sectors: the whole record set is 121 bytes, so a couple of nickname writes
        // fill a sector and the test reaches compaction without writing thousands of records.
        let mut store =
            Store::mount_with(MemFlash::<512>::erased(), MIN_SECTOR_LEN).expect("mount");
        store.write(Key::NoiseStatic, &NOISE_A).expect("noise");
        store.write(Key::SigningSeed, &SEED_A).expect("seed");

        let mut nick = [0u8; MAX_NICKNAME];
        for i in 0..40u8 {
            let text = [b'a' + (i % 26); MAX_NICKNAME];
            store.write(Key::Nickname, &text).expect("nickname");
            assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(MAX_NICKNAME));
            assert_eq!(nick, text);
            // The 32-byte keys must ride through every compaction untouched.
            assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
            assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));
        }

        let flash = store.into_inner();
        assert!(
            flash.erases > 1,
            "40 records of 35 bytes cannot fit two 256-byte sectors, so compaction must have run"
        );
        let mut store = Store::mount_with(flash, MIN_SECTOR_LEN).expect("remount");
        assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(MAX_NICKNAME));
        assert_eq!(nick, [b'a' + (39 % 26); MAX_NICKNAME]);
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));
    }

    #[test]
    fn a_real_sector_holds_many_updates_and_compacts() {
        // The production geometry: 4 KiB sectors, the ESP32 erase block. 600 nickname records
        // are ~21 KB of appends, so several compactions have to happen inside the same 8 KiB.
        let mut store = Store::mount(MemFlash::<8192>::erased()).expect("mount");
        store.write(Key::NoiseStatic, &NOISE_A).expect("noise");
        store.write(Key::SigningSeed, &SEED_A).expect("seed");

        let mut nick = [0u8; MAX_NICKNAME];
        for i in 0..600u16 {
            let text = [b'0' + (i % 10) as u8; MAX_NICKNAME];
            store.write(Key::Nickname, &text).expect("nickname");
        }
        assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(MAX_NICKNAME));
        assert_eq!(nick, [b'9'; MAX_NICKNAME]); // 599 % 10

        let flash = store.into_inner();
        assert!(
            flash.erases >= 2,
            "600 records do not fit one 4096-byte sector"
        );
        let mut store = Store::mount(flash).expect("remount");
        assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(MAX_NICKNAME));
        assert_eq!(nick, [b'9'; MAX_NICKNAME]);
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));
    }

    #[test]
    fn a_wrong_length_payload_is_refused() {
        let mut store = Store::mount(MemFlash::<8192>::erased()).expect("mount");
        let short = [0u8; NOISE_STATIC_LEN - 1];
        assert_eq!(store.write(Key::NoiseStatic, &short), Err(Error::BadLength));
        let long = [0u8; NOISE_STATIC_LEN + 1];
        assert_eq!(store.write(Key::SigningSeed, &long), Err(Error::BadLength));
        let long_nickname = [0u8; MAX_NICKNAME + 1];
        assert_eq!(
            store.write(Key::Nickname, &long_nickname),
            Err(Error::BadLength)
        );
        // A zero-length payload is the tombstone's encoding, so `write` refuses it: erasing is
        // `erase_key`, and an empty nickname reads back as "use the default".
        assert_eq!(store.write(Key::Nickname, &[]), Err(Error::BadLength));
        // Nothing was recorded by any of the refusals.
        assert!(!store.contains(Key::NoiseStatic));
        assert!(!store.contains(Key::SigningSeed));
        assert!(!store.contains(Key::Nickname));
    }

    #[test]
    fn a_failing_flash_is_a_typed_error_not_a_panic() {
        // A read that fails at mount.
        let mut flash = MemFlash::<8192>::erased();
        flash.fail = Some(Op::Read);
        assert_eq!(Store::mount(flash).err(), Some(Error::Flash));

        // A write that fails: reported, and nothing is left claiming to be stored.
        let mut flash = MemFlash::<8192>::erased();
        flash.fail = Some(Op::Write);
        let mut store = Store::mount(flash).expect("mount reads only");
        assert_eq!(store.write(Key::NoiseStatic, &NOISE_A), Err(Error::Flash));
        assert!(!store.contains(Key::NoiseStatic));
        assert_eq!(read32(&mut store, Key::NoiseStatic), Err(Error::Absent));

        // An erase that fails: the compaction a full log needs, on a 256-byte sector pair with
        // no room left in either half (7 records of 35 bytes fill 245 of 256). The old value
        // must still be readable.
        let mut flash = MemFlash::<512>::erased();
        let text = [b'z'; MAX_NICKNAME];
        for sector in 0..SECTORS {
            for i in 0..7u32 {
                let offset =
                    sector * MIN_SECTOR_LEN + i as usize * (RECORD_OVERHEAD + MAX_NICKNAME);
                plant(
                    &mut flash,
                    offset,
                    Key::Nickname,
                    i + 1 + 7 * sector as u32,
                    &text,
                );
            }
        }
        flash.fail = Some(Op::Erase);
        let mut store = Store::mount_with(flash, MIN_SECTOR_LEN).expect("mount");
        assert_eq!(store.write(Key::Nickname, b"new"), Err(Error::Flash));
        let mut nick = [0u8; MAX_NICKNAME];
        assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(MAX_NICKNAME));
        assert_eq!(nick, text);
    }

    #[test]
    fn a_write_failure_mid_compaction_leaves_a_usable_store() {
        // The state an interrupted compaction leaves: sector 0 holds only stale records, so the
        // store appends there while every newest value still lives in sector 1. Filling sector 0
        // then makes it both the append sector and the compaction target — the case where a
        // failure can strand the in-RAM position.
        let mut flash = MemFlash::<512>::erased();
        plant(&mut flash, 0, Key::Nickname, 1, &[b'a'; MAX_NICKNAME]);
        plant(&mut flash, 35, Key::Nickname, 2, &[b'b'; MAX_NICKNAME]);
        plant(&mut flash, MIN_SECTOR_LEN, Key::NoiseStatic, 3, &NOISE_A);
        plant(
            &mut flash,
            MIN_SECTOR_LEN + 43,
            Key::SigningSeed,
            4,
            &SEED_A,
        );
        plant(
            &mut flash,
            MIN_SECTOR_LEN + 86,
            Key::Nickname,
            5,
            &[b'c'; MAX_NICKNAME],
        );

        let mut store = Store::mount_with(flash, MIN_SECTOR_LEN).expect("mount");
        let mut nick = [0u8; MAX_NICKNAME];
        assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(MAX_NICKNAME));
        assert_eq!(nick, [b'c'; MAX_NICKNAME]);

        // Five records of 35 bytes take the sector to 245 of 256, so the next write must compact.
        for i in 0..5u8 {
            store
                .write(Key::Nickname, &[b'd' + i; MAX_NICKNAME])
                .expect("fill");
        }

        // Let the compaction copy one record and then fail on the next one.
        let before = store.flash_mut().writes;
        store.flash_mut().fail_after = Some(before + 4);
        assert_eq!(
            store.write(Key::Nickname, &[b'z'; MAX_NICKNAME]),
            Err(Error::Flash)
        );
        store.flash_mut().fail_after = None;

        // The position is no longer trusted: `clean` false is what makes the next write compact
        // first instead of programming at an offset the erase may have moved under it.
        assert!(!store.clean);
        // Whatever the cut left behind, the 32-byte keys are still there and correct.
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));

        // A write after the failure compacts, lands, and survives the boot.
        store
            .write(Key::Nickname, &[b'z'; MAX_NICKNAME])
            .expect("write");
        let mut store = Store::mount_with(store.into_inner(), MIN_SECTOR_LEN).expect("remount");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));
        assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(MAX_NICKNAME));
        assert_eq!(nick, [b'z'; MAX_NICKNAME]);
    }

    #[test]
    fn the_crc_matches_the_catalogue_check_value() {
        // CRC-32/ISO-HDLC, the check value every CRC catalogue lists for this polynomial.
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        // And it is not a constant: one flipped bit has to change it.
        assert_ne!(crc32(b"123456789"), crc32(b"123456788"));
    }

    #[test]
    fn a_region_too_small_for_the_record_set_is_refused() {
        // A sector below the floor, whatever the device size.
        assert_eq!(
            Store::mount_with(MemFlash::<8192>::erased(), MIN_SECTOR_LEN - 1).err(),
            Some(Error::RegionTooSmall)
        );
        // A sector that is big enough, but a device that cannot hold two of them.
        assert_eq!(
            Store::mount_with(MemFlash::<{ MIN_SECTOR_LEN - 1 }>::erased(), MIN_SECTOR_LEN).err(),
            Some(Error::RegionTooSmall)
        );
    }

    #[test]
    fn an_interrupted_compaction_keeps_the_newest_value_per_key() {
        // The state a compaction that lost power in the middle leaves: the copy of one key
        // landed in the target sector with a newer sequence number, the rest are still in the
        // source. Mount must resolve each key on its own, not pick a "winning sector".
        let mut flash = MemFlash::<512>::erased();
        plant(&mut flash, 0, Key::NoiseStatic, 1, &NOISE_A);
        plant(
            &mut flash,
            RECORD_OVERHEAD + NOISE_STATIC_LEN,
            Key::SigningSeed,
            2,
            &SEED_A,
        );
        plant(&mut flash, MIN_SECTOR_LEN, Key::NoiseStatic, 3, &NOISE_B);

        let mut store = Store::mount_with(flash, MIN_SECTOR_LEN).expect("mount");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_B));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));

        // The mixed state must still take writes, and keep both values across a reboot.
        store.write(Key::Nickname, b"cyd").expect("nickname");
        let mut store = Store::mount_with(store.into_inner(), MIN_SECTOR_LEN).expect("remount");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_B));
        assert_eq!(read32(&mut store, Key::SigningSeed), Ok(SEED_A));
        let mut nick = [0u8; MAX_NICKNAME];
        assert_eq!(store.read_into(Key::Nickname, &mut nick), Ok(3));
        assert_eq!(&nick[..3], b"cyd");
    }

    #[test]
    fn a_region_maps_offsets_and_refuses_anything_past_its_end() {
        // A window at base 0x1000 over an 8 KiB device, as the identity log sits at 0xC000 in
        // the `nvs` partition: every access must land at base+offset, and anything whose end
        // passes the window's len must be refused without touching the device.
        let mut region = Region::new(MemFlash::<0x4000>::erased(), 0x1000, 0x2000);
        assert_eq!(region.len(), 0x2000);

        region.write(0x10, &[0xAB; 4]).expect("in-window write");
        let mut back = [0u8; 4];
        region.read(0x10, &mut back).expect("in-window read");
        // NOR rule: writing 0xAB over erased 0xFF reads back 0xAB.
        assert_eq!(back, [0xAB; 4]);

        // The bytes really landed at the absolute offset 0x1010, not 0x10.
        let mut raw = [0u8; 4];
        region.inner.read(0x1010, &mut raw).unwrap();
        assert_eq!(raw, [0xAB; 4]);
        let mut before = [0u8; 4];
        region.inner.read(0x10, &mut before).unwrap();
        assert_eq!(before, [ERASED; 4], "nothing leaked below the window");

        // Past the end: refused, and the device is untouched past the window.
        assert_eq!(region.read(0x2000, &mut back), Err(Error::Flash));
        assert_eq!(region.write(0x1FFF, &[0x00; 2]), Err(Error::Flash));
        assert_eq!(region.erase(0x1FF0, 0x20), Err(Error::Flash));
        // An offset that overflows usize arithmetic is refused too, not wrapped.
        assert_eq!(region.read(usize::MAX, &mut back), Err(Error::Flash));
        let mut past = [0u8; 4];
        region.inner.read(0x3000, &mut past).unwrap();
        assert_eq!(past, [ERASED; 4], "the refusal wrote nothing");
    }

    #[test]
    fn group_records_round_trip_and_tombstone() {
        let mut store = Store::mount(MemFlash::<0x4000>::erased()).expect("mount");
        // One group record: id(16) + key(32) + epoch(4 LE) + name_len(1) + name(24).
        let mut rec = [0u8; GROUP_RECORD_LEN];
        rec[..16].copy_from_slice(&[0x7A; 16]);
        rec[16..48].copy_from_slice(&[0x42; 32]);
        rec[48..52].copy_from_slice(&7u32.to_le_bytes());
        rec[52] = 4;
        rec[53..57].copy_from_slice(b"yolo");
        store.write(Key::Group0, &rec).expect("write group");
        store.write(Key::Group2, &rec).expect("write group");
        // A wrong length is refused, not truncated.
        assert_eq!(store.write(Key::Group1, &rec[..70]), Err(Error::BadLength));

        let mut back = [0u8; GROUP_RECORD_LEN];
        assert_eq!(
            store.read_into(Key::Group0, &mut back),
            Ok(GROUP_RECORD_LEN)
        );
        assert_eq!(&back, &rec);
        assert_eq!(store.read_into(Key::Group1, &mut back), Err(Error::Absent));
        assert_eq!(
            store.read_into(Key::Group2, &mut back),
            Ok(GROUP_RECORD_LEN)
        );

        // Tombstone the slot, remount, and it stays gone.
        store.erase_key(Key::Group2).expect("erase");
        let mut store = Store::mount(store.into_inner()).expect("remount");
        assert_eq!(store.read_into(Key::Group2, &mut back), Err(Error::Absent));
        assert_eq!(
            store.read_into(Key::Group0, &mut back),
            Ok(GROUP_RECORD_LEN)
        );
    }

    #[test]
    fn favourites_round_trip_and_tombstone() {
        let mut store = Store::mount(MemFlash::<0x4000>::erased()).expect("mount");
        // count(1) + 4 peer ids (8 each); a short count means the tail is unused zeros.
        let mut rec = [0u8; FAVOURITE_RECORD_LEN];
        rec[0] = 2;
        rec[1..9].copy_from_slice(&[0x11; 8]);
        rec[9..17].copy_from_slice(&[0x22; 8]);
        store.write(Key::Favourites, &rec).expect("write favs");
        // A wrong length is refused, not truncated.
        assert_eq!(
            store.write(Key::Favourites, &rec[..20]),
            Err(Error::BadLength)
        );

        let mut back = [0u8; FAVOURITE_RECORD_LEN];
        assert_eq!(
            store.read_into(Key::Favourites, &mut back),
            Ok(FAVOURITE_RECORD_LEN)
        );
        assert_eq!(&back, &rec);

        // Tombstone, remount, and it stays gone.
        store.erase_key(Key::Favourites).expect("erase");
        let mut store = Store::mount(store.into_inner()).expect("remount");
        assert_eq!(
            store.read_into(Key::Favourites, &mut back),
            Err(Error::Absent)
        );
    }

    #[test]
    fn clock_record_round_trips() {
        let mut store = Store::mount(MemFlash::<0x4000>::erased()).expect("mount");
        // wall_ms(8 LE) + boot_ms at save(8 LE).
        let mut rec = [0u8; CLOCK_RECORD_LEN];
        rec[..8].copy_from_slice(&1_700_000_000_000u64.to_le_bytes());
        rec[8..].copy_from_slice(&60_000u64.to_le_bytes());
        store.write(Key::Clock, &rec).expect("write clock");
        assert_eq!(store.write(Key::Clock, &rec[..10]), Err(Error::BadLength));

        let mut back = [0u8; CLOCK_RECORD_LEN];
        assert_eq!(store.read_into(Key::Clock, &mut back), Ok(CLOCK_RECORD_LEN));
        assert_eq!(&back, &rec);

        let mut store = Store::mount(store.into_inner()).expect("remount");
        assert_eq!(store.read_into(Key::Clock, &mut back), Ok(CLOCK_RECORD_LEN));
        assert_eq!(&back, &rec);
    }

    #[test]
    fn a_store_runs_inside_a_region_without_escaping_it() {
        // The firmware use case: the log lives in the window, and a compaction's erase stays
        // inside it as well.
        let region = Region::new(MemFlash::<0x4000>::erased(), 0x1000, 2 * SECTOR_LEN);
        let mut store = Store::mount(region).expect("mount in the window");
        store.write(Key::NoiseStatic, &NOISE_A).expect("write");
        store.write(Key::Nickname, b"cyd").expect("write");
        let mut buf = [0u8; 32];
        assert_eq!(store.read_into(Key::NoiseStatic, &mut buf), Ok(32));
        assert_eq!(&buf, &NOISE_A);
        let mut store = Store::mount(store.into_inner()).expect("remount");
        assert_eq!(read32(&mut store, Key::NoiseStatic), Ok(NOISE_A));
    }

    /// The peer-name cache round-trips through flash and survives a remount (#120): the
    /// name a peer announced must still be there after a reboot, or the conversation list
    /// falls back to an id label for a peer whose nickname it knew.
    #[test]
    fn peer_name_slots_round_trip_and_survive_a_remount() {
        let mut nick_a = [0u8; MAX_NICKNAME];
        nick_a[..2].copy_from_slice(b"c1");
        let mut nick_b = [0u8; MAX_NICKNAME];
        nick_b[..7].copy_from_slice(b"0123456");
        let rec_a = peer_name_entry_encode(&[0xaa; 8], &nick_a);
        let rec_b = peer_name_entry_encode(&[0xbb; 8], &nick_b);

        let mut store = Store::mount(MemFlash::<8192>::erased()).expect("mount");
        store.write(Key::PeerName0, &rec_a).expect("write slot 0");
        store.write(Key::PeerName3, &rec_b).expect("write slot 3");

        let mut back = [0u8; PEER_NAME_ENTRY_LEN];
        assert_eq!(
            store.read_into(Key::PeerName0, &mut back),
            Ok(PEER_NAME_ENTRY_LEN)
        );
        let (id, nick, len) = peer_name_entry_decode(&back).expect("decode slot 0");
        assert_eq!(id, [0xaa; 8]);
        assert_eq!(&nick[..len], b"c1");
        assert_eq!(
            store.read_into(Key::PeerName3, &mut back),
            Ok(PEER_NAME_ENTRY_LEN)
        );
        let (id, nick, len) = peer_name_entry_decode(&back).expect("decode slot 3");
        assert_eq!(id, [0xbb; 8]);
        assert_eq!(&nick[..len], b"0123456");

        // A remount is the reboot: the same names come back.
        let mut store = Store::mount(store.into_inner()).expect("remount");
        assert_eq!(
            store.read_into(Key::PeerName0, &mut back),
            Ok(PEER_NAME_ENTRY_LEN)
        );
        let (id, nick, len) = peer_name_entry_decode(&back).expect("decode");
        assert_eq!(id, [0xaa; 8]);
        assert_eq!(&nick[..len], b"c1");
    }

    /// The decoder refuses what flash should never hold: a wrong-length slot is
    /// corruption, not an empty name — and padding after a short nickname does not leak
    /// into it: the first NUL ends it.
    #[test]
    fn peer_name_decoder_refuses_wrong_shapes() {
        assert!(peer_name_entry_decode(&[0u8; 3]).is_none());
        assert!(peer_name_entry_decode(&[0u8; 40]).is_none());
        let mut rec = peer_name_entry_encode(&[0xcc; 8], &[0x61; MAX_NICKNAME]);
        rec[8 + 3] = 0;
        let (_, nick, len) = peer_name_entry_decode(&rec).expect("decode");
        assert_eq!(&nick[..len], b"aaa");
    }

    /// The six peer-name keys are ordinary fixed-length keys: storable, and every one of
    /// them survives a compaction, like the group slots do.
    #[test]
    fn peer_name_keys_survive_a_compaction() {
        // The whole live record set (15 keys, ~730 bytes) must fit ONE sector for a
        // compaction to be possible, so the sectors are 1 KiB; 26 records then cannot fit
        // the two sectors' append space without a compaction running.
        let mut store = Store::mount_with(MemFlash::<2048>::erased(), 1024).expect("mount");
        let mut nick = [0u8; MAX_NICKNAME];
        nick[..4].copy_from_slice(b"bbbb");
        let rec = peer_name_entry_encode(&[0xdd; 8], &nick);
        for key in Key::PEER_NAMES {
            store.write(key, &rec).expect("write");
        }
        store.write(Key::Nickname, b"cyd").expect("write nickname");
        // Fill the log so a compaction has to move every live record over: 40 nickname
        // rewrites (~1200 bytes) exceed the one 1024-byte sector the appends live in.
        for i in 0..40u8 {
            let text = [b'a' + i; MAX_NICKNAME];
            store.write(Key::Nickname, &text).expect("nickname");
        }
        let flash = store.into_inner();
        assert!(flash.erases >= 1, "compaction must have run");

        let mut store = Store::mount_with(flash, 1024).expect("remount");
        let mut back = [0u8; PEER_NAME_ENTRY_LEN];
        for key in Key::PEER_NAMES {
            assert_eq!(store.read_into(key, &mut back), Ok(PEER_NAME_ENTRY_LEN));
            let (_, nick, len) = peer_name_entry_decode(&back).expect("decode");
            assert_eq!(&nick[..len], b"bbbb");
        }
    }
}
