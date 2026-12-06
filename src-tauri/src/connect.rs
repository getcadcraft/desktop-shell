// SPDX-License-Identifier: Apache-2.0
//! Studio › Connect your AI, the native half (docs/AI-CONNECT-SPEC.md § 6; Track AC.2). The hub page (studio/hub) decides what to write
//! with tools/mcp/clients.mjs; this file is the only file access that page has for AI apps' settings, and it is a FIXED list:
//! the settings file of each known AI app (+ its dated backup and its temp file), that app's folder, the names of four programs to
//! look for, and exactly three `claude mcp …` command lines. Anything else is refused. Only the hub window may ask, and only in the
//! suite. The table below is the same as `CLIENTS` in clients.mjs (`node tools/mcp/test/connect-table.mjs` compares them).

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::{Runtime, State, WebviewWindow};

const MAX_READ: u64 = 2 * 1024 * 1024;

/// id, folder on Windows, folder on macOS, folder on Linux, file. {home} {appdata} {xdgConfig} are filled in by `resolve`.
const TABLE: &[(&str, &str, &str, &str, &str)] = &[
    ("claude-desktop", "{appdata}/Claude", "{home}/Library/Application Support/Claude", "{xdgConfig}/Claude", "claude_desktop_config.json"),
    ("cursor", "{home}/.cursor", "{home}/.cursor", "{home}/.cursor", "mcp.json"),
    ("windsurf", "{home}/.codeium/windsurf", "{home}/.codeium/windsurf", "{home}/.codeium/windsurf", "mcp_config.json"),
    ("vscode", "{appdata}/Code/User", "{home}/Library/Application Support/Code/User", "{xdgConfig}/Code/User", "mcp.json"),
    ("codex", "{home}/.codex", "{home}/.codex", "{home}/.codex", "config.toml"),
    ("antigravity", "{home}/.gemini/config", "{home}/.gemini/config", "{home}/.gemini/config", "mcp_config.json"),
    ("gemini", "{home}/.gemini", "{home}/.gemini", "{home}/.gemini", "settings.json"),
    ("opencode", "{xdgConfig}/opencode", "{xdgConfig}/opencode", "{xdgConfig}/opencode", "opencode.json"),
];
/// A second settings file name in the same folder as a TABLE row (id, file): OpenCode also reads `opencode.jsonc`.
const ALT_FILES: &[(&str, &str)] = &[("opencode", "opencode.jsonc")];
/// Programs `which` may look for.
const PROGRAMS: &[&str] = &["antigravity", "claude", "codex", "gemini", "opencode", "code"];
/// The only command lines `run` may start (Claude Code's own `claude mcp`): add, remove, list.
const RUNS: &[&[&str]] = &[
    &["mcp", "add", "cadcraft", "--scope", "user", "--", "npx", "-y", "@getcadcraft/mcp", "connect"],
    &["mcp", "remove", "cadcraft", "--scope", "user"],
    &["mcp", "list"],
];

#[derive(Clone)]
pub struct Env {
    pub os: &'static str,
    pub home: String,
    pub appdata: String,
    pub xdg: String,
}

pub fn env_now() -> Env {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    let os = if cfg!(target_os = "windows") { "win32" } else if cfg!(target_os = "macos") { "darwin" } else { "linux" };
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| format!("{home}\\AppData\\Roaming"));
    let xdg = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config"));
    Env { os, home, appdata, xdg }
}

fn resolve(tpl: &str, e: &Env) -> String {
    let p = tpl.replace("{home}", &e.home).replace("{appdata}", &e.appdata).replace("{xdgConfig}", &e.xdg);
    if e.os == "win32" { p.replace('/', "\\") } else { p }
}

fn dir_of(row: &(&str, &str, &str, &str, &str), e: &Env) -> String {
    resolve(match e.os { "win32" => row.1, "darwin" => row.2, _ => row.3 }, e)
}

fn sep(e: &Env) -> &'static str {
    if e.os == "win32" { "\\" } else { "/" }
}

/// Is `path` one of the settings files, its dated backup (`.cadcraft-backup-<digits>`) or its temp file (`.cadcraft-tmp`)?
pub fn allowed_file(path: &str, e: &Env) -> bool {
    let alts = ALT_FILES.iter().filter_map(|(id, f)| TABLE.iter().find(|r| r.0 == *id).map(|r| (r, *f)));
    TABLE.iter().map(|r| (r, r.4)).chain(alts).any(|(row, name)| {
        let file = format!("{}{}{}", dir_of(row, e), sep(e), name);
        path == file
            || path == format!("{file}.cadcraft-tmp")
            || path.strip_prefix(&format!("{file}.cadcraft-backup-")).is_some_and(|d| !d.is_empty() && d.len() <= 14 && d.bytes().all(|b| b.is_ascii_digit()))
    })
}

pub fn allowed_dir(path: &str, e: &Env) -> bool {
    TABLE.iter().any(|row| dir_of(row, e) == path)
}

pub fn allowed_run(cmd: &str, args: &[String]) -> bool {
    cmd == "claude" && RUNS.iter().any(|r| r.len() == args.len() && r.iter().zip(args).all(|(a, b)| a == b))
}

fn guard<R: Runtime>(w: &WebviewWindow<R>, suite: &crate::windows::Suite) -> Result<(), String> {
    if !suite.on {
        return Err("off: not the suite".into());
    }
    if w.label() != "main" {
        return Err("not_allowed: only the hub".into());
    }
    Ok(())
}

fn check_file(path: &str) -> Result<(), String> {
    if allowed_file(path, &env_now()) { Ok(()) } else { Err("not_allowed: that file is not one of the AI apps' settings".into()) }
}

#[tauri::command]
pub fn cc_connect_env<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>) -> Result<Value, String> {
    guard(&window, &suite)?;
    let e = env_now();
    Ok(json!({ "platform": e.os, "home": e.home, "appdata": e.appdata, "xdgConfig": e.xdg }))
}

#[tauri::command]
pub fn cc_connect_exists<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, path: String) -> Result<bool, String> {
    guard(&window, &suite)?;
    let e = env_now();
    if !allowed_file(&path, &e) && !allowed_dir(&path, &e) {
        return Err("not_allowed: not a place Connect your AI looks".into());
    }
    Ok(Path::new(&path).exists())
}

#[tauri::command]
pub fn cc_connect_read<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, path: String) -> Result<String, String> {
    guard(&window, &suite)?;
    check_file(&path)?;
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_READ {
        return Err("too_large: the settings file is over 2 MB".into());
    }
    std::fs::read_to_string(&path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn cc_connect_write<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, path: String, text: String) -> Result<(), String> {
    guard(&window, &suite)?;
    check_file(&path)?;
    if text.len() as u64 > MAX_READ {
        return Err("too_large".into());
    }
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn cc_connect_rename<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, from: String, to: String) -> Result<(), String> {
    guard(&window, &suite)?;
    check_file(&from)?;
    check_file(&to)?;
    std::fs::rename(&from, &to).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn cc_connect_mkdirp<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, path: String) -> Result<(), String> {
    guard(&window, &suite)?;
    if !allowed_dir(&path, &env_now()) {
        return Err("not_allowed: not an AI app's settings folder".into());
    }
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())
}

fn find_program(name: &str) -> Option<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) { std::env::var("PATHEXT").unwrap_or(".EXE;.CMD;.BAT".into()).split(';').map(|s| s.to_string()).collect() } else { vec![String::new()] };
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|dir| exts.iter().map(|x| dir.join(format!("{name}{x}"))).find(|p| p.is_file()))
}

#[tauri::command]
pub fn cc_connect_which<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, cmd: String) -> Result<Option<String>, String> {
    guard(&window, &suite)?;
    if !PROGRAMS.contains(&cmd.as_str()) {
        return Err("not_allowed: not a program Connect your AI looks for".into());
    }
    Ok(find_program(&cmd).map(|p| p.to_string_lossy().into_owned()))
}

/// The longest a `claude mcp …` line may take (`mcp list` starts every MCP server the person has, to check it).
const RUN_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

/// The command that runs one allowed line. On Windows through `cmd /C` (Claude Code may be a .cmd shim), and with
/// CREATE_NO_WINDOW: Studio has no console, so without it Windows opened an empty console window (titled after the program)
/// for every run, again each time the hub looked (#1985).
fn run_command(program: &Path, args: &[String]) -> std::process::Command {
    #[cfg(windows)]
    let mut c = {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("cmd");
        c.arg("/C").arg(program).args(args).creation_flags(CREATE_NO_WINDOW);
        c
    };
    #[cfg(not(windows))]
    let mut c = {
        let mut c = std::process::Command::new(program);
        c.args(args);
        c
    };
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    c
}

/// CREATE_NO_WINDOW (winbase.h): the child gets no console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Run it, at most `wait`; a line that takes longer is stopped (with its children) and answered as code 1.
fn run_bounded(mut c: std::process::Command, wait: std::time::Duration) -> Result<(i32, String), String> {
    let child = c.spawn().map_err(|e| e.to_string())?;
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("cc-connect-run".into()).spawn(move || { let _ = tx.send(child.wait_with_output()); }).map_err(|e| e.to_string())?;
    match rx.recv_timeout(wait) {
        Ok(out) => {
            let out = out.map_err(|e| e.to_string())?;
            Ok((out.status.code().unwrap_or(1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))))
        }
        Err(_) => {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).creation_flags(CREATE_NO_WINDOW).status();
            }
            #[cfg(not(windows))]
            let _ = std::process::Command::new("kill").args(["-KILL", &pid.to_string()]).status();
            Ok((1, format!("stopped after {} s without an answer", wait.as_secs())))
        }
    }
}

// async: a sync command runs on the main thread, and `claude mcp list` can take many seconds (it starts and checks every MCP
// server, ours included, whose requests need this same main thread to reach the hub: the "Internal error" / "Server
// unavailable" at the start of #1985). On a worker thread the windows and the control channel keep going meanwhile.
#[tauri::command]
pub async fn cc_connect_run<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, cmd: String, args: Vec<String>) -> Result<Value, String> {
    guard(&window, &suite)?;
    if !allowed_run(&cmd, &args) {
        return Err("not_allowed: that command line is not one Connect your AI runs".into());
    }
    let program = find_program(&cmd).ok_or("not_found: Claude Code is not on this computer's PATH")?;
    let (code, text) = run_bounded(run_command(&program, &args), RUN_WAIT)?;
    Ok(json!({ "code": code, "out": text.chars().take(4000).collect::<String>() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lin() -> Env { Env { os: "linux", home: "/home/me".into(), appdata: "/home/me/AppData/Roaming".into(), xdg: "/home/me/.config".into() } }
    fn win() -> Env { Env { os: "win32", home: "C:\\Users\\me".into(), appdata: "C:\\Users\\me\\AppData\\Roaming".into(), xdg: "C:\\Users\\me\\.config".into() } }

    #[test]
    fn only_the_known_settings_files() {
        let e = lin();
        assert!(allowed_file("/home/me/.config/Claude/claude_desktop_config.json", &e));
        assert!(allowed_file("/home/me/.cursor/mcp.json", &e));
        assert!(allowed_file("/home/me/.codex/config.toml", &e));
        assert!(allowed_file("/home/me/.config/Claude/claude_desktop_config.json.cadcraft-backup-202610281230", &e));
        assert!(allowed_file("/home/me/.cursor/mcp.json.cadcraft-tmp", &e));
        for bad in [
            "/home/me/.ssh/id_rsa", "/home/me/.config/Claude/../../.ssh/id_rsa", "/home/me/.cursor/mcp.json.bak", "/home/me/.cursor/mcp.json.cadcraft-backup-",
            "/home/me/.cursor/mcp.json.cadcraft-backup-12ab", "/home/me/.cursor/mcp.json.cadcraft-backup-123456789012345", "/home/me/.cursor/other.json", "/etc/passwd", "",
        ] {
            assert!(!allowed_file(bad, &e), "{bad}");
        }
        assert!(allowed_dir("/home/me/.gemini", &e) && !allowed_dir("/home/me", &e) && !allowed_dir("/home/me/.gemini/x", &e));
    }

    // GH.20: OpenCode's settings are opencode.json or opencode.jsonc in <XDG config>/opencode, nothing else in that folder
    #[test]
    fn opencode_settings_files() {
        let e = lin();
        assert!(allowed_file("/home/me/.config/opencode/opencode.json", &e));
        assert!(allowed_file("/home/me/.config/opencode/opencode.jsonc", &e));
        assert!(allowed_file("/home/me/.config/opencode/opencode.jsonc.cadcraft-tmp", &e));
        assert!(allowed_file("/home/me/.config/opencode/opencode.json.cadcraft-backup-202612031200", &e));
        assert!(!allowed_file("/home/me/.config/opencode/auth.json", &e));
        assert!(!allowed_file("/home/me/.config/opencode/opencode.jsonc.bak", &e));
        assert!(allowed_dir("/home/me/.config/opencode", &e) && !allowed_dir("/home/me/.config", &e));
        assert!(PROGRAMS.contains(&"opencode"));
        let w = win();
        assert!(allowed_file("C:\\Users\\me\\.config\\opencode\\opencode.jsonc", &w));
        assert!(!allowed_file("C:/Users/me/.config/opencode/opencode.json", &w));
    }

    #[test]
    fn windows_paths_use_backslashes() {
        let e = win();
        assert!(allowed_file("C:\\Users\\me\\AppData\\Roaming\\Claude\\claude_desktop_config.json", &e));
        assert!(allowed_file("C:\\Users\\me\\.cursor\\mcp.json", &e));
        assert!(!allowed_file("C:/Users/me/.cursor/mcp.json", &e));
    }

    // #1985: a line runs off the main thread, bounded, and (Windows) with no console window
    #[test]
    fn a_run_is_bounded_and_answers_its_output() {
        #[cfg(not(windows))]
        {
            let c = run_command(Path::new("/bin/sh"), &["-c".into(), "echo hi; echo err >&2; exit 3".into()]);
            assert_eq!(run_bounded(c, RUN_WAIT).unwrap(), (3, "hi\nerr\n".into()));
            let t = std::time::Instant::now();
            let (code, out) = run_bounded(run_command(Path::new("/bin/sh"), &["-c".into(), "sleep 30".into()]), std::time::Duration::from_millis(300)).unwrap();
            assert!(code == 1 && out.starts_with("stopped after") && t.elapsed() < std::time::Duration::from_secs(5));
        }
        #[cfg(windows)]
        {
            let (code, out) = run_bounded(run_command(Path::new("cmd"), &["/C".into(), "echo hi".into()]), RUN_WAIT).unwrap();
            assert!(code == 0 && out.contains("hi"));
            let (code, out) = run_bounded(run_command(Path::new("ping"), &["-n".into(), "30".into(), "127.0.0.1".into()]), std::time::Duration::from_millis(500)).unwrap();
            assert!(code == 1 && out.starts_with("stopped after"));
        }
    }

    #[test]
    fn only_three_command_lines() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(allowed_run("claude", &a(&["mcp", "list"])));
        assert!(allowed_run("claude", &a(&["mcp", "remove", "cadcraft", "--scope", "user"])));
        assert!(allowed_run("claude", &a(&["mcp", "add", "cadcraft", "--scope", "user", "--", "npx", "-y", "@getcadcraft/mcp", "connect"])));
        assert!(!allowed_run("claude", &a(&["mcp", "add", "cadcraft", "--scope", "user", "--", "sh", "-c", "evil"])));
        assert!(!allowed_run("claude", &a(&["mcp", "list", "&&", "rm"])));
        assert!(!allowed_run("sh", &a(&["mcp", "list"])));
        assert!(!allowed_run("codex", &a(&["mcp", "list"])));
    }
}
