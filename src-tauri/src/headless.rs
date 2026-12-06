// SPDX-License-Identifier: Apache-2.0
//! Studio with no display and no person at it (Linux): `cadcraft-studio --headless`.
//!
//! The real Studio starts on a private virtual display (Xvfb), with its own data folder, no single-instance hand-over, no update
//! check and no dialogs, with the assistant server on from the start so an agent gets the live tools of every app. Which apps,
//! which permission groups and which folders come from the command line (or the environment twins); the hub page reads them
//! from `window.__ccShellFlags.headless` and turns the assistants on by itself.
//!
//! ```text
//! cadcraft-studio --headless [--allow=read,edit,save,export] [--apps=part,detail,cad,markup | all]
//!                            [--root=<folder>]... [--open=<app>]... [--port=<n>] [--print-token]
//! ```
//!
//! Same words as `cadcraft-mcp`: `--root` (repeatable) and `--allow` (default `read`; `all` = every group). Both `--k=v` and
//! `--k v`. Environment twins: `CADCRAFT_HEADLESS=1`, `CADCRAFT_HEADLESS_ALLOW`, `CADCRAFT_HEADLESS_APPS`, `CADCRAFT_HEADLESS_ROOTS`
//! (separated by `:`), `CADCRAFT_HEADLESS_PORT`. A setting on the command line replaces its environment twin.
//!
//! Exit codes: 2 = a value that is not understood, a root that is not a folder, or `--headless` on a system that is not Linux;
//! 3 = no Xvfb (or it would not start); 4 = the assistant server's port is taken.
//!
//! Everything above `mod runtime` is std-only and has no Tauri types, so `rustc --edition 2021 --test src/headless.rs` runs its tests alone.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The tool prefix and the slug of each app, in lineup order.
pub const APPS: [(&str, &str); 8] = [
    ("cad", "cadcraft"),
    ("bim", "bimcraft"),
    ("model", "modelcraft"),
    ("markup", "markupcraft"),
    ("takeoff", "takeoffcraft"),
    ("civil", "civilcraft"),
    ("detail", "detailcraft"),
    ("part", "partcraft"),
];

/// The permission groups, in the order they are listed.
pub const GROUPS: [&str; 4] = ["read", "edit", "save", "export"];

/// The data folder's name under the normal app-data folder (tauri.conf.json `identifier`).
pub const IDENTIFIER: &str = "com.getcadcraft.cadcraft";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Headless {
    pub allow: Vec<String>,
    pub apps: Vec<String>,
    pub roots: Vec<String>,
    pub open: Vec<String>,
    pub port: Option<u16>,
    pub print_token: bool,
    /// The headless profile folder (set by `begin`, not by `parse`).
    pub profile: PathBuf,
}

fn truthy(v: Option<String>) -> bool {
    matches!(v.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref(), Some("1") | Some("true") | Some("yes") | Some("on"))
}

fn split_list(s: &str, sep: char) -> Vec<String> {
    s.split(sep).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

/// An app by its tool prefix or its slug (any case) → the slug.
pub fn app_slug(word: &str) -> Option<&'static str> {
    let w = word.trim().to_ascii_lowercase();
    APPS.iter().find(|(p, s)| *p == w || *s == w).map(|(_, s)| *s)
}

fn apps_from(words: &[String], flag: &str) -> Result<Vec<String>, String> {
    let mut all = false;
    let mut got: Vec<&'static str> = Vec::new();
    for w in words {
        if w.eq_ignore_ascii_case("all") {
            all = true;
        } else if let Some(s) = app_slug(w) {
            got.push(s);
        } else {
            let names: Vec<&str> = APPS.iter().map(|(p, _)| *p).collect();
            return Err(format!("Unknown app \"{w}\" for {flag}. Use {} or all (or the full names such as partcraft).", names.join(", ")));
        }
    }
    Ok(APPS.iter().map(|(_, s)| *s).filter(|s| all || got.contains(s)).map(|s| s.to_string()).collect())
}

fn allow_from(words: &[String]) -> Result<Vec<String>, String> {
    let mut got: Vec<&str> = Vec::new();
    for w in words {
        let w = w.to_ascii_lowercase();
        if w == "all" {
            got.extend(GROUPS);
        } else if let Some(g) = GROUPS.iter().find(|g| **g == w) {
            got.push(g);
        } else {
            return Err(format!("Unknown permission \"{w}\". Groups: {}, all.", GROUPS.join(", ")));
        }
    }
    Ok(GROUPS.iter().filter(|g| got.contains(g)).map(|g| g.to_string()).collect())
}

fn root_from(r: &str) -> Result<String, String> {
    if r.trim().is_empty() {
        return Err("--root needs a folder.".to_string());
    }
    let p = Path::new(r);
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().map_err(|e| format!("--root {r}: {e}"))?.join(p) };
    let real = std::fs::canonicalize(&abs).map_err(|_| format!("--root {r} is not a folder that exists."))?;
    if !real.is_dir() {
        return Err(format!("--root {r} is not a folder."));
    }
    real.to_str().map(|s| s.to_string()).ok_or_else(|| format!("--root {r}: the folder's name is not valid text."))
}

/// The flags a person can give with a value.
const VALUE_FLAGS: [&str; 5] = ["--root", "--allow", "--apps", "--open", "--port"];

/// `args` = the command line without the program name; `get` = the environment. `Ok(None)` = not a headless start.
pub fn parse(args: &[String], get: &dyn Fn(&str) -> Option<String>) -> Result<Option<Headless>, String> {
    let asked = args.iter().any(|a| a == "--headless") || truthy(get("CADCRAFT_HEADLESS"));
    if !asked {
        return Ok(None);
    }
    let (mut roots, mut allow, mut apps, mut open, mut port): (Vec<String>, Vec<String>, Vec<String>, Vec<String>, Option<String>) =
        (vec![], vec![], vec![], vec![], None);
    let (mut allow_given, mut apps_given, mut roots_given) = (false, false, false);
    let mut print_token = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        i += 1;
        if a == "--headless" {
            continue;
        }
        if a == "--print-token" {
            print_token = true;
            continue;
        }
        if a == "--" {
            break;
        }
        if !a.starts_with("--") {
            return Err(format!("A headless Studio opens no files from the command line (\"{a}\"). Use --root <folder> and let the assistant open files there."));
        }
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (a, None),
        };
        if !VALUE_FLAGS.contains(&name) {
            return Err(format!("Unknown option {name}. Options: --headless --allow --apps --root --open --port --print-token."));
        }
        let value = match inline {
            Some(v) => v,
            None => {
                let v = args.get(i).filter(|n| !n.starts_with("--")).cloned();
                match v {
                    Some(v) => {
                        i += 1;
                        v
                    }
                    None => return Err(format!("{name} needs a value.")),
                }
            }
        };
        match name {
            "--root" => {
                roots_given = true;
                roots.push(value);
            }
            "--allow" => {
                allow_given = true;
                allow.extend(split_list(&value, ','));
            }
            "--apps" => {
                apps_given = true;
                apps.extend(split_list(&value, ','));
            }
            "--open" => open.extend(split_list(&value, ',')),
            _ => port = Some(value),
        }
    }
    let env = |k: &str| get(k).filter(|v| !v.trim().is_empty());
    if !allow_given {
        if let Some(v) = env("CADCRAFT_HEADLESS_ALLOW") {
            allow = split_list(&v, ',');
        }
    }
    if !apps_given {
        if let Some(v) = env("CADCRAFT_HEADLESS_APPS") {
            apps = split_list(&v, ',');
        }
    }
    if !roots_given {
        if let Some(v) = env("CADCRAFT_HEADLESS_ROOTS") {
            roots = split_list(&v, ':');
        }
    }
    let port_text = port.or_else(|| env("CADCRAFT_HEADLESS_PORT"));
    let port = match port_text {
        None => None,
        Some(t) => match t.trim().parse::<u16>() {
            Ok(p) if p >= 1 => Some(p),
            _ => return Err(format!("--port {t} is not a port number (1 to 65535).")),
        },
    };
    let allow = if allow.is_empty() { vec!["read".to_string()] } else { allow_from(&allow)? };
    let apps = if apps.is_empty() { apps_from(&["all".to_string()], "--apps")? } else { apps_from(&apps, "--apps")? };
    let mut open_slugs: Vec<String> = Vec::new();
    for w in &open {
        let Some(s) = app_slug(w) else {
            return Err(format!("Unknown app \"{w}\" for --open. Use cad, bim, model, markup, takeoff, civil, detail or part."));
        };
        if !apps.iter().any(|a| a == s) {
            return Err(format!("--open {w}: that app is not in --apps."));
        }
        if !open_slugs.iter().any(|a| a == s) {
            open_slugs.push(s.to_string());
        }
    }
    let mut roots_real: Vec<String> = Vec::new();
    for r in &roots {
        let real = root_from(r)?;
        if !roots_real.contains(&real) {
            roots_real.push(real);
        }
    }
    Ok(Some(Headless { allow, apps, roots: roots_real, open: open_slugs, port, print_token, profile: PathBuf::new() }))
}

/// A JSON string, escaped so it is also safe inside a JavaScript source (U+2028 / U+2029 included).
pub fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            '\u{2028}' => o.push_str("\\u2028"),
            '\u{2029}' => o.push_str("\\u2029"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

pub fn json_arr(v: &[String]) -> String {
    format!("[{}]", v.iter().map(|s| json_str(s)).collect::<Vec<_>>().join(","))
}

/// The value of `window.__ccShellFlags.headless`: `null` when not headless, else a frozen object.
pub fn flags_value(h: Option<&Headless>) -> String {
    match h {
        None => "null".to_string(),
        Some(h) => format!(
            "Object.freeze({{allow:Object.freeze({}),apps:Object.freeze({}),roots:Object.freeze({}),open:Object.freeze({})}})",
            json_arr(&h.allow),
            json_arr(&h.apps),
            json_arr(&h.roots),
            json_arr(&h.open)
        ),
    }
}

/// The one line of JSON on stdout when the assistant server is up. `token` is added only with `--print-token`.
pub fn banner_line(h: &Headless, version: &str, mcp: &str, connect: &str, token: &str) -> String {
    let mut s = format!(
        "{{\"cadcraft\":\"studio\",\"headless\":true,\"version\":{},\"mcp\":{},\"connect\":{},\"allow\":{},\"apps\":{},\"roots\":{}",
        json_str(version),
        json_str(mcp),
        json_str(connect),
        json_arr(&h.allow),
        json_arr(&h.apps),
        json_arr(&h.roots)
    );
    if h.print_token {
        s.push_str(&format!(",\"token\":{}", json_str(token)));
    }
    s.push('}');
    s
}

/// The plain sentences on stderr: what the assistant may touch (the same facts `cadcraft-mcp` prints).
pub fn notice(h: &Headless, version: &str, mcp: &str) -> String {
    let folders = if h.roots.is_empty() { "(none: no file access)".to_string() } else { h.roots.join(", ") };
    let mut s = format!(
        "cadcraft-studio --headless {version}: assistant server at {mcp}; folders {folders}; allowed: {}; apps: {}.",
        h.allow.join(", "),
        h.apps.join(", ")
    );
    if h.roots.is_empty() {
        s.push_str("\nWithout a --root folder no file can be opened or saved.");
    }
    if !h.allow.iter().any(|g| g == "edit") {
        s.push_str("\nEdits are off; start with --allow=read,edit,save,export to allow them.");
    }
    s
}

/// The headless profile: `<normal app-data folder>/headless`, so a headless run never touches the same person's desktop Studio data.
pub fn profile_dir(get: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    let data = get("XDG_DATA_HOME")
        .filter(|v| Path::new(v).is_absolute())
        .map(PathBuf::from)
        .or_else(|| get("HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join(".local").join("share")))
        .unwrap_or_else(std::env::temp_dir);
    data.join(IDENTIFIER).join("headless")
}

/// Environment settings the virtual display needs, only where the person set nothing: no GPU there, so WebKit's DMA-BUF renderer is
/// off and Mesa draws in software; no accessibility bus.
pub fn env_defaults(get: &dyn Fn(&str) -> Option<String>) -> Vec<(&'static str, &'static str)> {
    let unset = |k: &str| get(k).map_or(true, |v| v.is_empty());
    let mut out = Vec::new();
    for (k, v) in [("WEBKIT_DISABLE_DMABUF_RENDERER", "1"), ("LIBGL_ALWAYS_SOFTWARE", "1"), ("NO_AT_BRIDGE", "1")] {
        if unset(k) {
            out.push((k, v));
        }
    }
    out
}

/// What to install when there is no Xvfb.
pub const XVFB_HINT: &str = "Studio needs Xvfb (a virtual display) to run with no screen. Install it: apt install xvfb (Debian, Ubuntu) or dnf install xorg-x11-server-Xvfb (Fedora).";

/// The Xvfb command line: a number chosen by the server itself (`-displayfd`), no TCP listening.
pub fn xvfb_args(displayfd: i32) -> Vec<String> {
    ["-displayfd", &displayfd.to_string(), "-screen", "0", "1600x1000x24", "-nolisten", "tcp", "-noreset"].iter().map(|s| s.to_string()).collect()
}

/// An executable file called `name` in one of the folders of `path` (separated by `:`).
pub fn find_in_path(name: &str, path: &str) -> Option<PathBuf> {
    path.split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join(name)).find(|p| is_executable_file(p))
}

/// A file with an execute bit (Unix). Headless runs are Linux only; on Windows (no execute bit) any file counts, so the shell still compiles there.
#[cfg(unix)]
fn is_executable_file(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}
#[cfg(not(unix))]
fn is_executable_file(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

/// What Xvfb writes to the `-displayfd` pipe: the display number and a newline.
pub fn parse_display(line: &str) -> Option<u32> {
    let t = line.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse().ok()
}

static CONFIG: OnceLock<Headless> = OnceLock::new();

/// The headless settings of this run, or `None` for a normal start.
pub fn config() -> Option<&'static Headless> {
    CONFIG.get()
}

/// Print the "server is up" line and sentences once per run.
#[cfg(target_os = "linux")]
pub fn announce(version: &str, mcp: &str, connect: &str, token: &str) {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    let Some(h) = config() else { return };
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    eprintln!("{}", notice(h, version, mcp));
    let out = std::io::stdout();
    let mut l = out.lock();
    let _ = writeln!(l, "{}", banner_line(h, version, mcp, connect, token));
    let _ = l.flush();
}

/// Say it plainly and leave.
pub fn fail(code: i32, msg: &str) -> ! {
    eprintln!("cadcraft-studio: {msg}");
    std::process::exit(code)
}

/// First thing in `run()` when asked: read the command line, start the private display, set the environment, take the signals.
/// Returns `None` for a normal start. Exits (2 or 3) with a plain sentence when it cannot go on.
pub fn begin() -> Option<&'static Headless> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| std::env::var(k).ok();
    let mut h = match parse(&args, &get) {
        Ok(None) => return None,
        Ok(Some(h)) => h,
        Err(e) => fail(2, &e),
    };
    #[cfg(not(target_os = "linux"))]
    {
        let _ = &mut h;
        fail(2, "--headless is for Linux only in this version.");
    }
    #[cfg(target_os = "linux")]
    {
        h.profile = profile_dir(&get);
        if let Err(e) = std::fs::create_dir_all(&h.profile) {
            fail(2, &format!("could not make the headless data folder {}: {e}", h.profile.display()));
        }
        let display = match runtime::start_xvfb(&h.profile) {
            Ok(n) => n,
            Err(e) => fail(3, &e),
        };
        // Single-threaded here (before Tauri starts), which is when set_var is safe.
        std::env::set_var("DISPLAY", format!(":{display}"));
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::set_var("GDK_BACKEND", "x11");
        for (k, v) in env_defaults(&get) {
            std::env::set_var(k, v);
        }
        runtime::install_signal_handlers();
        let _ = CONFIG.set(h);
        CONFIG.get()
    }
}

#[cfg(target_os = "linux")]
pub use runtime::{stop_requested, stop_xvfb};

/// The Linux half: Xvfb as a child and the two signals. Plain `extern "C"` declarations (libc is linked already; no new crate).
#[cfg(target_os = "linux")]
pub mod runtime {
    use super::*;
    use std::io::BufRead;
    use std::os::unix::io::FromRawFd;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    mod sys {
        extern "C" {
            pub fn pipe2(fds: *mut i32, flags: i32) -> i32;
            pub fn close(fd: i32) -> i32;
            pub fn fcntl(fd: i32, cmd: i32, ...) -> i32;
            pub fn prctl(option: i32, ...) -> i32;
            pub fn signal(sig: i32, handler: usize) -> usize;
            pub fn kill(pid: i32, sig: i32) -> i32;
        }
        pub const O_CLOEXEC: i32 = 0o2000000;
        pub const F_SETFD: i32 = 2;
        pub const PR_SET_PDEATHSIG: i32 = 1;
        pub const SIGKILL: std::ffi::c_ulong = 9;
        pub const SIGINT: i32 = 2;
        pub const SIGTERM: i32 = 15;
    }

    static XVFB: Mutex<Option<Child>> = Mutex::new(None);
    static STOP: AtomicBool = AtomicBool::new(false);

    /// Start Xvfb on a number it picks itself; return that number. The child gets SIGKILL from the kernel when this process
    /// ends for any reason (PR_SET_PDEATHSIG, set between fork and exec), and `stop_xvfb` ends it first on a clean exit.
    pub fn start_xvfb(profile: &Path) -> Result<u32, String> {
        let path = find_in_path("Xvfb", &std::env::var("PATH").unwrap_or_default()).ok_or_else(|| XVFB_HINT.to_string())?;
        let mut fds = [0i32; 2];
        if unsafe { sys::pipe2(fds.as_mut_ptr(), sys::O_CLOEXEC) } != 0 {
            return Err("could not make a pipe to read Xvfb's display number.".to_string());
        }
        let (rd, wr) = (fds[0], fds[1]);
        let log = profile.join("xvfb.log");
        let err = std::fs::File::create(&log).map(Stdio::from).unwrap_or_else(|_| Stdio::null());
        let mut cmd = Command::new(&path);
        cmd.args(xvfb_args(wr)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(err);
        unsafe {
            cmd.pre_exec(move || {
                sys::fcntl(wr, sys::F_SETFD, 0); // the write end stays open across exec
                sys::prctl(sys::PR_SET_PDEATHSIG, sys::SIGKILL);
                Ok(())
            });
        }
        let spawned = cmd.spawn();
        unsafe { sys::close(wr) };
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                unsafe { sys::close(rd) };
                return Err(format!("Xvfb ({}) would not start: {e}. {XVFB_HINT}", path.display()));
            }
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let f = unsafe { std::fs::File::from_raw_fd(rd) };
            let mut line = String::new();
            let _ = std::io::BufReader::new(f).read_line(&mut line);
            let _ = tx.send(line);
        });
        match rx.recv_timeout(Duration::from_secs(20)).ok().and_then(|l| parse_display(&l)) {
            Some(n) => {
                *XVFB.lock().unwrap() = Some(child);
                Ok(n)
            }
            None => {
                let _ = child.kill();
                let _ = child.wait();
                Err(format!("Xvfb did not report a display number (its messages are in {}).", log.display()))
            }
        }
    }

    /// End Xvfb (SIGTERM so it removes its socket, SIGKILL after two seconds). Safe to call twice.
    pub fn stop_xvfb() {
        let Some(mut child) = XVFB.lock().unwrap().take() else { return };
        unsafe { sys::kill(child.id() as i32, sys::SIGTERM) };
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(2) {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    extern "C" fn on_signal(_: i32) {
        STOP.store(true, Ordering::SeqCst); // nothing else is async-signal-safe; a thread in lib.rs does the work
    }

    pub fn install_signal_handlers() {
        let h = on_signal as extern "C" fn(i32) as usize;
        unsafe {
            sys::signal(sys::SIGTERM, h);
            sys::signal(sys::SIGINT, h);
        }
    }

    /// True once SIGTERM or SIGINT has arrived.
    pub fn stop_requested() -> bool {
        STOP.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub fn pid() -> Option<u32> {
        XVFB.lock().unwrap().as_ref().map(|c| c.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k| m.get(k).cloned()
    }
    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cc-headless-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::canonicalize(&d).unwrap()
    }
    fn p(args: &[&str], e: &[(&str, &str)]) -> Result<Option<Headless>, String> {
        parse(&a(args), &env(e))
    }

    #[test]
    fn a_normal_start_is_not_headless() {
        assert_eq!(p(&[], &[]).unwrap(), None);
        assert_eq!(p(&["a.dwg", "--app=cad"], &[]).unwrap(), None);
        assert_eq!(p(&["--root", "/nowhere"], &[]).unwrap(), None, "the flags mean nothing without --headless");
        assert_eq!(p(&[], &[("CADCRAFT_HEADLESS", "0")]).unwrap(), None);
        assert_eq!(p(&[], &[("CADCRAFT_HEADLESS", "")]).unwrap(), None);
    }

    #[test]
    fn the_defaults() {
        let h = p(&["--headless"], &[]).unwrap().unwrap();
        assert_eq!(h.allow, a(&["read"]));
        assert_eq!(h.apps, a(&["cadcraft", "bimcraft", "modelcraft", "markupcraft", "takeoffcraft", "civilcraft", "detailcraft", "partcraft"]));
        assert!(h.roots.is_empty() && h.open.is_empty() && h.port.is_none() && !h.print_token);
    }

    #[test]
    fn the_environment_twin_alone_starts_headless() {
        let d = tmp("envroot");
        let d2 = tmp("envroot2");
        let roots = format!("{}:{}", d.display(), d2.display());
        let h = p(&[], &[("CADCRAFT_HEADLESS", "1"), ("CADCRAFT_HEADLESS_ALLOW", "read, edit"), ("CADCRAFT_HEADLESS_APPS", "part,detail"), ("CADCRAFT_HEADLESS_ROOTS", &roots), ("CADCRAFT_HEADLESS_PORT", "48000")])
            .unwrap()
            .unwrap();
        assert_eq!(h.allow, a(&["read", "edit"]));
        assert_eq!(h.apps, a(&["detailcraft", "partcraft"]), "lineup order, not typed order");
        assert_eq!(h.roots, vec![d.to_str().unwrap().to_string(), d2.to_str().unwrap().to_string()]);
        assert_eq!(h.port, Some(48000));
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&d2);
    }

    #[test]
    fn the_command_line_replaces_its_twin() {
        let h = p(&["--headless", "--allow=save"], &[("CADCRAFT_HEADLESS_ALLOW", "read,edit"), ("CADCRAFT_HEADLESS_PORT", "48000")]).unwrap().unwrap();
        assert_eq!(h.allow, a(&["save"]));
        assert_eq!(h.port, Some(48000), "a twin with no flag still counts");
        let h = p(&["--headless", "--port=49000"], &[("CADCRAFT_HEADLESS_PORT", "48000")]).unwrap().unwrap();
        assert_eq!(h.port, Some(49000));
    }

    #[test]
    fn both_spellings_of_a_value() {
        let d = tmp("spell");
        let ds = d.to_str().unwrap();
        let h = p(&["--headless", "--root", ds, "--allow", "read,export", "--apps", "cad", "--open", "cad", "--port", "47999"], &[]).unwrap().unwrap();
        assert_eq!(h.roots, vec![ds.to_string()]);
        assert_eq!(h.allow, a(&["read", "export"]));
        assert_eq!(h.apps, a(&["cadcraft"]));
        assert_eq!(h.open, a(&["cadcraft"]));
        assert_eq!(h.port, Some(47999));
        let eq = format!("--root={ds}");
        let h2 = p(&["--headless", &eq, "--allow=read,export", "--apps=cad", "--open=cad", "--port=47999"], &[]).unwrap().unwrap();
        assert_eq!(h, h2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn roots_repeat_and_are_made_absolute_and_unique() {
        let d = tmp("roots");
        let (x, y) = (d.join("x"), d.join("y"));
        std::fs::create_dir_all(&x).unwrap();
        std::fs::create_dir_all(&y).unwrap();
        let (xs, ys) = (x.to_str().unwrap(), y.to_str().unwrap());
        let dotted = format!("{xs}/../x");
        let h = p(&["--headless", "--root", xs, "--root", ys, &format!("--root={dotted}")], &[]).unwrap().unwrap();
        assert_eq!(h.roots, vec![xs.to_string(), ys.to_string()], "a second spelling of the same folder is one root");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_root_that_is_not_a_folder_is_refused() {
        let d = tmp("notdir");
        let f = d.join("file.txt");
        std::fs::write(&f, b"x").unwrap();
        let e = p(&["--headless", "--root", f.to_str().unwrap()], &[]).unwrap_err();
        assert!(e.contains("is not a folder"), "{e}");
        let e = p(&["--headless", "--root", d.join("missing").to_str().unwrap()], &[]).unwrap_err();
        assert!(e.contains("is not a folder"), "{e}");
        assert!(p(&["--headless", "--root="], &[]).unwrap_err().contains("needs a folder"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn app_names_take_prefixes_slugs_and_all() {
        for (word, slug) in [("cad", "cadcraft"), ("CadCraft", "cadcraft"), ("bim", "bimcraft"), ("model", "modelcraft"), ("markup", "markupcraft"), ("takeoff", "takeoffcraft"), ("civil", "civilcraft"), ("detail", "detailcraft"), ("part", "partcraft"), ("PARTCRAFT", "partcraft")] {
            assert_eq!(app_slug(word), Some(slug), "{word}");
        }
        assert_eq!(app_slug("studio"), None);
        let h = p(&["--headless", "--apps=part,all"], &[]).unwrap().unwrap();
        assert_eq!(h.apps.len(), 8, "all wins");
        let h = p(&["--headless", "--apps=markup", "--apps=part", "--apps=part"], &[]).unwrap().unwrap();
        assert_eq!(h.apps, a(&["markupcraft", "partcraft"]), "repeated, once each, lineup order");
    }

    #[test]
    fn open_must_be_a_listed_app() {
        let h = p(&["--headless", "--open=part", "--open", "detail", "--open=partcraft"], &[]).unwrap().unwrap();
        assert_eq!(h.open, a(&["partcraft", "detailcraft"]), "in the order given, once each");
        let e = p(&["--headless", "--apps=cad", "--open=part"], &[]).unwrap_err();
        assert!(e.contains("not in --apps"), "{e}");
        let e = p(&["--headless", "--open=studio"], &[]).unwrap_err();
        assert!(e.contains("Unknown app"), "{e}");
    }

    #[test]
    fn permission_groups() {
        assert_eq!(p(&["--headless", "--allow=export,read"], &[]).unwrap().unwrap().allow, a(&["read", "export"]), "listed in the usual order");
        assert_eq!(p(&["--headless", "--allow=all"], &[]).unwrap().unwrap().allow, a(&["read", "edit", "save", "export"]));
        assert_eq!(p(&["--headless", "--allow=edit", "--allow=save"], &[]).unwrap().unwrap().allow, a(&["edit", "save"]));
        let e = p(&["--headless", "--allow=read,delete"], &[]).unwrap_err();
        assert!(e.contains("Unknown permission \"delete\""), "{e}");
    }

    #[test]
    fn bad_values_say_so_in_one_sentence() {
        for bad in [&["--headless", "--port=0"][..], &["--headless", "--port=70000"], &["--headless", "--port=abc"], &["--headless", "--port="]] {
            let e = p(bad, &[]).unwrap_err();
            assert!(e.contains("not a port number"), "{bad:?} {e}");
        }
        assert!(p(&["--headless", "--apps=cad,studio"], &[]).unwrap_err().contains("Unknown app \"studio\""));
        assert!(p(&["--headless", "--wat"], &[]).unwrap_err().contains("Unknown option --wat"));
        assert!(p(&["--headless", "--root"], &[]).unwrap_err().contains("--root needs a value"));
        assert!(p(&["--headless", "--root", "--allow=read"], &[]).unwrap_err().contains("--root needs a value"));
        assert!(p(&["--headless", "drawing.dwg"], &[]).unwrap_err().contains("opens no files"));
        for e in [p(&["--headless", "--apps=x"], &[]).unwrap_err(), p(&["--headless", "--wat"], &[]).unwrap_err()] {
            assert!(!e.contains('\n'), "one sentence: {e}");
        }
        assert!(p(&[], &[("CADCRAFT_HEADLESS", "1"), ("CADCRAFT_HEADLESS_ALLOW", "nope")], ).unwrap_err().contains("Unknown permission"));
    }

    #[test]
    fn print_token_and_the_end_of_options() {
        assert!(p(&["--headless", "--print-token"], &[]).unwrap().unwrap().print_token);
        assert!(p(&["--headless", "--", "whatever"], &[]).unwrap().is_some());
    }

    #[test]
    fn the_flags_value_is_null_or_a_frozen_object() {
        assert_eq!(flags_value(None), "null");
        let h = Headless { allow: a(&["read", "edit"]), apps: a(&["partcraft"]), roots: a(&["/srv/a b", "/x\"y\\z"]), open: a(&["partcraft"]), ..Default::default() };
        assert_eq!(
            flags_value(Some(&h)),
            "Object.freeze({allow:Object.freeze([\"read\",\"edit\"]),apps:Object.freeze([\"partcraft\"]),roots:Object.freeze([\"/srv/a b\",\"/x\\\"y\\\\z\"]),open:Object.freeze([\"partcraft\"])})"
        );
    }

    #[test]
    fn json_strings_are_escaped_for_json_and_for_scripts() {
        assert_eq!(json_str("a\"b\\c\n\t\u{1}\u{2028}é"), "\"a\\\"b\\\\c\\n\\t\\u0001\\u2028é\"");
        assert_eq!(json_arr(&[]), "[]");
    }

    #[test]
    fn the_banner_is_one_line_and_the_token_only_on_request() {
        let mut h = Headless { allow: a(&["read"]), apps: a(&["partcraft"]), roots: a(&["/data"]), ..Default::default() };
        let line = banner_line(&h, "0.13.0", "http://127.0.0.1:47615/mcp", "/home/me/.config/cadcraft-studio/connect.json", "SECRET");
        assert_eq!(
            line,
            "{\"cadcraft\":\"studio\",\"headless\":true,\"version\":\"0.13.0\",\"mcp\":\"http://127.0.0.1:47615/mcp\",\"connect\":\"/home/me/.config/cadcraft-studio/connect.json\",\"allow\":[\"read\"],\"apps\":[\"partcraft\"],\"roots\":[\"/data\"]}"
        );
        assert!(!line.contains("SECRET") && !line.contains('\n'));
        h.print_token = true;
        let line = banner_line(&h, "0.13.0", "http://127.0.0.1:47615/mcp", "c", "SECRET");
        assert!(line.ends_with(",\"token\":\"SECRET\"}"), "{line}");
    }

    #[test]
    fn the_sentences_say_what_the_assistant_may_touch() {
        let h = Headless { allow: a(&["read"]), apps: a(&["partcraft"]), roots: vec![], ..Default::default() };
        let s = notice(&h, "0.13.0", "http://127.0.0.1:1/mcp");
        assert!(s.contains("folders (none: no file access)") && s.contains("allowed: read") && s.contains("Edits are off"), "{s}");
        let h = Headless { allow: a(&["read", "edit"]), apps: a(&["partcraft"]), roots: a(&["/data"]), ..Default::default() };
        let s = notice(&h, "0.13.0", "http://127.0.0.1:1/mcp");
        assert!(s.contains("folders /data") && !s.contains("Edits are off") && !s.contains("Without a --root"), "{s}");
    }

    #[test]
    fn the_profile_sits_under_the_normal_data_folder() {
        assert_eq!(profile_dir(&env(&[("XDG_DATA_HOME", "/xdg"), ("HOME", "/home/me")])), PathBuf::from("/xdg/com.getcadcraft.cadcraft/headless"));
        assert_eq!(profile_dir(&env(&[("HOME", "/home/me")])), PathBuf::from("/home/me/.local/share/com.getcadcraft.cadcraft/headless"));
        assert_eq!(profile_dir(&env(&[("XDG_DATA_HOME", "relative"), ("HOME", "/home/me")])), PathBuf::from("/home/me/.local/share/com.getcadcraft.cadcraft/headless"), "a relative XDG path is ignored, as the spec says");
        assert!(profile_dir(&env(&[])).ends_with("com.getcadcraft.cadcraft/headless"));
    }

    #[test]
    fn display_defaults_leave_the_persons_own_values_alone() {
        let all = env_defaults(&env(&[]));
        assert_eq!(all.len(), 3);
        let some = env_defaults(&env(&[("LIBGL_ALWAYS_SOFTWARE", "0")]));
        assert!(some.iter().all(|(k, _)| *k != "LIBGL_ALWAYS_SOFTWARE") && some.len() == 2);
    }

    #[test]
    fn xvfb_is_started_with_a_server_chosen_number_and_no_tcp() {
        let args = xvfb_args(7);
        assert_eq!(args, a(&["-displayfd", "7", "-screen", "0", "1600x1000x24", "-nolisten", "tcp", "-noreset"]));
        assert!(!args.iter().any(|x| x.starts_with(':')), "no fixed display number");
    }

    #[test]
    fn display_numbers_from_the_pipe() {
        assert_eq!(parse_display("99\n"), Some(99));
        assert_eq!(parse_display("0"), Some(0));
        assert_eq!(parse_display(""), None);
        assert_eq!(parse_display("\n"), None);
        assert_eq!(parse_display(":99"), None);
        assert_eq!(parse_display("12x"), None);
    }

    #[test]
    fn xvfb_is_found_on_the_path_only_when_it_is_an_executable_file() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("path");
        let (one, two) = (d.join("one"), d.join("two"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        std::fs::write(one.join("Xvfb"), b"#!/bin/sh\n").unwrap(); // not executable
        std::fs::write(two.join("Xvfb"), b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(two.join("Xvfb"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}::{}", one.display(), two.display());
        assert_eq!(find_in_path("Xvfb", &path), Some(two.join("Xvfb")));
        assert_eq!(find_in_path("Xvfb", &one.display().to_string()), None);
        assert_eq!(find_in_path("Xvfb", ""), None);
        assert!(XVFB_HINT.contains("apt install xvfb") && XVFB_HINT.contains("dnf install xorg-x11-server-Xvfb"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The real thing, when Xvfb is installed here: it picks its own number, prints it, and ends when asked.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_real_xvfb_starts_on_its_own_number_and_stops() {
        if find_in_path("Xvfb", &std::env::var("PATH").unwrap_or_default()).is_none() {
            eprintln!("skipped: no Xvfb on this machine");
            return;
        }
        let d = tmp("xvfb");
        let n = runtime::start_xvfb(&d).expect("Xvfb starts");
        let sock = format!("/tmp/.X11-unix/X{n}");
        assert!(Path::new(&sock).exists(), "{sock} exists while it runs");
        let pid = runtime::pid().expect("kept");
        assert!(Path::new(&format!("/proc/{pid}")).exists());
        runtime::stop_xvfb();
        assert!(!Path::new(&format!("/proc/{pid}")).exists(), "gone after stop_xvfb");
        runtime::stop_xvfb(); // twice is fine
        let _ = std::fs::remove_dir_all(&d);
    }
}
