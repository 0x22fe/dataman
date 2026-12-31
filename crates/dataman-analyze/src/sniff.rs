//! File-type sniffing from the bytes already read.

/// MIME type from magic bytes, if recognised.
#[must_use]
pub fn sniff_mime(header_and_prefix: &[u8]) -> Option<String> {
    infer::get(header_and_prefix).map(|kind| kind.mime_type().to_string())
}

/// True when a raw similarity hash would say little.
///
/// Compressed containers, media that is already compressed, and high-entropy
/// data are skipped, as the plan requires.
#[must_use]
pub fn is_compressed_or_encrypted(mime: Option<&str>, entropy_milli: i64, header: &[u8]) -> bool {
    if entropy_milli >= 7500 {
        return true;
    }
    if looks_encrypted(header) {
        return true;
    }
    let Some(mime) = mime else {
        return false;
    };
    mime.starts_with("image/")
        || mime.starts_with("audio/")
        || mime.starts_with("video/")
        || mime.starts_with("application/zip")
        || mime.starts_with("application/gzip")
        || mime.starts_with("application/x-gzip")
        || mime.starts_with("application/zstd")
        || mime.starts_with("application/x-xz")
        || mime.starts_with("application/x-bzip")
        || mime.starts_with("application/x-7z")
        || mime.starts_with("application/vnd.rar")
        || mime.starts_with("application/x-rar")
        || mime == "application/pdf"
}

fn looks_encrypted(header: &[u8]) -> bool {
    header.starts_with(b"-----BEGIN") && header.windows(9).any(|window| window == b"ENCRYPTED")
}
