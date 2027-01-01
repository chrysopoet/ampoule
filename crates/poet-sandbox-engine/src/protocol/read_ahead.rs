//! Cold image read-ahead byte ranges, gap-bounded coalescing, and metadata prefix extraction.

use std::path::Path;

/// Which image file a caller-supplied cold read-ahead byte range addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadAheadTarget {
    /// The world's packed image (or a clone's `--image`).
    Image,
    /// The base image of an incremental refresh line, when present.
    Base,
    /// A shared image at zero-based index `n` (root image, then each disk, then each seed).
    Shared(u16),
}

impl ReadAheadTarget {
    /// Converts this target into `poet-vm-image`'s [`Holder`](poet_vm_image::Holder).
    pub fn holder(self) -> poet_vm_image::Holder {
        match self {
            ReadAheadTarget::Image => poet_vm_image::Holder::Image,
            ReadAheadTarget::Base => poet_vm_image::Holder::Base,
            ReadAheadTarget::Shared(index) => poet_vm_image::Holder::Shared(index),
        }
    }

    /// Converts a `poet-vm-image` [`Holder`](poet_vm_image::Holder) into a read-ahead target.
    pub fn from_holder(holder: poet_vm_image::Holder) -> ReadAheadTarget {
        match holder {
            poet_vm_image::Holder::Image => ReadAheadTarget::Image,
            poet_vm_image::Holder::Base => ReadAheadTarget::Base,
            poet_vm_image::Holder::Shared(index) => ReadAheadTarget::Shared(index),
        }
    }
}

/// Maximum gap between adjacent read-ahead extents that [`ReadAheadRange::coalesce`] merges.
///
/// Calibrated to merge intra-cluster gaps (`<= 64 KiB`) and amortize `F_RDADVISE` syscalls while
/// preserving separation across `>= 256 KiB` gaps so unused image regions are not prefetched.
pub const DEFAULT_READ_AHEAD_MAX_GAP_BYTES: u64 = 64 << 10;

/// Maximum concurrent cold-image read-ahead workers before NVMe queue contention degrades
/// co-executing GPU decode tail latency.
pub const DEFAULT_MAX_PARALLEL_READ_AHEAD: usize = 4;

/// One caller-supplied byte range `[offset, offset + len)` to prefetch once via file-descriptor
/// read-ahead (`F_RDADVISE`) when a cold runner starts, without retaining state in `poet-vm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadAheadRange {
    /// Which image file the range lies in.
    pub target: ReadAheadTarget,
    /// Byte offset inside that file.
    pub offset: u64,
    /// Length in bytes; zero-length ranges are ignored.
    pub len: u64,
}

impl ReadAheadRange {
    /// Builds a read-ahead range for `target`.
    pub const fn new(target: ReadAheadTarget, offset: u64, len: u64) -> ReadAheadRange {
        ReadAheadRange {
            target,
            offset,
            len,
        }
    }

    /// Builds a read-ahead range for shared image `index`.
    pub const fn shared(index: u16, offset: u64, len: u64) -> ReadAheadRange {
        ReadAheadRange {
            target: ReadAheadTarget::Shared(index),
            offset,
            len,
        }
    }

    /// Builds a read-ahead range from a `(Holder, offset, len)` tuple returned by
    /// `poet_vm_image::ReadSet::ranges`.
    pub fn from_holder(holder: poet_vm_image::Holder, offset: u64, len: u64) -> ReadAheadRange {
        ReadAheadRange {
            target: ReadAheadTarget::from_holder(holder),
            offset,
            len,
        }
    }

    /// Returns the `(Holder, offset, len)` tuple expected by `HvfPlatform::read_ahead_image`.
    pub fn into_holder_tuple(self) -> (poet_vm_image::Holder, u64, u64) {
        (self.target.holder(), self.offset, self.len)
    }

    /// Coalesces overlapping or nearby ranges per target when the gap between them is at most
    /// `max_gap_bytes`, dropping zero-length entries.
    ///
    /// Gaps strictly greater than `max_gap_bytes` remain separate so cold prefetch never bridges
    /// large unused regions between active clusters.
    pub fn coalesce(ranges: &[ReadAheadRange], max_gap_bytes: u64) -> Vec<ReadAheadRange> {
        let mut keyed: Vec<((u8, u16), ReadAheadTarget, u64, u64)> = ranges
            .iter()
            .filter(|r| r.len > 0)
            .map(|r| {
                let key = match r.target {
                    ReadAheadTarget::Image => (0u8, 0u16),
                    ReadAheadTarget::Base => (1u8, 0u16),
                    ReadAheadTarget::Shared(idx) => (2u8, idx),
                };
                (key, r.target, r.offset, r.offset.saturating_add(r.len))
            })
            .collect();
        keyed.sort_unstable_by_key(|&(key, _, start, end)| (key, start, end));

        let mut merged: Vec<ReadAheadRange> = Vec::with_capacity(keyed.len());
        for (_, target, start, end) in keyed {
            if let Some(last) = merged.last_mut() {
                if last.target == target {
                    let last_end = last.offset.saturating_add(last.len);
                    if start <= last_end.saturating_add(max_gap_bytes) {
                        let new_end = last_end.max(end);
                        last.len = new_end.saturating_sub(last.offset);
                        continue;
                    }
                }
            }
            merged.push(ReadAheadRange {
                target,
                offset: start,
                len: end.saturating_sub(start),
            });
        }
        merged
    }

    /// Computes the exact layer image v2 metadata prefix `[0, data_off)` for `path` by reading only
    /// its 256-byte header, without mapping or faulting the file body into the page cache.
    pub fn layer_metadata(target: ReadAheadTarget, path: &Path) -> Result<ReadAheadRange, String> {
        use std::io::Read as _;
        let mut file = std::fs::File::open(path)
            .map_err(|error| format!("cannot open layer image {}: {error}", path.display()))?;
        let file_len = file
            .metadata()
            .map_err(|error| format!("cannot stat layer image {}: {error}", path.display()))?
            .len();
        let mut header = [0u8; 256];
        file.read_exact(&mut header).map_err(|error| {
            format!(
                "cannot read 256-byte layer header from {}: {error}",
                path.display()
            )
        })?;
        if &header[0..8] != b"CARBOYIM" {
            return Err(format!(
                "{} is not a layer image (invalid magic)",
                path.display()
            ));
        }
        let u32_at = |at: usize| {
            u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        };
        let u64_at = |at: usize| {
            u64::from_le_bytes([
                header[at],
                header[at + 1],
                header[at + 2],
                header[at + 3],
                header[at + 4],
                header[at + 5],
                header[at + 6],
                header[at + 7],
            ])
        };
        let version = u32_at(8);
        if version != poet_vm_image::VERSION {
            return Err(format!(
                "unsupported layer image version {version} in {} (expected {})",
                path.display(),
                poet_vm_image::VERSION
            ));
        }
        let count = u64::from(u32_at(16));
        let numbers = u64::from(u32_at(20));
        let paths_len = u64_at(24);
        let slots = u64_at(32);
        let data_len = u64_at(40);
        let shared = u64::from(u32_at(136));
        if shared > poet_vm_image::MAX_SHARED as u64 {
            return Err(format!(
                "invalid shared image count {shared} in {}",
                path.display()
            ));
        }
        let layout = poet_vm_image::Layout::new(count, numbers, paths_len, slots, data_len, shared)
            .ok_or_else(|| format!("layer header layout overflow in {}", path.display()))?;
        if file_len != layout.total {
            return Err(format!(
                "layer image {} length {file_len} does not match header total {}",
                path.display(),
                layout.total
            ));
        }
        Ok(ReadAheadRange::new(target, 0, layout.data_off))
    }

    /// Builds a cold read-ahead plan for shared image `shared_index`: its exact layer image v2
    /// metadata prefix plus `data_ranges`, coalesced across gaps of at most `max_gap_bytes`.
    pub fn for_cold_shared(
        shared_index: u16,
        image_path: &Path,
        data_ranges: &[ReadAheadRange],
        max_gap_bytes: u64,
    ) -> Result<Vec<ReadAheadRange>, String> {
        let meta =
            ReadAheadRange::layer_metadata(ReadAheadTarget::Shared(shared_index), image_path)?;
        let mut combined = Vec::with_capacity(data_ranges.len() + 1);
        combined.push(meta);
        combined.extend_from_slice(data_ranges);
        Ok(ReadAheadRange::coalesce(&combined, max_gap_bytes))
    }
}

/// Writes `ranges` to `path` in the line-oriented format expected by `--read-ahead`.
pub fn write_read_ahead_file(path: &Path, ranges: &[ReadAheadRange]) -> std::io::Result<()> {
    use std::fmt::Write as _;
    let mut text = String::new();
    for range in ranges {
        match range.target {
            ReadAheadTarget::Image => {
                let _ = writeln!(text, "image {} {}", range.offset, range.len);
            }
            ReadAheadTarget::Base => {
                let _ = writeln!(text, "base {} {}", range.offset, range.len);
            }
            ReadAheadTarget::Shared(index) => {
                let _ = writeln!(text, "shared:{index} {} {}", range.offset, range.len);
            }
        }
    }
    std::fs::write(path, text)
}

/// Reads `--read-ahead` byte ranges from `path`.
pub fn read_read_ahead_file(path: &Path) -> Result<Vec<ReadAheadRange>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let mut ranges = Vec::new();
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(kind) = parts.next() else {
            continue;
        };
        let (Some(off_s), Some(len_s), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!(
                "invalid read-ahead entry on line {}: expected `<target> <offset> <len>`",
                line_no + 1
            ));
        };
        let target = if kind == "image" {
            ReadAheadTarget::Image
        } else if kind == "base" {
            ReadAheadTarget::Base
        } else if let Some(rest) = kind.strip_prefix("shared:") {
            let index = rest.parse::<u16>().map_err(|_| {
                format!("invalid shared image index on line {}: {kind}", line_no + 1)
            })?;
            ReadAheadTarget::Shared(index)
        } else {
            return Err(format!(
                "unknown read-ahead target on line {}: {kind}",
                line_no + 1
            ));
        };
        let offset = off_s
            .parse::<u64>()
            .map_err(|_| format!("invalid read-ahead offset on line {}: {off_s}", line_no + 1))?;
        let len = len_s
            .parse::<u64>()
            .map_err(|_| format!("invalid read-ahead length on line {}: {len_s}", line_no + 1))?;
        ranges.push(ReadAheadRange {
            target,
            offset,
            len,
        });
    }
    Ok(ranges)
}
