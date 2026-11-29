// SPDX-License-Identifier: Apache-2.0
//! ORS3.3 (0.12): the fonts installed on this computer, for the PDF plot (sysfonts.rs has the two shell commands over this).
//! std only, so it can be checked alone (no tauri, no cargo):  rustc --edition 2021 --test font_scan.rs -o /tmp/font_scan && /tmp/font_scan
//!
//! What it may touch: font files (`.ttf` `.otf` `.ttc`) inside the operating system's own font folders, nowhere else.
//!   Windows: %WINDIR%\Fonts, %LOCALAPPDATA%\Microsoft\Windows\Fonts      macOS: /System/Library/Fonts, /Library/Fonts, ~/Library/Fonts
//!   Linux:   /usr/share/fonts, /usr/local/share/fonts, ~/.fonts, ~/.local/share/fonts
//! A path is read only after it is canonicalised and found inside one of the canonicalised folders, so `..` and a symlink that
//! leaves the folders both end in a refusal. A file larger than MAX_FONT_BYTES is neither listed nor read.
//! Names (family, style, full, PostScript) come from the font's own `name` table, read by the small reader below, so the page
//! can match a text style's font name without loading thousands of files.
#![allow(dead_code)]
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const MAX_FONT_BYTES: u64 = 40 * 1024 * 1024;
const MAX_FILES: usize = 20_000;
const MAX_DEPTH: usize = 8;
const MAX_NAME_TABLE: u32 = 1 << 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Names {
    pub family: String,
    pub style: String,
    pub full: String,
    pub ps: String,
}

#[derive(Clone, Debug)]
pub struct FontFile {
    pub path: PathBuf,
    pub file: String,
    pub size: u64,
    pub ttc: bool,
    pub names: Names,
}

/// The font folders for a system (`windows`, `macos`, anything else = Linux), given a way to read environment variables.
pub fn roots_for(os: &str, get: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    fn add(v: &mut Vec<PathBuf>, base: Option<String>, rest: &str) {
        if let Some(b) = base.filter(|b| !b.is_empty()) {
            v.push(PathBuf::from(b).join(rest));
        }
    }
    match os {
        "windows" => {
            add(&mut v, get("WINDIR").or_else(|| get("SystemRoot")), "Fonts");
            add(&mut v, get("LOCALAPPDATA"), "Microsoft/Windows/Fonts");
        }
        "macos" => {
            v.push(PathBuf::from("/System/Library/Fonts"));
            v.push(PathBuf::from("/Library/Fonts"));
            add(&mut v, get("HOME"), "Library/Fonts");
        }
        _ => {
            v.push(PathBuf::from("/usr/share/fonts"));
            v.push(PathBuf::from("/usr/local/share/fonts"));
            add(&mut v, get("HOME"), ".fonts");
            add(&mut v, get("HOME"), ".local/share/fonts");
        }
    }
    v
}

/// The folders of the system this program runs on.
pub fn roots() -> Vec<PathBuf> {
    let os = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" };
    roots_for(os, &|k| std::env::var(k).ok())
}

fn font_ext(p: &Path) -> Option<bool> {
    // → Some(is_collection) for .ttf / .otf / .ttc in any case
    let e = p.extension()?.to_str()?.to_ascii_lowercase();
    match e.as_str() {
        "ttf" | "otf" => Some(false),
        "ttc" => Some(true),
        _ => None,
    }
}

/// The folders that exist, canonicalised (what every later check compares against).
fn canon_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = roots.iter().filter_map(|r| std::fs::canonicalize(r).ok()).filter(|r| r.is_dir()).collect();
    out.sort();
    out.dedup();
    out
}

fn inside(canon: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|r| canon != r && canon.starts_with(r))
}

/// Every font file under the folders (symlinks followed only while they stay inside), with its names. Sorted by file name.
pub fn scan(roots: &[PathBuf]) -> Vec<FontFile> {
    let canon = canon_roots(roots);
    let mut seen_dirs: HashSet<PathBuf> = HashSet::new();
    let mut seen_files: HashSet<PathBuf> = HashSet::new();
    let mut out: Vec<FontFile> = Vec::new();
    for r in &canon {
        walk(r, r, &canon, 0, &mut seen_dirs, &mut seen_files, &mut out);
    }
    out.sort_by(|a, b| a.file.to_lowercase().cmp(&b.file.to_lowercase()).then(a.path.cmp(&b.path)));
    out
}

fn walk(dir: &Path, root: &Path, canon: &[PathBuf], depth: usize, dirs: &mut HashSet<PathBuf>, files: &mut HashSet<PathBuf>, out: &mut Vec<FontFile>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES || !dirs.insert(dir.to_path_buf()) {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if out.len() >= MAX_FILES {
            return;
        }
        let p = e.path();
        // Whatever it is, the real place it names must be inside a font folder (a link out of them is skipped).
        let Ok(real) = std::fs::canonicalize(&p) else { continue };
        if !inside(&real, canon) {
            continue;
        }
        let Ok(m) = std::fs::metadata(&real) else { continue };
        if m.is_dir() {
            walk(&real, root, canon, depth + 1, dirs, files, out);
        } else if m.is_file() && m.len() <= MAX_FONT_BYTES && m.len() >= 12 {
            let Some(ttc) = font_ext(&real) else { continue };
            if !files.insert(real.clone()) {
                continue;
            }
            let names = read_names(&real).unwrap_or_default();
            out.push(FontFile { file: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), path: real, size: m.len(), ttc, names });
        }
    }
}

/// The bytes of one font file, only when `path` is a `.ttf` / `.otf` / `.ttc` file inside the folders after canonicalising.
pub fn read_font(roots: &[PathBuf], path: &Path) -> Result<Vec<u8>, String> {
    let canon = canon_roots(roots);
    let real = std::fs::canonicalize(path).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { format!("not_found: {e}") } else { e.to_string() })?;
    if !inside(&real, &canon) || font_ext(&real).is_none() {
        return Err("not_allowed: only font files inside the system's font folders can be read".into());
    }
    let m = std::fs::metadata(&real).map_err(|e| e.to_string())?;
    if !m.is_file() {
        return Err("not_allowed: not a file".into());
    }
    if m.len() > MAX_FONT_BYTES {
        return Err("too_large: this font file is over the size limit".into());
    }
    let mut v = Vec::with_capacity(m.len() as usize);
    std::fs::File::open(&real).and_then(|f| f.take(MAX_FONT_BYTES + 1).read_to_end(&mut v)).map_err(|e| e.to_string())?;
    if v.len() as u64 > MAX_FONT_BYTES {
        return Err("too_large: this font file is over the size limit".into());
    }
    Ok(v)
}

fn u16be(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn u32be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The names of a font file (the first face of a collection) by reading only its table directory and `name` table.
pub fn read_names(path: &Path) -> Option<Names> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut head = [0u8; 16];
    f.read_exact(&mut head).ok()?;
    let mut base = 0u64;
    if &head[0..4] == b"ttcf" {
        base = u32be(&head, 12)? as u64;
        f.seek(SeekFrom::Start(base)).ok()?;
        f.read_exact(&mut head).ok()?;
    }
    let tag = u32be(&head, 0)?;
    if !(tag == 0x0001_0000 || &head[0..4] == b"true" || &head[0..4] == b"OTTO") {
        return None;
    }
    let n = u16be(&head, 4)? as usize;
    if n == 0 || n > 256 {
        return None;
    }
    let mut dir = vec![0u8; n * 16];
    f.seek(SeekFrom::Start(base + 12)).ok()?;
    f.read_exact(&mut dir).ok()?;
    let mut table = None;
    for i in 0..n {
        let r = &dir[i * 16..i * 16 + 16];
        if &r[0..4] == b"name" {
            table = Some((u32be(r, 8)?, u32be(r, 12)?));
            break;
        }
    }
    let (off, tlen) = table?;
    if tlen < 6 || tlen > MAX_NAME_TABLE || off as u64 + tlen as u64 > len {
        return None;
    }
    let mut t = vec![0u8; tlen as usize];
    f.seek(SeekFrom::Start(off as u64)).ok()?;
    f.read_exact(&mut t).ok()?;
    Some(names_from_table(&t))
}

/// The four names out of a `name` table's bytes. Windows records (UTF-16) first, English before others, then Unicode, then Mac Roman.
pub fn names_from_table(t: &[u8]) -> Names {
    let count = u16be(t, 2).unwrap_or(0) as usize;
    let sof = u16be(t, 4).unwrap_or(0) as usize;
    // best[id] = (rank, text); lower rank wins
    let mut best: std::collections::HashMap<u16, (u8, String)> = Default::default();
    for i in 0..count {
        let r = 6 + i * 12;
        let (Some(plat), Some(enc), Some(lang), Some(id), Some(l), Some(o)) = (u16be(t, r), u16be(t, r + 2), u16be(t, r + 4), u16be(t, r + 6), u16be(t, r + 8), u16be(t, r + 10)) else { break };
        if !matches!(id, 1 | 2 | 4 | 6 | 16 | 17) {
            continue;
        }
        let Some(raw) = t.get(sof + o as usize..sof + o as usize + l as usize) else { continue };
        let (rank, text) = match (plat, enc) {
            (3, 1) | (3, 10) | (0, _) => (if lang == 0x409 { 0 } else if plat == 3 { 1 } else { 2 }, utf16be(raw)),
            (1, 0) => (if lang == 0 { 3 } else { 4 }, raw.iter().map(|&b| b as char).collect::<String>()),
            _ => continue,
        };
        if text.trim().is_empty() {
            continue;
        }
        if best.get(&id).map_or(true, |(rk, _)| rank < *rk) {
            best.insert(id, (rank, text.trim().to_string()));
        }
    }
    let get = |a: u16, b: u16| best.get(&a).or_else(|| best.get(&b)).map(|x| x.1.clone()).unwrap_or_default();
    Names { family: get(16, 1), style: get(17, 2), full: get(4, 4), ps: get(6, 6) }
}

fn utf16be(raw: &[u8]) -> String {
    let u: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&u)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cc-fontscan-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn rec(plat: u16, enc: u16, lang: u16, id: u16, len: usize, off: usize) -> Vec<u8> {
        [plat, enc, lang, id, len as u16, off as u16].iter().flat_map(|x| x.to_be_bytes()).collect()
    }

    /// A name table with the given (platform, encoding, language, id, text) records.
    fn name_table(rs: &[(u16, u16, u16, u16, &str)]) -> Vec<u8> {
        let mut strings: Vec<u8> = vec![];
        let mut recs: Vec<u8> = vec![];
        for (p, e, l, id, s) in rs {
            let bytes: Vec<u8> = if *p == 1 { s.bytes().collect() } else { s.encode_utf16().flat_map(|c| c.to_be_bytes()).collect() };
            recs.extend(rec(*p, *e, *l, *id, bytes.len(), strings.len()));
            strings.extend(bytes);
        }
        let mut t: Vec<u8> = vec![0, 0];
        t.extend((rs.len() as u16).to_be_bytes());
        t.extend((6 + recs.len() as u16).to_be_bytes());
        t.extend(recs);
        t.extend(strings);
        t
    }

    /// A minimal sfnt: header, one table record (`name`), the table.
    pub fn font_with(table: &[u8], magic: &[u8; 4]) -> Vec<u8> {
        let mut f: Vec<u8> = magic.to_vec();
        f.extend([0, 1, 0, 16, 0, 0, 0, 0]);
        f.extend(b"name");
        f.extend([0, 0, 0, 0]);
        f.extend(28u32.to_be_bytes());
        f.extend((table.len() as u32).to_be_bytes());
        f.extend(table);
        f
    }

    #[test]
    fn names_prefer_english_windows_records_and_typographic_ids() {
        let t = name_table(&[
            (1, 0, 0, 1, "MacFamily"),
            (3, 1, 0x407, 1, "Familie"),
            (3, 1, 0x409, 1, "Arial Narrow"),
            (3, 1, 0x409, 2, "Bold"),
            (3, 1, 0x409, 4, "Arial Narrow Bold"),
            (3, 1, 0x409, 6, "ArialNarrow-Bold"),
            (3, 1, 0x409, 16, "Arial"),
            (3, 1, 0x409, 17, "Narrow Bold"),
        ]);
        let n = names_from_table(&t);
        assert_eq!(n, Names { family: "Arial".into(), style: "Narrow Bold".into(), full: "Arial Narrow Bold".into(), ps: "ArialNarrow-Bold".into() });
        let only_mac = names_from_table(&name_table(&[(1, 0, 0, 1, "Chicago"), (1, 0, 0, 2, "Regular")]));
        assert_eq!((only_mac.family.as_str(), only_mac.style.as_str()), ("Chicago", "Regular"));
        let polish = names_from_table(&name_table(&[(3, 1, 0x409, 1, "Zażółć Sans")]));
        assert_eq!(polish.family, "Zażółć Sans");
        assert_eq!(names_from_table(&[1, 2, 3]), Names::default(), "a broken table gives nothing and does not panic");
    }

    #[test]
    fn names_read_from_a_file_and_garbage_is_refused() {
        let d = tmp("names");
        let t = name_table(&[(3, 1, 0x409, 1, "Test Sans"), (3, 1, 0x409, 2, "Italic")]);
        std::fs::write(d.join("a.ttf"), font_with(&t, &[0, 1, 0, 0])).unwrap();
        std::fs::write(d.join("b.otf"), font_with(&t, b"OTTO")).unwrap();
        std::fs::write(d.join("junk.ttf"), vec![7u8; 64]).unwrap();
        std::fs::write(d.join("tiny.ttf"), b"x").unwrap();
        let n = read_names(&d.join("a.ttf")).unwrap();
        assert_eq!((n.family.as_str(), n.style.as_str()), ("Test Sans", "Italic"));
        assert!(read_names(&d.join("b.otf")).is_some());
        assert!(read_names(&d.join("junk.ttf")).is_none() && read_names(&d.join("tiny.ttf")).is_none());
        // a table that claims to run past the end of the file
        let mut cut = font_with(&t, &[0, 1, 0, 0]);
        cut.truncate(cut.len() - 10);
        std::fs::write(d.join("cut.ttf"), cut).unwrap();
        assert!(read_names(&d.join("cut.ttf")).is_none());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn folders_per_system() {
        let env = |k: &str| match k {
            "WINDIR" => Some("C:\\Windows".to_string()),
            "LOCALAPPDATA" => Some("C:\\Users\\me\\AppData\\Local".to_string()),
            "HOME" => Some("/home/me".to_string()),
            _ => None,
        };
        let w = roots_for("windows", &env);
        assert_eq!(w.len(), 2);
        assert!(w[0].starts_with("C:\\Windows") && w[1].to_string_lossy().contains("Microsoft"));
        let m = roots_for("macos", &env);
        assert_eq!(m, vec![PathBuf::from("/System/Library/Fonts"), PathBuf::from("/Library/Fonts"), PathBuf::from("/home/me/Library/Fonts")]);
        let l = roots_for("linux", &env);
        assert_eq!(l, vec![PathBuf::from("/usr/share/fonts"), PathBuf::from("/usr/local/share/fonts"), PathBuf::from("/home/me/.fonts"), PathBuf::from("/home/me/.local/share/fonts")]);
        let none = roots_for("linux", &|_| None);
        assert_eq!(none.len(), 2, "no home folder: the two system folders only");
    }

    #[test]
    fn scan_lists_font_files_in_the_folders_only() {
        let d = tmp("scan");
        let root = d.join("fonts");
        std::fs::create_dir_all(root.join("truetype/sub")).unwrap();
        let t = name_table(&[(3, 1, 0x409, 1, "Alpha"), (3, 1, 0x409, 2, "Regular")]);
        std::fs::write(root.join("truetype/Alpha.TTF"), font_with(&t, &[0, 1, 0, 0])).unwrap();
        std::fs::write(root.join("truetype/sub/beta.otf"), font_with(&t, b"OTTO")).unwrap();
        std::fs::write(root.join("truetype/readme.txt"), b"not a font at all").unwrap();
        std::fs::write(root.join("truetype/woff.woff2"), vec![0u8; 100]).unwrap();
        let got = scan(&[root.clone(), d.join("missing")]);
        let files: Vec<&str> = got.iter().map(|f| f.file.as_str()).collect();
        assert_eq!(files, vec!["Alpha.TTF", "beta.otf"]);
        assert_eq!(got[0].names.family, "Alpha");
        assert!(!got[0].ttc);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn reads_inside_and_refuses_everything_else() {
        let d = tmp("read");
        let root = d.join("fonts");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(d.join("outside")).unwrap();
        let t = name_table(&[(3, 1, 0x409, 1, "Gamma")]);
        let bytes = font_with(&t, &[0, 1, 0, 0]);
        std::fs::write(root.join("g.ttf"), &bytes).unwrap();
        std::fs::write(root.join("notes.txt"), b"hello").unwrap();
        std::fs::write(d.join("outside/o.ttf"), &bytes).unwrap();
        std::fs::write(d.join("secret.ttf"), &bytes).unwrap();
        let roots = vec![root.clone()];
        assert_eq!(read_font(&roots, &root.join("g.ttf")).unwrap(), bytes);
        assert!(read_font(&roots, &root.join("notes.txt")).unwrap_err().starts_with("not_allowed"), "not a font extension");
        assert!(read_font(&roots, &d.join("outside/o.ttf")).unwrap_err().starts_with("not_allowed"), "outside the folders");
        assert!(read_font(&roots, &root.join("../secret.ttf")).unwrap_err().starts_with("not_allowed"), ".. escape");
        assert!(read_font(&roots, &root.join("../fonts/g.ttf")).is_ok(), "a .. that stays inside is the same file");
        assert!(read_font(&roots, &root).unwrap_err().starts_with("not_allowed"), "the folder itself");
        assert!(read_font(&roots, &root.join("gone.ttf")).unwrap_err().starts_with("not_found"));
        assert!(read_font(&[], &root.join("g.ttf")).is_err(), "no folders, nothing readable");
        assert!(read_font(&roots, Path::new("/etc/passwd")).is_err());
        assert!(read_font(&roots, Path::new("relative.ttf")).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_folders_is_neither_listed_nor_read() {
        use std::os::unix::fs::symlink;
        let d = tmp("link");
        let root = d.join("fonts");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(d.join("private")).unwrap();
        let t = name_table(&[(3, 1, 0x409, 1, "Delta")]);
        let bytes = font_with(&t, &[0, 1, 0, 0]);
        std::fs::write(d.join("private/secret.ttf"), &bytes).unwrap();
        std::fs::write(root.join("real.ttf"), &bytes).unwrap();
        symlink(d.join("private/secret.ttf"), root.join("leak.ttf")).unwrap();
        symlink(d.join("private"), root.join("leakdir")).unwrap();
        symlink(&root, root.join("loop")).unwrap();
        symlink(root.join("real.ttf"), root.join("alias.ttf")).unwrap();
        let roots = vec![root.clone()];
        let got = scan(&roots);
        let files: Vec<&str> = got.iter().map(|f| f.file.as_str()).collect();
        assert_eq!(files, vec!["alias.ttf"], "the link out is skipped (the first name met for the one real file is kept); a link inside to the same file is listed once: {files:?}");
        assert!(read_font(&roots, &root.join("leak.ttf")).unwrap_err().starts_with("not_allowed"));
        assert!(read_font(&roots, &root.join("leakdir/secret.ttf")).unwrap_err().starts_with("not_allowed"));
        assert!(read_font(&roots, &root.join("alias.ttf")).is_ok());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn big_files_are_not_listed_or_read() {
        let d = tmp("big");
        let root = d.join("fonts");
        std::fs::create_dir_all(&root).unwrap();
        let f = std::fs::File::create(root.join("huge.ttf")).unwrap();
        f.set_len(MAX_FONT_BYTES + 1).unwrap();
        drop(f);
        assert!(scan(&[root.clone()]).is_empty());
        assert!(read_font(&[root], &d.join("fonts/huge.ttf")).unwrap_err().starts_with("too_large"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
