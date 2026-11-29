// SPDX-License-Identifier: Apache-2.0
//! Studio's bridge for live plant and building data (0.8 XE.9, Studio side 0.11): Modbus TCP, MQTT 3.1.1, BACnet/IP and (0.12 EC.19) OPC UA
//! binary. READ ONLY unless the person has turned writes on for one named device (see "Writes" below).
//!
//! A page cannot open a socket, so Studio does, and nothing else: the protocols themselves live once, in the page's own codecs
//! (getcadcraft.com lib/live: modbus.js, mqtt.js, bacnet.js; rule 39, one engine). This module is a pipe with a gate:
//! - **Where.** A device on this computer or a private network (IPv4 10/8, 172.16/12, 192.168/16, 169.254/16, loopback; IPv6 loopback,
//!   fc00::/7, fe80::/10) is reached at once. Any other address needs the person's yes in a Studio dialog, once per host while Studio
//!   runs (lib/live policy.js: "a public address needs an approval for that host"). Multicast, broadcast (but see BACnet discovery) and
//!   0.0.0.0 are refused. A name is looked up and the address it gives is what is checked and used.
//! - **What.** Every byte the page sends is checked here, so a page cannot talk Studio into writing to a device:
//!   Modbus TCP: one whole frame, protocol id 0, function 1 to 4 (the four reads); nothing else.
//!   MQTT: whole packets only, CONNECT (without a will message: a will is a publish), SUBSCRIBE, UNSUBSCRIBE, PUBACK, PINGREQ, DISCONNECT;
//!   never PUBLISH, never QoS 2 handshakes.
//!   BACnet/IP: Original-Unicast/Broadcast-NPDU with an application message (never a network-layer one), and the APDU is Who-Is
//!   (unconfirmed service 8) or an unsegmented ReadProperty request (confirmed service 12); nothing else.
//!   OPC UA binary (SecurityPolicy None only): whole single-chunk messages; HEL, OPN (policy None, no certificates), CLO and MSG with
//!   GetEndpoints, FindServers, CreateSession, ActivateSession, CloseSession, Browse, BrowseNext, TranslateBrowsePaths or Read. Write
//!   (service 673) only on a named device. Call, HistoryUpdate, AddNodes and the rest are never sent.
//! - **How much.** At most 8 connections at a time, 64 KiB out per call, 256 KiB in per call, 3 s to connect, at most 5 s per wait.
//!   Reads: nothing is logged or kept, bytes pass through.
//! - **Writes (0.12 EC.19, owner decision 2026-11-25: "Per device, opt-in").** A write (Modbus functions 5, 6, 15, 16; the OPC UA Write
//!   service) leaves only on a connection to a device the person has NAMED and approved: address (as typed, lowercase) + port, one
//!   entry per device, approved in a Studio dialog the page cannot answer for itself. Off by default for every device, unnamed devices
//!   never; the list is kept in the app's data folder (`live-writers.txt`) and each entry can be turned off at any time (it takes effect
//!   on the next send, also on open connections). Every write, sent or refused, is logged (`live-writes.log`, UTC): time, device,
//!   protocol, what, outcome. A refused write says "writes_off:" and names the setting. MQTT PUBLISH and BACnet WriteProperty stay
//!   refused for every device (not part of this decision).
//!
//! BACnet discovery: `host: "broadcast"` (BACnet only) sends Who-Is to 255.255.255.255:47808 and accepts answers from private addresses;
//! only Who-Is may go out on it. Studio binds UDP 47808 when it is free (devices broadcast I-Am to that port), else any port (then only
//! devices that answer the sender directly are heard).
//!
//! Page side (agreed shape, docs/0.11-sessions/closing.md § Inbox to `twin-11`): `cadcraftDesktop.liveNet.open({protocol, host, port})
//! → id`, `send(id, bytes)`, `recv(id, waitMs) → bytes` (empty = nothing yet), `close(id)`; lib/live builds `live.read(...)` on top.
//!
//! The std-only core compiles and passes alone: `rustc --edition 2021 --test --cfg standalone live_net.rs && ./live_net`.

use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_SESSIONS: usize = 8;
pub const MAX_SEND: usize = 64 * 1024;
pub const MAX_RECV: usize = 256 * 1024;
pub const CONNECT_WAIT: Duration = Duration::from_secs(3);
pub const MAX_WAIT_MS: u64 = 5000;
pub const BACNET_PORT: u16 = 47808;
pub const OPCUA_PORT: u16 = 4840;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    Modbus,
    Mqtt,
    Bacnet,
    Opcua,
}

impl Proto {
    pub fn parse(s: &str) -> Option<Proto> {
        match s {
            "modbus" => Some(Proto::Modbus),
            "mqtt" => Some(Proto::Mqtt),
            "bacnet" => Some(Proto::Bacnet),
            "opcua" => Some(Proto::Opcua),
            _ => None,
        }
    }
    pub fn default_port(self) -> u16 {
        match self {
            Proto::Modbus => 502,
            Proto::Mqtt => 1883,
            Proto::Bacnet => BACNET_PORT,
            Proto::Opcua => OPCUA_PORT,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Proto::Modbus => "Modbus TCP",
            Proto::Mqtt => "MQTT",
            Proto::Bacnet => "BACnet/IP",
            Proto::Opcua => "OPC UA",
        }
    }
}

/// May Studio reach this address: at once (`Ok(true)`), only after the person's yes (`Ok(false)`), or never (`Err`).
pub fn reach(ip: IpAddr) -> Result<bool, &'static str> {
    match ip {
        IpAddr::V4(v) => {
            if v.is_unspecified() || v.is_multicast() || v.is_broadcast() {
                return Err("multicast, broadcast and 0.0.0.0 are not devices");
            }
            Ok(v.is_loopback() || v.is_private() || v.is_link_local())
        }
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return reach(IpAddr::V4(m));
            }
            if v.is_unspecified() || v.is_multicast() {
                return Err("multicast and :: are not devices");
            }
            let s = v.segments()[0];
            Ok(v.is_loopback() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80)
        }
    }
}

/// A host the page typed: a name or an address (IPv6 with or without brackets). Plain characters only.
pub fn clean_host(host: &str) -> Result<String, &'static str> {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if h.is_empty() || h.len() > 253 || !h.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'%' | b'_')) {
        return Err("that is not a host name or address");
    }
    Ok(h)
}

// ---- the gate: what may go out -------------------------------------------------------------------------------------------------

/// The MBAP checks every Modbus frame passes: one frame, protocol id 0, a length that matches. Gives the function code.
fn modbus_head(f: &[u8]) -> Result<u8, &'static str> {
    if f.len() < 8 || f.len() > 260 {
        return Err("not a Modbus TCP frame");
    }
    if f[2] != 0 || f[3] != 0 {
        return Err("protocol id is not 0");
    }
    let len = ((f[4] as usize) << 8) | f[5] as usize;
    if len < 2 || 6 + len != f.len() {
        return Err("the length field does not match the frame");
    }
    Ok(f[7])
}

/// Modbus TCP, READ ONLY: exactly one frame, protocol id 0, a length that matches, function 1 to 4 (read coils, discrete inputs,
/// holding registers, input registers).
pub fn modbus_ok(f: &[u8]) -> Result<(), &'static str> {
    if !(1..=4).contains(&modbus_head(f)?) {
        return Err("only the four Modbus reads (functions 1 to 4) are sent to a device that is not set to allow writes");
    }
    Ok(())
}

/// Modbus TCP with writes possible: `Ok(None)` = a read (1 to 4), `Ok(Some(what))` = a write that is well formed (function 5, 6, 15 or
/// 16, counts and byte counts that agree with the frame). Anything else (diagnostics 8, mask write 22, read/write 23, encapsulated 43,
/// file records, anything malformed) is refused for every device.
pub fn modbus_check(f: &[u8]) -> Result<Option<String>, &'static str> {
    let fc = modbus_head(f)?;
    if (1..=4).contains(&fc) {
        return Ok(None);
    }
    let addr = |i: usize| ((f[i] as u32) << 8) | f[i + 1] as u32;
    let bad = Err("a Modbus write that is not whole or not well formed");
    match fc {
        5 => {
            if f.len() != 12 || !matches!((f[10], f[11]), (0, 0) | (0xff, 0)) {
                return bad;
            }
            Ok(Some(format!("Modbus write coil {} = {}", addr(8), if f[10] == 0xff { "on" } else { "off" })))
        }
        6 => {
            if f.len() != 12 {
                return bad;
            }
            Ok(Some(format!("Modbus write register {} = {}", addr(8), addr(10))))
        }
        15 => {
            let (q, n) = (addr(10) as usize, *f.get(12).ok_or("a Modbus write that is not whole or not well formed")? as usize);
            if q < 1 || q > 1968 || n != q.div_ceil(8) || f.len() != 13 + n {
                return bad;
            }
            Ok(Some(format!("Modbus write {} coil(s) from {}", q, addr(8))))
        }
        16 => {
            let (q, n) = (addr(10) as usize, *f.get(12).ok_or("a Modbus write that is not whole or not well formed")? as usize);
            if q < 1 || q > 123 || n != q * 2 || f.len() != 13 + n {
                return bad;
            }
            Ok(Some(format!("Modbus write {} register(s) from {}", q, addr(8))))
        }
        _ => Err("this Modbus function is never sent (only reads 1 to 4 and, on a named device, writes 5, 6, 15, 16)"),
    }
}

/// One MQTT fixed header at `o`: (packet type, flags, where the body starts, body length).
fn mqtt_head(b: &[u8], o: usize) -> Result<(u8, u8, usize, usize), &'static str> {
    let first = *b.get(o).ok_or("cut-off packet")?;
    let (mut len, mut mult, mut i) = (0usize, 1usize, o + 1);
    loop {
        let d = *b.get(i).ok_or("cut-off packet")?;
        len += (d & 127) as usize * mult;
        i += 1;
        if d & 128 == 0 {
            break;
        }
        mult *= 128;
        if i - o > 4 {
            return Err("bad remaining length");
        }
    }
    if i + len > b.len() {
        return Err("cut-off packet");
    }
    Ok((first >> 4, first & 15, i, len))
}

/// MQTT 3.1.1 as a subscriber: every packet in `b` is whole and one a reader sends. CONNECT is checked for its will flag (a will is
/// a message the broker publishes for us) and its reserved bit.
pub fn mqtt_ok(b: &[u8]) -> Result<(), &'static str> {
    if b.is_empty() || b.len() > MAX_SEND {
        return Err("nothing to send, or too much");
    }
    let mut o = 0;
    while o < b.len() {
        let (kind, flags, body, len) = mqtt_head(b, o)?;
        let ok_flags = match kind {
            1 => {
                // CONNECT: "MQTT", level 4, then the connect flags
                let v = &b[body..body + len];
                if v.len() < 10 || v[0] != 0 || v[1] != 4 || &v[2..6] != b"MQTT" || v[6] != 4 {
                    return Err("CONNECT must be MQTT 3.1.1");
                }
                if v[7] & 0x01 != 0 {
                    return Err("CONNECT reserved flag is set");
                }
                if v[7] & 0x04 != 0 {
                    return Err("CONNECT with a will message is refused: a will is a publish, and Studio never publishes");
                }
                flags == 0
            }
            4 | 12 | 14 => flags == 0,     // PUBACK, PINGREQ, DISCONNECT
            8 | 10 => flags == 2,          // SUBSCRIBE, UNSUBSCRIBE
            3 => return Err("PUBLISH is never sent: Studio only reads"),
            _ => return Err("not a packet a subscriber sends"),
        };
        if !ok_flags {
            return Err("bad flags in the packet header");
        }
        o = body + len;
    }
    Ok(())
}

/// BACnet/IP: BVLC Original-Unicast (0x0a) or Original-Broadcast (0x0b) NPDU, an application message, and Who-Is or an
/// unsegmented ReadProperty. `discovery` = the broadcast session: Who-Is only.
pub fn bacnet_ok(b: &[u8], discovery: bool) -> Result<(), &'static str> {
    if b.len() < 8 || b.len() > 1497 {
        return Err("not a BACnet/IP packet");
    }
    if b[0] != 0x81 || ((b[2] as usize) << 8 | b[3] as usize) != b.len() {
        return Err("not BACnet/IP (BVLC header)");
    }
    if b[1] != 0x0a && b[1] != 0x0b {
        return Err("only original unicast and broadcast messages are sent");
    }
    if b[4] != 1 {
        return Err("unknown NPDU version");
    }
    let c = b[5];
    if c & 0x80 != 0 {
        return Err("network-layer messages are never sent");
    }
    let mut o = 6;
    if c & 0x20 != 0 {
        let dlen = *b.get(o + 2).ok_or("cut-off NPDU")? as usize;
        o += 3 + dlen;
    }
    if c & 0x08 != 0 {
        let slen = *b.get(o + 2).ok_or("cut-off NPDU")? as usize;
        o += 3 + slen;
    }
    if c & 0x20 != 0 {
        o += 1; // hop count
    }
    let a = b.get(o..).filter(|a| !a.is_empty()).ok_or("no application data")?;
    let who_is = a[0] >> 4 == 1 && a.get(1) == Some(&8);
    if discovery {
        return if who_is { Ok(()) } else { Err("only Who-Is goes out on the discovery broadcast") };
    }
    if who_is {
        return Ok(());
    }
    if a[0] >> 4 == 0 {
        if a[0] & 0x08 != 0 {
            return Err("segmented requests are not sent");
        }
        if a.len() >= 4 && a[3] == 12 {
            return Ok(());
        }
    }
    Err("only Who-Is and ReadProperty are sent: Studio never writes to a device")
}

// ---- OPC UA binary (Part 6: 7.1.2 message header, 7.1.3 Hello, 6.7.2 OpenSecureChannel, 6.7.3 MSG; encoding ids from Opc.Ua.NodeIds.csv) --------

pub const OPCUA_POLICY_NONE: &[u8] = b"http://opcfoundation.org/UA/SecurityPolicy#None";
const UA_OPEN_REQ: u32 = 446;
const UA_CLOSE_CHANNEL_REQ: u32 = 452;
const UA_WRITE_REQ: u32 = 673;
/// FindServers 422, GetEndpoints 428, CreateSession 461, ActivateSession 467, CloseSession 473, Browse 527, BrowseNext 533,
/// TranslateBrowsePathsToNodeIds 554, Read 631.
const UA_READ_SERVICES: [u32; 9] = [422, 428, 461, 467, 473, 527, 533, 554, 631];

struct Rd<'a> {
    b: &'a [u8],
    o: usize,
}
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.o..self.o.checked_add(n)?)?;
        self.o += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        let b = self.take(2)?;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        let b = self.take(4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// A String or ByteString: Int32 length, -1 = null. `None` = cut off; `Some(&[])` also for null.
    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as i32;
        if n <= 0 {
            return Some(&[]);
        }
        self.take(n as usize)
    }
    /// A NodeId: (namespace, numeric id), or `None` for the id of a string, GUID or opaque identifier. Outer `None` = cut off.
    fn node_id(&mut self) -> Option<(u16, Option<u32>)> {
        match self.u8()? & 0x3f {
            0 => Some((0, Some(self.u8()? as u32))),
            1 => {
                let ns = self.u8()? as u16;
                Some((ns, Some(self.u16()? as u32)))
            }
            2 => {
                let ns = self.u16()?;
                Some((ns, Some(self.u32()?)))
            }
            3 => {
                let ns = self.u16()?;
                self.bytes()?;
                Some((ns, None))
            }
            4 => {
                let ns = self.u16()?;
                self.take(16)?;
                Some((ns, None))
            }
            5 => {
                let ns = self.u16()?;
                self.bytes()?;
                Some((ns, None))
            }
            _ => None,
        }
    }
}

/// How many values a WriteRequest carries (RequestHeader, then the NodesToWrite array length); `None` if the layout is not as expected.
fn ua_write_count(r: &mut Rd) -> Option<i32> {
    r.node_id()?; // authenticationToken
    r.take(8)?; // timestamp
    r.u32()?; // requestHandle
    r.u32()?; // returnDiagnostics
    r.bytes()?; // auditEntryId
    r.u32()?; // timeoutHint
    r.node_id()?; // additionalHeader: type id
    match r.u8()? {
        0 => {}
        1 | 2 => {
            r.bytes()?;
        }
        _ => return None,
    }
    Some(r.u32()? as i32)
}

/// OPC UA binary over TCP, SecurityPolicy None: one whole message in one single chunk per send. `Ok(None)` = allowed for every device,
/// `Ok(Some(what))` = a Write (needs a named device), `Err` = never.
pub fn opcua_check(b: &[u8]) -> Result<Option<String>, &'static str> {
    if b.len() < 8 || b.len() > MAX_SEND {
        return Err("not an OPC UA message");
    }
    if b[3] != b'F' {
        return Err("only whole, single-chunk OPC UA messages are sent");
    }
    if u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize != b.len() {
        return Err("the OPC UA message size does not match the bytes");
    }
    let mut r = Rd { b, o: 8 };
    let cut = "cut-off OPC UA message";
    match &b[0..3] {
        b"HEL" => {
            // version, receive size, send size, max message size, max chunk count, endpoint url
            r.take(20).ok_or(cut)?;
            let url = r.bytes().ok_or(cut)?;
            if r.o != b.len() || url.len() > 4096 {
                return Err("bad OPC UA Hello");
            }
            Ok(None)
        }
        b"OPN" => {
            r.u32().ok_or(cut)?; // secure channel id
            let uri = r.bytes().ok_or(cut)?;
            if uri != OPCUA_POLICY_NONE {
                return Err("only OPC UA SecurityPolicy None is sent (Studio cannot check a signed or encrypted message)");
            }
            if !r.bytes().ok_or(cut)?.is_empty() || !r.bytes().ok_or(cut)?.is_empty() {
                return Err("OpenSecureChannel with certificates is not sent");
            }
            r.take(8).ok_or(cut)?; // sequence number, request id
            if r.node_id().ok_or(cut)? != (0, Some(UA_OPEN_REQ)) {
                return Err("OPN must carry an OpenSecureChannelRequest");
            }
            Ok(None)
        }
        b"CLO" | b"MSG" => {
            r.take(16).ok_or(cut)?; // channel id, token id, sequence number, request id
            let (ns, id) = r.node_id().ok_or(cut)?;
            let id = match (ns, id) {
                (0, Some(id)) => id,
                _ => return Err("this OPC UA message is not one Studio sends"),
            };
            if &b[0..3] == b"CLO" {
                return if id == UA_CLOSE_CHANNEL_REQ { Ok(None) } else { Err("CLO must carry a CloseSecureChannelRequest") };
            }
            if UA_READ_SERVICES.contains(&id) {
                Ok(None)
            } else if id == UA_WRITE_REQ {
                let n = ua_write_count(&mut r);
                Ok(Some(match n {
                    Some(n) if n > 0 => format!("OPC UA Write of {n} value(s)"),
                    _ => "OPC UA Write".to_string(),
                }))
            } else {
                Err("this OPC UA service is never sent (Browse, Read and, on a named device, Write; no Call, history updates or node changes)")
            }
        }
        _ => Err("not a message an OPC UA client sends"),
    }
}

/// Does this refused send look like an attempt to write (so the log keeps it)?
fn write_like(p: Proto, b: &[u8]) -> bool {
    match p {
        Proto::Modbus => b.len() >= 8 && !(1..=4).contains(&b[7]),
        Proto::Opcua => b.len() >= 8 && &b[0..3] == b"MSG",
        _ => false,
    }
}

/// What a send is: `Ok(None)` a read, `Ok(Some(what))` a write, `Err` never. Writes also need a named device (see `Live::send`).
pub fn classify(p: Proto, bytes: &[u8], discovery: bool) -> Result<Option<String>, &'static str> {
    if bytes.len() > MAX_SEND {
        return Err("too much in one send");
    }
    match p {
        Proto::Modbus => modbus_check(bytes),
        Proto::Mqtt => mqtt_ok(bytes).map(|_| None),
        Proto::Bacnet => bacnet_ok(bytes, discovery).map(|_| None),
        Proto::Opcua => opcua_check(bytes),
    }
}

/// The read-only gate (no device is named): a write is refused.
pub fn gate(p: Proto, bytes: &[u8], discovery: bool) -> Result<(), &'static str> {
    match classify(p, bytes, discovery)? {
        None => Ok(()),
        Some(_) => Err("a write: needs a device that is named and allowed in Studio"),
    }
}

// ---- writes: the named devices, and the log -------------------------------------------------------------------------------------

/// One device the person named and allowed writes to. `host` is as typed, trimmed and lowercase; with `port` it is the device.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(standalone), derive(serde::Serialize))]
pub struct Writer {
    pub name: String,
    pub host: String,
    pub port: u16,
}

/// The key of a device: its cleaned host and its port ("192.168.1.20:502", "[fe80::1]:502").
pub fn device_key(host: &str, port: u16) -> Result<String, &'static str> {
    let h = clean_host(host)?;
    if port == 0 {
        return Err("port 0 is not a port");
    }
    Ok(if h.contains(':') { format!("[{h}]:{port}") } else { format!("{h}:{port}") })
}

/// A device name the person gave: 1 to 60 printable characters.
pub fn clean_name(name: &str) -> Result<String, &'static str> {
    let n: String = name.trim().chars().filter(|c| !c.is_control()).collect();
    if n.is_empty() || n.chars().count() > 60 {
        return Err("name the device in 1 to 60 characters");
    }
    Ok(n)
}

/// The list file: one device per line, `host<TAB>port<TAB>name`.
pub fn format_writers(w: &[Writer]) -> String {
    w.iter().map(|x| format!("{}\t{}\t{}\n", x.host, x.port, x.name)).collect()
}
pub fn parse_writers(text: &str) -> Vec<Writer> {
    let mut out: Vec<Writer> = Vec::new();
    for line in text.lines() {
        let mut it = line.splitn(3, '\t');
        if let (Some(h), Some(p), Some(n)) = (it.next(), it.next(), it.next()) {
            if let (Ok(h), Ok(p), Ok(n)) = (clean_host(h), p.parse::<u16>(), clean_name(n)) {
                if p != 0 && !out.iter().any(|x| x.host == h && x.port == p) {
                    out.push(Writer { name: n, host: h, port: p });
                }
            }
        }
    }
    out
}

/// One line of the write log.
#[derive(Clone, Debug)]
#[cfg_attr(not(standalone), derive(serde::Serialize))]
pub struct WriteRecord {
    pub at: String,
    pub device: String,
    pub protocol: String,
    pub what: String,
    pub outcome: String,
}

/// 2026-11-25T14:03:09Z from Unix seconds (days since 1970 to a civil date, H. Hinnant's algorithm).
pub fn iso_utc(secs: u64) -> String {
    let (days, rem) = ((secs / 86400) as i64, secs % 86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// The words a refused write carries. The page looks for the `writes_off:` prefix.
pub fn writes_off_text(device: &str) -> String {
    let who = if device.is_empty() { "this device".to_string() } else { device.to_string() };
    format!("writes_off: writes to {who} are off. In Studio, Device writes: name the device (its address and port) and press Allow writes. Reading is not affected.")
}

const LOG_KEEP: usize = 500;

// ---- sessions ----------------------------------------------------------------------------------------------------------------------

enum Sock {
    Tcp(TcpStream),
    Udp { sock: UdpSocket, to: SocketAddr, discovery: bool },
}

struct Session {
    proto: Proto,
    sock: Sock,
    /// The device as the person would name it (`device_key`), empty when the host could not be read.
    device: String,
}

/// Where to connect: the address for `host`, after the reach rule (`approved` = the person said yes to this host). `Err` says why not;
/// `Ok(Err(addr))` = a yes is needed for that address first.
pub fn target(p: Proto, host: &str, port: u16, approved: bool) -> Result<Result<SocketAddr, SocketAddr>, String> {
    if port == 0 {
        return Err("port 0 is not a port".into());
    }
    let h = clean_host(host)?;
    let addrs: Vec<SocketAddr> = match h.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => (h.as_str(), port).to_socket_addrs().map_err(|e| format!("cannot find {h}: {e}"))?.collect(),
    };
    let mut needs_yes = None;
    let mut why = "no address";
    for a in addrs {
        match reach(a.ip()) {
            Ok(true) => return Ok(Ok(a)),
            Ok(false) if approved => return Ok(Ok(a)),
            Ok(false) => needs_yes = needs_yes.or(Some(a)),
            Err(m) => why = m,
        }
    }
    let _ = p;
    match needs_yes {
        Some(a) => Ok(Err(a)),
        None => Err(why.into()),
    }
}

#[derive(Default)]
pub struct Live {
    sessions: Mutex<HashMap<u32, Arc<Session>>>,
    next: AtomicU32,
    /// Hosts the person said yes to while Studio runs (lowercase, as typed).
    approved: Mutex<HashSet<String>>,
    /// Devices writes are allowed to (named and approved by the person), and where the list and the log live.
    writers: Mutex<Vec<Writer>>,
    wlog: Mutex<Vec<WriteRecord>>,
    files: Mutex<Option<std::path::PathBuf>>,
}

impl Live {
    pub fn approved(&self, host: &str) -> bool {
        clean_host(host).ok().is_some_and(|h| self.approved.lock().map(|a| a.contains(&h)).unwrap_or(false))
    }
    pub fn approve(&self, host: &str) {
        if let (Ok(h), Ok(mut a)) = (clean_host(host), self.approved.lock()) {
            a.insert(h);
        }
    }

    /// Where the device list lives (`live-writers.txt`); the log is `live-writes.log` beside it. Loads the list.
    pub fn set_store(&self, list: std::path::PathBuf) {
        if let Ok(text) = std::fs::read_to_string(&list) {
            if let Ok(mut w) = self.writers.lock() {
                *w = parse_writers(&text);
            }
        }
        if let Ok(mut f) = self.files.lock() {
            *f = Some(list);
        }
    }

    fn save_writers(&self) {
        let (Ok(f), Ok(w)) = (self.files.lock(), self.writers.lock()) else { return };
        if let Some(path) = f.as_ref() {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).ok();
            }
            std::fs::write(path, format_writers(&w)).ok();
        }
    }

    /// The devices writes are on for.
    pub fn writers(&self) -> Vec<Writer> {
        self.writers.lock().map(|w| w.clone()).unwrap_or_default()
    }

    /// Writes allowed to the device `key` (a `device_key`)? Read at every send, so turning a device off acts at once.
    pub fn may_write(&self, key: &str) -> bool {
        !key.is_empty() && self.writers.lock().map(|w| w.iter().any(|x| device_key(&x.host, x.port).as_deref() == Ok(key))).unwrap_or(false)
    }

    /// Turn writes on for a named device. Only the Studio dialog calls this, after the person said yes.
    pub fn allow_writes(&self, name: &str, host: &str, port: u16) -> Result<Writer, String> {
        let name = clean_name(name)?;
        let key = device_key(host, port)?;
        let h = clean_host(host)?;
        if let Ok(ip) = h.parse::<IpAddr>() {
            reach(ip)?;
        }
        let w = Writer { name, host: h, port };
        {
            let mut l = self.writers.lock().map_err(|_| "poisoned".to_string())?;
            l.retain(|x| device_key(&x.host, x.port).as_deref() != Ok(key.as_str()));
            l.push(w.clone());
        }
        self.save_writers();
        self.log_line(&key, "-", &format!("writes turned on for \"{}\"", w.name), "allowed by the person");
        Ok(w)
    }

    /// Turn writes off for a device. True if it was on.
    pub fn deny_writes(&self, host: &str, port: u16) -> bool {
        let Ok(key) = device_key(host, port) else { return false };
        let was = self.writers.lock().map(|mut l| {
            let n = l.len();
            l.retain(|x| device_key(&x.host, x.port).as_deref() != Ok(key.as_str()));
            l.len() != n
        });
        if was.unwrap_or(false) {
            self.save_writers();
            self.log_line(&key, "-", "writes turned off", "by the person");
            return true;
        }
        false
    }

    /// The last `n` lines of the write log, oldest first.
    pub fn write_log(&self, n: usize) -> Vec<WriteRecord> {
        self.wlog.lock().map(|l| l[l.len().saturating_sub(n)..].to_vec()).unwrap_or_default()
    }

    fn log_line(&self, device: &str, proto: &str, what: &str, outcome: &str) {
        let clean = |t: &str| -> String { t.chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect() };
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let r = WriteRecord { at: iso_utc(secs), device: clean(device), protocol: proto.to_string(), what: clean(what), outcome: clean(outcome) };
        if let Ok(f) = self.files.lock() {
            if let Some(path) = f.as_ref() {
                if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path.with_file_name("live-writes.log")) {
                    let _ = writeln!(file, "{}\t{}\t{}\t{}\t{}", r.at, r.device, r.protocol, r.what, r.outcome);
                }
            }
        }
        if let Ok(mut l) = self.wlog.lock() {
            l.push(r);
            if l.len() > LOG_KEEP {
                l.remove(0);
            }
        }
    }

    fn add(&self, s: Session) -> Result<u32, String> {
        let mut m = self.sessions.lock().map_err(|_| "poisoned".to_string())?;
        if m.len() >= MAX_SESSIONS {
            return Err(format!("at most {MAX_SESSIONS} device connections at a time: close one first"));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        m.insert(id, Arc::new(s));
        Ok(id)
    }

    /// Open a connection to an address `target` already allowed.
    pub fn open_at(&self, p: Proto, at: SocketAddr) -> Result<u32, String> {
        self.open_for(p, at, "")
    }

    /// The same, for the device `device` (a `device_key`): writes are judged by it.
    pub fn open_for(&self, p: Proto, at: SocketAddr, device: &str) -> Result<u32, String> {
        let sock = match p {
            Proto::Modbus | Proto::Mqtt | Proto::Opcua => {
                let s = TcpStream::connect_timeout(&at, CONNECT_WAIT).map_err(|e| format!("cannot connect to {at}: {e}"))?;
                s.set_nodelay(true).ok();
                s.set_write_timeout(Some(CONNECT_WAIT)).ok();
                Sock::Tcp(s)
            }
            Proto::Bacnet => {
                let any: SocketAddr = if at.is_ipv4() { (Ipv4Addr::UNSPECIFIED, 0).into() } else { (Ipv6Addr::UNSPECIFIED, 0).into() };
                let sock = UdpSocket::bind(any).map_err(|e| format!("cannot open a UDP port: {e}"))?;
                Sock::Udp { sock, to: at, discovery: false }
            }
        };
        self.add(Session { proto: p, sock, device: device.to_string() })
    }

    /// BACnet discovery: Who-Is to the local broadcast, answers from private addresses. Port 47808 when free (I-Am is broadcast
    /// there), else any port.
    pub fn open_discovery(&self) -> Result<u32, String> {
        let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, BACNET_PORT)).or_else(|_| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))).map_err(|e| format!("cannot open a UDP port: {e}"))?;
        sock.set_broadcast(true).map_err(|e| format!("cannot broadcast: {e}"))?;
        let to = SocketAddr::from((Ipv4Addr::BROADCAST, BACNET_PORT));
        self.add(Session { proto: Proto::Bacnet, sock: Sock::Udp { sock, to, discovery: true }, device: String::new() })
    }

    fn get(&self, id: u32) -> Result<Arc<Session>, String> {
        self.sessions.lock().map_err(|_| "poisoned".to_string())?.get(&id).cloned().ok_or_else(|| "no such connection (it was closed)".into())
    }

    pub fn send(&self, id: u32, bytes: &[u8]) -> Result<(), String> {
        let s = self.get(id)?;
        let discovery = matches!(s.sock, Sock::Udp { discovery: true, .. });
        let what = match classify(s.proto, bytes, discovery) {
            Ok(w) => w,
            Err(m) => {
                if write_like(s.proto, bytes) {
                    self.log_line(&s.device, s.proto.name(), "a write", &format!("refused for every device: {m}"));
                }
                return Err(m.to_string());
            }
        };
        if let Some(w) = &what {
            if !self.may_write(&s.device) {
                self.log_line(&s.device, s.proto.name(), w, "refused: writes are off for this device");
                return Err(writes_off_text(&s.device));
            }
        }
        let r = match &s.sock {
            Sock::Tcp(t) => (&*t).write_all(bytes),
            Sock::Udp { sock, to, .. } => sock.send_to(bytes, to).map(|_| ()),
        };
        if let Some(w) = &what {
            self.log_line(&s.device, s.proto.name(), w, &match &r {
                Ok(()) => "sent".to_string(),
                Err(e) => format!("not sent: {e}"),
            });
        }
        r.map_err(|e| {
            self.close(id);
            format!("send failed, connection closed: {e}")
        })
    }

    /// What has arrived, waiting up to `wait_ms` (at most 5 s) for the first byte. Empty = nothing yet. TCP: what is there, up to
    /// 256 KiB (the page's codec joins the pieces). UDP: one datagram from the device (discovery: from any private address).
    pub fn recv(&self, id: u32, wait_ms: u64) -> Result<Vec<u8>, String> {
        let s = self.get(id)?;
        let wait = Duration::from_millis(wait_ms.clamp(1, MAX_WAIT_MS));
        match &s.sock {
            Sock::Tcp(t) => {
                t.set_read_timeout(Some(wait)).ok();
                let mut buf = vec![0u8; 64 * 1024];
                let mut out = Vec::new();
                match (&*t).read(&mut buf) {
                    Ok(0) => {
                        self.close(id);
                        return Err("the device closed the connection".into());
                    }
                    Ok(n) => out.extend_from_slice(&buf[..n]),
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(out),
                    Err(e) => {
                        self.close(id);
                        return Err(format!("connection lost: {e}"));
                    }
                }
                // take what else is already there, without waiting again
                t.set_nonblocking(true).ok();
                while out.len() < MAX_RECV {
                    let room = (MAX_RECV - out.len()).min(buf.len());
                    match (&*t).read(&mut buf[..room]) {
                        Ok(0) => break,
                        Ok(n) => out.extend_from_slice(&buf[..n]),
                        Err(_) => break,
                    }
                }
                t.set_nonblocking(false).ok();
                Ok(out)
            }
            Sock::Udp { sock, to, discovery } => {
                let end = Instant::now() + wait;
                let mut buf = vec![0u8; 1500];
                loop {
                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Ok(Vec::new());
                    }
                    sock.set_read_timeout(Some(left)).ok();
                    match sock.recv_from(&mut buf) {
                        Ok((n, from)) => {
                            let ours = if *discovery { reach(from.ip()) == Ok(true) } else { from.ip() == to.ip() };
                            if ours {
                                return Ok(buf[..n].to_vec());
                            }
                        }
                        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(Vec::new()),
                        Err(e) => return Err(format!("receive failed: {e}")),
                    }
                }
            }
        }
    }

    pub fn close(&self, id: u32) -> bool {
        let s = self.sessions.lock().ok().and_then(|mut m| m.remove(&id));
        if let Some(s) = &s {
            if let Sock::Tcp(t) = &s.sock {
                t.shutdown(Shutdown::Both).ok();
            }
        }
        s.is_some()
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.sessions.lock().map(|m| m.len()).unwrap_or(0)
    }
}

#[cfg(not(standalone))]
mod commands {
    use super::*;
    use tauri::State;

    /// Open a read-only connection. A device outside this computer and the private networks needs the person's yes (asked here,
    /// once per host while Studio runs). `host: "broadcast"` = BACnet discovery.
    #[tauri::command]
    pub async fn cc_live_net_open(win: tauri::WebviewWindow, live: State<'_, Live>, protocol: String, host: String, port: Option<u16>) -> Result<u32, String> {
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
        let p = Proto::parse(&protocol).ok_or("unknown protocol (modbus, mqtt, bacnet or opcua)")?;
        if host.trim().eq_ignore_ascii_case("broadcast") {
            return if p == Proto::Bacnet { live.open_discovery() } else { Err("only BACnet discovers devices by broadcast".into()) };
        }
        let port = port.unwrap_or(p.default_port());
        let (h, pp) = (host.clone(), p);
        let approved = live.approved(&host);
        let t = tauri::async_runtime::spawn_blocking(move || target(pp, &h, port, approved)).await.map_err(|e| e.to_string())??;
        let at = match t {
            Ok(a) => a,
            Err(a) => {
                let shown: String = host.chars().filter(|c| !c.is_control()).take(80).collect();
                let text = format!(
                    "Connect to {shown} ({}) with {}?\n\nThis device is not on this computer or a private network. Studio only reads from it, unless you turn writes on for it under Device writes.",
                    a.ip(),
                    p.name()
                );
                let yes = match crate::files::test_answer() {
                    Some(x) => x.is_some(),
                    None => {
                        let w = win.clone();
                        tauri::async_runtime::spawn_blocking(move || w.dialog().message(text).title("Connect to a device?").kind(MessageDialogKind::Warning).buttons(MessageDialogButtons::OkCancelCustom("Connect".into(), "Cancel".into())).blocking_show()).await.map_err(|e| e.to_string())?
                    }
                };
                if !yes {
                    return Err("not_allowed: you did not allow a connection to that device".into());
                }
                live.approve(&host);
                a
            }
        };
        // At most 3 s (CONNECT_WAIT), on the async runtime: never the main thread.
        live.open_for(p, at, &device_key(&host, port).unwrap_or_default())
    }

    #[tauri::command]
    pub fn cc_live_net_send(live: State<'_, Live>, id: u32, bytes: Vec<u8>) -> Result<(), String> {
        live.send(id, &bytes)
    }

    /// Async: the wait (up to 5 s) never holds the main thread.
    #[tauri::command]
    pub async fn cc_live_net_recv(live: State<'_, Live>, id: u32, wait_ms: Option<u64>) -> Result<Vec<u8>, String> {
        live.recv(id, wait_ms.unwrap_or(1000))
    }

    /// The devices writes are on for (the "writes on" state): name, address, port.
    #[tauri::command]
    pub fn cc_live_net_writers(live: State<'_, Live>) -> Vec<Writer> {
        live.writers()
    }

    /// A page asks to turn writes on for one device it names. Only the person's yes in this Studio dialog does it; the page cannot answer.
    #[tauri::command]
    pub async fn cc_live_net_writer_ask(win: tauri::WebviewWindow, live: State<'_, Live>, name: String, host: String, port: Option<u16>) -> Result<Writer, String> {
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
        let port = port.unwrap_or(502);
        let (name, key) = (clean_name(&name)?, device_key(&host, port)?);
        let shown: String = key.chars().filter(|c| !c.is_control()).take(100).collect();
        let text = format!(
            "Allow writes to \"{name}\" at {shown}?\n\nPages in Studio will be able to change values in that device (outputs, set points, registers). Writes stay off for every other device, and every write is logged. You can turn this off again at any time under Device writes."
        );
        let yes = match crate::files::test_answer() {
            Some(x) => x.is_some(),
            None => {
                let w = win.clone();
                tauri::async_runtime::spawn_blocking(move || w.dialog().message(text).title("Allow writes to a device?").kind(MessageDialogKind::Warning).buttons(MessageDialogButtons::OkCancelCustom("Allow writes".into(), "Cancel".into())).blocking_show()).await.map_err(|e| e.to_string())?
            }
        };
        if !yes {
            return Err("not_allowed: you did not allow writes to that device".into());
        }
        live.allow_writes(&name, &host, port)
    }

    /// Turn writes off for a device (no question: off is always safe).
    #[tauri::command]
    pub fn cc_live_net_writer_revoke(live: State<'_, Live>, host: String, port: Option<u16>) -> bool {
        live.deny_writes(&host, port.unwrap_or(502))
    }

    /// The write log (this run, last 500 lines at most; the file keeps all of them).
    #[tauri::command]
    pub fn cc_live_net_write_log(live: State<'_, Live>, limit: Option<usize>) -> Vec<WriteRecord> {
        live.write_log(limit.unwrap_or(100).min(500))
    }

    #[tauri::command]
    pub fn cc_live_net_close(live: State<'_, Live>, id: u32) -> bool {
        live.close(id)
    }
}
#[cfg(not(standalone))]
pub use commands::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn where_studio_may_connect() {
        let v4 = |s: &str| reach(s.parse().unwrap());
        assert_eq!(v4("192.168.1.20"), Ok(true));
        assert_eq!(v4("10.0.0.5"), Ok(true));
        assert_eq!(v4("172.20.1.1"), Ok(true));
        assert_eq!(v4("169.254.3.4"), Ok(true));
        assert_eq!(v4("127.0.0.1"), Ok(true));
        assert_eq!(v4("172.32.0.1"), Ok(false), "outside 172.16/12: a yes first");
        assert_eq!(v4("203.0.113.9"), Ok(false));
        assert!(v4("0.0.0.0").is_err() && v4("224.0.0.1").is_err() && v4("255.255.255.255").is_err());
        assert_eq!(v4("::1"), Ok(true));
        assert_eq!(v4("fd12:3456::1"), Ok(true));
        assert_eq!(v4("fe80::1"), Ok(true));
        assert_eq!(v4("::ffff:192.168.0.2"), Ok(true), "a mapped IPv4 address is judged as IPv4");
        assert_eq!(v4("2001:db8::1"), Ok(false));
        assert!(v4("ff02::1").is_err());
        assert!(clean_host("plc 1").is_err() && clean_host("").is_err() && clean_host("a/b").is_err());
        assert_eq!(clean_host(" [FE80::1] ").unwrap(), "fe80::1");
    }

    #[test]
    fn a_target_needs_a_yes_outside_private_networks() {
        assert_eq!(target(Proto::Modbus, "192.168.1.20", 502, false).unwrap(), Ok("192.168.1.20:502".parse().unwrap()));
        assert_eq!(target(Proto::Mqtt, "203.0.113.9", 1883, false).unwrap(), Err("203.0.113.9:1883".parse().unwrap()));
        assert_eq!(target(Proto::Mqtt, "203.0.113.9", 1883, true).unwrap(), Ok("203.0.113.9:1883".parse().unwrap()));
        assert!(target(Proto::Modbus, "224.0.0.1", 502, true).is_err(), "never multicast, yes or not");
        assert!(target(Proto::Modbus, "192.168.1.20", 0, false).is_err());
        assert_eq!(target(Proto::Modbus, "localhost", 502, false).unwrap().map(|a| a.ip().is_loopback()), Ok(true), "a name: the address it gives is checked");
    }

    // frames as lib/live's codecs build them
    fn mb(fc: u8) -> Vec<u8> {
        vec![0, 1, 0, 0, 0, 6, 1, fc, 0, 0, 0, 2]
    }

    #[test]
    fn modbus_reads_only() {
        for fc in 1..=4 {
            assert_eq!(modbus_ok(&mb(fc)), Ok(()));
        }
        for fc in [5u8, 6, 15, 16, 8, 43, 0x2b, 0x17] {
            assert!(modbus_ok(&mb(fc)).is_err(), "function {fc} refused");
        }
        let mut f = mb(3);
        f[5] = 7;
        assert!(modbus_ok(&f).is_err(), "length that does not match");
        let mut two = mb(3);
        two.extend(mb(3));
        assert!(modbus_ok(&two).is_err(), "one frame per send");
        let mut p = mb(3);
        p[2] = 1;
        assert!(modbus_ok(&p).is_err(), "protocol id 0 only");
    }

    fn mqtt_connect(flags: u8) -> Vec<u8> {
        let mut v = vec![0, 4, b'M', b'Q', b'T', b'T', 4, flags, 0, 60, 0, 2, b'c', b'c'];
        let mut p = vec![0x10, v.len() as u8];
        p.append(&mut v);
        p
    }

    #[test]
    fn mqtt_subscribes_and_never_publishes() {
        assert_eq!(mqtt_ok(&mqtt_connect(0x02)), Ok(()));
        assert_eq!(mqtt_ok(&mqtt_connect(0xc2)), Ok(()), "user name and password are fine");
        assert!(mqtt_ok(&mqtt_connect(0x06)).unwrap_err().contains("will"), "a will message is a publish");
        assert!(mqtt_ok(&mqtt_connect(0x03)).is_err(), "reserved bit");
        let sub = [0x82, 8, 0, 1, 0, 3, b'a', b'/', b'#', 0];
        assert_eq!(mqtt_ok(&sub), Ok(()));
        assert_eq!(mqtt_ok(&[0xa2, 5, 0, 2, 0, 1, b'a']), Ok(()), "UNSUBSCRIBE");
        assert_eq!(mqtt_ok(&[0x40, 2, 0, 7]), Ok(()), "PUBACK");
        assert_eq!(mqtt_ok(&[0xc0, 0, 0xe0, 0]), Ok(()), "PINGREQ then DISCONNECT in one send");
        assert!(mqtt_ok(&[0x30, 5, 0, 1, b'a', b'h', b'i']).unwrap_err().contains("PUBLISH"));
        let mut mixed = sub.to_vec();
        mixed.extend([0x30, 3, 0, 1, b'a']);
        assert!(mqtt_ok(&mixed).is_err(), "a PUBLISH hidden after a SUBSCRIBE");
        assert!(mqtt_ok(&[0x80, 3, 0, 1, 0]).is_err(), "SUBSCRIBE needs flags 2");
        assert!(mqtt_ok(&[0x50, 2, 0, 1]).is_err() && mqtt_ok(&[0x62, 2, 0, 1]).is_err(), "no QoS 2 handshake");
        assert!(mqtt_ok(&[0x82, 8, 0, 1]).is_err(), "cut-off packet");
        assert!(mqtt_ok(&[0xc0, 0xff, 0xff, 0xff, 0xff, 0x01]).is_err(), "bad remaining length");
    }

    // bacnet.js whoIs() and readProperty({invoke 1, analog-input 3, present-value})
    fn who_is() -> Vec<u8> {
        vec![0x81, 0x0b, 0, 12, 1, 0x20, 0xff, 0xff, 0, 0xff, 0x10, 0x08]
    }
    fn read_prop() -> Vec<u8> {
        let mut b = vec![0x81, 0x0a, 0, 0, 1, 0x04, 0x00, 0x05, 1, 12, 0x0c, 0, 0, 0, 3, 0x19, 85];
        let n = b.len() as u16;
        b[2] = (n >> 8) as u8;
        b[3] = n as u8;
        b
    }

    #[test]
    fn bacnet_who_is_and_read_property_only() {
        assert_eq!(bacnet_ok(&who_is(), false), Ok(()));
        assert_eq!(bacnet_ok(&who_is(), true), Ok(()));
        assert_eq!(bacnet_ok(&read_prop(), false), Ok(()));
        assert!(bacnet_ok(&read_prop(), true).is_err(), "discovery sends Who-Is only");
        let mut write = read_prop();
        write[9] = 15; // WriteProperty
        assert!(bacnet_ok(&write, false).is_err());
        let mut reinit = read_prop();
        reinit[9] = 20; // ReinitializeDevice
        assert!(bacnet_ok(&reinit, false).is_err());
        let mut seg = read_prop();
        seg[6] = 0x08;
        assert!(bacnet_ok(&seg, false).is_err(), "segmented");
        let mut net = who_is();
        net[5] = 0x80;
        assert!(bacnet_ok(&net, false).is_err(), "network-layer message");
        let mut len = who_is();
        len[3] = 13;
        assert!(bacnet_ok(&len, false).is_err(), "BVLC length must match");
        let mut fwd = who_is();
        fwd[1] = 0x04;
        assert!(bacnet_ok(&fwd, false).is_err(), "no Forwarded-NPDU");
        let mut i_have = who_is();
        i_have[11] = 1; // unconfirmed service 1 = I-Have
        assert!(bacnet_ok(&i_have, false).is_err());
    }

    #[test]
    fn a_modbus_read_goes_through_and_a_write_never_leaves() {
        let srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = srv.local_addr().unwrap();
        let h = std::thread::spawn(move || {
            let (mut c, _) = srv.accept().unwrap();
            let mut req = [0u8; 12];
            c.read_exact(&mut req).unwrap();
            assert_eq!(req[7], 3, "only the read arrived");
            c.write_all(&[0, 1, 0, 0, 0, 7, 1, 3, 4, 0, 42, 0, 7]).unwrap();
            let mut more = [0u8; 1];
            c.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
            assert!(c.read(&mut more).map(|n| n == 0).unwrap_or(true), "nothing else was sent");
        });
        let live = Live::default();
        let id = live.open_at(Proto::Modbus, at).unwrap();
        assert!(live.send(id, &mb(6)).is_err(), "a write is refused before it leaves");
        live.send(id, &mb(3)).unwrap();
        let mut got = Vec::new();
        for _ in 0..20 {
            got.extend(live.recv(id, 200).unwrap());
            if got.len() >= 13 {
                break;
            }
        }
        assert_eq!(got, vec![0, 1, 0, 0, 0, 7, 1, 3, 4, 0, 42, 0, 7]);
        assert!(live.close(id));
        h.join().unwrap();
        assert!(live.send(id, &mb(3)).is_err(), "closed is closed");
    }

    #[test]
    fn bacnet_answers_come_from_the_device_only() {
        let dev = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = dev.local_addr().unwrap();
        let live = Live::default();
        let id = live.open_at(Proto::Bacnet, at).unwrap();
        live.send(id, &read_prop()).unwrap();
        let mut buf = [0u8; 64];
        let (n, from) = dev.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], &read_prop()[..]);
        dev.send_to(&[0x81, 0x0a, 0, 4], from).unwrap();
        assert_eq!(live.recv(id, 1000).unwrap(), vec![0x81, 0x0a, 0, 4]);
        assert!(live.recv(id, 50).unwrap().is_empty(), "nothing more: empty, not an error");
        live.close(id);
    }

    #[test]
    fn at_most_eight_connections() {
        let live = Live::default();
        let dev = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = dev.local_addr().unwrap();
        let ids: Vec<u32> = (0..MAX_SESSIONS).map(|_| live.open_at(Proto::Bacnet, at).unwrap()).collect();
        assert!(live.open_at(Proto::Bacnet, at).unwrap_err().contains("at most"));
        live.close(ids[0]);
        assert!(live.open_at(Proto::Bacnet, at).is_ok());
        assert_eq!(live.count(), MAX_SESSIONS);
        assert!(live.approved("203.0.113.9") == false);
        live.approve("203.0.113.9");
        assert!(live.approved(" 203.0.113.9 "));
    }
    // ---- 0.12 EC.19: per-device writes -------------------------------------------------------------------------------------------

    fn mb_write(fc: u8) -> Vec<u8> {
        match fc {
            5 => vec![0, 1, 0, 0, 0, 6, 1, 5, 0, 7, 0xff, 0],
            6 => vec![0, 1, 0, 0, 0, 6, 1, 6, 0, 9, 0x12, 0x34],
            15 => vec![0, 1, 0, 0, 0, 9, 1, 15, 0, 0, 0, 10, 2, 0xff, 0x03],
            16 => vec![0, 1, 0, 0, 0, 11, 1, 16, 0, 0, 0, 2, 4, 0, 1, 0, 2],
            _ => unreachable!(),
        }
    }

    #[test]
    fn modbus_writes_are_told_apart_and_checked() {
        for fc in [1u8, 2, 3, 4] {
            assert_eq!(modbus_check(&mb(fc)), Ok(None));
        }
        assert_eq!(modbus_check(&mb_write(5)).unwrap().unwrap(), "Modbus write coil 7 = on");
        assert_eq!(modbus_check(&mb_write(6)).unwrap().unwrap(), "Modbus write register 9 = 4660");
        assert_eq!(modbus_check(&mb_write(15)).unwrap().unwrap(), "Modbus write 10 coil(s) from 0");
        assert_eq!(modbus_check(&mb_write(16)).unwrap().unwrap(), "Modbus write 2 register(s) from 0");
        // the read-only gate still refuses every one of them
        for fc in [5u8, 6, 15, 16] {
            assert!(modbus_ok(&mb_write(fc)).is_err() && gate(Proto::Modbus, &mb_write(fc), false).is_err(), "read-only gate: {fc}");
        }
        let mut c = mb_write(5);
        c[10] = 0x12;
        assert!(modbus_check(&c).is_err(), "a coil is 0xff00 or 0x0000");
        let mut n = mb_write(15);
        n[12] = 3;
        assert!(modbus_check(&n).is_err(), "byte count must be ceil(quantity / 8)");
        let mut r = mb_write(16);
        r[12] = 6;
        assert!(modbus_check(&r).is_err(), "byte count must be 2 x quantity");
        assert!(modbus_check(&mb_write(16)[..15]).is_err(), "cut-off");
        for fc in [8u8, 22, 23, 43, 20, 21, 24] {
            assert!(modbus_check(&mb(fc)).is_err(), "function {fc} is refused for every device");
        }
        let mut two = mb_write(5);
        two.extend(mb_write(5));
        assert!(modbus_check(&two).is_err(), "one frame per send, also for writes");
    }

    #[test]
    fn the_device_list_round_trips_and_is_clean() {
        assert_eq!(device_key("192.168.1.20", 502).unwrap(), "192.168.1.20:502");
        assert_eq!(device_key(" PLC1.local ", 4840).unwrap(), "plc1.local:4840");
        assert_eq!(device_key("[FE80::1]", 502).unwrap(), "[fe80::1]:502");
        assert!(device_key("192.168.1.20", 0).is_err() && device_key("a b", 502).is_err());
        assert!(clean_name("  ").is_err() && clean_name(&"x".repeat(61)).is_err());
        assert_eq!(clean_name(" Press 3\n\t").unwrap(), "Press 3");
        let w = vec![Writer { name: "Press 3".into(), host: "192.168.1.20".into(), port: 502 }, Writer { name: "Mill, east".into(), host: "plc2.local".into(), port: 4840 }];
        assert_eq!(parse_writers(&format_writers(&w)), w);
        assert_eq!(parse_writers("junk\n192.168.1.5\t0\tzero\n\t502\tno host\n192.168.1.5\t502\tOk\n192.168.1.5\t502\tdup\n").len(), 1, "bad lines and duplicates are dropped");
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(iso_utc(1_782_345_600 + 3661), "2026-06-25T01:01:01Z");
    }

    fn tmp_store(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("cc-live-net-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d.join("live-writers.txt")
    }

    #[test]
    fn writes_are_off_by_default_and_per_named_device() {
        let (a, b) = (TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind("127.0.0.1:0").unwrap());
        let (at_a, at_b) = (a.local_addr().unwrap(), b.local_addr().unwrap());
        let store = tmp_store("perdev");
        let live = Live::default();
        live.set_store(store.clone());
        let (ka, kb) = (device_key("127.0.0.1", at_a.port()).unwrap(), device_key("127.0.0.1", at_b.port()).unwrap());
        let ia = live.open_for(Proto::Modbus, at_a, &ka).unwrap();
        let ib = live.open_for(Proto::Modbus, at_b, &kb).unwrap();
        let iu = live.open_at(Proto::Modbus, at_a).unwrap();
        // 1. nothing is named: every write is refused, and says which setting
        for id in [ia, ib, iu] {
            let e = live.send(id, &mb_write(5)).unwrap_err();
            assert!(e.starts_with("writes_off:") && e.contains("Device writes") && e.contains("Allow writes"), "{e}");
        }
        assert!(live.send(ia, &mb(3)).is_ok(), "reads are not touched");
        // 2. name device A: only A writes (and the connection that was open before the name)
        let w = live.allow_writes("  Press 3 ", "127.0.0.1", at_a.port()).unwrap();
        assert_eq!((w.name.as_str(), w.port), ("Press 3", at_a.port()));
        assert!(live.send(ia, &mb_write(5)).is_ok(), "A: open before the grant, allowed after it");
        assert!(live.send(ia, &mb_write(16)).is_ok());
        assert!(live.send(ib, &mb_write(5)).is_err(), "B: another device, another port: still off");
        assert!(live.send(iu, &mb_write(5)).is_err(), "a connection with no device name never writes");
        assert!(live.send(ia, &mb(8)).is_err(), "function 8 is never sent, even to A");
        assert!(live.send(ia, &mb_write(15)[..13]).is_err(), "a cut-off write never leaves");
        // 3. what A's socket received: the read, the two writes, nothing else
        let (mut c, _) = a.accept().unwrap();
        c.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let mut got = Vec::new();
        let _ = c.read_to_end(&mut got);
        let want: Vec<u8> = [mb(3), mb_write(5), mb_write(16)].concat();
        assert_eq!(got, want);
        // 4. the list is kept, and reading it back names the same device
        let again = Live::default();
        again.set_store(store.clone());
        assert_eq!(again.writers(), vec![w.clone()]);
        assert!(again.may_write(&ka) && !again.may_write(&kb) && !again.may_write(""));
        // 5. turning it off acts on the next send, on the open connection
        assert!(live.deny_writes("127.0.0.1", at_a.port()));
        assert!(!live.deny_writes("127.0.0.1", at_a.port()), "already off");
        assert!(live.send(ia, &mb_write(5)).unwrap_err().starts_with("writes_off:"));
        assert!(live.writers().is_empty());
        assert!(Live::default().writers().is_empty(), "off by default in a new Studio");
        // 6. an address that is not a device cannot be named
        assert!(live.allow_writes("x", "0.0.0.0", 502).is_err() && live.allow_writes("x", "224.0.0.1", 502).is_err() && live.allow_writes("", "127.0.0.1", 502).is_err());
        std::fs::remove_dir_all(store.parent().unwrap()).ok();
    }

    #[test]
    fn every_write_is_logged() {
        let a = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = a.local_addr().unwrap();
        let store = tmp_store("log");
        let live = Live::default();
        live.set_store(store.clone());
        let k = device_key("127.0.0.1", at.port()).unwrap();
        let id = live.open_for(Proto::Modbus, at, &k).unwrap();
        let _ = live.send(id, &mb_write(6)); // refused: off
        live.allow_writes("Press 3", "127.0.0.1", at.port()).unwrap();
        live.send(id, &mb_write(6)).unwrap(); // sent
        let _ = live.send(id, &mb(43)); // refused for every device
        live.send(id, &mb(3)).unwrap(); // a read: not a write, not logged
        let log = live.write_log(50);
        let out: Vec<&str> = log.iter().map(|r| r.outcome.as_str()).collect();
        assert_eq!(out.len(), 4, "{out:?}");
        assert!(out[0].starts_with("refused: writes are off") && out[1] == "allowed by the person" && out[2] == "sent" && out[3].starts_with("refused for every device"), "{out:?}");
        assert_eq!(log[0].what, "Modbus write register 9 = 4660");
        assert!(log.iter().all(|r| r.device == k && r.at.ends_with('Z') && r.at.len() == 20));
        let file = std::fs::read_to_string(store.with_file_name("live-writes.log")).unwrap();
        assert_eq!(file.lines().count(), 4, "the file keeps the same lines");
        assert!(file.lines().nth(2).unwrap().contains("\tModbus TCP\tModbus write register 9 = 4660\tsent"));
        live.deny_writes("127.0.0.1", at.port());
        assert_eq!(live.write_log(50).last().unwrap().what, "writes turned off");
        std::fs::remove_dir_all(store.parent().unwrap()).ok();
    }

    // ---- OPC UA binary: worked from Part 6 (7.1.2 header, 7.1.3 Hello, 6.7.2 OpenSecureChannel, 6.7.3 MSG) ---------------------------

    fn ua_msg(kind: &[u8; 3], body: &[u8]) -> Vec<u8> {
        let mut m = kind.to_vec();
        m.push(b'F');
        m.extend(((body.len() + 8) as u32).to_le_bytes());
        m.extend(body);
        m
    }
    fn ua_hello(url: &str) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [0u32, 65536, 65536, 0, 0] {
            b.extend(v.to_le_bytes());
        }
        b.extend((url.len() as u32).to_le_bytes());
        b.extend(url.as_bytes());
        ua_msg(b"HEL", &b)
    }
    fn ua_opn(policy: &[u8], cert: bool) -> Vec<u8> {
        let mut b = 0u32.to_le_bytes().to_vec();
        b.extend((policy.len() as u32).to_le_bytes());
        b.extend(policy);
        b.extend(if cert { vec![2, 0, 0, 0, 1, 2] } else { vec![0xff; 4] });
        b.extend([0xff; 4]);
        b.extend([1, 0, 0, 0, 1, 0, 0, 0]); // sequence number 1, request id 1
        b.extend([1, 0, 0xbe, 0x01]); // four-byte node id ns 0, 446
        b.extend([0u8; 12]);
        ua_msg(b"OPN", &b)
    }
    /// MSG with a given request type id; for Write, a RequestHeader (null auth token, no audit id, no additional header) and `n` values.
    fn ua_svc(id: u16, n: i32) -> Vec<u8> {
        let mut b = vec![7, 0, 0, 0, 3, 0, 0, 0, 5, 0, 0, 0, 2, 0, 0, 0]; // channel 7, token 3, seq 5, request 2
        b.extend([1, 0, (id & 255) as u8, (id >> 8) as u8]);
        b.extend([0, 0]); // authenticationToken: two-byte node id 0
        b.extend([0u8; 8]); // timestamp
        b.extend([1, 0, 0, 0]); // requestHandle
        b.extend([0u8; 4]); // returnDiagnostics
        b.extend([0xff; 4]); // auditEntryId null
        b.extend([0u8; 4]); // timeoutHint
        b.extend([0, 0, 0]); // additionalHeader: node id 0, no body
        b.extend(n.to_le_bytes());
        ua_msg(b"MSG", &b)
    }

    #[test]
    fn opcua_reads_pass_and_a_write_is_told_apart() {
        assert_eq!(opcua_check(&ua_hello("opc.tcp://192.168.1.20:4840")), Ok(None));
        assert_eq!(opcua_check(&ua_opn(OPCUA_POLICY_NONE, false)), Ok(None));
        for id in [422u16, 428, 461, 467, 473, 527, 533, 554, 631] {
            assert_eq!(opcua_check(&ua_svc(id, 1)), Ok(None), "service {id}");
        }
        assert_eq!(opcua_check(&ua_svc(673, 3)).unwrap().unwrap(), "OPC UA Write of 3 value(s)");
        // never, for any device: Call 712, AddNodes 488, DeleteNodes 500, HistoryUpdate 700, CreateSubscription 787, Publish 826, a made-up id
        for id in [712u16, 488, 494, 500, 506, 700, 787, 826, 9999] {
            assert!(opcua_check(&ua_svc(id, 1)).is_err(), "service {id} refused");
        }
        // the read-only gate refuses Write
        assert!(gate(Proto::Opcua, &ua_svc(673, 1), false).is_err() && gate(Proto::Opcua, &ua_svc(631, 1), false).is_ok());
    }

    #[test]
    fn opcua_only_security_none_and_whole_messages() {
        assert!(opcua_check(&ua_opn(b"http://opcfoundation.org/UA/SecurityPolicy#Basic256Sha256", false)).unwrap_err().contains("SecurityPolicy None"));
        assert!(opcua_check(&ua_opn(OPCUA_POLICY_NONE, true)).is_err(), "certificates: not sent");
        let mut chunk = ua_svc(631, 1);
        chunk[3] = b'C';
        assert!(opcua_check(&chunk).is_err(), "an intermediate chunk");
        let mut size = ua_svc(631, 1);
        size[4] += 1;
        assert!(opcua_check(&size).is_err(), "size field");
        let mut two = ua_svc(631, 1);
        two.extend(ua_svc(673, 1));
        assert!(opcua_check(&two).is_err(), "two messages in one send: a Write hidden behind a Read");
        assert!(opcua_check(&ua_svc(631, 1)[..20]).is_err());
        assert!(opcua_check(b"ERR\x46\x08\0\0\0").is_err() && opcua_check(b"ACK\x46\x08\0\0\0").is_err(), "a client never sends ERR or ACK");
        // a string node id for the service type is not one of ours
        let mut s = ua_svc(631, 1);
        s[24] = 3;
        assert!(opcua_check(&s).is_err());
        assert_eq!(Proto::parse("opcua"), Some(Proto::Opcua));
        assert_eq!(Proto::Opcua.default_port(), 4840);
    }

    #[test]
    fn an_opcua_write_needs_a_named_device() {
        let a = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = a.local_addr().unwrap();
        let live = Live::default();
        let k = device_key("127.0.0.1", at.port()).unwrap();
        let id = live.open_for(Proto::Opcua, at, &k).unwrap();
        live.send(id, &ua_hello("opc.tcp://127.0.0.1")).unwrap();
        live.send(id, &ua_svc(631, 1)).unwrap();
        assert!(live.send(id, &ua_svc(673, 2)).unwrap_err().starts_with("writes_off:"));
        assert!(live.send(id, &ua_svc(712, 1)).is_err());
        live.allow_writes("Line PLC", "127.0.0.1", at.port()).unwrap();
        live.send(id, &ua_svc(673, 2)).unwrap();
        assert!(live.send(id, &ua_svc(712, 1)).is_err(), "Call stays refused on a named device");
        let (mut c, _) = a.accept().unwrap();
        c.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let mut got = Vec::new();
        let _ = c.read_to_end(&mut got);
        assert_eq!(got, [ua_hello("opc.tcp://127.0.0.1"), ua_svc(631, 1), ua_svc(673, 2)].concat());
        let w: Vec<String> = live.write_log(20).into_iter().map(|r| format!("{}|{}", r.what, r.outcome)).collect();
        assert!(w.iter().any(|x| x == "OPC UA Write of 2 value(s)|sent") && w.iter().any(|x| x.starts_with("OPC UA Write of 2 value(s)|refused: writes are off")), "{w:?}");
    }
    /// With CC_FRAMES=<file> (written by the site's `CC_EMIT_FRAMES=<file> node bin/test-robotcell3.mjs`): the bytes the page's real OPC UA and Modbus
    /// clients send go through this gate, and it says what the client expects. Skipped without the file.
    #[test]
    fn the_gate_agrees_with_the_pages_own_clients() {
        let Ok(path) = std::env::var("CC_FRAMES") else { return };
        let text = std::fs::read_to_string(path).unwrap();
        let mut n = 0;
        for line in text.lines() {
            let (name, hex) = line.split_once(' ').unwrap();
            let bytes: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect();
            let p = if name.starts_with("mb_") { Proto::Modbus } else { Proto::Opcua };
            let got = classify(p, &bytes, false);
            if name == "write_client" {
                assert!(got.clone().unwrap().unwrap().starts_with("OPC UA Write of 3 value(s)"), "{name}: {got:?}");
            } else if name.starts_with("mb_w") {
                assert!(matches!(got, Ok(Some(_))), "{name}: {got:?}");
            } else {
                assert_eq!(got, Ok(None), "{name}");
            }
            n += 1;
        }
        assert!(n >= 15, "all the frames were read");
    }
}
