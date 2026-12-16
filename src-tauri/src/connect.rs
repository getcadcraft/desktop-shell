// SPDX-License-Identifier: Apache-2.0
//! Studio › Connect your AI, the native half (docs/AI-CONNECT-SPEC.md § 6; Track AC.2). The hub page (studio/hub) decides what to write
//! with tools/mcp/clients.mjs; this file is the only file access that page has for AI apps' settings, and it is a FIXED list:
//! the settings file of each known AI app (+ its dated backup and its temp file), that app's folder, the names of four programs to
//! look for, and exactly three `claude mcp …` command lines (plus, FX.835, the one add line with `--root <folder>` for a shell with no hub;
//! the folder is checked by `root_ok` and must exist). Anything else is refused. Only the `main` window may ask: the hub in the suite, the
//! app's one window in a one-app shell (SuperCad Studio). The table below is the same as `CLIENTS` in clients.mjs (`node tools/mcp/test/connect-table.mjs` compares them).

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
    /// FX.850: settings folders of a packaged (MSIX) Claude Desktop on this computer, best first (`packaged_claude`; Windows only).
    pub packaged: Vec<String>,
}

pub fn env_now() -> Env {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    let os = if cfg!(target_os = "windows") { "win32" } else if cfg!(target_os = "macos") { "darwin" } else { "linux" };
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| format!("{home}\\AppData\\Roaming"));
    let xdg = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config"));
    let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| format!("{home}\\AppData\\Local"));
    let packaged = if os == "win32" { packaged_claude(Path::new(&local), Path::new(&appdata)) } else { Vec::new() };
    Env { os, home, appdata, xdg, packaged }
}

/// A packaged app's family name as Windows writes it: `Claude_<publisher id>`, in any case.
fn claude_family(name: &str) -> bool {
    name.len() <= 80 && name.to_ascii_lowercase().strip_prefix("claude_").is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn families(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = read.filter_map(|e| e.ok()).filter(|e| e.file_name().to_str().is_some_and(claude_family) && e.path().is_dir()).map(|e| e.path()).collect();
    out.sort();
    out
}

/// FX.850: where a packaged Claude Desktop keeps its settings, best first. `<LocalAppData>\Claude-Data\<family>` is where the reported
/// installation reads them. With no such folder and no ordinary `<AppData>\Claude`, the folder Windows gives a packaged app in place of
/// AppData (`Packages\<family>\LocalCache\Roaming\Claude`). With an ordinary one and no Claude-Data, nothing: the usual place stands.
pub fn packaged_claude(local: &Path, appdata: &Path) -> Vec<String> {
    let mut dirs = families(&local.join("Claude-Data"));
    if dirs.is_empty() && !appdata.join("Claude").is_dir() {
        dirs = families(&local.join("Packages")).into_iter().map(|p| p.join("LocalCache").join("Roaming").join("Claude")).collect();
    }
    dirs.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

/// Every settings folder of one TABLE row on this computer: the usual one, and for Claude Desktop the packaged ones.
fn dirs_of(row: &(&str, &str, &str, &str, &str), e: &Env) -> Vec<String> {
    let mut out = vec![dir_of(row, e)];
    if row.0 == "claude-desktop" {
        out.extend(e.packaged.iter().cloned());
    }
    out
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
        dirs_of(row, e).iter().any(|dir| {
            let file = format!("{dir}{}{name}", sep(e));
            path == file
                || path == format!("{file}.cadcraft-tmp")
                || path.strip_prefix(&format!("{file}.cadcraft-backup-")).is_some_and(|d| !d.is_empty() && d.len() <= 14 && d.bytes().all(|b| b.is_ascii_digit()))
        })
    })
}

pub fn allowed_dir(path: &str, e: &Env) -> bool {
    TABLE.iter().any(|row| dirs_of(row, e).iter().any(|d| d == path))
}

/// FX.835, the hub-less add line (a one-app shell such as SuperCad Studio has no hub): the fixed `claude mcp add` words, then `--root`, then ONE folder.
const ADD_ROOT: &[&str] = &["mcp", "add", "cadcraft", "--scope", "user", "--", "npx", "-y", "@getcadcraft/mcp", "--root"];

/// A folder the file server may be pointed at: a full path (drive or root), no `..`, no character that means something to `cmd.exe` or a shell
/// (& | < > ^ % " ! ; ` $), no control character, not a bare drive or root, no trailing separator. Whether it exists is checked where it is used.
pub fn root_ok(p: &str) -> bool {
    if p.is_empty() || p.len() > 400 || p.chars().any(|c| c.is_control() || "&|<>^%\"!;`$".contains(c)) {
        return false;
    }
    if p.split(['/', '\\']).any(|s| s == "..") || p.ends_with('/') || p.ends_with('\\') {
        return false;
    }
    let b = p.as_bytes();
    let win = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
    let unc = p.starts_with("\\\\") && p.len() > 3;
    let unix = p.starts_with('/') && p.len() > 1;
    win || unc || unix
}

pub fn allowed_run(cmd: &str, args: &[String]) -> bool {
    cmd == "claude"
        && (RUNS.iter().any(|r| r.len() == args.len() && r.iter().zip(args).all(|(a, b)| a == b))
            || (args.len() == ADD_ROOT.len() + 1 && ADD_ROOT.iter().zip(args).all(|(a, b)| a == b) && root_ok(&args[ADD_ROOT.len()])))
}

/// Who may ask: the window labelled `main`. In the suite that is the hub; in a one-app shell (SuperCad Studio) it is the app's only window, and
/// there is no hub to ask instead (FX.835). An app window of the suite, and every pop-out, is refused as before.
pub fn may_ask(label: &str) -> bool {
    label == "main"
}

fn guard<R: Runtime>(w: &WebviewWindow<R>, _suite: &crate::windows::Suite) -> Result<(), String> {
    if !may_ask(w.label()) {
        return Err("not_allowed: only the main window".into());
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
    let file = crate::control::connect_file().map(|p| {
        let real = real_path(&p);
        json!({ "path": real, "exists": p.is_file() })
    });
    Ok(json!({ "platform": e.os, "home": e.home, "appdata": e.appdata, "xdgConfig": e.xdg, "packagedClaude": e.packaged, "connectFile": file }))
}

/// FX.850: where a file really is. A packaged (MSIX) Studio writes "AppData" into its own private folder, and other programs need that
/// path; Windows gives it for an opened file or folder. A file not written yet takes its folder's; with neither, the path as it is.
pub fn real_path(p: &Path) -> String {
    let real = std::fs::canonicalize(p).ok().or_else(|| Some(std::fs::canonicalize(p.parent()?).ok()?.join(p.file_name()?)));
    let s = real.unwrap_or_else(|| p.to_path_buf()).to_string_lossy().into_owned();
    // canonicalize on Windows answers in the \\?\ form, which Node and other programs need not take
    match s.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s),
    }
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

/// FX.1291: the folders a command-line AI program is usually installed in, searched after the process's own PATH. A Studio started from the Dock,
/// Finder or a desktop launcher gets the system's short PATH (macOS: /usr/bin:/bin:/usr/sbin:/sbin), not the one Terminal builds from the shell's
/// startup files, so `claude` (installed by its own installer into ~/.local/bin, by Homebrew into /opt/homebrew/bin, by npm, nvm, Volta or bun) was
/// "not found" although `claude mcp add` worked in Terminal. Fixed list only; nothing is read from the person's shell files.
fn extra_dirs(home: &str) -> Vec<PathBuf> {
    if cfg!(windows) || home.is_empty() {
        return Vec::new();
    }
    let h = Path::new(home);
    let mut v: Vec<PathBuf> = vec![
        h.join(".local/bin"), h.join(".claude/local"), h.join(".claude/bin"), h.join(".npm-global/bin"), h.join(".volta/bin"), h.join(".bun/bin"), h.join(".cargo/bin"),
        PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin"), PathBuf::from("/opt/local/bin"), PathBuf::from("/home/linuxbrew/.linuxbrew/bin"),
    ];
    // nvm: every installed Node version's bin folder, newest name first
    if let Ok(rd) = std::fs::read_dir(h.join(".nvm/versions/node")) {
        let mut n: Vec<PathBuf> = rd.flatten().map(|e| e.path().join("bin")).collect();
        n.sort();
        n.reverse();
        v.extend(n);
    }
    v
}

/// The process PATH, then `extra_dirs`.
fn search_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for d in extra_dirs(&env_now().home) {
        if !v.contains(&d) {
            v.push(d);
        }
    }
    v
}

fn find_in(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) { std::env::var("PATHEXT").unwrap_or(".EXE;.CMD;.BAT".into()).split(';').map(|s| s.to_string()).collect() } else { vec![String::new()] };
    dirs.iter().find_map(|dir| exts.iter().map(|x| dir.join(format!("{name}{x}"))).find(|p| p.is_file()))
}

fn find_program(name: &str) -> Option<PathBuf> {
    find_in(name, &search_dirs())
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
    // FX.1291: a program found in one of the extra folders may start others from its own folder (an npm-installed `claude` runs `node`): give the child the
    // same folders the search used, the program's own first.
    #[cfg(not(windows))]
    if let Some(dir) = program.parent() {
        let mut dirs = vec![dir.to_path_buf()];
        dirs.extend(search_dirs());
        if let Ok(p) = std::env::join_paths(dirs) {
            c.env("PATH", p);
        }
    }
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
    if args.len() > ADD_ROOT.len() && !Path::new(&args[ADD_ROOT.len()]).is_dir() {
        return Err("not_found: that folder does not exist".into());
    }
    let program = find_program(&cmd).ok_or("not_found: Claude Code is not on this computer's PATH")?;
    let (code, text) = run_bounded(run_command(&program, &args), RUN_WAIT)?;
    Ok(json!({ "code": code, "out": text.chars().take(4000).collect::<String>() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lin() -> Env { Env { os: "linux", home: "/home/me".into(), appdata: "/home/me/AppData/Roaming".into(), xdg: "/home/me/.config".into(), packaged: vec![] } }
    fn win() -> Env { Env { os: "win32", home: "C:\\Users\\me".into(), appdata: "C:\\Users\\me\\AppData\\Roaming".into(), xdg: "C:\\Users\\me\\.config".into(), packaged: vec![] } }

    // FX.1291: Claude Code installed where Terminal finds it but the Dock-launched app's short PATH does not
    #[cfg(unix)]
    #[test]
    fn claude_is_found_in_the_usual_install_folders_without_the_shell_path() {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("cc-claude-home-{}", std::process::id()));
        let bin = home.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let nv = home.join(".nvm/versions/node/v22.1.0/bin");
        std::fs::create_dir_all(&nv).unwrap();
        std::fs::write(nv.join("codex"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(nv.join("codex"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let empty = home.join("empty-system-path");
        std::fs::create_dir_all(&empty).unwrap();
        let short_path = vec![empty];
        assert!(find_in("claude", &short_path).is_none(), "the short PATH alone does not have it");
        std::fs::write(bin.join("claude"), "#!/bin/sh\n").unwrap();
        let mut all = short_path.clone();
        all.extend(extra_dirs(home.to_str().unwrap()));
        assert_eq!(find_in("claude", &all), Some(bin.join("claude")), "~/.local/bin (the installer's folder)");
        assert_eq!(find_in("codex", &all), Some(nv.join("codex")), "an nvm Node version's bin folder");
        assert!(extra_dirs("").is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }

    // FX.850
    #[test]
    fn a_packaged_claude_desktop_is_found_and_only_its_settings_file_is_allowed() {
        let root = std::env::temp_dir().join(format!("cc-packaged-{}", std::process::id()));
        let (local, roaming) = (root.join("Local"), root.join("Roaming"));
        std::fs::create_dir_all(local.join("Packages").join("Claude_pzs8sxrjxfjjc")).unwrap();
        std::fs::create_dir_all(&roaming).unwrap();
        // installed, nothing written yet and no ordinary folder: the packaged app's own AppData
        let found = packaged_claude(&local, &roaming);
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("LocalCache"), "{found:?}");
        // an ordinary %APPDATA%\Claude and no Claude-Data: the usual place stands
        std::fs::create_dir_all(roaming.join("Claude")).unwrap();
        assert!(packaged_claude(&local, &roaming).is_empty());
        // Claude-Data\<family> wins; other folders there do not count
        for d in ["claude_pzs8sxrjxfjjc", "claude_", "other_abc"] {
            std::fs::create_dir_all(local.join("Claude-Data").join(d)).unwrap();
        }
        let found = packaged_claude(&local, &roaming);
        assert_eq!(found, vec![local.join("Claude-Data").join("claude_pzs8sxrjxfjjc").to_string_lossy().into_owned()]);
        let _ = std::fs::remove_dir_all(&root);

        let mut e = win();
        let dir = "C:\\Users\\me\\AppData\\Local\\Claude-Data\\claude_pzs8sxrjxfjjc";
        let file = format!("{dir}\\claude_desktop_config.json");
        assert!(!allowed_file(&file, &e), "not found on this computer: not allowed");
        e.packaged = vec![dir.into()];
        assert!(allowed_file(&file, &e) && allowed_dir(dir, &e));
        assert!(allowed_file(&format!("{file}.cadcraft-tmp"), &e));
        assert!(!allowed_file(&format!("{dir}\\other.json"), &e) && !allowed_file(&format!("{dir}\\mcp.json"), &e));
        assert!(allowed_file("C:\\Users\\me\\AppData\\Roaming\\Claude\\claude_desktop_config.json", &e), "the usual place stays");
    }

    #[test]
    fn the_real_path_of_a_file_not_there_yet_is_its_folder_and_name() {
        let dir = std::env::temp_dir();
        let p = dir.join("cc-not-written-yet.json");
        assert!(real_path(&p).ends_with("cc-not-written-yet.json") && !real_path(&p).starts_with(r"\\?\"));
    }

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

    // FX.835: the hub-less line takes one folder and nothing else
    #[test]
    fn the_root_line_takes_one_checked_folder() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let line = |f: &str| { let mut v = a(ADD_ROOT); v.push(f.to_string()); v };
        assert!(allowed_run("claude", &line("/home/me/Jobs")));
        assert!(allowed_run("claude", &line("/home/me/My Jobs")));
        assert!(allowed_run("claude", &line("C:\\Users\\me\\My Jobs")));
        assert!(allowed_run("claude", &line("\\\\server\\share\\jobs")));
        for bad in ["", "/", "relative/dir", "C:\\", "C:\\a\\", "/a/", "/a/../b", "C:\\a\\..\\b", "/a&b", "/a|b", "/a<b", "/a>b", "/a^b", "/a%b", "/a\"b", "/a!b", "/a;b", "/a`b", "/a$b", "/a\nb", "-y"] {
            assert!(!allowed_run("claude", &line(bad)), "{bad:?}");
        }
        assert!(!allowed_run("claude", &line(&"/a".repeat(250))));
        let mut two = line("/home/me/Jobs"); two.push("--allow".into());
        assert!(!allowed_run("claude", &two));
        assert!(!allowed_run("claude", &a(ADD_ROOT)));
        let mut other = a(ADD_ROOT); other[6] = "sh".into(); other.push("/home/me".into());
        assert!(!allowed_run("claude", &other));
        assert!(!allowed_run("sh", &line("/home/me/Jobs")));
    }

    #[test]
    fn the_one_app_window_may_ask_a_popout_may_not() {
        assert!(may_ask("main"));
        for l in ["", "popup-1", "markupcraft", "app-2", "Main"] { assert!(!may_ask(l), "{l:?}"); }
    }
}
