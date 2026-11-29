// SPDX-License-Identifier: Apache-2.0
//! ORS3.3 (0.12): the two commands that give the PDF plot the fonts installed on this computer (Studio, desktop only).
//!   cc_system_fonts({refresh?})  → [{ id, file, family, style, full, ps, size, ttc }]   the font files in the system's font folders
//!   cc_system_font_bytes({id})   → the bytes of one of them
//! The page never names a path: it names an `id` from the last list, and font_scan.rs reads only a file that is, after
//! canonicalising, inside the system's font folders (so no other path is reachable through here). The list is made once and kept
//! (thousands of files); `refresh` makes it again. Both commands are async and do the disk work off the runtime's threads: a
//! sync command runs on the main thread and a slow one freezes the window.
//! Tablets have no font folders the app may read: the list is empty there and the bytes are refused.
use serde::Serialize;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FontInfo {
    pub id: usize,
    pub file: String,
    pub family: String,
    pub style: String,
    pub full: String,
    pub ps: String,
    pub size: u64,
    pub ttc: bool,
}

#[cfg(desktop)]
mod imp {
    use super::FontInfo;
    use crate::font_scan::{self, FontFile};
    use std::sync::{Arc, Mutex};

    static CACHE: Mutex<Option<Arc<Vec<FontFile>>>> = Mutex::new(None);

    /// The kept list, made on first use (or again when `refresh`).
    fn list(refresh: bool) -> Arc<Vec<FontFile>> {
        if !refresh {
            if let Some(c) = CACHE.lock().unwrap().as_ref() {
                return c.clone();
            }
        }
        let made = Arc::new(font_scan::scan(&font_scan::roots()));
        *CACHE.lock().unwrap() = Some(made.clone());
        made
    }

    pub fn infos(fonts: &[FontFile]) -> Vec<FontInfo> {
        fonts
            .iter()
            .enumerate()
            .map(|(id, f)| FontInfo { id, file: f.file.clone(), family: f.names.family.clone(), style: f.names.style.clone(), full: f.names.full.clone(), ps: f.names.ps.clone(), size: f.size, ttc: f.ttc })
            .collect()
    }

    pub fn fonts(refresh: bool) -> Vec<FontInfo> {
        infos(&list(refresh))
    }

    /// One listed font's bytes. read_font canonicalises again: a link changed since the list was made cannot lead out of the folders.
    pub fn bytes(id: usize) -> Result<Vec<u8>, String> {
        let fonts = list(false);
        let f = fonts.get(id).ok_or_else(|| "not_found: no such font in the list".to_string())?;
        font_scan::read_font(&font_scan::roots(), &f.path)
    }
}

#[tauri::command]
pub async fn cc_system_fonts(refresh: Option<bool>) -> Result<Vec<FontInfo>, String> {
    #[cfg(desktop)]
    {
        let refresh = refresh.unwrap_or(false);
        tauri::async_runtime::spawn_blocking(move || imp::fonts(refresh)).await.map_err(|e| e.to_string())
    }
    #[cfg(mobile)]
    {
        let _ = refresh;
        Ok(Vec::new())
    }
}

#[tauri::command]
pub async fn cc_system_font_bytes(id: usize) -> Result<tauri::ipc::Response, String> {
    #[cfg(desktop)]
    {
        let b = tauri::async_runtime::spawn_blocking(move || imp::bytes(id)).await.map_err(|e| e.to_string())??;
        Ok(tauri::ipc::Response::new(b))
    }
    #[cfg(mobile)]
    {
        let _ = id;
        Err("unsupported: this device has no font folders the app may read".into())
    }
}
