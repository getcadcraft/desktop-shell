// SPDX-License-Identifier: Apache-2.0
//! cadcraft-thumbnailer [-s SIZE] INPUT OUTPUT — the freedesktop.org thumbnailer for DWG and DXF files (ORS.33).
//! Exit 0 and a PNG at OUTPUT when the file carries a picture; exit 1 and nothing written otherwise (the file manager keeps the icon).
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const WHOLE_FILE_MAX: u64 = 256 << 20; // read a bigger DXF only at its end, where the picture is kept
const TAIL: u64 = 16 << 20;

/// The picture's PNG, reading as little of the file as the format allows.
fn thumb(path: &str, max: usize) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut head = [0u8; 32];
    let n = f.read(&mut head).ok()?;
    if n >= 17 && &head[0..4] == b"AC10" {
        // DWG: the header says where the picture is; only that part is read, else the whole file
        if let Some(at) = cc_preview::dwg_preview_offset(&head[..n]) {
            if at < len {
                f.seek(SeekFrom::Start(at)).ok()?;
                let mut buf = Vec::new();
                f.by_ref().take(8 << 20).read_to_end(&mut buf).ok()?;
                if let Some(p) = cc_preview::dwg_preview_at(&buf) {
                    return cc_preview::png_of_picture(&p, max);
                }
            }
        }
    }
    let mut buf = Vec::new();
    if len <= WHOLE_FILE_MAX {
        f.seek(SeekFrom::Start(0)).ok()?;
    } else {
        f.seek(SeekFrom::Start(len - TAIL)).ok()?;
    }
    f.read_to_end(&mut buf).ok()?;
    cc_preview::thumbnail_png(&buf, max)
}

fn main() {
    let mut size = 256usize;
    let mut rest: Vec<String> = Vec::new();
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        if x == "-s" {
            size = a.next().and_then(|s| s.parse().ok()).unwrap_or(256);
        } else {
            rest.push(x);
        }
    }
    if rest.len() != 2 {
        eprintln!("usage: cadcraft-thumbnailer [-s SIZE] INPUT OUTPUT");
        std::process::exit(2);
    }
    let size = size.clamp(16, 1024);
    let ok = thumb(&rest[0], size)
        .map(|png| std::fs::write(&rest[1], png).is_ok())
        .unwrap_or(false);
    std::process::exit(if ok { 0 } else { 1 });
}
