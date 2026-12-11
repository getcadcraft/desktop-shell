// SPDX-License-Identifier: Apache-2.0
//! What the updater tells the person while it works (0.14 FX.1022, FX.1023): the download's progress, and the HTTP status and reason of a failed
//! check. Std only, no Tauri: updates.rs feeds it and Studio's Settings › Updates reads it through `cc_updates_status`.
//! Standalone test: `rustc --edition 2021 --test update_report.rs -o /tmp/update_report && /tmp/update_report`.
//!
//!   * `Progress::push(chunk, total, now_ms)` counts bytes and answers when a new line is worth showing (a whole percent more, or 400 ms and
//!     some bytes later), so the page is not woken for every 16 KB chunk of a 948 MB installer.
//!   * `View` is what the page gets: phase (downloading | installing), bytes got, bytes of the total (0 = the server did not say), percent.
//!   * `fill_endpoint` fills the updater's `{{target}}` / `{{arch}}` / `{{current_version}}` the way the Tauri updater does, so a failed check can
//!     ask the same address once more for its status line (the updater itself drops the status: any answer that is not 2xx reads as "no release").
//!   * `http_detail(status, body)` = "HTTP 400 bad_edition": the status and the `code` of the service's JSON answer (api/v1/updates.php), else
//!     the status and a short word.

#![allow(dead_code)]

/// The page's view of a download in progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// downloading | installing
    pub phase: &'static str,
    pub got: u64,
    /// 0 = the server did not say how big the file is.
    pub total: u64,
    /// 0 to 100; 0 when the total is unknown.
    pub percent: u8,
}

#[derive(Debug, Default, Clone)]
pub struct Progress {
    got: u64,
    total: u64,
    last_pct: u8,
    last_ms: u64,
    last_got: u64,
    installing: bool,
}

/// Whole percent of `got` in `total` (0 when the total is unknown; never above 100).
pub fn percent(got: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    ((got.min(total) as u128 * 100) / total as u128) as u8
}

/// "412.3 MB" (decimal, as the download page and the installer's size say it).
pub fn bytes_text(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < U.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", U[i]) }
}

impl Progress {
    pub fn new() -> Self {
        Progress::default()
    }
    /// One chunk arrived. Answers `Some(view)` when the page should be told (the first chunk, a whole percent more, or 400 ms and 1 MB later
    /// when the total is unknown).
    pub fn push(&mut self, chunk: u64, total: Option<u64>, now_ms: u64) -> Option<View> {
        self.got = self.got.saturating_add(chunk);
        if let Some(t) = total {
            self.total = t;
        }
        let pct = percent(self.got, self.total);
        let first = self.last_ms == 0;
        let due = if self.total > 0 {
            pct > self.last_pct
        } else {
            now_ms.saturating_sub(self.last_ms) >= 400 && self.got - self.last_got >= 1_000_000
        };
        if first || due {
            self.last_pct = pct;
            self.last_ms = now_ms.max(1);
            self.last_got = self.got;
            return Some(self.view());
        }
        None
    }
    /// The download finished: the file is in memory and is being checked and put in place; Studio restarts after this.
    pub fn installing(&mut self) -> View {
        self.installing = true;
        self.view()
    }
    pub fn view(&self) -> View {
        let pct = if self.installing && self.total > 0 { 100 } else { percent(self.got, self.total) };
        View { phase: if self.installing { "installing" } else { "downloading" }, got: self.got, total: self.total, percent: pct }
    }
}

/// The updater's own address filling: `{{target}}` windows | linux | darwin, `{{arch}}` x86_64 | aarch64 | i686 | armv7,
/// `{{current_version}}`. Anything else in the address stays as it is.
pub fn fill_endpoint(endpoint: &str, os: &str, arch: &str, version: &str) -> String {
    let target = match os {
        "macos" => "darwin",
        o => o,
    };
    let arch = match arch {
        "x86" => "i686",
        "arm" => "armv7",
        a => a,
    };
    endpoint.replace("{{target}}", target).replace("{{arch}}", arch).replace("{{current_version}}", version)
}

/// The service's reason in its JSON answer (`{"code":"bad_edition", ...}`, or `"error"` / `"reason"`): a lower-case word with underscores or
/// dots, else None. No JSON library: the answers are small and flat.
pub fn reason_in(body: &str) -> Option<String> {
    for key in ["code", "reason", "error"] {
        let pat = format!("\"{key}\"");
        let Some(at) = body.find(&pat) else { continue };
        let rest = body[at + pat.len()..].trim_start();
        let Some(rest) = rest.strip_prefix(':') else { continue };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('"') else { continue };
        let word: String = rest.chars().take_while(|c| *c != '"').collect();
        if !word.is_empty() && word.len() <= 60 && word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.' || c == '-') {
            return Some(word);
        }
    }
    None
}

/// "HTTP 400 bad_edition": the status and the service's reason; with no reason, the status and its common name.
pub fn http_detail(status: u16, body: &str) -> String {
    if let Some(r) = reason_in(body) {
        return format!("HTTP {status} {r}");
    }
    let name = match status {
        400 => "bad request",
        401 | 403 => "refused",
        404 => "not found",
        429 => "too many requests",
        500 => "server error",
        502 | 503 | 504 => "server unavailable",
        _ => "",
    };
    if name.is_empty() { format!("HTTP {status}") } else { format!("HTTP {status} {name}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_is_whole_and_capped() {
        assert_eq!(percent(0, 0), 0);
        assert_eq!(percent(5, 0), 0);
        assert_eq!(percent(474_000_000, 948_000_000), 50);
        assert_eq!(percent(948_000_000, 948_000_000), 100);
        assert_eq!(percent(2_000, 1_000), 100);
        assert_eq!(percent(u64::MAX, u64::MAX), 100);
    }

    #[test]
    fn sizes_read_like_the_download_page() {
        assert_eq!(bytes_text(512), "512 B");
        assert_eq!(bytes_text(412_300_000), "412.3 MB");
        assert_eq!(bytes_text(948_000_000), "948.0 MB");
        assert_eq!(bytes_text(2_500_000_000), "2.5 GB");
    }

    #[test]
    fn a_big_download_tells_the_page_once_per_percent() {
        let mut p = Progress::new();
        let total = 948_000_000u64;
        let (mut told, mut t) = (0, 1_000u64);
        let mut last = None;
        let mut got = 0u64;
        while got < total {
            let c = 16_384.min(total - got);
            got += c;
            t += 1;
            if let Some(v) = p.push(c, Some(total), t) {
                told += 1;
                last = Some(v);
            }
        }
        assert!(told <= 101 && told >= 99, "about one line a percent, got {told}");
        let v = last.unwrap();
        assert_eq!((v.phase, v.got, v.total, v.percent), ("downloading", total, total, 100));
    }

    #[test]
    fn the_first_chunk_is_always_told_and_a_repeat_percent_is_not() {
        let mut p = Progress::new();
        let v = p.push(10, Some(1_000_000), 5).unwrap();
        assert_eq!((v.got, v.percent), (10, 0));
        assert!(p.push(10, Some(1_000_000), 6).is_none());
        assert!(p.push(10_000, Some(1_000_000), 7).is_some());
    }

    #[test]
    fn an_unknown_size_is_told_by_time_and_bytes() {
        let mut p = Progress::new();
        assert!(p.push(100, None, 10).is_some());
        assert!(p.push(2_000_000, None, 100).is_none(), "under 400 ms");
        let v = p.push(10, None, 600).unwrap();
        assert_eq!((v.total, v.percent), (0, 0));
        assert_eq!(v.got, 2_000_110);
    }

    #[test]
    fn installing_is_its_own_phase_at_a_full_bar() {
        let mut p = Progress::new();
        p.push(1_000, Some(1_000), 1);
        let v = p.installing();
        assert_eq!((v.phase, v.percent), ("installing", 100));
        let mut q = Progress::new();
        q.push(7, None, 1);
        assert_eq!(q.installing().percent, 0, "no total: no bar");
    }

    #[test]
    fn the_endpoint_is_filled_like_the_updater_does() {
        let e = "https://getcadcraft.com/api/v1/updates/{{target}}/{{arch}}/{{current_version}}?app=studio&edition=installer";
        assert_eq!(fill_endpoint(e, "windows", "x86_64", "0.12.1"), "https://getcadcraft.com/api/v1/updates/windows/x86_64/0.12.1?app=studio&edition=installer");
        assert_eq!(fill_endpoint(e, "macos", "aarch64", "0.13.0"), "https://getcadcraft.com/api/v1/updates/darwin/aarch64/0.13.0?app=studio&edition=installer");
        assert!(fill_endpoint(e, "linux", "x86", "1.0.0").contains("/linux/i686/1.0.0?"));
    }

    #[test]
    fn a_bad_edition_names_its_status_and_reason() {
        assert_eq!(http_detail(400, r#"{"status":"error","code":"bad_edition","message":"x"}"#), "HTTP 400 bad_edition");
        assert_eq!(http_detail(400, "{\n  \"code\" : \"bad_edition\"\n}"), "HTTP 400 bad_edition");
        assert_eq!(http_detail(429, r#"{"code":"rate_limited"}"#), "HTTP 429 rate_limited");
    }

    #[test]
    fn with_no_reason_the_status_still_shows() {
        assert_eq!(http_detail(400, ""), "HTTP 400 bad request");
        assert_eq!(http_detail(503, "<html>Service Unavailable</html>"), "HTTP 503 server unavailable");
        assert_eq!(http_detail(418, "teapot"), "HTTP 418");
        assert_eq!(http_detail(400, r#"{"code":"Not A Word, really"}"#), "HTTP 400 bad request", "only a plain word counts as a reason");
    }
}
