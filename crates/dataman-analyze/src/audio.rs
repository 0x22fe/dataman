//! Audio fingerprinting with Chromaprint.

use std::io::Cursor;

use rusty_chromaprint::{Configuration, Fingerprinter};

/// Chromaprint algorithm version stored with each hash.
pub const CHROMAPRINT_VERSION: i64 = 1;

/// Audio fingerprint plus duration in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTypeHash {
    /// Packed fingerprint words.
    pub hash: Vec<u8>,
    /// Duration in milliseconds.
    pub duration_ms: u64,
}

/// Failure while hashing audio.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AudioHashError {
    /// The format is not decoded in this revision.
    #[error("audio format is not supported")]
    Unsupported,
    /// Decoding failed.
    #[error("audio decode failed: {0}")]
    Decode(String),
    /// The clip is too short to fingerprint.
    #[error("audio is too short to fingerprint")]
    TooShort,
}

/// Fingerprint WAV or FLAC bytes.
///
/// # Errors
///
/// Returns [`AudioHashError`] when the file cannot be decoded.
pub fn hash_audio(bytes: &[u8], mime: Option<&str>) -> Result<AudioTypeHash, AudioHashError> {
    let decoded = decode_audio(bytes, mime)?;
    fingerprint(&decoded)
}

struct DecodedAudio {
    samples: Vec<i16>,
    sample_rate: u32,
    channels: u32,
}

fn decode_audio(bytes: &[u8], mime: Option<&str>) -> Result<DecodedAudio, AudioHashError> {
    if bytes.starts_with(b"RIFF") || mime == Some("audio/wav") || mime == Some("audio/x-wav") {
        return decode_wav(bytes);
    }
    if bytes.starts_with(b"fLaC") || mime == Some("audio/flac") {
        return decode_flac(bytes);
    }
    Err(AudioHashError::Unsupported)
}

fn decode_wav(bytes: &[u8]) -> Result<DecodedAudio, AudioHashError> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes))
        .map_err(|error| AudioHashError::Decode(error.to_string()))?;
    let spec = reader.spec();
    let channels = u32::from(spec.channels.max(1));
    let sample_rate = spec.sample_rate.max(1);
    let mut samples = Vec::new();
    match spec.sample_format {
        hound::SampleFormat::Int => {
            for sample in reader.samples::<i32>() {
                let value = sample.map_err(|error| AudioHashError::Decode(error.to_string()))?;
                let shift = spec.bits_per_sample.saturating_sub(16);
                let scaled = if spec.bits_per_sample >= 16 {
                    value >> shift
                } else {
                    value << (16 - spec.bits_per_sample)
                };
                samples.push(scaled.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16);
            }
        }
        hound::SampleFormat::Float => {
            for sample in reader.samples::<f32>() {
                let value = sample.map_err(|error| AudioHashError::Decode(error.to_string()))?;
                samples.push((value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16);
            }
        }
    }
    Ok(DecodedAudio {
        samples,
        sample_rate,
        channels,
    })
}

fn decode_flac(bytes: &[u8]) -> Result<DecodedAudio, AudioHashError> {
    let mut reader = claxon::FlacReader::new(Cursor::new(bytes))
        .map_err(|error| AudioHashError::Decode(error.to_string()))?;
    let info = reader.streaminfo();
    let channels = info.channels.max(1);
    let sample_rate = info.sample_rate.max(1);
    let bits = info.bits_per_sample.max(1);
    let mut samples = Vec::new();
    for sample in reader.samples() {
        let value = sample.map_err(|error| AudioHashError::Decode(error.to_string()))?;
        let shift = bits.saturating_sub(16);
        let scaled = if bits >= 16 {
            value >> shift
        } else {
            value << (16 - bits)
        };
        samples.push(scaled.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16);
    }
    Ok(DecodedAudio {
        samples,
        sample_rate,
        channels,
    })
}

fn fingerprint(audio: &DecodedAudio) -> Result<AudioTypeHash, AudioHashError> {
    if audio.samples.len() < audio.channels as usize * audio.sample_rate as usize / 2 {
        return Err(AudioHashError::TooShort);
    }
    let frames = audio.samples.len() / audio.channels.max(1) as usize;
    let duration_ms = (frames as u64).saturating_mul(1000) / u64::from(audio.sample_rate.max(1));
    let config = Configuration::preset_test2();
    let mut printer = Fingerprinter::new(&config);
    printer
        .start(audio.sample_rate, audio.channels)
        .map_err(|error| AudioHashError::Decode(format!("{error:?}")))?;
    printer.consume(&audio.samples);
    printer.finish();
    let words = printer.fingerprint();
    if words.is_empty() {
        return Err(AudioHashError::TooShort);
    }
    let mut hash = Vec::with_capacity(words.len() * 4);
    for word in words {
        hash.extend_from_slice(&word.to_le_bytes());
    }
    Ok(AudioTypeHash { hash, duration_ms })
}

/// Similarity of two Chromaprint fingerprints, 0 to 1000.
#[must_use]
pub fn chromaprint_score(left: &[u8], right: &[u8]) -> u32 {
    let left_words = words(left);
    let right_words = words(right);
    if left_words.is_empty() || right_words.is_empty() {
        return 0;
    }
    let shorter = left_words.len().min(right_words.len());
    let longer = left_words.len().max(right_words.len());
    if shorter * 10 < longer * 8 {
        return 0;
    }
    let mut best = 0_u32;
    let max_offset = longer.saturating_sub(shorter).min(32);
    let (base, other) = if left_words.len() <= right_words.len() {
        (&left_words, &right_words)
    } else {
        (&right_words, &left_words)
    };
    for offset in 0..=max_offset {
        if offset + base.len() > other.len() {
            break;
        }
        let mut matching_bits = 0_u32;
        for (index, word) in base.iter().enumerate() {
            matching_bits += 32 - (word ^ other[offset + index]).count_ones();
        }
        let total = (base.len() as u32).saturating_mul(32).max(1);
        let score = matching_bits.saturating_mul(1000) / total;
        if score > best {
            best = score;
        }
    }
    best
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect()
}

/// True when two durations agree within 5 percent or one second.
#[must_use]
pub fn durations_agree(left_ms: u64, right_ms: u64) -> bool {
    let diff = left_ms.abs_diff(right_ms);
    if diff <= 1000 {
        return true;
    }
    let longest = left_ms.max(right_ms).max(1);
    diff.saturating_mul(100) / longest <= 5
}
