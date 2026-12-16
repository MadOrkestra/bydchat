# 11 — Pictures and voice: what upstream does, what this port can do

Written **2026-12-16**. Sources are the upstream iOS client at the same pinned commit as
`research/03` (`permissionlesstech/bitchat` @ `669d5ea1`), read 2026-12-16 — file paths are
cited per section. Follow-up work is filed as GitHub issues (#147 pictures/files, #148
voice); neither is planned — this document is the "when someone wants it, start here".

The repo is further along on both than "not implemented" suggests: the wire codecs for
both features already exist and are host-tested. What is missing is everything above the
codec — transport policy, storage, audio hardware and (for voice) a use for the speaker
we do not have.

## 1. Files and pictures

### 1.1 The wire (already implemented — `bitchat-proto/src/file.rs`, `fragment.rs`, `inner.rs`)

- `BitchatFilePacket` (`bitchat/Protocols/BitchatFilePacket.swift`): TLVs `0x01` name,
  `0x02` size (u32 BE; 8-byte legacy accepted on decode), `0x03` mime, `0x04` content —
  the only 4-byte-length tag in the protocol. **Repeated `0x04` TLVs concatenate on
  decode** — that is how a streamed file arrives. Ceiling 1 MiB
  (`FileTransferLimits.maxPayloadBytes`).
- Two transport paths: a **private file** is `noiseEncrypted` with inner type **0x20**
  (prerelease builds used 0x09; `inner.rs` canonicalises it) inside an established
  session; a **public/group file** is a **0x22 fileTransfer frame** — signed, cleartext
  skeleton, broadcast recipient (upstream's `BLEFileTransferPolicy.deliveryPlan`: no
  recipient or an all-`0xFF` recipient is public and sync-tracked; a targeted recipient
  is private).
- Files too big for one frame ride the **0x20 fragment** path — chunk size is
  platform-defined (469–500 B), and `bitchat-mesh` already reassembles (bounds: 128
  concurrent sets, 30 s, 1 MiB). `p5` both sends and receives fragments today.
- Upstream **validates on accept** (`bitchat/Services/BLE/BLEFileTransferPolicy.swift`
  `BLEIncomingFileValidator`): mime must be in the allowlist, size within limits, and
  the bytes must match the mime's magic — a `image/jpeg` whose payload is not a JPEG is
  rejected, not displayed.

### 1.2 What the phone does before sending (`bitchat/Features/media/`)

`ImageDownsampler`/`ImageUtils`: images are downsampled before transfer — inline
previews to ≤1,024 px, full-screen ≤2,048 px, JPEG quality 0.82; send-side source images
are capped at 12–48 MP bounds. So the *typical on-air image* is a few dozen KB of JPEG,
not megabytes — the 1 MiB cap is a ceiling, not a norm.

The MIME allowlist (`bitchat/Services/BLE/MimeType.swift`): images `image/jpeg`,
`image/png`, `image/gif`, `image/webp`; audio `audio/mp4|aac|m4a|mpeg|mp3|wav|x-wav|ogg`;
plus `application/pdf` and `application/octet-stream`. Anything else is rejected on
arrival.

### 1.3 Caveats for this port (the issue's backbone)

1. **RAM, not flash, is the constraint.** No PSRAM: the firmware cannot buffer a 1 MiB
   file anywhere internal. The receive path must stream content chunks to the **SD
   card** (#139/#140 storage exists — `SdFlash` with byte addressing and a read cache);
   `file.rs` was deliberately built to hand content back in chunks for exactly this.
2. **Radio time.** At the bench's effective mesh throughput, a 300 KB image is minutes
   of air time and ~600+ fragments. A v1 should refuse >100–200 KB on send and rely on
   downsampling; upstream's 448 px/0.82-quality behaviour is the shape to copy.
3. **Displaying an image is a separate, optional feature.** The panel is a write-only
   ST7789 240×320. Showing a JPEG needs a decoder (TJpgDec-class) plus a scaled blit —
   feasible at 240 MHz, but a decoded 240×320 RGB565 frame is 150 KB of internal RAM,
   so it must paint line-by-line from the decoder, never into a full framebuffer. GIF
   and WebP are out of realistic scope. A v1 receive path that stores to SD and shows
   "image from peer (n KB)" is already useful and interop-complete.
4. **Sending needs a source.** The boards have no camera; the natural sources are files
   already on the SD card (#140's capture ring is one candidate — see the research/10
   export issue #146) or a fixed test image. A v1 "send" is `sd <file> <peer>`, not a
   picker.
5. **Public vs private emission rule.** A 0x22 frame is a public emission (signed
   cleartext skeleton) — under the repo's public-traffic rule (AGENTS.md §4) our boards
   may only send **private** files (inner 0x20 inside a session) until the owner
   explicitly signs off on the public path. Receiving either is unaffected.
6. Interop baseline: today an incoming private file is recognised, counted and dropped
   (`inner.rs`); the phone does not see a protocol error — the work is entirely additive.

## 2. Voice (push-to-talk)

### 2.1 The wire (upstream `bitchat/Protocols/VoiceBurstPacket.swift`,
`bitchat/Features/voice/PTTAudioFormat.swift`)

- Audio: **AAC-LC, 16 kHz, mono, ~16 kbps** — deliberately identical to the voice-note
  recorder. AAC-LC frame = 1,024 samples = **64 ms**. Bursts are ADTS-framed so a
  partially received burst is already a playable `.aac`.
- `VoiceBurstPacket`: `burstID(8) | seq u16 BE | flags u8 | [groupID 16 if 0x80] |
  payload…`. Flags low bits: `0x01` START (payload = codec byte — **0x01 AAC-LC is the
  only value defined**, carried so receivers can reject bursts they cannot decode
  instead of feeding a decoder garbage), `0x02` END (total data packets u16 BE +
  duration ms u32 BE), `0x04` CANCELED (empty), `0x00` data (repeated
  `[len u16 BE][AAC frame]`, 1–2 frames real, ≤8 by cap, ≤8,184 B each).
- Transport: **private 1:1 bursts** are `noiseEncrypted` with inner type **0x08**
  (`inner.rs TYPE_VOICE_FRAME`); **public mesh bursts** are **0x29 voiceFrame frames** —
  signed cleartext, full fanout (`research/03` §3.2/§5).

### 2.2 Caveats for this port

1. **The boards have no microphone and no speaker.** This is the gating caveat: the
   CYD2USB ships no audio hardware at all. Voice needs an external I2S mic
   (INMP441-class) and I2S amp (MAX98357-class) — 3 GPIOs each. The confirmed pin map
   (`bringup-log.md` §4b) has **no free GPIOs recorded**; input-only 34/35 could carry
   mic data and 16/17/22/26/27 are candidates, but **all of this is UNVERIFIED** until
   a probe is written and §4b gains rows.
2. **Codec cost is real but plausible.** No hardware codec on the ESP32. Software
   AAC-LC decode at 16 kHz (Helix `libAACDec`-class) is a known-feasible ~20–30 MHz;
   the *encoder* is heavier and less proven in Rust/no_std wrappers. A **decode-only v1**
   (hear the phone's bursts through the amp) is the sensible first milestone; encoding
   to a stock peer is the second.
   There is no shortcut: `START` carries the codec byte and only 0x01 exists, so a
   cheaper codec (ADPCM etc.) would make stock peers reject our bursts — visible but
   not interoperable. (Rejecting is the designed behaviour, so experimenting is *safe*
   on air, just not compatible.)
3. **Latency shape.** 64 ms per AAC frame plus BLE connection intervals plus (for
   public bursts) relay fanout. PTT half-duplex is the only shape that works; upstream
   is PTT too, not duplex. `research/03` §5's 8–25 ms relay budget for voice is
   upstream's; our bit-banged-SD and relay cadence must not sit in the audio path.
4. **RAM.** Small, surprisingly: a 64 ms AAC frame at 16 kbps is ~128 B on air; the
   decode side needs the decoder state plus a PCM ring (0.5 s at 16 kHz/16-bit = 16 KB)
   — it fits the §2.1 budget of `research/05`, but the I2S DMA buffers and decoder
   must be measured, not assumed, before promising anything.
5. **Public-traffic rule.** Group-scoped bursts (0x80 flag, or public 0x29 frames) are
   public emissions — audio content on air in the clear (signed). Same rule as §1.3.5:
   our boards' voice must stay 1:1 (inner 0x08) until the owner signs off otherwise.
6. Interop baseline: incoming voice is recognised, counted and dropped today; additive.

## 3. Sources

All upstream paths read at pinned commit `669d5ea1`, 2026-12-16:

- `bitchat/Protocols/BitchatFilePacket.swift` — file TLV layout, content concatenation
- `bitchat/Protocols/VoiceBurstPacket.swift` — burst wire format, codec byte, caps
- `bitchat/Features/voice/PTTAudioFormat.swift` — AAC-LC 16 kHz mono 16 kbps, 64 ms frames, ADTS
- `bitchat/Services/BLE/BLEFileTransferPolicy.swift` — delivery plan (public vs private), accept validator, magic-byte check
- `bitchat/Services/BLE/MimeType.swift` — the MIME allowlist
- `bitchat/Features/media/ImageDownsampler.swift`, `ImageUtils.swift` — downsample sizes, quality 0.82
- Repo-internal: `research/03` §3.2/§5 (type tables, relay budgets), `crates/bitchat-proto/src/{file,fragment,inner}.rs`, `crates/bitchat-mesh/src/lib.rs` (reassembly bounds), `bringup-log.md` §4b (pin map), AGENTS.md §4 (public-traffic rule)

Issues: #147 (pictures/files), #148 (voice).
