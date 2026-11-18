/// Errors returned by the compression and decompression entry points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The output buffer passed to a slice API is too small.
    BufferTooSmall,
    /// The input ends before the stream does.
    UnexpectedEof,
    /// The input doesn't start with a `BZh1`..`BZh9` stream header.
    InvalidHeader,
    /// A block starts with neither the block nor the end-of-stream magic.
    InvalidMagic,
    /// A block's symbol map, Huffman tables or selectors are malformed.
    InvalidTables,
    /// A block's coded data is malformed: an unassigned codeword, a block
    /// longer than its header allows, or an out-of-range origin pointer.
    InvalidData,
    /// A block or stream CRC doesn't match the decompressed data.
    ChecksumMismatch,
    /// The input continues after the last stream with something that isn't
    /// another stream.
    TrailingData,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::BufferTooSmall => "destination buffer is too small",
            Self::UnexpectedEof => "unexpected end of compressed input",
            Self::InvalidHeader => "invalid bzip2 stream header",
            Self::InvalidMagic => "invalid bzip2 block magic",
            Self::InvalidTables => "invalid bzip2 block tables",
            Self::InvalidData => "invalid bzip2 block data",
            Self::ChecksumMismatch => "checksum mismatch",
            Self::TrailingData => "trailing data after compressed stream",
        })
    }
}

impl core::error::Error for Error {}
