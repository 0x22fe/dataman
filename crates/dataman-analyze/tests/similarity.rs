//! Type hashes, two-signal matching, HEIC, labelled samples and search.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Cursor;

use dataman_analyze::{
    FileKindGuess, HashedFile, MatchLimits, MemoryBudget, classify_mime, extract_text, find_pairs,
    hash_typed, heic_enabled, looks_like_heic, pair_matches, preview_pair, search_pdq,
};
use dataman_model::TypeHashStatus;
use image::{ImageBuffer, ImageFormat, Rgb};

fn budget() -> MemoryBudget {
    MemoryBudget::default()
}

fn pattern(seed: u8, width: u32, height: u32) -> ImageBuffer<Rgb<u8>, Vec<u8>> {
    ImageBuffer::from_fn(width, height, |x, y| {
        let checker: u8 = if (x / 12 + y / 12 + u32::from(seed) / 40) % 2 == 0 {
            30
        } else {
            200
        };
        let stripe = ((x.wrapping_mul(3) + y.wrapping_mul(5) + u32::from(seed)) % 64) as u8;
        Rgb([
            checker.wrapping_add(stripe / 2),
            checker.wrapping_add(seed / 3),
            255_u8.wrapping_sub(checker).wrapping_add(stripe / 3),
        ])
    })
}

fn encode(image: &ImageBuffer<Rgb<u8>, Vec<u8>>, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), format)
        .unwrap();
    bytes
}

fn hashed(id: i64, bytes: &[u8], mime: &str, kind: FileKindGuess) -> HashedFile {
    let typed = hash_typed(bytes, Some(mime), kind, &budget());
    HashedFile {
        content_id: id,
        algorithm: typed.algorithm,
        hash: typed.hash,
        quality: typed.quality,
        size: bytes.len() as i64,
        mime: Some(mime.to_string()),
        media_json: typed.media_json,
        raw_hash: None,
    }
}

#[test]
fn similar_png_and_jpeg_match_with_two_signals() {
    let image = pattern(40, 192, 192);
    let png = encode(&image, ImageFormat::Png);
    let jpeg = encode(&image, ImageFormat::Jpeg);
    let left = hashed(1, &png, "image/png", FileKindGuess::Image);
    let right = hashed(2, &jpeg, "image/jpeg", FileKindGuess::Image);
    assert_eq!(
        hash_typed(&png, Some("image/png"), FileKindGuess::Image, &budget()).status,
        TypeHashStatus::Done
    );
    assert!(pair_matches(&left, &right, MatchLimits::default()).is_some());
}

#[test]
fn different_images_do_not_match() {
    let left_png = encode(&pattern(10, 192, 192), ImageFormat::Png);
    let right = ImageBuffer::from_fn(192, 192, |x, y| {
        Rgb([
            ((x * 7 + y * 3) % 256) as u8,
            ((y * 11) % 256) as u8,
            ((x * 13 + 40) % 256) as u8,
        ])
    });
    let right_png = encode(&right, ImageFormat::Png);
    let left = hashed(1, &left_png, "image/png", FileKindGuess::Image);
    let right = hashed(2, &right_png, "image/png", FileKindGuess::Image);
    assert!(pair_matches(&left, &right, MatchLimits::default()).is_none());
}

#[test]
fn one_signal_is_not_enough() {
    let image = pattern(40, 192, 192);
    let png = encode(&image, ImageFormat::Png);
    let mut left = hashed(1, &png, "image/png", FileKindGuess::Image);
    let mut right = hashed(2, &png, "image/png", FileKindGuess::Image);
    left.media_json = Some("{\"width\":96,\"height\":96}".to_string());
    right.media_json = Some("{\"width\":10,\"height\":400}".to_string());
    right.size = 10;
    left.size = 10_000;
    assert!(pair_matches(&left, &right, MatchLimits::default()).is_none());
}

#[test]
fn near_text_matches_and_unrelated_text_does_not() {
    let original =
        b"the quick brown fox jumps over the lazy dog and keeps running through the field";
    let edited = b"the quick brown fox jumps over the lazy dog and keeps running through the yard";
    let other = b"completely different words about tax forms invoices and quarterly reports only";
    let a = hashed(1, original, "text/plain", FileKindGuess::Document);
    let b = hashed(2, edited, "text/plain", FileKindGuess::Document);
    let c = hashed(3, other, "text/plain", FileKindGuess::Document);
    assert!(pair_matches(&a, &b, MatchLimits::default()).is_some());
    assert!(pair_matches(&a, &c, MatchLimits::default()).is_none());
}

#[test]
fn pdf_text_extracts_and_near_pdfs_match() {
    let original = pdf_with_text(
        "the quick brown fox jumps over the lazy dog and keeps running through the field",
    );
    let edited = pdf_with_text(
        "the quick brown fox jumps over the lazy dog and keeps running through the yard",
    );
    let other = pdf_with_text(
        "completely different words about tax forms invoices and quarterly reports only",
    );
    let extracted = extract_text(&original, Some("application/pdf")).unwrap();
    assert!(extracted.contains("quick brown fox"));
    let a = hashed(1, &original, "application/pdf", FileKindGuess::Document);
    let b = hashed(2, &edited, "application/pdf", FileKindGuess::Document);
    let c = hashed(3, &other, "application/pdf", FileKindGuess::Document);
    assert_eq!(
        hash_typed(
            &original,
            Some("application/pdf"),
            FileKindGuess::Document,
            &budget()
        )
        .status,
        TypeHashStatus::Done
    );
    assert!(pair_matches(&a, &b, MatchLimits::default()).is_some());
    assert!(pair_matches(&a, &c, MatchLimits::default()).is_none());
}

#[test]
fn damaged_pdf_does_not_crash() {
    let junk = b"%PDF-1.4\nthis is not a valid pdf body";
    let hashed = hash_typed(
        junk,
        Some("application/pdf"),
        FileKindGuess::Document,
        &budget(),
    );
    assert_ne!(hashed.status, TypeHashStatus::Done);
    assert!(extract_text(junk, Some("application/pdf")).is_err());
}

#[test]
fn wav_fingerprint_matches_same_tone() {
    let left = wav_melody(0, 10.0);
    let right = wav_melody(0, 10.0);
    let other = wav_melody(1, 10.0);
    let a = hashed(1, &left, "audio/wav", FileKindGuess::Audio);
    let b = hashed(2, &right, "audio/wav", FileKindGuess::Audio);
    let c = hashed(3, &other, "audio/wav", FileKindGuess::Audio);
    assert_eq!(
        hash_typed(&left, Some("audio/wav"), FileKindGuess::Audio, &budget()).status,
        TypeHashStatus::Done
    );
    assert!(pair_matches(&a, &b, MatchLimits::default()).is_some());
    assert!(pair_matches(&a, &c, MatchLimits::default()).is_none());
}

#[test]
fn damaged_heic_returns_error_or_unsupported() {
    let mut junk = b"xxxxftypheic".to_vec();
    junk.extend(std::iter::repeat_n(0_u8, 64));
    assert!(looks_like_heic(&junk));
    let hashed = hash_typed(&junk, Some("image/heic"), FileKindGuess::Image, &budget());
    assert!(matches!(
        hashed.status,
        TypeHashStatus::Failed | TypeHashStatus::Unsupported
    ));
}

#[cfg(feature = "heic")]
#[test]
fn heic_matches_jpeg_of_the_same_picture() {
    assert!(heic_enabled());
    let image = pattern(70, 192, 192);
    let jpeg = encode(&image, ImageFormat::Jpeg);
    let mut rgba = Vec::new();
    for pixel in image.pixels() {
        rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
    }
    let heic = heifer::encode_rgba8(
        192,
        192,
        &rgba,
        &heifer::EncodeOptions::new().with_quality(90),
    )
    .unwrap();
    let left = hashed(1, &jpeg, "image/jpeg", FileKindGuess::Image);
    let right = hashed(2, &heic, "image/heic", FileKindGuess::Image);
    let distance = pair_matches(&left, &right, MatchLimits::default());
    assert!(
        distance.is_some(),
        "HEIC and JPEG of the same picture should match, hashes {:?} {:?}",
        left.hash,
        right.hash
    );
}

#[cfg(not(feature = "heic"))]
#[test]
fn heic_is_unsupported_without_the_feature() {
    assert!(!heic_enabled());
    let mut junk = b"xxxxftypheic".to_vec();
    junk.extend(std::iter::repeat_n(1_u8, 32));
    let hashed = hash_typed(&junk, Some("image/heic"), FileKindGuess::Image, &budget());
    assert_eq!(hashed.status, TypeHashStatus::Unsupported);
}

#[test]
fn labelled_sample_set_precision_and_recall() {
    let mut files = Vec::new();
    let mut labels = Vec::new();
    let base = pattern(30, 192, 192);
    files.push(hashed(
        1,
        &encode(&base, ImageFormat::Png),
        "image/png",
        FileKindGuess::Image,
    ));
    labels.push("photo-a");
    files.push(hashed(
        2,
        &encode(&base, ImageFormat::Jpeg),
        "image/jpeg",
        FileKindGuess::Image,
    ));
    labels.push("photo-a");
    files.push(hashed(
        3,
        &encode(
            &ImageBuffer::from_fn(192, 192, |x, y| {
                Rgb([
                    ((x * 7 + y * 3) % 256) as u8,
                    ((y * 11) % 256) as u8,
                    ((x * 13 + 40) % 256) as u8,
                ])
            }),
            ImageFormat::Png,
        ),
        "image/png",
        FileKindGuess::Image,
    ));
    labels.push("photo-b");
    let text_a = b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
    let text_a2 = b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda nu";
    let text_b = b"invoice total amount due payment received thank you for your business order";
    files.push(hashed(4, text_a, "text/plain", FileKindGuess::Document));
    labels.push("note-a");
    files.push(hashed(5, text_a2, "text/plain", FileKindGuess::Document));
    labels.push("note-a");
    files.push(hashed(6, text_b, "text/plain", FileKindGuess::Document));
    labels.push("note-b");

    let pairs = find_pairs(&files, MatchLimits::default());
    let mut true_pos = 0;
    let mut false_pos = 0;
    for pair in &pairs {
        let left = labels[(pair.content_a - 1) as usize];
        let right = labels[(pair.content_b - 1) as usize];
        if left == right {
            true_pos += 1;
        } else {
            false_pos += 1;
        }
    }
    let expected = 2; // photo-a pair and note-a pair
    let recall = true_pos as f64 / expected as f64;
    let precision = if true_pos + false_pos == 0 {
        1.0
    } else {
        true_pos as f64 / (true_pos + false_pos) as f64
    };
    assert!(recall >= 1.0, "recall {recall} pairs {pairs:?}");
    assert!(precision >= 1.0, "precision {precision} pairs {pairs:?}");
}

#[test]
fn preview_and_diff_for_text() {
    let preview = preview_pair(
        b"hello world\nsecond line\n",
        b"hello world\nchanged line\n",
        Some("text/plain"),
        Some("text/plain"),
        false,
        &budget(),
    )
    .unwrap();
    assert!(!preview.diff.is_empty());
    assert!(
        preview_pair(
            b"secret",
            b"secret",
            Some("text/plain"),
            Some("text/plain"),
            true,
            &budget()
        )
        .is_none()
    );
}

#[test]
fn classify_image_mime() {
    assert_eq!(classify_mime(Some("image/jpeg")), FileKindGuess::Image);
}

#[test]
#[ignore = "benchmark; run with --ignored"]
fn record_similarity_search_speed() {
    let mut corpus = Vec::new();
    for index in 0..200_000_u32 {
        let mut hash = [0_u8; 32];
        hash[0..4].copy_from_slice(&index.to_le_bytes());
        hash[4] = (index % 251) as u8;
        corpus.push(hash);
    }
    let mut queries = Vec::new();
    for index in 0..200_u32 {
        queries.push([0xff_u8; 32]);
        let _ = index;
    }
    let started = std::time::Instant::now();
    let hits = std::hint::black_box(search_pdq(
        std::hint::black_box(&corpus),
        std::hint::black_box(&queries),
        31,
    ));
    let elapsed = started.elapsed();
    println!(
        "similarity search: {} hashes, {} queries, {} hits, {:.6} s",
        corpus.len(),
        queries.len(),
        hits,
        elapsed.as_secs_f64()
    );
    assert_eq!(hits, 0);
    assert!(
        elapsed.as_secs_f64() < 5.0,
        "similarity search slowed down to {elapsed:?}"
    );
}

fn pdf_with_text(text: &str) -> Vec<u8> {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)");
    let stream = format!("BT /F1 12 Tf 10 100 Td ({escaped}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn wav_melody(kind: u8, seconds: f32) -> Vec<u8> {
    let sample_rate = 22_050;
    let samples = (sample_rate as f32 * seconds) as usize;
    let mut pcm = Vec::with_capacity(samples);
    let notes_a = [261.63, 329.63, 392.00, 523.25, 392.00, 329.63];
    let notes_b = [196.00, 246.94, 293.66, 196.00, 440.00, 349.23];
    let notes = if kind == 0 { notes_a } else { notes_b };
    for index in 0..samples {
        let t = index as f32 / sample_rate as f32;
        let note = notes[(t * 3.0) as usize % notes.len()];
        let noise = if kind == 0 {
            0.0
        } else {
            (((index * 1103515245 + 12345) % 2000) as f32) - 1000.0
        };
        let sample = (t * note * std::f32::consts::TAU).sin() * 11_000.0 + noise;
        pcm.push(sample.clamp(-32_000.0, 32_000.0) as i16);
    }
    let mut cursor = Cursor::new(Vec::new());
    {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::new(&mut cursor, spec).unwrap();
        for sample in pcm {
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().unwrap();
    }
    cursor.into_inner()
}
