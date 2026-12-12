//! PNG output for a premultiplied N32 pixmap, encoded in parallel.
//!
//! The image is cut into strips of rows; each strip is filtered and deflated on its own
//! (a fresh dictionary, ending in a sync flush so it stops on a byte boundary), and the
//! raw deflate pieces are concatenated into one zlib stream, whose Adler-32 combines the
//! strips' checksums. Lossless: the decoded pixels are what `Pixmap::to_rgba` gives.

use std::io::Write;

use flate2::{Compress, Compression, FlushCompress};
use rayon::prelude::*;

use crate::paint2::Pixmap;

/// The pixmap as an RGBA PNG file.
pub fn encode(pix: &Pixmap) -> Vec<u8> {
    let (w, h) = (pix.width.max(0) as usize, pix.height.max(0) as usize);
    let rows = (h / (2 * rayon::current_num_threads().max(1))).clamp(16, 256);
    let strips: Vec<(Vec<u8>, u32, usize)> = (0..h.div_ceil(rows))
        .into_par_iter()
        .map(|i| {
            let (y0, y1) = (i * rows, ((i + 1) * rows).min(h));
            let raw = filtered(pix, w, y0, y1);
            let mut c = Compress::new(Compression::fast(), false);
            // room for incompressible data (stored blocks) so one call does it all
            let mut out = Vec::with_capacity(raw.len() + raw.len() / 64 + 4096);
            let flush = if y1 == h {
                FlushCompress::Finish
            } else {
                FlushCompress::Sync
            };
            let st = c.compress_vec(&raw, &mut out, flush).expect("deflate");
            assert!(
                c.total_in() as usize == raw.len()
                    && out.len() < out.capacity()
                    && (flush == FlushCompress::Sync || st == flate2::Status::StreamEnd)
            );
            (out, adler32(&raw), raw.len())
        })
        .collect();
    let mut adler = 1u32;
    for (_, a, len) in &strips {
        adler = adler32_combine(adler, *a, *len);
    }
    let mut idat = Vec::with_capacity(strips.iter().map(|s| s.0.len()).sum::<usize>() + 6);
    // CMF/FLG: deflate, 32K window, fastest level, no dictionary (31 | 0x7801)
    idat.extend([0x78, 0x01]);
    for (s, _, _) in &strips {
        idat.extend_from_slice(s);
    }
    if h == 0 {
        // an empty image still needs a final block
        idat.extend([0x03, 0x00]);
    }
    idat.extend(adler.to_be_bytes());

    let mut out = Vec::with_capacity(idat.len() + 64);
    out.extend(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend((w as u32).to_be_bytes());
    ihdr.extend((h as u32).to_be_bytes());
    // 8-bit RGBA, deflate, adaptive filtering, no interlace
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Writes the pixmap to `path` as PNG.
pub fn save(pix: &Pixmap, path: &std::path::Path) -> std::io::Result<()> {
    std::fs::File::create(path)?.write_all(&encode(pix))
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend(kind);
    out.extend(data);
    let crc = crc32fast::hash(&out[start..]);
    out.extend(crc.to_be_bytes());
}

/// Rows y0..y1 as RGBA scanlines, each with the Sub filter (cheap, and about as small as
/// adaptive filtering at the fast level).
fn filtered(pix: &Pixmap, w: usize, y0: usize, y1: usize) -> Vec<u8> {
    let mut raw = Vec::with_capacity((y1 - y0) * (w * 4 + 1));
    for y in y0..y1 {
        raw.push(1);
        let mut prev = [0u8; 4];
        for &p in &pix.data[y * w..(y + 1) * w] {
            let px = [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8];
            raw.extend([
                px[0].wrapping_sub(prev[0]),
                px[1].wrapping_sub(prev[1]),
                px[2].wrapping_sub(prev[2]),
                px[3].wrapping_sub(prev[3]),
            ]);
            prev = px;
        }
    }
    raw
}

const MOD: u32 = 65521;

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552: the most bytes before the sums can overflow u32
    for block in data.chunks(5552) {
        for &x in block {
            a += x as u32;
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    b << 16 | a
}

/// zlib's adler32_combine: the checksum of A‖B from those of A and B and B's length.
fn adler32_combine(a1: u32, a2: u32, len2: usize) -> u32 {
    let rem = (len2 % MOD as usize) as u64;
    let m = MOD as u64;
    let (s1a, s2a) = ((a1 & 0xFFFF) as u64, (a1 >> 16) as u64);
    let (s1b, s2b) = ((a2 & 0xFFFF) as u64, (a2 >> 16) as u64);
    let s1 = (s1a + s1b + m - 1) % m;
    let s2 = (rem * s1a % m + s2a + s2b + m - rem) % m;
    (s2 << 16 | s1) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adler_combines() {
        let d: Vec<u8> = (0..20000u32).map(|i| (i * 7 + i / 13) as u8).collect();
        for cut in [0, 1, 5552, 12345, 20000] {
            assert_eq!(
                adler32_combine(adler32(&d[..cut]), adler32(&d[cut..]), d.len() - cut),
                adler32(&d)
            );
        }
    }

    #[test]
    fn decodes_to_the_same_pixels() {
        let (w, h) = (37, 301);
        let data = (0..w * h)
            .map(|i| {
                if i % 5 == 0 {
                    0
                } else {
                    0xFF00_0000 | (i as u32).wrapping_mul(2654435761) >> 8
                }
            })
            .collect();
        let pix = Pixmap {
            width: w,
            height: h,
            data,
        };
        let img = image::load_from_memory(&encode(&pix)).unwrap().to_rgba8();
        assert_eq!(img.as_raw(), &pix.to_rgba());
    }
}
