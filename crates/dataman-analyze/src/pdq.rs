//! PDQ image hash: 256-bit perceptual hash of a decoded picture.
//!
//! The steps follow Meta's PDQ: luminance, two-pass Jarosz downsample to
//! 64×64, quality from gradients, then a DCT that keeps slots 1–16.

/// PDQ algorithm version stored with each hash.
pub const PDQ_VERSION: i64 = 1;

/// Match limit used by the plan.
pub const PDQ_MATCH_LIMIT: u32 = 31;

/// Lowest quality that may take part in a match.
pub const PDQ_MIN_QUALITY: i64 = 50;

const MIN_HASHABLE_DIM: u32 = 5;
const JAROSZ_PASSES: usize = 2;

/// Hash a packed RGB picture.
#[must_use]
pub fn pdq_hash(width: u32, height: u32, rgb: &[u8]) -> Option<([u8; 32], i64)> {
    if width < MIN_HASHABLE_DIM || height < MIN_HASHABLE_DIM {
        return None;
    }
    let pixels = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?;
    if rgb.len() < pixels.saturating_mul(3) {
        return None;
    }
    let (work_w, work_h, luma) = working_luma(width, height, rgb);
    let buffer = downsample_64(work_w, work_h, &luma);
    let quality = image_quality(&buffer);
    let dct = dct64_to_16(&buffer);
    let median = median_256(&dct);
    let mut hash = [0_u8; 32];
    for (index, value) in dct.iter().enumerate() {
        if *value > median {
            hash[index / 8] |= 1 << (index % 8);
        }
    }
    Some((hash, quality))
}

/// Hamming distance between two 256-bit hashes.
#[must_use]
pub fn hamming256(left: &[u8], right: &[u8]) -> u32 {
    left.iter()
        .zip(right.iter())
        .map(|(a, b)| (a ^ b).count_ones())
        .sum()
}

fn working_luma(width: u32, height: u32, rgb: &[u8]) -> (u32, u32, Vec<f32>) {
    let max_side = width.max(height);
    if max_side <= 512 {
        return (width, height, rgb_to_luma(width, height, rgb));
    }
    let scale = 512.0 / f64::from(max_side);
    let out_w = ((f64::from(width) * scale).round() as u32).max(MIN_HASHABLE_DIM);
    let out_h = ((f64::from(height) * scale).round() as u32).max(MIN_HASHABLE_DIM);
    let mut luma = vec![0.0_f32; (out_w * out_h) as usize];
    for y in 0..out_h {
        let y0 = y.saturating_mul(height) / out_h;
        let y1 = ((y + 1).saturating_mul(height) / out_h)
            .max(y0 + 1)
            .min(height);
        for x in 0..out_w {
            let x0 = x.saturating_mul(width) / out_w;
            let x1 = ((x + 1).saturating_mul(width) / out_w)
                .max(x0 + 1)
                .min(width);
            let mut sum = 0.0_f32;
            let mut count = 0.0_f32;
            for py in y0..y1 {
                for px in x0..x1 {
                    let index = ((py * width + px) * 3) as usize;
                    sum += luma_at(rgb, index);
                    count += 1.0;
                }
            }
            luma[(y * out_w + x) as usize] = if count > 0.0 { sum / count } else { 0.0 };
        }
    }
    (out_w, out_h, luma)
}

fn rgb_to_luma(width: u32, height: u32, rgb: &[u8]) -> Vec<f32> {
    let pixels = (width * height) as usize;
    let mut luma = Vec::with_capacity(pixels);
    for index in 0..pixels {
        luma.push(luma_at(rgb, index * 3));
    }
    luma
}

fn luma_at(rgb: &[u8], index: usize) -> f32 {
    0.299 * f32::from(rgb[index])
        + 0.587 * f32::from(rgb[index + 1])
        + 0.114 * f32::from(rgb[index + 2])
}

fn downsample_64(width: u32, height: u32, luma: &[f32]) -> Vec<f32> {
    if width == 64 && height == 64 {
        return luma.to_vec();
    }
    let rows = height as usize;
    let cols = width as usize;
    let mut buffer1 = luma.to_vec();
    let mut buffer2 = vec![0.0_f32; buffer1.len()];
    let window_rows = jarosz_window(cols, 64);
    let window_cols = jarosz_window(rows, 64);
    jarosz_filter(
        &mut buffer1,
        &mut buffer2,
        rows,
        cols,
        window_rows,
        window_cols,
        JAROSZ_PASSES,
    );
    decimate(&buffer1, rows, cols, 64, 64)
}

fn jarosz_window(old_dimension: usize, new_dimension: usize) -> usize {
    old_dimension.div_ceil(2 * new_dimension)
}

fn jarosz_filter(
    buffer1: &mut [f32],
    buffer2: &mut [f32],
    rows: usize,
    cols: usize,
    window_rows: usize,
    window_cols: usize,
    nreps: usize,
) {
    for _ in 0..nreps {
        box_along_rows(buffer1, buffer2, rows, cols, window_rows.max(1));
        box_along_cols(buffer2, buffer1, rows, cols, window_cols.max(1));
    }
}

fn box_along_rows(input: &[f32], output: &mut [f32], rows: usize, cols: usize, window: usize) {
    for row in 0..rows {
        let start = row * cols;
        box_1d(
            &input[start..start + cols],
            &mut output[start..start + cols],
            cols,
            1,
            window,
        );
    }
}

fn box_along_cols(input: &[f32], output: &mut [f32], rows: usize, cols: usize, window: usize) {
    for col in 0..cols {
        box_1d_strided(input, output, col, rows, cols, window);
    }
}

fn box_1d(input: &[f32], output: &mut [f32], length: usize, stride: usize, window: usize) {
    let half = window.div_ceil(2);
    let phase1 = half.saturating_sub(1);
    let phase2 = window.saturating_sub(half).saturating_add(1);
    let phase3 = length.saturating_sub(window);
    let phase4 = half.saturating_sub(1);
    let mut left = 0;
    let mut right = 0;
    let mut out = 0;
    let mut sum = 0.0_f32;
    let mut current = 0_usize;
    for _ in 0..phase1 {
        if right / stride < length {
            sum += input[right];
            current += 1;
            right += stride;
        }
    }
    for _ in 0..phase2 {
        if right / stride < length {
            sum += input[right];
            current += 1;
            right += stride;
        }
        if current > 0 {
            output[out] = sum / current as f32;
        }
        out += stride;
    }
    for _ in 0..phase3 {
        if right / stride < length {
            sum += input[right];
            right += stride;
        }
        if left / stride < length {
            sum -= input[left];
            left += stride;
        }
        if current > 0 {
            output[out] = sum / current as f32;
        }
        out += stride;
    }
    for _ in 0..phase4 {
        if left / stride < length {
            sum -= input[left];
            current = current.saturating_sub(1);
            left += stride;
        }
        if current > 0 {
            output[out] = sum / current as f32;
        }
        out += stride;
    }
}

fn box_1d_strided(
    input: &[f32],
    output: &mut [f32],
    col: usize,
    rows: usize,
    cols: usize,
    window: usize,
) {
    let mut column_in = vec![0.0_f32; rows];
    let mut column_out = vec![0.0_f32; rows];
    for row in 0..rows {
        column_in[row] = input[row * cols + col];
    }
    box_1d(&column_in, &mut column_out, rows, 1, window);
    for row in 0..rows {
        output[row * cols + col] = column_out[row];
    }
}

fn decimate(
    input: &[f32],
    in_rows: usize,
    in_cols: usize,
    out_rows: usize,
    out_cols: usize,
) -> Vec<f32> {
    let mut out = vec![0.0_f32; out_rows * out_cols];
    for out_i in 0..out_rows {
        let in_i = (((out_i as f32) + 0.5) * in_rows as f32 / out_rows as f32) as usize;
        let in_i = in_i.min(in_rows.saturating_sub(1));
        for out_j in 0..out_cols {
            let in_j = (((out_j as f32) + 0.5) * in_cols as f32 / out_cols as f32) as usize;
            let in_j = in_j.min(in_cols.saturating_sub(1));
            out[out_i * out_cols + out_j] = input[in_i * in_cols + in_j];
        }
    }
    out
}

fn image_quality(buffer: &[f32]) -> i64 {
    let mut gradient_sum = 0_i32;
    for i in 0..63 {
        for j in 0..64 {
            let delta = ((buffer[i * 64 + j] - buffer[(i + 1) * 64 + j]) * 100.0) / 255.0;
            gradient_sum += delta.abs() as i32;
        }
    }
    for i in 0..64 {
        for j in 0..63 {
            let delta = ((buffer[i * 64 + j] - buffer[i * 64 + j + 1]) * 100.0) / 255.0;
            gradient_sum += delta.abs() as i32;
        }
    }
    i64::from((gradient_sum / 90).min(100))
}

fn dct64_to_16(buffer: &[f32]) -> [f32; 256] {
    let dct = dct_matrix();
    let mut temp = [0.0_f32; 16 * 64];
    for i in 0..16 {
        for j in 0..64 {
            let mut sum = 0.0_f32;
            for k in 0..64 {
                sum += dct[i * 64 + k] * buffer[k * 64 + j];
            }
            temp[i * 64 + j] = sum;
        }
    }
    let mut out = [0.0_f32; 256];
    for i in 0..16 {
        for j in 0..16 {
            let mut sum = 0.0_f32;
            for k in 0..64 {
                sum += temp[i * 64 + k] * dct[j * 64 + k];
            }
            out[i * 16 + j] = sum;
        }
    }
    out
}

fn dct_matrix() -> [f32; 16 * 64] {
    let mut matrix = [0.0_f32; 16 * 64];
    let scale = (2.0_f32 / 64.0).sqrt();
    for i in 0..16 {
        for j in 0..64 {
            let angle =
                (std::f32::consts::PI / 2.0 / 64.0) * (i as f32 + 1.0) * (2.0 * j as f32 + 1.0);
            matrix[i * 64 + j] = scale * angle.cos();
        }
    }
    matrix
}

fn median_256(values: &[f32; 256]) -> f32 {
    let mut ordered = *values;
    ordered.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    (ordered[127] + ordered[128]) / 2.0
}
