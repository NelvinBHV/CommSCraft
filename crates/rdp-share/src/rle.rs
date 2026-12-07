//! Interleaved RLE for bitmaps of 15, 16 and 24 bits per pixel ([MS-RDPBCGR] v20260309
//! §2.2.9.1.1.3.1.2.4, RLE_BITMAP_STREAM, pp. 193–197): the encoder uses only two of the
//! compression orders – color runs (a pixel repeated) and color images (pixels as they are) –
//! which depend on no earlier scanline, so the first scanline needs no special case. A bitmap
//! "can have many valid compressed representations" (ibid.); the decoder of any viewer takes these.

/// Regular color run (code 0x3) and its MEGA_MEGA form (0xF3).
const COLOR_RUN: (u8, u8) = (0x3, 0xF3);
/// Regular color image (code 0x4) and its MEGA_MEGA form (0xF4).
const COLOR_IMAGE: (u8, u8) = (0x4, 0xF4);
/// Longest run of the regular form without the extra byte, and with it (31 + 1 + 255).
const MAX_REGULAR: usize = 31;
const MAX_MEGA: usize = 287;
/// Longest run of the MEGA_MEGA form (its length has two bytes).
const MAX_MEGA_MEGA: usize = 0xFFFF;
/// Shortest repetition sent as a color run rather than as part of a color image (design: a
/// run of three costs at most four bytes at 16 bpp, three plain pixels six).
const MIN_RUN: usize = 3;

/// The order header with its run length (regular form, MEGA, MEGA_MEGA).
fn header(order: (u8, u8), len: usize, out: &mut Vec<u8>) {
    match len {
        // `len` fits by the arms; the casts cannot truncate.
        1..=MAX_REGULAR => out.push((order.0 << 5) | (len as u8)),
        0..=MAX_MEGA if len > MAX_REGULAR => {
            out.push(order.0 << 5);
            out.push((len - (MAX_REGULAR + 1)) as u8);
        }
        _ => {
            out.push(order.1);
            out.extend_from_slice(&(len.min(MAX_MEGA_MEGA) as u16).to_le_bytes());
        }
    }
}

fn pixel(p: u32, bytes: usize, out: &mut Vec<u8>) {
    out.extend_from_slice(p.to_le_bytes().get(..bytes).unwrap_or(&[]));
}

fn image(px: &[u32], bytes: usize, out: &mut Vec<u8>) {
    for chunk in px.chunks(MAX_MEGA_MEGA) {
        header(COLOR_IMAGE, chunk.len(), out);
        for &p in chunk {
            pixel(p, bytes, out);
        }
    }
}

/// Encodes pixels (each in the low `bytes` bytes of a `u32`, the scanlines in the order the
/// bitmap wants: bottom row first) as an RLE bitmap stream.
pub(crate) fn encode(px: &[u32], bytes: usize, out: &mut Vec<u8>) {
    let mut literal = 0;
    let mut i = 0;
    while let Some(&p) = px.get(i) {
        let run = px
            .get(i..)
            .unwrap_or(&[])
            .iter()
            .take(MAX_MEGA_MEGA)
            .take_while(|&&q| q == p)
            .count();
        if run >= MIN_RUN {
            image(px.get(literal..i).unwrap_or(&[]), bytes, out);
            header(COLOR_RUN, run, out);
            pixel(p, bytes, out);
            i += run;
            literal = i;
        } else {
            i += run.max(1);
        }
    }
    image(px.get(literal..).unwrap_or(&[]), bytes, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded(px: &[u32], bytes: usize, width: usize) -> Vec<u8> {
        let mut out = Vec::new();
        encode(px, bytes, &mut out);
        let mut dst = Vec::new();
        ironrdp_graphics::rle::decompress(&out, &mut dst, width, px.len() / width, bytes * 8)
            .unwrap();
        dst
    }

    fn plain(px: &[u32], bytes: usize) -> Vec<u8> {
        px.iter()
            .flat_map(|p| p.to_le_bytes()[..bytes].to_vec())
            .collect()
    }

    /// IronRDP's decoder (independent of this encoder) gives back every pixel: runs, single
    /// pixels, runs of every length class (regular, MEGA, MEGA_MEGA) and images over 65 535.
    #[test]
    fn the_decoder_gives_back_what_was_encoded() {
        let mut px: Vec<u32> = (0..64 * 64).map(|i| (i * 7919 % 65_536) as u32).collect();
        for (start, len) in [(0, 31), (100, 32), (300, 287), (700, 288), (1200, 2)] {
            for p in &mut px[start..start + len] {
                *p = 0x1234;
            }
        }
        assert_eq!(decoded(&px, 2, 64), plain(&px, 2));
        let flat = vec![0xF800u32; 64 * 64];
        let mut out = Vec::new();
        encode(&flat, 2, &mut out);
        assert_eq!(out, [0xF3, 0x00, 0x10, 0x00, 0xF8]);
        assert_eq!(decoded(&flat, 2, 64), plain(&flat, 2));
        let wide: Vec<u32> = (0..256 * 300).map(|i| (i % 2) as u32).collect();
        assert_eq!(decoded(&wide, 2, 256), plain(&wide, 2));
        let bgr: Vec<u32> = (0..64 * 8)
            .map(|i| (i / 5 * 0x010203) as u32 & 0xFF_FFFF)
            .collect();
        assert_eq!(decoded(&bgr, 3, 64), plain(&bgr, 3));
    }
}
