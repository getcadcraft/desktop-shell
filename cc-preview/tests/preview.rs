// SPDX-License-Identifier: Apache-2.0
use cc_preview::*;

fn dib24(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
    let row = (w * 3 + 3) & !3;
    let mut d = vec![0u8; 40 + row * h];
    d[0..4].copy_from_slice(&40u32.to_le_bytes());
    d[4..8].copy_from_slice(&(w as i32).to_le_bytes());
    d[8..12].copy_from_slice(&(h as i32).to_le_bytes());
    d[12..14].copy_from_slice(&1u16.to_le_bytes());
    d[14..16].copy_from_slice(&24u16.to_le_bytes());
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = f(x, y);
            let o = 40 + (h - 1 - y) * row + x * 3;
            d[o] = b;
            d[o + 1] = g;
            d[o + 2] = r;
        }
    }
    d
}

fn dxf_with(dib: &[u8]) -> Vec<u8> {
    let mut s = String::from("  0\nSECTION\n  2\nENTITIES\n  0\nENDSEC\n  0\nSECTION\n  2\nTHUMBNAILIMAGE\n 90\n");
    s += &format!("{}\n", dib.len());
    for c in dib.chunks(128) {
        s += "310\n";
        for b in c {
            s += &format!("{:02X}", b);
        }
        s += "\n";
    }
    s += "  0\nENDSEC\n  0\nEOF\n";
    s.into_bytes()
}

fn dwg_with(kind: u8, img: &[u8]) -> Vec<u8> {
    let sentinel = [0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28, 0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B];
    let mut f = vec![0u8; 100];
    f[0..6].copy_from_slice(b"AC1015");
    f[13..17].copy_from_slice(&100u32.to_le_bytes());
    f.extend_from_slice(&sentinel);
    f.extend_from_slice(&0u32.to_le_bytes());
    f.push(2);
    f.push(1);
    f.extend_from_slice(&0u32.to_le_bytes());
    f.extend_from_slice(&80u32.to_le_bytes());
    f.push(kind);
    f.extend_from_slice(&0u32.to_le_bytes());
    f.extend_from_slice(&(img.len() as u32).to_le_bytes());
    f.extend_from_slice(&[0u8; 80]);
    f.extend_from_slice(img);
    f
}

fn px(i: &Rgb, x: usize, y: usize) -> [u8; 3] {
    let o = (y * i.w + x) * 3;
    [i.px[o], i.px[o + 1], i.px[o + 2]]
}

#[test]
fn dib_decodes_top_row_first() {
    let d = dib24(5, 3, |x, y| [x as u8 * 10, y as u8 * 20, 7]);
    let i = decode_dib(&d).unwrap();
    assert_eq!((i.w, i.h), (5, 3));
    assert_eq!(px(&i, 4, 2), [40, 40, 7]);
    assert_eq!(px(&i, 0, 0), [0, 0, 7]);
}

#[test]
fn dxf_picture_round_trips() {
    let d = dib24(40, 30, |x, y| [x as u8, y as u8, 99]);
    let p = read_dxf(&dxf_with(&d)).unwrap();
    assert_eq!(p.bytes, d);
    let png = thumbnail_png(&dxf_with(&d), 20).unwrap();
    assert_eq!(&png[1..4], b"PNG");
}

#[test]
fn dwg_picture_found_by_pointer_and_by_scan() {
    let d = dib24(8, 8, |_, _| [1, 2, 3]);
    let f = dwg_with(2, &d);
    assert_eq!(read_dwg(&f).unwrap().bytes, d);
    let mut moved = f.clone();
    moved[13..17].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(read_dwg(&moved).unwrap().bytes, d);
    let png = dwg_with(6, b"\x89PNG-not-really");
    assert_eq!(read_dwg(&png).unwrap().kind, Kind::Png);
}

#[test]
fn shrink_keeps_shape_and_never_enlarges() {
    let i = decode_dib(&dib24(400, 200, |_, _| [9, 9, 9])).unwrap();
    let s = shrink(&i, 100);
    assert_eq!((s.w, s.h), (100, 50));
    assert_eq!(px(&s, 3, 3), [9, 9, 9]);
    let t = shrink(&i, 1000);
    assert_eq!((t.w, t.h), (400, 200));
}

#[test]
fn no_picture_and_garbage_give_none_without_panic() {
    assert!(thumbnail_png(b"", 64).is_none());
    assert!(thumbnail_png(b"AC1015\0\0\0\0\0\0\0\xff\xff\xff\xff", 64).is_none());
    assert!(thumbnail_png(b"  0\nSECTION\n  2\nENTITIES\n  0\nEOF\n", 64).is_none());
    // truncated and lying headers
    let d = dib24(8, 8, |_, _| [1, 2, 3]);
    let mut f = dwg_with(2, &d);
    f.truncate(f.len() - 50);
    let _ = thumbnail_png(&f, 64);
    assert!(decode_dib(&[40, 0, 0, 0, 255, 255, 255, 127, 255, 255, 255, 127, 1, 0, 24, 0]).is_none());
    for n in 0..60 {
        let mut x = dwg_with(2, &d);
        x.truncate(100 + n);
        let _ = thumbnail_png(&x, 64);
    }
}
