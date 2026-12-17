// ---------------------------------------------------------------------------
// Compressed OCIR transport variant (issue #46, part 1).
//
// OCIR itself is a dense, offset-agnostic op stream (see `draw_encoding`). When
// an envelope must cross a bandwidth-sensitive hop (server → browser), the raw
// bytes can be wrapped in a small container that carries a raw-deflate payload:
//
//   magic "OCZ1" | version u32 | codec u8 | reserved[3] | uncompressed_len u32
//   | deflate stream
//
// The codec is **raw DEFLATE** (RFC 1951), not zlib/gzip — the browser side
// decodes the payload with `DecompressionStream('deflate-raw')`, which has no
// wrapper to strip. The constants here feed the generated TS schema
// (`schema_gen`); the compressed form is opt-in per hop and never replaces
// the in-memory OCIR the wasm bridge hands to JS.
// ---------------------------------------------------------------------------

/// Magic bytes for the compressed OCIR container.
pub const IR_COMPRESSED_MAGIC: [u8; 4] = *b"OCZ1";

/// Container format version.
pub const IR_COMPRESSED_VERSION: u32 = 1;

/// Codec id: raw DEFLATE (RFC 1951). Decoded in the browser by
/// `DecompressionStream('deflate-raw')`.
pub const CODEC_DEFLATE_RAW: u8 = 1;

/// Fixed container header length: magic(4) + version(4) + codec(1) +
/// reserved(3) + uncompressed_len(4).
pub const CONTAINER_HEADER_LEN: usize = 16;

