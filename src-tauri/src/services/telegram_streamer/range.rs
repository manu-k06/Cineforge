//! HTTP byte-range parsing and Telegram block-aligned chunk planning.

use super::error::StreamError;

/// Minimum alignment unit required by Telegram `upload.getFile` (4 KiB).
pub const TELEGRAM_ALIGNMENT_BYTES: u64 = 4 * 1024;
/// Maximum `limit` supported cleanly across Telegram `upload.getFile` calls (512 KiB).
pub const MAX_TELEGRAM_CHUNK_SIZE: usize = 512 * 1024;
/// Probe ranges at or below 128 KiB use 64 KiB blocks to avoid 8x over-fetching during MKV header/cue probing.
pub const SMALL_PROBE_THRESHOLD_BYTES: u64 = 128 * 1024;
/// Probe ranges at or below 256 KiB use 256 KiB blocks.
pub const MEDIUM_PROBE_THRESHOLD_BYTES: u64 = 256 * 1024;
/// Default read-ahead window (12 MiB) for open-ended HTTP `Range: bytes=<start>-` requests.
/// Prevents a single LibVLC seek from expanding to the end of a multi-gigabyte file.
pub const DEFAULT_OPEN_ENDED_READ_AHEAD_BYTES: u64 = 12 * 1024 * 1024;
/// Minimum configurable read-ahead window (4 MiB) for open-ended HTTP ranges.
pub const MIN_OPEN_ENDED_READ_AHEAD_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum configurable read-ahead window (32 MiB) for open-ended HTTP ranges.
pub const MAX_OPEN_ENDED_READ_AHEAD_BYTES: u64 = 32 * 1024 * 1024;

/// Returns the configured open-ended HTTP range read-ahead window in bytes.
pub fn open_ended_read_ahead_bytes() -> u64 {
    std::env::var("CINEFORGE_STREAM_READ_AHEAD_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|v| v.clamp(MIN_OPEN_ENDED_READ_AHEAD_BYTES, MAX_OPEN_ENDED_READ_AHEAD_BYTES))
        .unwrap_or(DEFAULT_OPEN_ENDED_READ_AHEAD_BYTES)
}

/// Inclusive HTTP byte range `[start, end]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    /// Total number of bytes covered by this range.
    pub fn len(&self) -> u64 {
        self.end - self.start + 1
    }
}

/// One aligned `upload.getFile` request and the slice bounds needed to extract requested bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlignedBlock {
    pub index: usize,
    pub aligned_offset: u64,
    pub request_limit: i32,
    pub trim_start: usize,
    pub trim_end: usize,
}

/// Parses an optional HTTP `Range` header against `total_size`.
///
/// Supports `None` (full file), `bytes=<start>-<end>`, `bytes=<start>-`, and
/// suffix ranges (`bytes=-<length>`).
pub fn parse_http_range(header: Option<&str>, total_size: u64) -> Result<ByteRange, StreamError> {
    parse_http_range_inner(header, total_size).map(|(range, _)| range)
}

/// Parses an optional HTTP `Range` header for media streaming, bounding open-ended
/// `bytes=<start>-` requests to at most `max_open_ended_window` bytes (clamped to `total_size - 1`).
///
/// Explicit `bytes=<start>-<end>` ranges and `None` (full-file) requests preserve exact semantics.
pub fn parse_bounded_media_range(
    header: Option<&str>,
    total_size: u64,
    max_open_ended_window: u64,
) -> Result<ByteRange, StreamError> {
    let (range, is_open_ended) = parse_http_range_inner(header, total_size)?;
    if !is_open_ended {
        return Ok(range);
    }

    let window = max_open_ended_window.max(1);
    let bounded_end = range
        .start
        .saturating_add(window - 1)
        .min(total_size - 1);
    Ok(ByteRange {
        start: range.start,
        end: bounded_end,
    })
}

fn parse_http_range_inner(
    header: Option<&str>,
    total_size: u64,
) -> Result<(ByteRange, bool), StreamError> {
    if total_size == 0 {
        return Err(StreamError::InvalidDocumentMetadata(
            "cannot serve byte range for empty file".to_string(),
        ));
    }

    let Some(raw) = header else {
        return Ok((
            ByteRange {
                start: 0,
                end: total_size - 1,
            },
            false,
        ));
    };

    let trimmed = raw.trim();
    let spec = trimmed
        .strip_prefix("bytes=")
        .ok_or_else(|| StreamError::InvalidRange("expected 'bytes=' prefix".to_string()))?;

    if spec.contains(',') {
        return Err(StreamError::InvalidRange(
            "multi-range requests are not supported".to_string(),
        ));
    }

    let (start_str, end_str) = spec
        .split_once('-')
        .ok_or_else(|| StreamError::InvalidRange("missing '-' separator".to_string()))?;

    // Suffix range: `bytes=-N` means the final N bytes of the representation.
    if start_str.is_empty() {
        let suffix_len: u64 = end_str
            .parse()
            .map_err(|_| StreamError::InvalidRange("invalid suffix range length".to_string()))?;
        if suffix_len == 0 {
            return Err(StreamError::RangeNotSatisfiable { total_size });
        }
        let start = total_size.saturating_sub(suffix_len);
        return Ok((
            ByteRange {
                start,
                end: total_size - 1,
            },
            false,
        ));
    }

    let start: u64 = start_str
        .parse()
        .map_err(|_| StreamError::InvalidRange("invalid range start".to_string()))?;

    if start >= total_size {
        return Err(StreamError::RangeNotSatisfiable { total_size });
    }

    let is_open_ended = end_str.is_empty();
    let end = if is_open_ended {
        total_size - 1
    } else {
        let parsed_end: u64 = end_str
            .parse()
            .map_err(|_| StreamError::InvalidRange("invalid range end".to_string()))?;
        if parsed_end < start {
            return Err(StreamError::InvalidRange(
                "range end precedes range start".to_string(),
            ));
        }
        parsed_end.min(total_size - 1)
    };

    Ok((ByteRange { start, end }, is_open_ended))
}

/// Selects a Telegram-compliant block size (multiple of 4 KiB, capped at 512 KiB).
pub fn select_block_size(total_size: u64) -> usize {
    if total_size < 512 * 1024 {
        64 * 1024
    } else if total_size < 4 * 1024 * 1024 {
        256 * 1024
    } else {
        MAX_TELEGRAM_CHUNK_SIZE
    }
}

/// Selects a Telegram-compliant block size tailored to the requested byte range.
/// Small container probes (e.g. MKV header/cue reads) use 64 KiB or 256 KiB blocks
/// instead of fetching a full 512 KiB chunk, reducing initial probe latency while
/// keeping full playback at 512 KiB blocks.
pub fn select_block_size_for_range(total_size: u64, range: ByteRange) -> usize {
    let range_len = range.len();
    let range_cap = if range_len <= SMALL_PROBE_THRESHOLD_BYTES {
        64 * 1024
    } else if range_len <= MEDIUM_PROBE_THRESHOLD_BYTES {
        256 * 1024
    } else {
        MAX_TELEGRAM_CHUNK_SIZE
    };
    select_block_size(total_size).min(range_cap)
}

/// Splits `range` into aligned `upload.getFile` blocks with exact leading/trailing trim offsets.
pub fn plan_aligned_blocks(
    range: ByteRange,
    total_size: u64,
    block_size: usize,
) -> Result<Vec<AlignedBlock>, StreamError> {
    if block_size == 0
        || block_size > MAX_TELEGRAM_CHUNK_SIZE
        || (block_size as u64) % TELEGRAM_ALIGNMENT_BYTES != 0
    {
        return Err(StreamError::InvalidDocumentMetadata(format!(
            "invalid block_size {block_size}"
        )));
    }
    if range.end >= total_size || range.start > range.end {
        return Err(StreamError::RangeNotSatisfiable { total_size });
    }

    let bs = block_size as u64;
    let first_block_offset = (range.start / bs) * bs;
    let last_block_offset = (range.end / bs) * bs;

    let mut blocks = Vec::new();
    let mut offset = first_block_offset;
    let mut index = 0usize;

    while offset <= last_block_offset {
        let block_end_inclusive = (offset + bs - 1).min(total_size - 1);
        let want_start = range.start.max(offset);
        let want_end = range.end.min(block_end_inclusive);

        let trim_start = (want_start - offset) as usize;
        let trim_end = (want_end - offset + 1) as usize;

        blocks.push(AlignedBlock {
            index,
            aligned_offset: offset,
            request_limit: block_size as i32,
            trim_start,
            trim_end,
        });

        index += 1;
        offset += bs;
    }

    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_normal_and_open_ended_ranges() {
        assert_eq!(
            parse_http_range(None, 1000).unwrap(),
            ByteRange { start: 0, end: 999 }
        );
        assert_eq!(
            parse_http_range(Some("bytes=100-249"), 1000).unwrap(),
            ByteRange {
                start: 100,
                end: 249
            }
        );
        assert_eq!(
            parse_http_range(Some("bytes=250-"), 1000).unwrap(),
            ByteRange {
                start: 250,
                end: 999
            }
        );
        // End beyond EOF clamps to total_size - 1 per HTTP Range semantics.
        assert_eq!(
            parse_http_range(Some("bytes=900-5000"), 1000).unwrap(),
            ByteRange {
                start: 900,
                end: 999
            }
        );
    }

    #[test]
    fn parses_suffix_ranges_as_the_final_bytes() {
        assert_eq!(
            parse_http_range(Some("bytes=-500"), 1000).unwrap(),
            ByteRange {
                start: 500,
                end: 999
            }
        );
        // A suffix larger than the file selects the whole representation.
        assert_eq!(
            parse_http_range(Some("bytes=-5000"), 1000).unwrap(),
            ByteRange { start: 0, end: 999 }
        );
        // A zero-length suffix is unsatisfiable.
        assert!(matches!(
            parse_http_range(Some("bytes=-0"), 1000),
            Err(StreamError::RangeNotSatisfiable { total_size: 1000 })
        ));
    }

    #[test]
    fn rejects_invalid_and_out_of_bounds_ranges() {
        assert!(matches!(
            parse_http_range(Some("items=0-10"), 1000),
            Err(StreamError::InvalidRange(_))
        ));
        assert!(matches!(
            parse_http_range(Some("bytes=0-10,20-30"), 1000),
            Err(StreamError::InvalidRange(_))
        ));
        assert!(matches!(
            parse_http_range(Some("bytes=500-100"), 1000),
            Err(StreamError::InvalidRange(_))
        ));
        assert!(matches!(
            parse_http_range(Some("bytes=1000-"), 1000),
            Err(StreamError::RangeNotSatisfiable { total_size: 1000 })
        ));
    }

    #[test]
    fn aligns_blocks_and_computes_trim_bounds() {
        let block_size = 64 * 1024;
        let total_size = 200 * 1024;
        // Spans blocks 0 (64K..128K? No: 0..64K), 1 (64K..128K), 2 (128K..192K)
        let range = ByteRange {
            start: 10_000,
            end: 140_000,
        };
        let blocks = plan_aligned_blocks(range, total_size, block_size).unwrap();
        assert_eq!(blocks.len(), 3);

        assert_eq!(blocks[0].aligned_offset, 0);
        assert_eq!(blocks[0].trim_start, 10_000);
        assert_eq!(blocks[0].trim_end, block_size);

        assert_eq!(blocks[1].aligned_offset, block_size as u64);
        assert_eq!(blocks[1].trim_start, 0);
        assert_eq!(blocks[1].trim_end, block_size);

        assert_eq!(blocks[2].aligned_offset, (2 * block_size) as u64);
        assert_eq!(blocks[2].trim_start, 0);
        assert_eq!(blocks[2].trim_end, 140_000 - (2 * block_size) + 1);

        let total_trimmed: usize = blocks.iter().map(|b| b.trim_end - b.trim_start).sum();
        assert_eq!(total_trimmed as u64, range.len());
    }

    #[test]
    fn small_probe_ranges_use_smaller_aligned_blocks() {
        let large_file = 2 * 1024 * 1024 * 1024; // 2 GiB MKV
        assert_eq!(
            select_block_size_for_range(large_file, ByteRange { start: 0, end: 65_535 }),
            64 * 1024
        );
        assert_eq!(
            select_block_size_for_range(large_file, ByteRange { start: 0, end: 200_000 }),
            256 * 1024
        );
        assert_eq!(
            select_block_size_for_range(
                large_file,
                ByteRange {
                    start: 0,
                    end: 10 * 1024 * 1024 - 1
                }
            ),
            MAX_TELEGRAM_CHUNK_SIZE
        );
    }

    #[test]
    fn bounded_media_range_caps_open_ended_requests_and_clamps_eof() {
        let total_size = 2_000_000_000_u64;
        let window = DEFAULT_OPEN_ENDED_READ_AHEAD_BYTES; // 12 MiB

        // Initial open-ended request: bytes=0- -> 0..(12 MiB - 1)
        assert_eq!(
            parse_bounded_media_range(Some("bytes=0-"), total_size, window).unwrap(),
            ByteRange {
                start: 0,
                end: window - 1,
            }
        );

        // Mid-file seek open-ended request: bytes=537927463- -> bounded to 12 MiB
        let seek_start = 537_927_463_u64;
        let bounded =
            parse_bounded_media_range(Some(&format!("bytes={seek_start}-")), total_size, window)
                .unwrap();
        assert_eq!(bounded.start, seek_start);
        assert_eq!(bounded.len(), window);

        // Near EOF: clamps to total_size - 1
        let near_eof = total_size - 1_000_000;
        assert_eq!(
            parse_bounded_media_range(Some(&format!("bytes={near_eof}-")), total_size, window)
                .unwrap(),
            ByteRange {
                start: near_eof,
                end: total_size - 1,
            }
        );

        // Explicit range larger than window preserves explicit end
        let explicit_end = seek_start + (window * 2) - 1;
        assert_eq!(
            parse_bounded_media_range(
                Some(&format!("bytes={seek_start}-{explicit_end}")),
                total_size,
                window,
            )
            .unwrap(),
            ByteRange {
                start: seek_start,
                end: explicit_end,
            }
        );

        // No Range header preserves full-file range
        assert_eq!(
            parse_bounded_media_range(None, 1000, window).unwrap(),
            ByteRange { start: 0, end: 999 }
        );
    }
}
