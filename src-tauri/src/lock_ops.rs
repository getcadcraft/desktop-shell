// SPDX-License-Identifier: Apache-2.0
//! Hand-over to `platforms-08` (from `vault-08`, SU.1058 step 1): the two file operations strict vault locks need.
//! Paste into desktop-shell/src-tauri/src/files.rs (next to write_atomic); `check`, `io_err`, `Grants` are that file's.
//! Standalone check (no tauri, no cargo):  rustc --edition 2021 --test lock_ops.rs -o /tmp/lock_ops && /tmp/lock_ops
use std::path::Path;

fn io_err(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => format!("not_found: {e}"),
        std::io::ErrorKind::PermissionDenied => format!("permission_denied: {e}"),
        _ => e.to_string(),
    }
}

/// Make the file only if it does not exist (the OS decides: `create_new` = O_EXCL / CREATE_NEW). → Ok(true) when this call
/// made it, Ok(false) when it was already there. Folders above it are made. A write that fails after the file was made
/// removes it again, so a lock is never left empty.
pub fn create_exclusive(p: &Path, bytes: &[u8]) -> Result<bool, String> {
    use std::io::Write;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| io_err(&e))?;
    }
    let mut f = match std::fs::OpenOptions::new().write(true).create_new(true).open(p) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(io_err(&e)),
    };
    if let Err(e) = f.write_all(bytes).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(p);
        return Err(io_err(&e));
    }
    Ok(true)
}

/// 0.11 ORS.27: a drawing's own lock file is the drawing's whole name plus `.cclock` (`Plan.dwg` → `Plan.dwg.cclock`,
/// drawing-lock.js `lockPathFor`). Given a normalised path, → the drawing it locks, when it is one: the `.cclock` ending in
/// any case (paths are case-folded on Windows and macOS), something before it, and not a bare separator. Grants::allows
/// lets the page reach this one sibling of a file the person opened, nothing else beside it.
pub fn lock_target(n: &str) -> Option<&str> {
    const END: &str = ".cclock";
    if n.len() <= END.len() || !n.is_char_boundary(n.len() - END.len()) {
        return None;
    }
    let (base, end) = n.split_at(n.len() - END.len());
    if !end.eq_ignore_ascii_case(END) || base.ends_with(['/', '\\']) || base.is_empty() {
        return None;
    }
    Some(base)
}

// ORS2.10: the other program's lock files beside a drawing are `<stem>.dwl` and `<stem>.dwl2` (foreign-lock.js). Given a
// normalised path, → the stem (everything before the ending) when it is one of those two: the ending in any case, a
// non-empty name before it, not a bare separator. Exactly `.dwl` and `.dwl2`: not `.dwl3`, not `.dwl.tmp`.
fn foreign_lock_stem(n: &str) -> Option<&str> {
    for end in [".dwl2", ".dwl"] {
        if n.len() > end.len() && n.is_char_boundary(n.len() - end.len()) {
            let (stem, e) = n.split_at(n.len() - end.len());
            if e.eq_ignore_ascii_case(end) {
                return if stem.is_empty() || stem.ends_with(['/', '\\']) { None } else { Some(stem) };
            }
        }
    }
    None
}

/// ORS2.10: the `<stem>.dwg` a `<stem>.dwl` / `<stem>.dwl2` belongs to, or None when `n` is neither.
pub fn foreign_lock_target(n: &str) -> Option<String> {
    foreign_lock_stem(n).map(|s| format!("{s}.dwg"))
}

/// ORS2.10: is `n` a `.dwl` / `.dwl2` beside one of the granted drawings? The granted file must be a `.dwg` (any case of
/// the ending) with the same stem; the stem itself is compared as given (callers pass `norm`ed paths, folded on Windows
/// and macOS, exact on Linux). Nothing else beside the drawing, and no other folder, qualifies.
pub fn foreign_lock_granted<'a>(n: &str, mut granted: impl Iterator<Item = &'a String>) -> bool {
    let Some(stem) = foreign_lock_stem(n) else { return false };
    granted.any(|f| {
        f.len() == stem.len() + 4
            && f.is_char_boundary(stem.len())
            && f.starts_with(stem)
            && f[stem.len()..].eq_ignore_ascii_case(".dwg")
    })
}

/// Delete one file. → Ok(true) when something was removed, Ok(false) when there was no such file. A folder is refused.
pub fn remove_one(p: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => Err("not_a_file: that is a folder".into()),
        Ok(_) => match std::fs::remove_file(p) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io_err(&e)),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_err(&e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cc-lockops-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn second_create_loses_and_keeps_the_first_bytes() {
        let d = tmp("create");
        let f = d.join(".ccvault/locks/a.json"); // folders above it do not exist yet
        assert_eq!(create_exclusive(&f, b"one"), Ok(true));
        assert_eq!(create_exclusive(&f, b"two"), Ok(false));
        assert_eq!(std::fs::read(&f).unwrap(), b"one");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn sixteen_threads_one_winner() {
        let d = tmp("race");
        let f = d.join("locks/x.json");
        let wins: usize = (0..16)
            .map(|i| { let f = f.clone(); std::thread::spawn(move || create_exclusive(&f, format!("t{i}").as_bytes()).unwrap()) })
            .collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap() as usize).sum();
        assert_eq!(wins, 1);
        let body = String::from_utf8(std::fs::read(&f).unwrap()).unwrap();
        assert!(body.starts_with('t') && body.len() >= 2, "the winner's bytes are whole: {body}");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn remove_says_whether_it_removed_and_refuses_folders() {
        let d = tmp("remove");
        let f = d.join("a.json");
        assert_eq!(remove_one(&f), Ok(false));
        std::fs::write(&f, b"x").unwrap();
        assert_eq!(remove_one(&f), Ok(true));
        assert!(!f.exists());
        assert_eq!(remove_one(&f), Ok(false));
        assert!(remove_one(&d).unwrap_err().starts_with("not_a_file"));
        assert!(d.exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_drawings_lock_names_its_drawing() {
        assert_eq!(lock_target("/jobs/Plan.dwg.cclock"), Some("/jobs/Plan.dwg"));
        assert_eq!(lock_target("c:\\jobs\\plan.dwg.cclock"), Some("c:\\jobs\\plan.dwg"));
        assert_eq!(lock_target("/jobs/Plan.dxf.CCLOCK"), Some("/jobs/Plan.dxf"));
        assert_eq!(lock_target("/jobs/Plan.dwg"), None);
        assert_eq!(lock_target(".cclock"), None);
        assert_eq!(lock_target("/jobs/.cclock"), None);
        assert_eq!(lock_target("/jobs/Plan.dwg.cclock.tmp"), None);
        assert_eq!(lock_target("/jobs/Plan.dwgcclock"), None);
        assert_eq!(lock_target("/j/é.cclock"), Some("/j/é"));
    }

    #[test]
    fn foreign_locks_name_their_drawing() {
        // ORS2.10
        assert_eq!(foreign_lock_target("/jobs/Plan.dwl"), Some("/jobs/Plan.dwg".into()));
        assert_eq!(foreign_lock_target("/jobs/Plan.dwl2"), Some("/jobs/Plan.dwg".into()));
        assert_eq!(foreign_lock_target("c:\\jobs\\plan.DWL2"), Some("c:\\jobs\\plan.dwg".into()));
        assert_eq!(foreign_lock_target("/jobs/Plan.Dwl"), Some("/jobs/Plan.dwg".into()));
        assert_eq!(foreign_lock_target("/j/é.dwl"), Some("/j/é.dwg".into()));
        assert_eq!(foreign_lock_target("/jobs/Plan.dwl3"), None);
        assert_eq!(foreign_lock_target("/jobs/Plan.dwl.tmp"), None);
        assert_eq!(foreign_lock_target("/jobs/Plan.dwg"), None);
        assert_eq!(foreign_lock_target("/jobs/Plan.dwlx"), None);
        assert_eq!(foreign_lock_target("/jobs/.dwl"), None);
        assert_eq!(foreign_lock_target("/jobs/.dwl2"), None);
        assert_eq!(foreign_lock_target("c:\\jobs\\.dwl"), None);
        assert_eq!(foreign_lock_target(".dwl"), None);
        assert_eq!(foreign_lock_target("dwl"), None);
        assert_eq!(foreign_lock_target(""), None);
    }

    #[test]
    fn foreign_locks_are_reachable_only_beside_a_granted_drawing() {
        // ORS2.10
        let g = vec!["/jobs/Plan.dwg".to_string(), "/jobs/Big.DWG".to_string(), "/jobs/Other.dxf".to_string()];
        let ok = |n: &str| foreign_lock_granted(n, g.iter());
        assert!(ok("/jobs/Plan.dwl") && ok("/jobs/Plan.dwl2") && ok("/jobs/Plan.DWL"));
        assert!(ok("/jobs/Big.dwl") && ok("/jobs/Big.dwl2"), "the granted drawing may end in .DWG");
        assert!(!ok("/jobs/Nope.dwl"), "a drawing that was not granted");
        assert!(!ok("/jobs/Other.dwl"), "a granted file that is not a .dwg");
        assert!(!ok("/other/Plan.dwl"), "another folder");
        assert!(!ok("/jobs/plan.dwl"), "another stem (a case-sensitive system)");
        assert!(!ok("/jobs/Plan.dwl3") && !ok("/jobs/Plan.dwl.bak") && !ok("/jobs/Plan.dwg"));
        assert!(!ok("/jobs/.dwl") && !ok("/jobs/sub/../Plan.dwl2x"));
        assert!(!ok("/jobs/Plan.dwg.dwl"), "the stem must be the drawing's own stem");
        assert!(!foreign_lock_granted("/jobs/Plan.dwl", std::iter::empty()));
    }

    #[test]
    fn a_lock_can_be_taken_again_after_removal() {
        let d = tmp("again");
        let f = d.join("l.json");
        assert_eq!(create_exclusive(&f, b"a"), Ok(true));
        assert_eq!(remove_one(&f), Ok(true));
        assert_eq!(create_exclusive(&f, b"b"), Ok(true));
        std::fs::remove_dir_all(d).unwrap();
    }
}
