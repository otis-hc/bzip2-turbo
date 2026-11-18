//! Types shared by the streaming encoder and decoder.

/// How much of its input a [`CompressStream`](crate::CompressStream) must
/// put out now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Flush {
    /// None: input is buffered until a whole block's worth is in, which
    /// compresses best.
    #[default]
    None,
    /// Everything so far, as a block of its own (libbzip2's `BZ_FLUSH`).
    ///
    /// Blocks aren't byte-aligned, so up to 7 bits of it stay buffered
    /// until more is written: a decoder can't finish the block until then.
    Block,
    /// Everything, then the end of the stream and its CRC.
    Finish,
}

/// Where a stream stands after a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    /// More input, output space or calls are needed.
    Ok,
    /// The stream is complete and all of it has been written out.
    StreamEnd,
}

/// What one streaming call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use = "input past `consumed` must be passed again"]
pub struct StreamResult {
    /// Input bytes used. The rest must be passed again.
    pub consumed: usize,
    /// Output bytes written.
    pub written: usize,
    /// Whether the stream is complete.
    pub status: Status,
}
