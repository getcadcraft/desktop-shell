// SPDX-License-Identifier: Apache-2.0
//! cc-preview: the picture saved inside a DWG or DXF file, as a PNG (ORS.19 step 2, ORS.33).
//!
//! Mirrors `thumbnail.js` (readDwgPreview, readDxfThumbnail, toImage) in the CadCraft apps. No geometry is drawn: only the
//! picture the file already carries is found, decoded if it is a bitmap, shrunk if too big, and written as a PNG.
//! Runs inside a file manager's thumbnail helper, so: no network, no outside crates, no panics on bad input (every read is
//! bounds-checked and returns None).

const SENTINEL: [u8; 16] = [0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28, 0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A DIB: a bitmap without the 14-byte file header (what DWG and DXF store).
    Dib,
    Png,
}

#[derive(Debug, Clone)]
pub struct Picture {
    pub kind: Kind,
    pub bytes: Vec<u8>,
}

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    let first = needle[0];
    let last = hay.len() - needle.len();
    let mut i = 0;
    while i <= last {
        match hay[i..=last].iter().position(|&c| c == first) {
            None => return None,
            Some(p) => {
                i += p;
                if &hay[i..i + needle.len()] == needle {
                    return Some(i);
                }
                i += 1;
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------- DWG

/// Where the DWG header says the preview section starts (the "image seeker" at byte 13), if it is a DWG.
pub fn dwg_preview_offset(header: &[u8]) -> Option<u64> {
    if header.len() < 17 || &header[0..4] != b"AC10" {
        return None;
    }
    let at = u32le(header, 13)? as u64;
    if at == 0 { None } else { Some(at) }
}

/// The picture, given bytes that START at the preview section's sentinel.
pub fn dwg_preview_at(b: &[u8]) -> Option<Picture> {
    if b.len() < 16 + 4 + 1 || b[0..16] != SENTINEL {
        return None;
    }
    let mut p = 16 + 4;
    let count = *b.get(p)? as usize;
    p += 1;
    if count == 0 || count > 8 {
        return None;
    }
    let mut ent = Vec::with_capacity(count);
    for _ in 0..count {
        let code = *b.get(p)?;
        let size = u32le(b, p + 5)? as usize;
        ent.push((code, size));
        p += 9;
    }
    let mut q = p;
    let mut found: Option<Picture> = None;
    for (code, size) in ent {
        let end = q.checked_add(size)?;
        if end > b.len() {
            return found;
        }
        if found.is_none() {
            let kind = match code {
                2 => Some(Kind::Dib),
                6 => Some(Kind::Png),
                _ => None, // 1 = header data, 3 = WMF: not used
            };
            if let Some(kind) = kind {
                found = Some(Picture { kind, bytes: b[q..end].to_vec() });
            }
        }
        q = end;
    }
    found
}

/// The picture of a whole DWG file held in memory. Header pointer first, then a scan for the sentinel.
pub fn read_dwg(b: &[u8]) -> Option<Picture> {
    if b.len() < 32 || &b[0..4] != b"AC10" {
        return None;
    }
    if let Some(at) = dwg_preview_offset(b) {
        if let Some(rest) = b.get(at as usize..) {
            if let Some(p) = dwg_preview_at(rest) {
                return Some(p);
            }
        }
    }
    let at = find(b, &SENTINEL)?;
    dwg_preview_at(&b[at..])
}

// ---------------------------------------------------------------------------- DXF

/// The picture of an ASCII DXF file (THUMBNAILIMAGE section: group 90 = size, group 310 = hex lines). Binary DXF: None.
pub fn read_dxf(b: &[u8]) -> Option<Picture> {
    let at = find(b, b"THUMBNAILIMAGE")?;
    let text = String::from_utf8_lossy(&b[at + 14..]);
    let mut lines = text.lines();
    lines.next(); // the rest of the "THUMBNAILIMAGE" line
    let mut size = 0usize;
    let mut out: Vec<u8> = Vec::new();
    let mut hi: Option<u8> = None;
    loop {
        let code = match lines.next() {
            Some(c) => c.trim(),
            None => break,
        };
        let val = match lines.next() {
            Some(v) => v.trim(),
            None => break,
        };
        match code {
            "0" => break,
            "90" => size = val.parse().unwrap_or(0),
            "310" => {
                for c in val.bytes() {
                    let d = match c {
                        b'0'..=b'9' => c - b'0',
                        b'a'..=b'f' => c - b'a' + 10,
                        b'A'..=b'F' => c - b'A' + 10,
                        _ => continue,
                    };
                    match hi.take() {
                        None => hi = Some(d),
                        Some(h) => out.push(h << 4 | d),
                    }
                }
            }
            _ => {}
        }
        if out.len() > 64 << 20 {
            return None;
        }
    }
    if out.is_empty() {
        return None;
    }
    if size != 0 && out.len() >= size {
        out.truncate(size);
    }
    Some(Picture { kind: Kind::Dib, bytes: out })
}

/// The picture of a file's bytes, DWG or DXF by content.
pub fn picture_of(b: &[u8]) -> Option<Picture> {
    if b.len() >= 4 && &b[0..4] == b"AC10" {
        read_dwg(b)
    } else {
        read_dxf(b)
    }
}

// ---------------------------------------------------------------------------- bitmap -> pixels

pub struct Rgb {
    pub w: usize,
    pub h: usize,
    /// 3 bytes per pixel, top row first.
    pub px: Vec<u8>,
}

const MAX_SIDE: usize = 8192;

/// Decode a DIB (1, 4, 8, 24 or 32 bits, not compressed) to RGB, top row first.
pub fn decode_dib(d: &[u8]) -> Option<Rgb> {
    let hdr = u32le(d, 0)? as usize;
    if !(12..=124).contains(&hdr) || d.len() < hdr {
        return None;
    }
    let (w, h_raw, bpp, comp, used) = if hdr == 12 {
        (
            u16::from_le_bytes([d[4], d[5]]) as i64,
            u16::from_le_bytes([d[6], d[7]]) as i64,
            u16::from_le_bytes([d[10], d[11]]) as usize,
            0u32,
            0usize,
        )
    } else {
        (
            u32le(d, 4)? as i32 as i64,
            u32le(d, 8)? as i32 as i64,
            u16::from_le_bytes([*d.get(14)?, *d.get(15)?]) as usize,
            if hdr >= 20 { u32le(d, 16)? } else { 0 },
            if hdr >= 36 { u32le(d, 32)? as usize } else { 0 },
        )
    };
    if comp != 0 && !(comp == 3 && (bpp == 32 || bpp == 16)) {
        return None;
    }
    if w <= 0 || h_raw == 0 || w as usize > MAX_SIDE || h_raw.unsigned_abs() as usize > MAX_SIDE {
        return None;
    }
    if !matches!(bpp, 1 | 4 | 8 | 24 | 32) {
        return None;
    }
    let (w, h, top_down) = (w as usize, h_raw.unsigned_abs() as usize, h_raw < 0);
    let pal_n = if bpp <= 8 { if used != 0 { used } else { 1 << bpp } } else { 0 };
    let pal_entry = if hdr == 12 { 3 } else { 4 };
    let mut start = hdr;
    // BI_BITFIELDS puts three masks after a 40-byte header; they are before the pixels (we assume the usual BGRA order)
    if comp == 3 && hdr == 40 {
        start += 12;
    }
    let pal_at = start;
    start += pal_n * pal_entry;
    let row = (w * bpp + 31) / 32 * 4;
    let need = start.checked_add(row.checked_mul(h)?)?;
    if d.len() < need {
        return None;
    }
    let mut px = vec![0u8; w * h * 3];
    for y in 0..h {
        let sy = if top_down { y } else { h - 1 - y };
        let r = &d[start + sy * row..start + (sy + 1) * row];
        for x in 0..w {
            let o = (y * w + x) * 3;
            let (rr, gg, bb) = match bpp {
                24 => (r[x * 3 + 2], r[x * 3 + 1], r[x * 3]),
                32 => (r[x * 4 + 2], r[x * 4 + 1], r[x * 4]),
                _ => {
                    let idx = match bpp {
                        8 => r[x] as usize,
                        4 => ((r[x / 2] >> (if x % 2 == 0 { 4 } else { 0 })) & 15) as usize,
                        _ => ((r[x / 8] >> (7 - x % 8)) & 1) as usize,
                    };
                    let e = pal_at + idx.min(pal_n.saturating_sub(1)) * pal_entry;
                    let c = d.get(e..e + 3)?;
                    (c[2], c[1], c[0])
                }
            };
            px[o] = rr;
            px[o + 1] = gg;
            px[o + 2] = bb;
        }
    }
    Some(Rgb { w, h, px })
}

/// Shrink (never enlarge) so the longest side is at most `max`, averaging the source pixels under each new pixel.
pub fn shrink(i: &Rgb, max: usize) -> Rgb {
    let max = max.max(1);
    if i.w <= max && i.h <= max {
        return Rgb { w: i.w, h: i.h, px: i.px.clone() };
    }
    let k = max as f64 / i.w.max(i.h) as f64;
    let nw = ((i.w as f64 * k).round() as usize).max(1);
    let nh = ((i.h as f64 * k).round() as usize).max(1);
    let mut px = vec![0u8; nw * nh * 3];
    for y in 0..nh {
        let y0 = y * i.h / nh;
        let y1 = ((y + 1) * i.h / nh).max(y0 + 1).min(i.h);
        for x in 0..nw {
            let x0 = x * i.w / nw;
            let x1 = ((x + 1) * i.w / nw).max(x0 + 1).min(i.w);
            let mut s = [0u32; 3];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let o = (yy * i.w + xx) * 3;
                    s[0] += i.px[o] as u32;
                    s[1] += i.px[o + 1] as u32;
                    s[2] += i.px[o + 2] as u32;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (y * nw + x) * 3;
            for c in 0..3 {
                px[o + c] = (s[c] / n) as u8;
            }
        }
    }
    Rgb { w: nw, h: nh, px }
}

// ---------------------------------------------------------------------------- PNG out (stored blocks, no compression library)

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    let mut c = Vec::with_capacity(4 + body.len());
    c.extend_from_slice(kind);
    c.extend_from_slice(body);
    out.extend_from_slice(&c);
    out.extend_from_slice(&crc32(&c).to_be_bytes());
}

pub fn png_from_rgb(i: &Rgb) -> Vec<u8> {
    let mut raw = Vec::with_capacity((i.w * 3 + 1) * i.h);
    for y in 0..i.h {
        raw.push(0);
        raw.extend_from_slice(&i.px[y * i.w * 3..(y + 1) * i.w * 3]);
    }
    let mut z = vec![0x78, 0x01];
    let mut at = 0;
    while at < raw.len() || at == 0 {
        let n = (raw.len() - at).min(65535);
        let last = at + n >= raw.len();
        z.push(last as u8);
        z.extend_from_slice(&(n as u16).to_le_bytes());
        z.extend_from_slice(&(!(n as u16)).to_le_bytes());
        z.extend_from_slice(&raw[at..at + n]);
        at += n;
        if last {
            break;
        }
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(i.w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(i.h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// The whole job: a file's bytes -> a PNG no larger than `max` on its longest side. A stored PNG is passed through as it is
/// (the file manager scales it). None when the file carries no usable picture.
pub fn thumbnail_png(file: &[u8], max: usize) -> Option<Vec<u8>> {
    png_of_picture(&picture_of(file)?, max)
}

/// The same from a picture already found.
pub fn png_of_picture(pic: &Picture, max: usize) -> Option<Vec<u8>> {
    match pic.kind {
        Kind::Png => {
            if pic.bytes.len() > 8 && pic.bytes[1..4] == *b"PNG" { Some(pic.bytes.clone()) } else { None }
        }
        Kind::Dib => Some(png_from_rgb(&shrink(&decode_dib(&pic.bytes)?, max))),
    }
}

// ---------------------------------------------------------------------------- C interface (Swift / other native hosts)

/// Returns a malloc-style buffer holding a PNG, its length in `*out_len`; null when there is no picture. Free with `cc_preview_free`.
///
/// # Safety
/// `data` must point to `len` readable bytes and `out_len` to a writable usize.
#[no_mangle]
pub unsafe extern "C" fn cc_preview_png(data: *const u8, len: usize, max: usize, out_len: *mut usize) -> *mut u8 {
    if data.is_null() || out_len.is_null() {
        return std::ptr::null_mut();
    }
    *out_len = 0;
    let file = std::slice::from_raw_parts(data, len);
    match std::panic::catch_unwind(|| thumbnail_png(file, max)) {
        Ok(Some(v)) => {
            let b = v.into_boxed_slice();
            *out_len = b.len();
            Box::into_raw(b) as *mut u8
        }
        _ => std::ptr::null_mut(),
    }
}

/// # Safety
/// `p` and `len` must be exactly what `cc_preview_png` returned.
#[no_mangle]
pub unsafe extern "C" fn cc_preview_free(p: *mut u8, len: usize) {
    if !p.is_null() {
        drop(Box::from_raw(std::slice::from_raw_parts_mut(p, len)));
    }
}
