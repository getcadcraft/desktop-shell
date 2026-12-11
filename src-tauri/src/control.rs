// SPDX-License-Identifier: Apache-2.0
//! Studio's local MCP server (docs/AGENTS-SPEC.md §6.2; X.5, asked by `agents`): the native twin of the reference
//! `getcadcraft.com/tools/mcp/live-server.mjs`, with exactly its rules. It decides nothing about tools: it checks each
//! request, hands the JSON-RPC message to the **hub window** (`cadcraftDesktop.control.onRequest`) and returns the hub's
//! answer. Off until the hub starts it; suite mode only; only the hub window may drive it. The token lasts the whole run
//! (kept across stop/start, so assistants stay set up); newToken() replaces it. It is not kept across restarts.
//!
//! Rules: listens on 127.0.0.1 only (port 47615, else the next free one) · `Authorization: Bearer <token>` on every
//! request (32 random bytes, base64url; made at start and by newToken(); compared in constant time; never in a URL) else
//! 401 + WWW-Authenticate · Host other than 127.0.0.1:<port> / localhost:<port> → 403 · any Origin header → 403 ·
//! POST /mcp (JSON answers, no SSE): `initialize` issues Mcp-Session-Id (32 hex); later requests need it (missing 400,
//! unknown 404); a notification or response → 202; GET → 405 (with a session and Accept: text/event-stream: the change-notice stream, below); DELETE with the session → 204 (0.8: a request whose
//! `params._meta` carries `io.modelcontextprotocol/protocolVersion` is MCP 2026-07-28 and needs no session: the headers
//! MCP-Protocol-Version / Mcp-Method / Mcp-Name must equal the body, else 400 with -32020; protocol errors answer 400; see
//! `modern_check` and docs/AI-CONNECT-SPEC.md § 0, § 1.4; the address and token are also written to `connect.json`, a file only
//! the person can read, for `cadcraft-mcp connect`) · POST /control (same token,
//! optional X-CadCraft-Session) · JSON only (415), ≤ 4 MB (413), query strings 400 · anything else 404. An answer with
//! error code -32002 (the person pressed Disconnect) ends the session.
//!
//! AC.24 (0.13, progress): a `tools/call` whose `params._meta.progressToken` is set, from a client whose Accept names
//! `text/event-stream`, may get its answer as a stream. The hub passes the call's progress on (`cc_control_progress`); the
//! first progress note turns the answer into `text/event-stream` (chunked, flushed per event: the progress notes, then the
//! answer, then the end). A call that sends no progress before its answer is answered with plain JSON exactly as before, so
//! clients that never ask for progress see nothing new. While progress keeps coming the wait is measured from the last note
//! (`ANSWER_WAIT` of silence, at most `LONGEST_WAIT` in all). Cancelling stays `notifications/cancelled`, as before.
//!
//! Change notices (0.14): `GET /mcp` with `Mcp-Session-Id` and `Accept: text/event-stream` opens one stream per session (a new GET
//! replaces the old; a keep-alive comment every 15 s; it ends with DELETE of the session, a new token, or stop). The hub passes
//! `notifications/cadcraft/changed` notices in (`cc_control_notice`, to chosen sessions or all); Studio only checks the method and
//! the size. GET without a session stays 405, an unknown session 404, no event-stream in Accept 406; the token rule is the same.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, Runtime, State, WebviewWindow};

pub const DEFAULT_PORT: u16 = 47615;
const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_SESSIONS: usize = 32;
const ANSWER_WAIT: Duration = Duration::from_secs(120);
/// AC.24: a call that keeps reporting progress may run this long in all (each note restarts the `ANSWER_WAIT` of silence).
const LONGEST_WAIT: Duration = Duration::from_secs(30 * 60);
/// AC.24: a progress note's message is cut to this many characters (host.js already sends at most 200).
const PROGRESS_TEXT_MAX: usize = 500;

/// AC.24: what comes back from the hub for one forwarded message: progress notes while a tool runs, then the answer (None = no answer).
pub enum Event {
    Progress(Value),
    Answer(Option<Value>),
}

/// One forwarded message being waited on. Dropping it forgets the message (the hub's late answer or progress goes nowhere).
pub struct Waiting {
    rx: mpsc::Receiver<Event>,
    forget: Option<Box<dyn FnOnce() + Send>>,
}

impl Waiting {
    pub fn new(rx: mpsc::Receiver<Event>, forget: Option<Box<dyn FnOnce() + Send>>) -> Waiting {
        Waiting { rx, forget }
    }
    /// An answer that is already there (tests, stand-ins).
    pub fn ready(answer: Option<Value>) -> Waiting {
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(Event::Answer(answer));
        Waiting { rx, forget: None }
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(f) = self.forget.take() {
            f();
        }
    }
}

/// Wait for the answer, handing each progress note to `on_progress` on the way. Err = no answer in time (or the hub went away).
fn wait_answer(w: &Waiting, idle: Duration, longest: Duration, on_progress: &mut dyn FnMut(Value)) -> Result<Option<Value>, ()> {
    let start = Instant::now();
    loop {
        let left = longest.checked_sub(start.elapsed()).ok_or(())?;
        match w.rx.recv_timeout(idle.min(left)) {
            Ok(Event::Answer(a)) => return Ok(a),
            Ok(Event::Progress(p)) => on_progress(p),
            Err(_) => return Err(()),
        }
    }
}

/// AC.24: the progress token of a call that may be answered as a stream, or None: only `tools/call` with
/// `params._meta.progressToken` (a string or an integer), from a client whose Accept names `text/event-stream`.
fn stream_token(msg: &Value, accept: &str) -> Option<Value> {
    if msg.get("method").and_then(|m| m.as_str()) != Some("tools/call") || msg.get("id").is_none() {
        return None;
    }
    if !accept.to_ascii_lowercase().split(',').any(|a| a.trim().split(';').next().unwrap_or("").trim() == "text/event-stream") {
        return None;
    }
    let tok = msg.get("params")?.get("_meta")?.get("progressToken")?;
    (tok.is_string() || tok.is_i64() || tok.is_u64()).then(|| tok.clone())
}

/// AC.24: the progress notification the client gets, rebuilt by Studio from the hub's note: always the request's own token,
/// `progress` a number, `total` a number when given, `message` text cut to `PROGRESS_TEXT_MAX`. None = not a usable note.
pub fn progress_note(token: &Value, note: &Value) -> Option<Value> {
    let p = note.get("params").unwrap_or(note);
    let progress = p.get("progress").and_then(|v| v.as_f64()).filter(|v| v.is_finite())?;
    let mut params = json!({ "progressToken": token, "progress": progress });
    if let Some(t) = p.get("total").and_then(|v| v.as_f64()).filter(|v| v.is_finite()) {
        params["total"] = json!(t);
    }
    if let Some(m) = p.get("message").and_then(|v| v.as_str()).filter(|m| !m.is_empty()) {
        params["message"] = json!(m.chars().take(PROGRESS_TEXT_MAX).collect::<String>());
    }
    Some(json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": params }))
}

/// One server-sent event holding one JSON-RPC message (serde writes JSON on one line).
fn sse_event(v: &Value) -> String {
    format!("event: message\ndata: {v}\n\n")
}

/// One HTTP/1.1 chunk.
fn chunk(data: &[u8]) -> Vec<u8> {
    let mut out = format!("{:x}\r\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
    out
}

/// The head of a streamed answer (status 200, chunked, `text/event-stream`).
fn stream_head(extra: &[(&str, String)]) -> String {
    let mut h = String::from("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nTransfer-Encoding: chunked\r\n");
    for (k, v) in extra {
        if !k.contains(['\r', '\n', ':']) && !v.contains(['\r', '\n']) {
            h.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    h.push_str("\r\n");
    h
}

/// Write one streamed piece and flush it at once (a client waits for each note). Err = the client has gone.
fn send_piece(w: &mut dyn std::io::Write, bytes: &[u8]) -> std::io::Result<()> {
    w.write_all(bytes)?;
    w.flush()
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the system's random source");
    b
}

fn base64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 2);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        if c.len() > 1 {
            out.push(A[(n >> 6) as usize & 63] as char);
        }
        if c.len() > 2 {
            out.push(A[n as usize & 63] as char);
        }
    }
    out
}

pub fn random_token() -> String {
    base64url(&random_bytes::<32>())
}

fn session_id() -> String {
    random_bytes::<16>().iter().map(|b| format!("{b:02x}")).collect()
}

/// Constant time for equal lengths; the same amount of work when the lengths differ.
pub fn token_matches(given: &str, token: &str) -> bool {
    let (a, b) = (given.as_bytes(), token.as_bytes());
    if b.is_empty() || a.len() != b.len() {
        let _ = b.iter().fold(0u8, |acc, x| acc | (x ^ x));
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

struct Session {
    last: Instant,
    /// The open change-notice stream of this session (GET /mcp), if any. A new GET replaces it; dropping it (DELETE, end of the session) ends the stream.
    tx: Option<mpsc::Sender<Value>>,
}

/// Change notices (`notifications/cadcraft/changed`): the hub passes them on; Studio only checks the method and the size.
pub const NOTICE_METHOD: &str = "notifications/cadcraft/changed";
const NOTICE_MAX: usize = 16 * 1024;
const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// Hand one notice to the open streams: `to` = those sessions only (the hub filters per session), None = every open stream.
/// Returns how many streams took it. A notice that is not ours or too big goes nowhere.
fn push_notice(run: &Running, note: &Value, to: Option<&[String]>) -> usize {
    if note.get("method").and_then(|m| m.as_str()) != Some(NOTICE_METHOD) || note.to_string().len() > NOTICE_MAX {
        return 0;
    }
    let mut n = 0;
    let mut ss = run.sessions.lock().unwrap();
    for (id, s) in ss.iter_mut() {
        if to.is_some_and(|t| !t.iter().any(|x| x == id)) {
            continue;
        }
        if let Some(tx) = &s.tx {
            if tx.send(note.clone()).is_ok() {
                n += 1;
            } else {
                s.tx = None;
            }
        }
    }
    n
}

/// GET /mcp with a session: one `text/event-stream` per session: the notices as events, a keep-alive comment every 15 s. Ends when
/// a newer GET replaces it, or the session ends (DELETE, new token, stop), or the client goes.
fn serve_stream(run: &Running, req: tiny_http::Request, session: &str) {
    let (tx, rx) = mpsc::channel::<Value>();
    {
        let mut ss = run.sessions.lock().unwrap();
        let Some(s) = ss.get_mut(session) else { return reply(req, 404, Some(&rpc_err(&Value::Null, -32000, "No such session")), &[]) };
        s.tx = Some(tx);
        s.last = Instant::now();
    }
    let mut wr = req.into_writer();
    if send_piece(&mut wr, stream_head(&[("Mcp-Session-Id", session.to_string())]).as_bytes()).is_err() || send_piece(&mut wr, &chunk(b": open\n\n")).is_err() {
        return;
    }
    loop {
        match rx.recv_timeout(KEEP_ALIVE) {
            Ok(note) => {
                if send_piece(&mut wr, &chunk(sse_event(&note).as_bytes())).is_err() {
                    return;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if send_piece(&mut wr, &chunk(b": keep-alive\n\n")).is_err() {
                    return;
                }
                if let Some(s) = run.sessions.lock().unwrap().get_mut(session) {
                    s.last = Instant::now();
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = send_piece(&mut wr, b"0\r\n\r\n");
                return;
            }
        }
    }
}

const META_V: &str = "io.modelcontextprotocol/protocolVersion";
const META_I: &str = "io.modelcontextprotocol/clientInfo";

/// Standard base64 decoding (the `=?base64?…?=` form of Mcp-Name / Mcp-Method headers); None when it is not valid base64 or UTF-8.
fn unb64(s: &str) -> Option<String> {
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a') as u32 + 26),
            b'0'..=b'9' => Some((c - b'0') as u32 + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let bytes: Vec<u8> = s.bytes().filter(|c| *c != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i as u32);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    String::from_utf8(out).ok()
}

/// A header value as the body would say it: the `=?base64?…?=` form is decoded, anything else is taken as it is.
fn header_value(h: &str) -> String {
    match h.strip_prefix("=?base64?").and_then(|r| r.strip_suffix("?=")) {
        Some(b) => unb64(b).unwrap_or_default(),
        None => h.to_string(),
    }
}

/// MCP 2026-07-28 (docs/AI-CONNECT-SPEC.md § 0): a request whose `params._meta` has the protocol version is stateless. Ok(None) = a
/// legacy request (no session logic changes); Ok(Some(name)) = a stateless request from the client `name` (clientInfo, else
/// "unknown"); Err(body) = HTTP 400 with code -32020 because a header differs from the body or is missing.
fn modern_check(msg: &Value, hdr: &dyn Fn(&str) -> Option<String>) -> Result<Option<String>, Value> {
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let Some(meta) = msg.get("params").and_then(|p| p.get("_meta")).filter(|m| m.is_object()) else {
        return Ok(None);
    };
    let Some(version) = meta.get(META_V) else {
        return Ok(None);
    };
    if method == "initialize" {
        return Ok(None);
    }
    let bad = |m: &str| rpc_err(&id, -32020, &format!("Header mismatch: {m}"));
    if hdr("MCP-Protocol-Version").as_deref() != version.as_str() {
        return Err(bad("MCP-Protocol-Version must equal the protocol version in _meta."));
    }
    if !method.is_empty() && hdr("Mcp-Method").map(|h| header_value(&h)).as_deref() != Some(method) {
        return Err(bad("Mcp-Method must equal the method."));
    }
    let named = match method {
        "tools/call" | "prompts/get" => msg.get("params").and_then(|p| p.get("name")).and_then(|n| n.as_str()),
        "resources/read" => msg.get("params").and_then(|p| p.get("uri")).and_then(|n| n.as_str()),
        _ => None,
    };
    if method.is_empty() || !["tools/call", "prompts/get", "resources/read"].contains(&method) {
        // no name to compare
    } else if hdr("Mcp-Name").map(|h| header_value(&h)).as_deref() != named {
        return Err(bad("Mcp-Name must equal the name in the request."));
    }
    let name = meta
        .get(META_I)
        .and_then(|c| c.get("name"))
        .and_then(|n| n.as_str())
        .map(|n| n.chars().take(100).collect::<String>())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "unknown".into());
    Ok(Some(name))
}

/// Where `cadcraft-mcp connect` finds the hub's address and token (tools/mcp/bridge.mjs `connectFile` is the same rule).
pub fn connect_file() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    if let Some(p) = std::env::var_os("CADCRAFT_CONNECT_FILE") {
        return Some(PathBuf::from(p));
    }
    #[cfg(target_os = "windows")]
    {
        return std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("CadCraft Studio").join("connect.json"));
    }
    #[cfg(target_os = "macos")]
    {
        return std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support").join("CadCraft Studio").join("connect.json"));
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
        base.map(|b| b.join("cadcraft-studio").join("connect.json"))
    }
}

/// Write {url, token, pid, startedAt} for the bridge: readable by this user only (0600 on Unix; under the user's own
/// %APPDATA% on Windows, which only that user and administrators can read). Best effort: a failure is not Studio's failure.
fn write_connect(url: &str, token: &str) {
    let Some(path) = connect_file() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let text = json!({ "url": url, "token": token, "pid": std::process::id(), "startedAt": started }).to_string();
    let tmp = path.with_extension("json.tmp");
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)
    };
    #[cfg(not(unix))]
    let file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp);
    if let Ok(mut f) = file {
        use std::io::Write;
        if f.write_all(text.as_bytes()).is_ok() {
            drop(f);
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn clear_connect() {
    if let Some(p) = connect_file() {
        let _ = std::fs::remove_file(p);
    }
}

struct Running {
    port: u16,
    token: Mutex<String>,
    sessions: Mutex<HashMap<String, Session>>,
    server: Arc<tiny_http::Server>,
}

#[derive(Default)]
pub struct Control {
    running: Mutex<Option<Arc<Running>>>,
    /// One token for the whole run: made on the first start, kept across stop/start; only newToken() changes it.
    token: Mutex<Option<String>>,
    pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Event>>>>,
    next: AtomicU64,
}

fn rpc_err(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn reply(req: tiny_http::Request, code: u16, body: Option<&Value>, extra: &[(&str, String)]) {
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut r = tiny_http::Response::from_string(text).with_status_code(code);
    let mut h = vec![("Cache-Control", "no-store".to_string()), ("X-Content-Type-Options", "nosniff".to_string())];
    if body.is_some() {
        h.push(("Content-Type", "application/json".to_string()));
    }
    h.extend(extra.iter().cloned());
    for (k, v) in h {
        if let Ok(hd) = tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            r.add_header(hd);
        }
    }
    let _ = req.respond(r);
}

fn header(req: &tiny_http::Request, name: &str) -> Option<String> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string())
}

/// Hand one message to the hub. The `Waiting` gets the hub's progress notes (AC.24) and then its answer (None = no answer: a
/// notification, or reply(null)).
fn forward<R: Runtime>(app: &AppHandle<R>, msg: &Value, session: &str) -> Result<Waiting, ()> {
    let ctl = app.state::<Control>();
    let id = ctl.next.fetch_add(1, Ordering::Relaxed) + 1;
    let (tx, rx) = mpsc::channel();
    ctl.pending.lock().unwrap().insert(id, tx);
    let pending = ctl.pending.clone();
    let waiting = Waiting::new(rx, Some(Box::new(move || {
        pending.lock().unwrap().remove(&id);
    })));
    let hub = app.get_webview_window("main").ok_or(())?;
    let js = format!(
        "window.__ccDesktopControl?window.__ccDesktopControl({id},{msg},{{id:{}}}):window.__TAURI_INTERNALS__.invoke('cc_control_reply',{{id:{id},answer:null,missing:true}})",
        serde_json::to_string(session).unwrap()
    );
    if hub.eval(&js).is_err() {
        return Err(());
    }
    Ok(waiting)
}

/// One request, by the rules above. `forward` = the hub (or a stand-in in tests).
fn handle(forward: &dyn Fn(&Value, &str) -> Result<Waiting, ()>, run: &Running, mut req: tiny_http::Request) {
    let null = Value::Null;
    let port = run.port;
    // Read the body first (≤ 4 MB), whatever the answer: clients keep the connection open, and an unread body would be
    // parsed as the next request.
    let mut body = Vec::new();
    if req.as_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut body).is_err() {
        return;
    }
    if body.len() > MAX_BODY {
        return reply(req, 413, Some(&rpc_err(&null, -32000, "Too large")), &[("Connection", "close".into())]);
    }
    let host = header(&req, "Host").unwrap_or_default().to_ascii_lowercase();
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return reply(req, 403, Some(&rpc_err(&null, -32000, "Forbidden host")), &[]);
    }
    if header(&req, "Origin").is_some() {
        return reply(req, 403, Some(&rpc_err(&null, -32000, "Requests from web pages are refused")), &[]);
    }
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').map(|(p, q)| (p.to_string(), Some(q.to_string()))).unwrap_or((url.clone(), None));
    if path != "/mcp" && path != "/control" {
        return reply(req, 404, Some(&rpc_err(&null, -32000, "Not found")), &[]);
    }
    let auth = header(&req, "Authorization").unwrap_or_default();
    let ok = auth.strip_prefix("Bearer ").is_some_and(|t| token_matches(t, &run.token.lock().unwrap()));
    if !ok {
        let msg = rpc_err(&null, -32000, "A valid token is needed (Authorization: Bearer …)");
        return reply(req, 401, Some(&msg), &[("WWW-Authenticate", "Bearer realm=\"CadCraft Studio\"".into())]);
    }
    if query.is_some() {
        return reply(req, 400, Some(&rpc_err(&null, -32000, "No query strings")), &[]);
    }
    let mcp = path == "/mcp";
    let sid = header(&req, "Mcp-Session-Id");
    let method = req.method().as_str().to_ascii_uppercase();
    if method == "GET" && mcp {
        let accepts = header(&req, "Accept").unwrap_or_default().to_ascii_lowercase().split(',').any(|a| a.trim().split(';').next().unwrap_or("").trim() == "text/event-stream");
        let Some(s) = sid else {
            return reply(req, 405, Some(&rpc_err(&null, -32000, "No event stream here: POST JSON-RPC messages, or GET with Mcp-Session-Id")), &[("Allow", "POST, GET, DELETE".into())]);
        };
        if !run.sessions.lock().unwrap().contains_key(&s) {
            return reply(req, 404, Some(&rpc_err(&null, -32000, "This session has ended; initialize again")), &[]);
        }
        if !accepts {
            return reply(req, 406, Some(&rpc_err(&null, -32000, "Accept: text/event-stream is needed")), &[]);
        }
        return serve_stream(run, req, &s);
    }
    if method == "GET" {
        return reply(req, 405, Some(&rpc_err(&null, -32000, "No event stream here: POST JSON-RPC messages")), &[("Allow", "POST, DELETE".into())]);
    }
    if method == "DELETE" && mcp {
        let gone = sid.as_ref().is_some_and(|s| run.sessions.lock().unwrap().remove(s).is_some());
        return if gone { reply(req, 204, None, &[]) } else { reply(req, 404, Some(&rpc_err(&null, -32000, "No such session")), &[]) };
    }
    if method != "POST" {
        let allow = if mcp { "POST, GET, DELETE" } else { "POST" };
        return reply(req, 405, Some(&rpc_err(&null, -32000, "POST only")), &[("Allow", allow.into())]);
    }
    let ctype = header(&req, "Content-Type").unwrap_or_default().to_ascii_lowercase();
    if !(ctype == "application/json" || ctype.starts_with("application/json;") || ctype.starts_with("application/json ")) {
        return reply(req, 415, Some(&rpc_err(&null, -32000, "Content-Type must be application/json")), &[]);
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return reply(req, 400, Some(&rpc_err(&null, -32700, "Parse error")), &[]);
    };
    if msg.is_array() {
        return reply(req, 400, Some(&rpc_err(&null, -32600, "Batches are not supported")), &[]);
    }
    if !msg.is_object() {
        return reply(req, 400, Some(&rpc_err(&null, -32600, "Invalid request")), &[]);
    }
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    // 2026-07-28: stateless requests (version and capabilities in params._meta) need no session
    let modern = if mcp {
        match modern_check(&msg, &|n| header(&req, n)) {
            Ok(m) => m,
            Err(body) => return reply(req, 400, Some(&body), &[]),
        }
    } else {
        None
    };
    let session = if let Some(name) = &modern {
        format!("client:{name}")
    } else if mcp {
        if msg.get("method").and_then(|m| m.as_str()) == Some("initialize") {
            let mut ss = run.sessions.lock().unwrap();
            if ss.len() >= MAX_SESSIONS {
                if let Some(oldest) = ss.iter().min_by_key(|(_, s)| s.last).map(|(k, _)| k.clone()) {
                    ss.remove(&oldest);
                }
            }
            let s = session_id();
            ss.insert(s.clone(), Session { last: Instant::now(), tx: None });
            s
        } else {
            let Some(s) = sid else {
                return reply(req, 400, Some(&rpc_err(&id, -32000, "Mcp-Session-Id is required (initialize first)")), &[]);
            };
            if !run.sessions.lock().unwrap().contains_key(&s) {
                return reply(req, 404, Some(&rpc_err(&id, -32000, "This session has ended; initialize again")), &[]);
            }
            s
        }
    } else {
        let cid: String = header(&req, "X-CadCraft-Session")
            .unwrap_or_else(|| "control".into())
            .chars()
            .take(64)
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        let s = format!("control:{}", if cid.is_empty() { "control" } else { &cid });
        run.sessions.lock().unwrap().entry(s.clone()).or_insert(Session { last: Instant::now(), tx: None });
        s
    };
    if let Some(s) = run.sessions.lock().unwrap().get_mut(&session) {
        s.last = Instant::now();
    }
    let hdr: Vec<(&str, String)> = if mcp && modern.is_none() { vec![("Mcp-Session-Id", session.clone())] } else { vec![] };
    // #1985: say what happened (the hub page not loaded yet, or no answer in time); the bridge tries safe messages again by itself
    let no_answer = || Some(rpc_err(&id, -32603, "Internal error: Studio's hub did not answer (it may still be starting); try again in a moment"));
    let token = if mcp { stream_token(&msg, &header(&req, "Accept").unwrap_or_default()) } else { None };
    let mut req = Some(req);
    let mut stream: Option<Box<dyn std::io::Write + Send>> = None;
    let mut gone = false;
    let answer = match forward(&msg, &session) {
        Err(()) => no_answer(),
        Ok(w) => {
            // AC.24: the first progress note turns the answer into a stream (head, then one event per note); without a token notes are dropped
            let mut on_progress = |note: Value| {
                let (Some(tok), false) = (token.as_ref(), gone) else { return };
                let Some(n) = progress_note(tok, &note) else { return };
                if stream.is_none() {
                    let mut wr = req.take().expect("the request is answered once").into_writer();
                    if send_piece(&mut wr, stream_head(&hdr).as_bytes()).is_err() {
                        gone = true;
                        return;
                    }
                    stream = Some(wr);
                }
                if let Some(wr) = stream.as_mut() {
                    gone = send_piece(wr, &chunk(sse_event(&n).as_bytes())).is_err();
                }
            };
            wait_answer(&w, ANSWER_WAIT, LONGEST_WAIT, &mut on_progress).unwrap_or_else(|_| no_answer())
        }
    };
    let is_init = msg.get("method").and_then(|m| m.as_str()) == Some("initialize");
    let err_code = answer.as_ref().and_then(|a| a.get("error")).and_then(|e| e.get("code")).and_then(|c| c.as_i64());
    if (mcp && is_init && err_code.is_some()) || err_code == Some(-32002) {
        run.sessions.lock().unwrap().remove(&session);
    }
    if let Some(mut wr) = stream {
        // the streamed answer: the last event, then the end of the chunked body
        if !gone {
            let out = answer.unwrap_or_else(|| rpc_err(&id, -32603, "No answer"));
            let _ = send_piece(&mut wr, &chunk(sse_event(&out).as_bytes())).and_then(|_| send_piece(&mut wr, b"0\r\n\r\n"));
        }
        return;
    }
    let Some(req) = req else { return };
    if msg.get("id").is_none() || msg.get("method").is_none() {
        return reply(req, 202, None, &hdr);
    }
    let out = answer.unwrap_or_else(|| rpc_err(&id, -32603, "No answer"));
    // protocol errors of a stateless request are HTTP 400 (invalid params, unsupported version, missing capability, header mismatch)
    let status = if modern.is_some() && matches!(err_code, Some(-32602) | Some(-32020) | Some(-32021) | Some(-32022)) { 400 } else { 200 };
    reply(req, status, Some(&out), &hdr)
}

fn info(run: &Running) -> Value {
    json!({ "running": true, "url": format!("http://127.0.0.1:{}/mcp", run.port), "port": run.port, "token": *run.token.lock().unwrap() })
}

fn hub_only<R: Runtime>(w: &WebviewWindow<R>, suite: &crate::windows::Suite) -> Result<(), String> {
    if !suite.on {
        return Err("off: not the suite".into());
    }
    if w.label() != "main" {
        return Err("not_allowed: only the hub".into());
    }
    Ok(())
}

#[tauri::command]
pub fn cc_control_start<R: Runtime>(
    app: AppHandle<R>,
    window: WebviewWindow<R>,
    suite: State<'_, crate::windows::Suite>,
    ctl: State<'_, Control>,
) -> Result<Value, String> {
    hub_only(&window, &suite)?;
    let mut slot = ctl.running.lock().unwrap();
    if let Some(r) = slot.as_ref() {
        return Ok(info(r));
    }
    // 127.0.0.1 only; the usual port, else the next free one. A headless run with --port takes exactly that port.
    #[cfg(target_os = "linux")]
    let asked_port = crate::headless::config().and_then(|h| h.port);
    #[cfg(not(target_os = "linux"))]
    let asked_port: Option<u16> = None;
    let ports = match asked_port {
        Some(p) => p..p + 1,
        None => DEFAULT_PORT..DEFAULT_PORT + 20,
    };
    let Some((server, port)) = ports.clone().find_map(|p| tiny_http::Server::http(("127.0.0.1", p)).ok().map(|s| (s, p))) else {
        #[cfg(target_os = "linux")]
        if let Some(p) = asked_port {
            // A headless run has no use without its server: say so and end (exit 4), the same way a bad value does at the start.
            eprintln!("cadcraft-studio: port {p} is taken, so the assistant server cannot start. Choose another with --port.");
            crate::headless::stop_xvfb();
            std::process::exit(4);
        }
        return Err("no free port near 47615".into());
    };
    let token = ctl.token.lock().unwrap().get_or_insert_with(random_token).clone();
    let run = Arc::new(Running { port, token: Mutex::new(token), sessions: Mutex::new(HashMap::new()), server: Arc::new(server) });
    let (r2, h) = (run.clone(), app.clone());
    std::thread::spawn(move || {
        for req in r2.server.incoming_requests() {
            let (r3, h3) = (r2.clone(), h.clone());
            std::thread::spawn(move || handle(&|m: &Value, s: &str| forward(&h3, m, s), &r3, req));
        }
    });
    let out = info(&run);
    write_connect(out["url"].as_str().unwrap_or_default(), out["token"].as_str().unwrap_or_default());
    // Headless: one line of JSON on stdout (and the plain sentences on stderr) now that the server is up.
    #[cfg(target_os = "linux")]
    if crate::headless::config().is_some() {
        let version = app.state::<crate::ShellConfig>().version.clone();
        let version = if version.is_empty() { app.package_info().version.to_string() } else { version };
        let connect = connect_file().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        crate::headless::announce(&version, out["url"].as_str().unwrap_or_default(), &connect, out["token"].as_str().unwrap_or_default());
    }
    *slot = Some(run);
    Ok(out)
}

#[tauri::command]
pub fn cc_control_stop<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, ctl: State<'_, Control>) -> Result<(), String> {
    hub_only(&window, &suite)?;
    if let Some(r) = ctl.running.lock().unwrap().take() {
        r.server.unblock();
        r.sessions.lock().unwrap().clear();
        clear_connect();
    }
    Ok(())
}

/// The end of a run (a stop signal, or Studio closing): close the server and remove `connect.json`, the same as the hub's stop does.
pub fn stop_for_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(ctl) = app.try_state::<Control>() {
        if let Some(r) = ctl.running.lock().unwrap().take() {
            r.server.unblock();
            r.sessions.lock().unwrap().clear();
        }
    }
    clear_connect();
}

#[tauri::command]
pub fn cc_control_server<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, ctl: State<'_, Control>) -> Result<Value, String> {
    hub_only(&window, &suite)?;
    Ok(ctl.running.lock().unwrap().as_ref().map(|r| info(r)).unwrap_or_else(|| json!({ "running": false })))
}

/// A new token: every session ends.
#[tauri::command]
pub fn cc_control_new_token<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, ctl: State<'_, Control>) -> Result<String, String> {
    hub_only(&window, &suite)?;
    let t = random_token();
    *ctl.token.lock().unwrap() = Some(t.clone());
    if let Some(r) = ctl.running.lock().unwrap().as_ref() {
        *r.token.lock().unwrap() = t.clone();
        r.sessions.lock().unwrap().clear();
        write_connect(&format!("http://127.0.0.1:{}/mcp", r.port), &t);
    }
    Ok(t)
}

#[tauri::command]
pub fn cc_control_drop_session<R: Runtime>(window: WebviewWindow<R>, suite: State<'_, crate::windows::Suite>, ctl: State<'_, Control>, id: String) -> Result<bool, String> {
    hub_only(&window, &suite)?;
    Ok(ctl.running.lock().unwrap().as_ref().is_some_and(|r| r.sessions.lock().unwrap().remove(&id).is_some()))
}

/// The hub's answer to message `id` (null = no answer). `missing` = the hub has no listener.
#[tauri::command]
pub fn cc_control_reply<R: Runtime>(window: WebviewWindow<R>, ctl: State<'_, Control>, id: u64, answer: Option<Value>, missing: Option<bool>) -> Result<(), String> {
    if window.label() != "main" {
        return Err("not_allowed: only the hub".into());
    }
    let answer = if missing == Some(true) { Some(rpc_err(&Value::Null, -32603, "Studio's hub is not listening")) } else { answer };
    if let Some(tx) = ctl.pending.lock().unwrap().remove(&id) {
        let _ = tx.send(Event::Answer(answer));
    }
    Ok(())
}

/// Change notices: the hub passes one notice (`notifications/cadcraft/changed`) to the open GET streams, to `sessions` only or, left
/// out, to all. Returns how many streams took it.
#[tauri::command]
pub fn cc_control_notice<R: Runtime>(window: WebviewWindow<R>, ctl: State<'_, Control>, note: Value, sessions: Option<Vec<String>>) -> Result<usize, String> {
    if window.label() != "main" {
        return Err("not_allowed: only the hub".into());
    }
    Ok(ctl.running.lock().unwrap().as_ref().map(|r| push_notice(r, &note, sessions.as_deref())).unwrap_or(0))
}

/// AC.24: a progress note for message `id`, while the hub still works on it. Studio rebuilds the notification from it with the
/// request's own token (`progress_note`); a note for a message nobody waits on any more is dropped.
#[tauri::command]
pub fn cc_control_progress<R: Runtime>(window: WebviewWindow<R>, ctl: State<'_, Control>, id: u64, note: Value) -> Result<(), String> {
    if window.label() != "main" {
        return Err("not_allowed: only the hub".into());
    }
    let mut pending = ctl.pending.lock().unwrap();
    if let Some(tx) = pending.get(&id) {
        if tx.send(Event::Progress(note)).is_err() {
            pending.remove(&id);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(version: &str) -> Value {
        json!({ META_V: version, "io.modelcontextprotocol/clientCapabilities": {}, META_I: { "name": "evalclient", "version": "1" } })
    }
    fn hdrs<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |n: &str| pairs.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.to_string())
    }

    #[test]
    fn base64_headers() {
        assert_eq!(unb64("SGVsbG8sIOS4lueVjA==").as_deref(), Some("Hello, 世界"));
        assert_eq!(header_value("=?base64?SGVsbG8sIOS4lueVjA==?="), "Hello, 世界");
        assert_eq!(header_value("cad_command_run"), "cad_command_run");
        assert_eq!(unb64("!!!"), None);
    }

    #[test]
    fn stateless_requests() {
        let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "cad_hello", "arguments": {}, "_meta": meta("2026-07-28") } });
        let ok = [("MCP-Protocol-Version", "2026-07-28"), ("Mcp-Method", "tools/call"), ("Mcp-Name", "cad_hello")];
        assert_eq!(modern_check(&call, &hdrs(&ok)).unwrap().as_deref(), Some("evalclient"));
        // a legacy request (no _meta, or an initialize) is not touched
        let legacy = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        assert_eq!(modern_check(&legacy, &hdrs(&[])).unwrap(), None);
        let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-11-25", "_meta": meta("2026-07-28") } });
        assert_eq!(modern_check(&init, &hdrs(&[])).unwrap(), None);
        // each header that differs is -32020
        for wrong in [
            [("MCP-Protocol-Version", "2025-11-25"), ("Mcp-Method", "tools/call"), ("Mcp-Name", "cad_hello")],
            [("MCP-Protocol-Version", "2026-07-28"), ("Mcp-Method", "tools/list"), ("Mcp-Name", "cad_hello")],
            [("MCP-Protocol-Version", "2026-07-28"), ("Mcp-Method", "tools/call"), ("Mcp-Name", "other")],
        ] {
            let e = modern_check(&call, &hdrs(&wrong)).unwrap_err();
            assert_eq!(e["error"]["code"], -32020);
        }
        assert!(modern_check(&call, &hdrs(&[("Mcp-Method", "tools/call"), ("Mcp-Name", "cad_hello")])).is_err(), "a missing version header");
        // tools/list needs no Mcp-Name; a base64 Mcp-Name is decoded
        let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": { "_meta": meta("2026-07-28") } });
        assert!(modern_check(&list, &hdrs(&[("MCP-Protocol-Version", "2026-07-28"), ("Mcp-Method", "tools/list")])).is_ok());
        let unicode = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "Hello, 世界", "_meta": meta("2026-07-28") } });
        assert!(modern_check(&unicode, &hdrs(&[("MCP-Protocol-Version", "2026-07-28"), ("Mcp-Method", "tools/call"), ("Mcp-Name", "=?base64?SGVsbG8sIOS4lueVjA==?=")])).is_ok());
    }

    #[test]
    fn connect_file_override() {
        // only checked when the variable is set by the caller; the rule itself is tools/mcp/bridge.mjs connectFile
        if let Some(p) = std::env::var_os("CADCRAFT_CONNECT_FILE") {
            assert_eq!(connect_file(), Some(std::path::PathBuf::from(p)));
        }
    }

    /// agents' own checker (docs/AGENTS-SPEC.md §6.2) against this server with a stand-in hub. Needs Node and the site
    /// (CADCRAFT_SITE = the site's folder, which has tools/mcp/test/check-server.mjs):
    /// `CADCRAFT_SITE=<site> cargo test -- --ignored mcp_checker`
    #[test]
    #[ignore]
    fn mcp_checker() {
        let site = std::env::var("CADCRAFT_SITE").expect("CADCRAFT_SITE is not set: point it at the site's folder (tools/mcp/test/check-server.mjs)");
        let checker = std::path::Path::new(&site).join("tools/mcp/test/check-server.mjs");
        assert!(checker.is_file(), "no checker at {}", checker.display());
        let (server, port) = (47700..47720).find_map(|p| tiny_http::Server::http(("127.0.0.1", p)).ok().map(|s| (s, p))).unwrap();
        let run = Arc::new(Running { port, token: Mutex::new(random_token()), sessions: Mutex::new(HashMap::new()), server: Arc::new(server) });
        let r2 = run.clone();
        std::thread::spawn(move || {
            for req in r2.server.incoming_requests() {
                let r3 = r2.clone();
                std::thread::spawn(move || {
                    let hub = |m: &Value, _s: &str| -> Result<Waiting, ()> {
                        if m.get("id").is_none() {
                            return Ok(Waiting::ready(None));
                        }
                        Ok(Waiting::ready(Some(json!({ "jsonrpc": "2.0", "id": m["id"], "result": { "tools": [], "protocolVersion": "2025-06-18" } }))))
                    };
                    handle(&hub, &r3, req)
                });
            }
        });
        let token = run.token.lock().unwrap().clone();
        let out = std::process::Command::new("node").arg(&checker).args([format!("http://127.0.0.1:{port}/mcp").as_str(), token.as_str(), "--verbose"]).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        println!("{text}");
        assert!(out.status.success(), "{text}");
    }

    /// AC.24: which calls may be streamed, and what Studio sends for a note.
    #[test]
    fn progress_pieces() {
        let call = |meta: Value| json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "cad_check", "arguments": {}, "_meta": meta } });
        let both = "application/json, text/event-stream";
        assert_eq!(stream_token(&call(json!({ "progressToken": "p1" })), both), Some(json!("p1")));
        assert_eq!(stream_token(&call(json!({ "progressToken": 12 })), "text/event-stream;q=0.9"), Some(json!(12)));
        assert_eq!(stream_token(&call(json!({ "progressToken": "p1" })), "application/json"), None, "a client that cannot read a stream");
        assert_eq!(stream_token(&call(json!({ "progressToken": "p1" })), "text/event-streamx"), None);
        assert_eq!(stream_token(&call(json!({})), both), None, "no token: plain JSON");
        assert_eq!(stream_token(&call(json!({ "progressToken": 1.5 })), both), None);
        assert_eq!(stream_token(&call(json!({ "progressToken": null })), both), None);
        assert_eq!(stream_token(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": { "_meta": { "progressToken": "p" } } }), both), None);
        assert_eq!(stream_token(&json!({ "jsonrpc": "2.0", "method": "tools/call", "params": { "_meta": { "progressToken": "p" } } }), both), None, "a notification is never streamed");
        // the note is rebuilt: the request's token wins, odd fields go, the text is cut
        let n = progress_note(&json!("p1"), &json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": { "progressToken": "someone-else", "progress": 3, "total": 10, "message": "Rule 3 of 10", "extra": 1 } })).unwrap();
        assert_eq!(n, json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": { "progressToken": "p1", "progress": 3.0, "total": 10.0, "message": "Rule 3 of 10" } }));
        assert_eq!(progress_note(&json!(4), &json!({ "progress": 0.5 })).unwrap()["params"], json!({ "progressToken": 4, "progress": 0.5 }));
        assert!(progress_note(&json!("p"), &json!({ "progress": "3" })).is_none() && progress_note(&json!("p"), &json!({})).is_none());
        let long = progress_note(&json!("p"), &json!({ "progress": 1, "message": "x".repeat(2000) })).unwrap();
        assert_eq!(long["params"]["message"].as_str().unwrap().len(), PROGRESS_TEXT_MAX);
        // framing
        assert_eq!(sse_event(&json!({ "a": 1 })), "event: message\ndata: {\"a\":1}\n\n");
        assert_eq!(chunk(b"hello"), b"5\r\nhello\r\n");
        assert_eq!(chunk(&[b'x'; 26])[..4], *b"1a\r\n");
        let head = stream_head(&[("Mcp-Session-Id", "ab12".into()), ("Bad\r\nX", "y".into())]);
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n") && head.contains("Content-Type: text/event-stream\r\n") && head.contains("Transfer-Encoding: chunked\r\n"));
        assert!(head.contains("Mcp-Session-Id: ab12\r\n") && !head.contains("Bad") && head.ends_with("\r\n\r\n"));
    }

    /// AC.24: the wait follows the notes: each one restarts the silence; the whole wait has a ceiling.
    #[test]
    fn waiting_with_progress() {
        let (tx, rx) = mpsc::channel();
        let forgot = Arc::new(Mutex::new(false));
        let f2 = forgot.clone();
        let w = Waiting::new(rx, Some(Box::new(move || *f2.lock().unwrap() = true)));
        let t = std::thread::spawn(move || {
            for i in 0..4 {
                std::thread::sleep(Duration::from_millis(60));
                tx.send(Event::Progress(json!({ "progress": i }))).unwrap();
            }
            std::thread::sleep(Duration::from_millis(60));
            tx.send(Event::Answer(Some(json!({ "ok": 1 })))).unwrap();
        });
        let mut seen = vec![];
        // 100 ms of silence is allowed, the whole call takes 300 ms: only the notes keep it alive
        let a = wait_answer(&w, Duration::from_millis(100), Duration::from_secs(5), &mut |n| seen.push(n["progress"].as_i64().unwrap()));
        t.join().unwrap();
        assert_eq!(a, Ok(Some(json!({ "ok": 1 }))));
        assert_eq!(seen, [0, 1, 2, 3]);
        drop(w);
        assert!(*forgot.lock().unwrap(), "dropping the wait forgets the message");
        // silence ends the wait; so does the ceiling, notes or not
        let (_tx, rx) = mpsc::channel::<Event>();
        assert!(wait_answer(&Waiting::new(rx, None), Duration::from_millis(30), Duration::from_secs(5), &mut |_| {}).is_err());
        let (tx, rx) = mpsc::channel();
        let chatty = std::thread::spawn(move || {
            while tx.send(Event::Progress(json!({ "progress": 1 }))).is_ok() {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let w = Waiting::new(rx, None);
        let t0 = Instant::now();
        assert!(wait_answer(&w, Duration::from_millis(200), Duration::from_millis(150), &mut |_| {}).is_err());
        assert!(t0.elapsed() < Duration::from_millis(1000));
        drop(w);
        chatty.join().unwrap();
    }

    /// AC.24 over a real socket: the stand-in hub reports progress, the client reads each note as it comes, then the answer; the
    /// same call without a token, or without text/event-stream in Accept, gets plain JSON; a call with no progress stays JSON.
    #[test]
    fn a_long_call_streams_its_progress() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpStream;
        let (server, port) = (47740..47760).find_map(|p| tiny_http::Server::http(("127.0.0.1", p)).ok().map(|s| (s, p))).unwrap();
        let run = Arc::new(Running { port, token: Mutex::new(random_token()), sessions: Mutex::new(HashMap::new()), server: Arc::new(server) });
        let r2 = run.clone();
        std::thread::spawn(move || {
            for req in r2.server.incoming_requests() {
                let r3 = r2.clone();
                std::thread::spawn(move || {
                    // the stand-in hub: "slow" reports three notes 150 ms apart (with a foreign token, which Studio replaces), then answers
                    let hub = |m: &Value, _s: &str| -> Result<Waiting, ()> {
                        let (tx, rx) = mpsc::channel();
                        let (id, slow) = (m["id"].clone(), m["params"]["name"] == "slow");
                        std::thread::spawn(move || {
                            if slow {
                                for i in 1..=3 {
                                    std::thread::sleep(Duration::from_millis(150));
                                    let _ = tx.send(Event::Progress(json!({ "params": { "progressToken": "not-yours", "progress": i, "total": 3, "message": format!("step {i}") } })));
                                }
                            }
                            let _ = tx.send(Event::Answer(Some(json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{ "type": "text", "text": "done" }] } }))));
                        });
                        Ok(Waiting::new(rx, None))
                    };
                    handle(&hub, &r3, req)
                });
            }
        });
        let token = run.token.lock().unwrap().clone();
        let modern = |name: &str, meta: Value| {
            let body = json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": name, "arguments": {}, "_meta": meta } }).to_string();
            (body, name.to_string())
        };
        let send = |body: &str, name: &str, accept: &str| -> (String, BufReader<TcpStream>) {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            write!(s, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: {accept}\r\nMCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nMcp-Name: {name}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            let mut r = BufReader::new(s);
            let mut head = String::new();
            loop {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                if l == "\r\n" || l.is_empty() {
                    break;
                }
                head.push_str(&l);
            }
            (head, r)
        };
        let meta = |tok: Option<&str>| {
            let mut m = json!({ META_V: "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {}, META_I: { "name": "streamtest", "version": "1" } });
            if let Some(t) = tok {
                m["progressToken"] = json!(t);
            }
            m
        };
        // streamed: three notes, each read as it arrives (one chunk per event), then the answer, then the end
        let (body, name) = modern("slow", meta(Some("tok-1")));
        let t0 = Instant::now();
        let (head, mut r) = send(&body, &name, "application/json, text/event-stream");
        assert!(head.starts_with("HTTP/1.1 200") && head.to_ascii_lowercase().contains("content-type: text/event-stream") && head.to_ascii_lowercase().contains("transfer-encoding: chunked"), "{head}");
        let mut events = vec![];
        let mut at = vec![];
        loop {
            let mut size = String::new();
            r.read_line(&mut size).unwrap();
            let n = usize::from_str_radix(size.trim(), 16).unwrap();
            let mut data = vec![0u8; n + 2];
            std::io::Read::read_exact(&mut r, &mut data).unwrap();
            if n == 0 {
                break;
            }
            let text = String::from_utf8(data[..n].to_vec()).unwrap();
            let line = text.lines().find(|l| l.starts_with("data: ")).unwrap();
            events.push(serde_json::from_str::<Value>(&line[6..]).unwrap());
            at.push(t0.elapsed());
        }
        assert_eq!(events.len(), 4, "{events:?}");
        for (i, e) in events[..3].iter().enumerate() {
            assert_eq!(e["method"], "notifications/progress");
            assert_eq!(e["params"]["progressToken"], "tok-1", "Studio puts the request's own token");
            assert_eq!(e["params"]["progress"], json!((i + 1) as f64));
            assert_eq!(e["params"]["message"], format!("step {}", i + 1));
        }
        assert_eq!(events[3]["id"], 5);
        assert_eq!(events[3]["result"]["content"][0]["text"], "done");
        assert!(at[1] - at[0] >= Duration::from_millis(100), "each note is sent when it happens, not at the end: {at:?}");
        // the same call, no token / no event-stream in Accept: plain JSON with the answer only
        for (tok, accept) in [(None, "application/json, text/event-stream"), (Some("tok-2"), "application/json")] {
            let (body, name) = modern("slow", meta(tok));
            let (head, mut r) = send(&body, &name, accept);
            assert!(head.starts_with("HTTP/1.1 200") && head.to_ascii_lowercase().contains("content-type: application/json"), "{head}");
            let mut rest = String::new();
            std::io::Read::read_to_string(&mut r, &mut rest).unwrap();
            let v: Value = serde_json::from_str(rest.trim()).unwrap();
            assert_eq!(v["result"]["content"][0]["text"], "done");
        }
        // a quick call with a token sends no progress: plain JSON, as before AC.24
        let (body, name) = modern("quick", meta(Some("tok-3")));
        let (head, _) = send(&body, &name, "application/json, text/event-stream");
        assert!(head.to_ascii_lowercase().contains("content-type: application/json"), "{head}");
        run.server.unblock();
    }

    /// Change notices: GET without a session is 405, with an unknown one 404, without event-stream 406; with a session it opens a
    /// stream that gets the notices pushed (only to the chosen sessions), a second GET replaces the first, DELETE closes it.
    #[test]
    fn the_notice_stream() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpStream;
        let (server, port) = (47770..47790).find_map(|p| tiny_http::Server::http(("127.0.0.1", p)).ok().map(|s| (s, p))).unwrap();
        let run = Arc::new(Running { port, token: Mutex::new(random_token()), sessions: Mutex::new(HashMap::new()), server: Arc::new(server) });
        let r2 = run.clone();
        std::thread::spawn(move || {
            for req in r2.server.incoming_requests() {
                let r3 = r2.clone();
                std::thread::spawn(move || handle(&|_m: &Value, _s: &str| -> Result<Waiting, ()> { Err(()) }, &r3, req));
            }
        });
        let token = run.token.lock().unwrap().clone();
        for sid in ["aaaa", "bbbb"] {
            run.sessions.lock().unwrap().insert(sid.into(), Session { last: Instant::now(), tx: None });
        }
        let open = |method: &str, sid: Option<&str>, accept: &str, tok: &str| -> (String, BufReader<TcpStream>) {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let sidh = sid.map(|x| format!("Mcp-Session-Id: {x}\r\n")).unwrap_or_default();
            write!(s, "{method} /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {tok}\r\nAccept: {accept}\r\n{sidh}Content-Length: 0\r\n\r\n").unwrap();
            let mut r = BufReader::new(s);
            let mut head = String::new();
            loop {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                if l == "\r\n" || l.is_empty() {
                    break;
                }
                head.push_str(&l);
            }
            (head, r)
        };
        let es = "text/event-stream";
        assert!(open("GET", None, es, &token).0.starts_with("HTTP/1.1 405"));
        assert!(open("GET", Some("nope"), es, &token).0.starts_with("HTTP/1.1 404"));
        assert!(open("GET", Some("aaaa"), "application/json", &token).0.starts_with("HTTP/1.1 406"));
        assert!(open("GET", Some("aaaa"), es, "wrong").0.starts_with("HTTP/1.1 401"), "no stream without the token");
        let read_event = |r: &mut BufReader<TcpStream>| -> String {
            let mut size = String::new();
            r.read_line(&mut size).unwrap();
            let n = usize::from_str_radix(size.trim(), 16).unwrap();
            let mut data = vec![0u8; n + 2];
            r.read_exact(&mut data).unwrap();
            String::from_utf8(data[..n].to_vec()).unwrap()
        };
        let note = |seq: u64| json!({ "jsonrpc": "2.0", "method": NOTICE_METHOD, "params": { "seq": seq, "app": "partcraft", "kind": "changed", "ids": ["p1"] } });
        let (head, mut a1) = open("GET", Some("aaaa"), es, &token);
        assert!(head.starts_with("HTTP/1.1 200") && head.to_ascii_lowercase().contains("text/event-stream"), "{head}");
        assert!(read_event(&mut a1).starts_with(':'));
        let (_, mut b1) = open("GET", Some("bbbb"), es, &token);
        assert!(read_event(&mut b1).starts_with(':'));
        // to one session only, then to all; other methods and sessions without a stream take nothing
        assert_eq!(push_notice(&run, &note(1), Some(&["aaaa".to_string()])), 1);
        assert_eq!(push_notice(&run, &json!({ "method": "notifications/progress" }), None), 0);
        assert_eq!(push_notice(&run, &note(2), None), 2);
        let e = read_event(&mut a1);
        let v: Value = serde_json::from_str(e.lines().find(|l| l.starts_with("data: ")).unwrap()[6..].trim()).unwrap();
        assert_eq!((v["method"].as_str(), v["params"]["seq"].as_u64(), v["params"]["ids"][0].as_str()), (Some(NOTICE_METHOD), Some(1), Some("p1")));
        assert!(read_event(&mut a1).contains("\"seq\":2"));
        assert!(read_event(&mut b1).contains("\"seq\":2"), "b never saw seq 1");
        // a second GET for the same session replaces the first: the first ends, the new one gets the notices
        let (_, mut a2) = open("GET", Some("aaaa"), es, &token);
        assert!(read_event(&mut a2).starts_with(':'));
        let mut rest = String::new();
        a1.read_to_string(&mut rest).unwrap_or_default();
        assert_eq!(push_notice(&run, &note(3), Some(&["aaaa".to_string()])), 1);
        assert!(read_event(&mut a2).contains("\"seq\":3"));
        // DELETE of the session closes its stream (the chunked body ends)
        let (head, _) = open("DELETE", Some("aaaa"), "application/json", &token);
        assert!(head.starts_with("HTTP/1.1 204"), "{head}");
        let mut size = String::new();
        a2.read_line(&mut size).unwrap();
        assert_eq!(size.trim(), "0", "the stream ends when its session ends");
        assert_eq!(push_notice(&run, &note(4), Some(&["aaaa".to_string()])), 0);
        run.server.unblock();
    }

    #[test]
    fn tokens() {
        let t = random_token();
        assert_eq!(t.len(), 43, "32 bytes base64url without padding");
        assert!(t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        assert_ne!(t, random_token());
        assert!(token_matches(&t, &t));
        assert!(!token_matches(&t[..42], &t) && !token_matches("", &t) && !token_matches(&t, ""));
        assert_eq!(base64url(b"\xfb\xff"), "-_8");
        assert_eq!(session_id().len(), 32);
    }
}
