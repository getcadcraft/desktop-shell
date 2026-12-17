// SPDX-License-Identifier: Apache-2.0
//! Add-ons over TeamWork (FX.1331; docs/LIVE-PROTOCOL.md § 4.9): the limits, the host's switch and the small table a session
//! keeps for each add-on. The server never reads what an add-on sends; it only bounds it. Nothing here is saved in the file.

use super::msg::{get, get_str, get_u64, map};
use rmpv::Value;
use std::collections::{BTreeMap, HashMap};

/// One message or one stored value, encoded.
pub const MSG_MAX: usize = 8 * 1024;
/// All of one person's shared state (`presence.ad`); the client holds each add-on to 2 KB.
pub const AD_MAX: usize = 4 * 1024 + 256;
const PER_SEC: f64 = 30.0;
const BURST: f64 = 60.0;
const TABLES_MAX: usize = 16;
const KEYS_MAX: usize = 200;
const TABLE_MAX: usize = 256 * 1024;

#[derive(Default)]
struct Table {
    v: String,
    rev: u64,
    bytes: usize,
    keys: BTreeMap<String, (Value, u64, usize)>,
}

pub struct Addons {
    pub on: bool,
    tables: BTreeMap<String, Table>,
    /// (client, add-on) → tokens left, when last filled.
    rate: HashMap<(u32, String), (f64, u64)>,
}

impl Default for Addons {
    fn default() -> Self {
        Addons { on: true, tables: BTreeMap::new(), rate: HashMap::new() }
    }
}

fn size(v: &Value) -> usize {
    let mut out = Vec::new();
    match rmpv::encode::write_value(&mut out, v) {
        Ok(()) => out.len(),
        Err(_) => usize::MAX,
    }
}

fn name(b: &Value, key: &str) -> Option<String> {
    get_str(b, key).filter(|s| !s.is_empty() && s.len() <= 64).map(String::from)
}

impl Addons {
    /// The id and version of a request that may go ahead, else the reason it is refused.
    fn admit(&mut self, c: u32, may: bool, b: &Value, now: u64) -> Result<(String, String), &'static str> {
        let (Some(id), Some(v)) = (name(b, "id"), name(b, "v")) else { return Err("bad") };
        if !self.on {
            return Err("off");
        }
        if !may {
            return Err("role");
        }
        if self.rate.len() > 4096 {
            self.rate.clear();
        }
        let (tokens, at) = self.rate.entry((c, id.clone())).or_insert((BURST, now));
        *tokens = (*tokens + now.saturating_sub(*at) as f64 * PER_SEC / 1000.0).min(BURST);
        *at = now;
        if *tokens < 1.0 {
            return Err("rate");
        }
        *tokens -= 1.0;
        Ok((id, v))
    }

    /// `addon`: → (who it is for: 0 = everyone, the body to deliver).
    pub fn message(&mut self, c: u32, may: bool, b: &Value, now: u64) -> Result<(u32, Value), &'static str> {
        let (id, v) = self.admit(c, may, b, now)?;
        let d = get(b, "d").cloned().unwrap_or(Value::Nil);
        if size(&d) > MSG_MAX {
            return Err("size");
        }
        let to = get_u64(b, "to").unwrap_or(0).min(u32::MAX as u64) as u32;
        let mut out = vec![("c", c.into()), ("id", id.into()), ("v", v.into()), ("d", d)];
        if to != 0 {
            out.push(("to", to.into()));
        }
        Ok((to, map(out)))
    }

    /// `addon-set`: write (or with `val` nil, remove) one key; `rev` = the revision the writer read (0 = it was not there).
    pub fn set(&mut self, c: u32, may: bool, b: &Value, now: u64) -> Result<Value, &'static str> {
        let (id, v) = self.admit(c, may, b, now)?;
        let Some(k) = name(b, "k") else { return Err("bad") };
        let val = get(b, "val").cloned().unwrap_or(Value::Nil);
        let len = if val.is_nil() { 0 } else { size(&val) };
        if len > MSG_MAX {
            return Err("size");
        }
        if !self.tables.contains_key(&id) && self.tables.len() >= TABLES_MAX {
            return Err("full");
        }
        let t = self.tables.entry(id.clone()).or_default();
        if t.v != v {
            if !t.keys.is_empty() {
                return Err("version");
            }
            t.v = v.clone();
        }
        let (old_rev, old_len) = t.keys.get(&k).map(|x| (x.1, x.2)).unwrap_or((0, 0));
        if get_u64(b, "rev").is_some_and(|r| r != old_rev) {
            return Err("rev");
        }
        if !val.is_nil() && ((old_rev == 0 && t.keys.len() >= KEYS_MAX) || t.bytes - old_len + len > TABLE_MAX) {
            return Err("full");
        }
        t.rev += 1;
        t.bytes = t.bytes - old_len + len;
        if val.is_nil() {
            t.keys.remove(&k);
        } else {
            t.keys.insert(k.clone(), (val.clone(), t.rev, len));
        }
        Ok(map(vec![("c", c.into()), ("id", id.into()), ("v", v.into()), ("k", k.into()), ("val", val), ("rev", t.rev.into())]))
    }

    /// `welcome.addons`: the switch and everything kept so far.
    pub fn welcome(&self) -> Value {
        let data = self
            .tables
            .iter()
            .map(|(id, t)| {
                let keys = t.keys.iter().map(|(k, (val, rev, _))| (Value::from(k.as_str()), Value::Array(vec![val.clone(), (*rev).into()]))).collect();
                (Value::from(id.as_str()), map(vec![("v", t.v.as_str().into()), ("keys", Value::Map(keys))]))
            })
            .collect();
        map(vec![("on", self.on.into()), ("data", Value::Map(data))])
    }

    /// A presence record as it may be passed on: without `ad` when add-ons are off or it is too big.
    pub fn presence(&self, p: Value) -> Value {
        match p {
            Value::Map(m) => Value::Map(m.into_iter().filter(|(k, v)| k.as_str() != Some("ad") || (self.on && size(v) <= AD_MAX)).collect()),
            other => other,
        }
    }
}
