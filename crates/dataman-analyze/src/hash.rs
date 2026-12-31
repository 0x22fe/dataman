//! Incremental SHA-256, entropy, compression samples and TLSH.

use std::io::Write;

use dataman_model::RawHashStatus;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use sha2::{Digest, Sha256};
use tlsh2::TlshDefaultBuilder;

use crate::sniff::is_compressed_or_encrypted;

/// First 16 MB of a file, the TLSH window used by this build.
pub const RAW_HASH_LIMIT: usize = 16 * 1024 * 1024;

/// Sample size used for the compression estimate.
const SAMPLE_BYTES: usize = 64 * 1024;

/// After this many bytes, take a middle compression sample.
const BLOCK_FOR_MIDDLE: u64 = 1024 * 1024;

/// Running analysis of one file's bytes.
pub struct PassState {
    hasher: Sha256,
    counts: [u64; 256],
    total: u64,
    header: Vec<u8>,
    sniff: Vec<u8>,
    kept: Option<Vec<u8>>,
    keep_limit: u64,
    tlsh: TlshDefaultBuilder,
    tlsh_fed: usize,
    samples: Vec<Vec<u8>>,
}

impl PassState {
    /// Start a pass. `keep_limit` is 0 when the file must not stay in memory.
    #[must_use]
    pub fn new(keep_limit: u64) -> Self {
        Self {
            hasher: Sha256::new(),
            counts: [0; 256],
            total: 0,
            header: Vec::with_capacity(16),
            sniff: Vec::with_capacity(8192),
            kept: if keep_limit > 0 {
                Some(Vec::new())
            } else {
                None
            },
            keep_limit,
            tlsh: TlshDefaultBuilder::new(),
            tlsh_fed: 0,
            samples: Vec::new(),
        }
    }

    /// Feed one block.
    pub fn update(&mut self, block: &[u8]) {
        if block.is_empty() {
            return;
        }
        self.hasher.update(block);
        for byte in block {
            self.counts[*byte as usize] += 1;
        }
        if self.header.len() < 16 {
            let need = 16 - self.header.len();
            self.header
                .extend_from_slice(&block[..need.min(block.len())]);
        }
        if self.sniff.len() < 8192 {
            let need = 8192 - self.sniff.len();
            self.sniff
                .extend_from_slice(&block[..need.min(block.len())]);
        }
        if let Some(kept) = self.kept.as_mut() {
            let remaining = self.keep_limit.saturating_sub(kept.len() as u64) as usize;
            if remaining > 0 {
                kept.extend_from_slice(&block[..remaining.min(block.len())]);
            }
            if kept.len() as u64 > self.keep_limit {
                self.kept = None;
            }
        }
        if self.tlsh_fed < RAW_HASH_LIMIT {
            let take = (RAW_HASH_LIMIT - self.tlsh_fed).min(block.len());
            self.tlsh.update(&block[..take]);
            self.tlsh_fed += take;
        }
        self.take_sample(block);
        self.total += block.len() as u64;
    }

    fn take_sample(&mut self, block: &[u8]) {
        if self.samples.len() >= 3 {
            return;
        }
        let take = SAMPLE_BYTES.min(block.len());
        if take == 0 {
            return;
        }
        if self.samples.is_empty() {
            self.samples.push(block[..take].to_vec());
            return;
        }
        if self.samples.len() == 1 && self.total >= BLOCK_FOR_MIDDLE {
            self.samples.push(block[..take].to_vec());
            return;
        }
        if self.samples.len() == 2 {
            self.samples.push(block[..take].to_vec());
        }
    }

    /// Bytes used to sniff the file type.
    #[must_use]
    pub fn sniff_bytes(&self) -> &[u8] {
        &self.sniff
    }

    /// Finish the pass.
    #[must_use]
    pub fn finish(self, mime: Option<&str>) -> PassResult {
        let sha256: [u8; 32] = self.hasher.finalize().into();
        let entropy_milli = entropy_milli(&self.counts, self.total);
        let sample_permille = compression_permille(&self.samples);
        let skip_raw = is_compressed_or_encrypted(mime, entropy_milli, &self.header);
        let (raw_hash, raw_hash_status) = if skip_raw {
            (None, RawHashStatus::Skipped)
        } else {
            finish_tlsh(self.tlsh, self.total, self.tlsh_fed)
        };
        PassResult {
            sha256,
            size: self.total,
            header: self.header,
            entropy_milli,
            sample_permille,
            raw_hash,
            raw_hash_status,
            kept: self.kept,
        }
    }
}

/// Values produced by one pass.
pub struct PassResult {
    /// SHA-256 of the whole file.
    pub sha256: [u8; 32],
    /// Bytes read.
    pub size: u64,
    /// First 16 bytes, or fewer for a short file.
    pub header: Vec<u8>,
    /// Entropy in bits per byte times 1000.
    pub entropy_milli: i64,
    /// Compressed size of samples, per 1000, if samples were taken.
    pub sample_permille: Option<i64>,
    /// TLSH bytes, when a hash was produced.
    pub raw_hash: Option<Vec<u8>>,
    /// Why the raw hash is present or missing.
    pub raw_hash_status: RawHashStatus,
    /// Whole file, when it fitted in the keep limit.
    pub kept: Option<Vec<u8>>,
}

fn entropy_milli(counts: &[u64; 256], total: u64) -> i64 {
    if total == 0 {
        return 0;
    }
    let total_f = total as f64;
    let mut entropy = 0.0;
    for count in counts {
        if *count == 0 {
            continue;
        }
        let p = *count as f64 / total_f;
        entropy -= p * p.log2();
    }
    let milli = (entropy * 1000.0).round() as i64;
    milli.clamp(0, 8000)
}

fn compression_permille(samples: &[Vec<u8>]) -> Option<i64> {
    if samples.is_empty() {
        return None;
    }
    let mut raw = 0_u64;
    let mut compressed = 0_u64;
    for sample in samples {
        raw += sample.len() as u64;
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        if encoder.write_all(sample).is_err() {
            return None;
        }
        match encoder.finish() {
            Ok(bytes) => compressed += bytes.len() as u64,
            Err(_) => return None,
        }
    }
    if raw == 0 {
        return None;
    }
    Some(((compressed * 1000) / raw) as i64)
}

fn finish_tlsh(
    builder: TlshDefaultBuilder,
    total: u64,
    fed: usize,
) -> (Option<Vec<u8>>, RawHashStatus) {
    if total < 50 {
        return (None, RawHashStatus::TooSmall);
    }
    match builder.build() {
        Some(hash) => {
            let status = if total > RAW_HASH_LIMIT as u64 || fed >= RAW_HASH_LIMIT {
                RawHashStatus::First16MbOnly
            } else {
                RawHashStatus::Ok
            };
            (Some(hash.hash().to_vec()), status)
        }
        None => (None, RawHashStatus::TooUniform),
    }
}
