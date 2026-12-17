// SPDX-License-Identifier: Apache-2.0
// bridge.test.mjs — bridge/bridge.js against a stand-in for the shell's invoke, and the site's host.js on top of it
// (the contract in host.js's header). No webview needed:  node test/bridge.test.mjs
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';

const HERE = path.dirname(new URL(import.meta.url).pathname);
// host.js: CADCRAFT_HOST_JS (any copy, e.g. an edition's), else the one in CADCRAFT_SITE; neither = its checks skip.
const HOST = process.env.CADCRAFT_HOST_JS
  || (process.env.CADCRAFT_SITE ? path.join(process.env.CADCRAFT_SITE, 'public_html/assets/js/host.js') : '');
let pass = 0, fail = 0;
const ok = (c, what, extra = '') => { if (c) { pass++; console.log(`  ✓ ${what}`); } else { fail++; console.log(`  ✗ ${what} ${extra}`); } };

// A stand-in shell: a tiny file system and the commands bridge.js calls.
const disk = new Map([['/home/me/a.dwg', new Uint8Array([1, 2, 3])]]);
const granted = new Set(['/home/me/a.dwg']);
const calls = [];
let answer = null;
const invoke = async (cmd, args, opts) => {
  calls.push({ cmd, args, opts });
  const need = (p) => { if (!granted.has(p)) throw 'not_allowed: the app can reach only files you opened or saved, or folders you chose'; };
  switch (cmd) {
    case 'cc_open_dialog': if (answer) answer.forEach((p) => granted.add(p)); return answer;
    case 'cc_save_dialog': if (answer) granted.add(answer[0]); return answer && answer[0];
    case 'cc_open_folder_dialog': return answer && answer[0];
    case 'cc_read_file': need(args.path); if (!disk.has(args.path)) throw 'not_found: gone'; return disk.get(args.path).buffer.slice(0);
    case 'cc_write_file': { const p = decodeURIComponent(opts.headers['x-cc-path']); need(p); disk.set(p, new Uint8Array(args)); return null; }
    case 'cc_stat': need(args.path); return disk.has(args.path) ? { size: disk.get(args.path).length, mtime: 1700000000000 } : null;
    case 'cc_list_dir': need(args.path); return [];
    case 'cc_launch_files': return ['/home/me/a.dwg'];
    case 'cc_info': return { shell: '0.4.0', app: 'cadcraft', platform: 'windows' };
    case 'cc_set_fullscreen': return null;
    case 'cc_account_status': return { state: 'signed_out' };
    case 'cc_cloud_request': {
      const head = new TextEncoder().encode(JSON.stringify({ 'content-type': 'application/json' }));
      const body = new TextEncoder().encode(JSON.stringify({ data: { path: opts.headers['x-cc-path'], method: opts.headers['x-cc-method'], n: args.length } }));
      const out = new Uint8Array(6 + head.length + body.length);
      new DataView(out.buffer).setUint16(0, 200); new DataView(out.buffer).setUint32(2, head.length);
      out.set(head, 6); out.set(body, 6 + head.length);
      return out.buffer;
    }
    case 'cc_machine_request': {
      const head = new TextEncoder().encode(JSON.stringify({ 'content-type': 'application/json' }));
      const body = new TextEncoder().encode(JSON.stringify({ n: args.length, url: opts.headers['x-cc-url'], machine: opts.headers['x-cc-machine'], headers: JSON.parse(opts.headers['x-cc-headers']) }));
      const out = new Uint8Array(6 + head.length + body.length);
      new DataView(out.buffer).setUint16(0, 201); new DataView(out.buffer).setUint32(2, head.length);
      out.set(head, 6); out.set(body, 6 + head.length);
      return out.buffer;
    }
    case 'cc_machine_key_set': case 'cc_machine_key_forget': return null;
    case 'cc_plc_start': return { port: args.port || 5020 };
    case 'cc_plc_poll': return [{ id: 3, bytes: [0, 1, 0, 0, 0, 6, 1, 1, 0, 0, 0, 1] }];
    case 'cc_plc_respond': case 'cc_plc_stop': case 'cc_plc_connect': case 'cc_plc_disconnect': return null;
    case 'cc_plc_exchange': return [args.bytes[0], args.bytes[1], 0, 0, 0, 4, 1, 1, 1, 0];
    case 'cc_engine_list': return [{ id: 'unreal', name: 'Unreal Engine', kind: 'link', found: false }];
    case 'cc_engine_open_list': return [{ id: 'usdview', found: false }, { id: 'system', found: true }];
    case 'cc_engine_addon_find': return { found: true, program: 'node', allowed: true, fetchAllowed: false };
    case 'cc_engine_addon_start': return 7;
    case 'cc_engine_open': return '/home/me/Documents/CadCraft hand-off/scene';
    case 'cc_ask_key_has': return args.name === 'anthropic-main';
    case 'cc_ask_key_set': case 'cc_ask_key_delete': return null;
    case 'cc_ask_call': return { status: 200, json: { echo: args }, error: null };
    case 'cc_machine_key_has': return args.id === 'ender-3';
    case 'cc_printers_list': return { accepts: 'pdf', printers: [{ name: 'Office', default: true, papers: ['A4'] }] };
    case 'cc_print': return 'request id 7 (1 file)';
    case 'cc_open_url': return null;
    default: throw `unknown command ${cmd}`;
  }
};

const listeners = {};
const opened = [];
const window = { __TAURI_INTERNALS__: { invoke }, open: (u) => { opened.push(u); return { opened: u }; } };
window.top = window;
// Every listener is kept (the bridge adds two click listeners on computers: links out and the FX.311 download hook).
const document = { addEventListener: (t, f) => { (listeners[t] = listeners[t] || []).push(f); }, fullscreenElement: null };
const fire = (t, ev) => (listeners[t] || []).forEach((f) => f(ev));
const location = { href: 'cadcraft://localhost/index.html', origin: 'cadcraft://localhost' };   // macOS's origin for our pages
// A stand-in anchor element: the FX.311 hook patches HTMLAnchorElement.prototype.click for detached anchors.
const anchorClicks = [];
class HTMLAnchorElement {
  constructor(attrs = {}) { this.attrs = attrs; this.href = attrs.href || ''; this.isConnected = false; }
  hasAttribute(k) { return k in this.attrs; }
  getAttribute(k) { return k in this.attrs ? this.attrs[k] : null; }
  click() { anchorClicks.push(this.href); }
}
const ctx = vm.createContext({ window, document, location, URL, Blob, HTMLAnchorElement, setTimeout, Promise, Uint8Array, ArrayBuffer, DataView, Error, TypeError, Object, Array, String, JSON, encodeURIComponent, TextEncoder, TextDecoder });
vm.runInContext(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8'), ctx);
const d = window.cadcraftDesktop;

console.log('bridge.js');
ok(d.printers && typeof d.printers.list === 'function' && typeof d.printers.print === 'function', 'printers: list and print (0.7 D7.20)');
{
  const l = await d.printers.list();
  ok(l.accepts === 'pdf' && l.printers[0].name === 'Office', 'printers.list gives what to send and the printers');
  await d.printers.print(new Uint8Array([37, 80, 68, 70]), { printer: 'Office', copies: 500, paper: 'A4', landscape: 1, title: 'Plan' });
  const c = calls.filter((x) => x.cmd === 'cc_print').pop();
  const job = JSON.parse(decodeURIComponent(c.opts.headers['x-cc-print']));
  ok(job.printer === 'Office' && job.copies === 99 && job.paper === 'A4' && job.landscape === true && job.title === 'Plan', 'printers.print sends the job as a header, copies held to 1–99', JSON.stringify(job));
  ok(c.args instanceof Uint8Array && c.args.length === 4, 'and the bytes as the body');
  ok(/mobile\) \{[\s\S]*delete bridge\.printers/.test(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8')), 'tablets have no printers (the bridge removes it)');
}
ok(d && d.version === 1 && Object.isFrozen(d), 'window.cadcraftDesktop v1, frozen');
ok(typeof d.openFolderDialog === 'function' && typeof d.listDir === 'function', 'folder bridge present (W2.15)');
vm.runInContext(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8'), ctx);
ok(window.cadcraftDesktop === d, 'running twice keeps the first bridge');

{
  // Links out on computers (owner 2026-11-01: What's new links did nothing on macOS): the page asks the shell.
  const n = () => calls.filter((c) => c.cmd === 'cc_open_url').length;
  const a = (href, extra = {}) => ({ getAttribute: (k) => (k === 'href' ? href : null), hasAttribute: (k) => k in extra });
  const click = (el) => { const ev = { defaultPrevented: false, target: { closest: (sel) => (sel === 'a[download]' ? (el.hasAttribute('download') ? el : null) : el) }, preventDefault: () => { ev.defaultPrevented = true; } }; fire('click', ev); return ev.defaultPrevented; };
  const before = n();
  ok(Array.isArray(listeners.click) && click(a('https://getcadcraft.com/news/studio-08')) && calls.filter((c) => c.cmd === 'cc_open_url').pop().args.url === 'https://getcadcraft.com/news/studio-08',
     'a link out (What\'s new) → cc_open_url, the click is stopped');
  ok(!click(a('apps/cadcraft/index.html')) && !click(a('cadcraft://localhost/x.html')) && !click(a('javascript:alert(1)')) && !click(a('https://x.example/f.zip', { download: '' })) && n() === before + 1,
     'our own pages, javascript: and downloads are left alone');
  ok(window.open('https://getcadcraft.com/tutorials') === null && n() === before + 2, 'window.open of a link out → the browser, no window');
  ok(window.open('about:blank', 'panels', 'width=400')?.opened === 'about:blank' && opened.length === 1, 'window.open of our own pages still opens (the panels window)');
}

{
  // 0.10 FX.311 (suggestion #1827): `<a download>` of the page's own data on computers goes to the page's save dialog,
  // never down the web view's download path (lib.rs on_download froze the window on Linux under Wayland).
  const saves = () => calls.filter((c) => c.cmd === 'cc_save_dialog');
  const settle = () => new Promise((r) => setTimeout(r, 30));
  const pdf = new Uint8Array([0x25, 0x50, 0x44, 0x46, 0x2d]);   // %PDF-
  const url = vm.runInContext('(bytes) => URL.createObjectURL(new Blob([bytes], { type: "application/pdf" }))', ctx)(pdf);
  ok(/^blob:/.test(url), 'a blob: URL made in the page (the bridge remembers the Blob behind it)', url);
  // 1. The in-document click (an anchor in the page) is taken by the capture listener.
  const n0 = saves().length;
  answer = ['/home/me/Plan.pdf'];
  const el = new HTMLAnchorElement({ href: url, download: 'Plan.pdf' });
  el.isConnected = true;
  const ev = { defaultPrevented: false, target: { closest: (sel) => (sel === 'a[download]' || sel === 'a[href]' ? el : null) }, preventDefault: () => { ev.defaultPrevented = true; } };
  fire('click', ev);
  await settle();
  const s1 = saves().pop();
  ok(ev.defaultPrevented && saves().length === n0 + 1 && s1.args.opts.defaultPath === 'Plan.pdf', 'a click on <a download href=blob:> → cc_save_dialog with the file name, the click is stopped', JSON.stringify(s1 && s1.args));
  ok(disk.has('/home/me/Plan.pdf') && disk.get('/home/me/Plan.pdf').length === 5 && disk.get('/home/me/Plan.pdf')[0] === 0x25, 'the blob\'s bytes are written where the person chose (cc_write_file)');
  // 2. The programmatic click() of a detached anchor (append, click, remove) is taken by the prototype patch.
  answer = ['/home/me/Plan-2.pdf'];
  const det = new HTMLAnchorElement({ href: url, download: 'Plan-2.pdf' });
  det.click();
  await settle();
  ok(saves().length === n0 + 2 && disk.has('/home/me/Plan-2.pdf') && anchorClicks.length === 0, 'a detached anchor\'s click() → the save dialog too, the web view never sees a download');
  // 3. Cancelled: nothing written. A plain link's click() still reaches the element.
  answer = null;
  new HTMLAnchorElement({ href: url, download: 'Plan-3.pdf' }).click();
  await settle();
  ok(saves().length === n0 + 3 && !disk.has('/home/me/Plan-3.pdf'), 'cancelling the dialog writes nothing');
  new HTMLAnchorElement({ href: 'https://getcadcraft.com/x.pdf', download: 'x.pdf' }).click();
  ok(anchorClicks.length === 1 && saves().length === n0 + 3, 'an http(s) download is not the page\'s own data: left to the web view and lib.rs');
  ok(/saveDownloads\(bridge\)/.test(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8')), 'the hook is installed on computers (not only the tablet bridge)');
}

const bytes = await d.readFile('/home/me/a.dwg');
ok(bytes instanceof Uint8Array && bytes.length === 3, 'readFile → Uint8Array');
await d.writeFile('/home/me/a.dwg', new Uint8Array([9, 9]));
const w = calls.filter((c) => c.cmd === 'cc_write_file').pop();   // the newest: the FX.311 block above wrote files too
ok(w.args instanceof Uint8Array && w.opts.headers['x-cc-path'] === encodeURIComponent('/home/me/a.dwg'), 'writeFile sends raw bytes + the path header');
ok(disk.get('/home/me/a.dwg').length === 2, 'writeFile wrote');
await d.writeFile('/home/me/a.dwg', new Uint8Array([1, 2, 3, 4]).subarray(1, 3));
ok(disk.get('/home/me/a.dwg').join() === '2,3', 'a typed-array view writes only its own bytes');
let e = null;
try { await d.readFile('/etc/passwd'); } catch (x) { e = x; }
ok(e instanceof Error && e.code === 'not_allowed', 'refusals reject with an Error, code not_allowed');
try { await d.writeFile('/home/me/a.dwg', 'text'); e = null; } catch (x) { e = x; }
ok(e instanceof TypeError, 'writeFile refuses a non-byte value');

let got = null;
window.__ccDesktopOpen(['/home/me/b.dwg']);
d.onOpenFiles((p) => { got = p; });
ok(got && got[0] === '/home/me/b.dwg', 'files opened before onOpenFiles are delivered once a listener exists');
window.__ccDesktopOpen(['/home/me/c.dwg']);
ok(got[0] === '/home/me/c.dwg', 'and later ones go straight to it');

ok(Object.isFrozen(d.account) && typeof d.account.signIn === 'function' && typeof d.cloud.request === 'function', 'account + cloud present (C.2), frozen');
ok((await d.account.status()).state === 'signed_out', 'account.status()');
const cr = await d.cloud.request({ method: 'post', path: '/api/v1/sync/save?drawing=x&base=1', body: new Uint8Array([1, 2, 3]) });
ok(cr.status === 200 && cr.headers['content-type'] === 'application/json' && cr.json().data.n === 3 && cr.json().data.method === 'POST',
  'cloud.request sends bytes and decodes status, headers and body');
// 0.8 EG.40: the bridge's machines API (the shell fills in the key; the page only names the machine)
{
  const mr = await d.machines.request({ method: 'put', url: 'http://192.168.1.40/api/v1/files/usb/a.gcode', machine: 'ender-3', headers: { 'X-Api-Key': '{{key}}' }, body: new Uint8Array([1, 2, 3, 4]) });
  const echo = JSON.parse(new TextDecoder().decode(mr.body));
  ok(Object.isFrozen(d.machines) && mr.status === 201 && mr.headers['content-type'] === 'application/json' && echo.n === 4 && echo.machine === 'ender-3' && echo.headers['X-Api-Key'] === '{{key}}', 'machines.request sends the step and decodes status, headers, body (the key placeholder goes through untouched)');
  ok(calls.filter((c) => c.cmd === 'cc_machine_request').pop().opts.headers['x-cc-method'] === 'PUT', 'the method is upper-cased');
  ok((await d.machines.keyHas('ender-3')) === true && (await d.machines.keyHas('other-1')) === false && (await d.machines.keySet('ender-3', 'k')) === null, 'keySet / keyHas / keyForget reach the shell; there is no way to read a key back');
  ok(!('keyGet' in d.machines) && !('key' in d.machines), 'no getter for keys');
}
// 0.8 RE.3/RE.6: outside programs (engines.rs). Blender is GPL and is not in the shipped table (rule 43), so the shell never lists it.
{
  ok(Object.isFrozen(d.engines) && typeof d.engines.start === 'function' && typeof d.engines.openList === 'function' && typeof d.engines.addonStart === 'function', 'engines API present and frozen');
  const l = await d.engines.list();
  ok(l.every((e) => e.id !== 'blender') && (await d.engines.openList()).every((e) => e.id !== 'blender'), 'no Blender row from the shell');
  const folder = await d.engines.open('system', new Uint8Array([1, 2]), { kind: 'glb', name: 'house' });
  const c = calls.filter((x) => x.cmd === 'cc_engine_open').pop();
  ok(/hand-off/.test(folder) && JSON.parse(decodeURIComponent(c.opts.headers['x-cc-open'])).program === 'system' && JSON.parse(decodeURIComponent(c.opts.headers['x-cc-open'])).kind === 'glb', 'Open in… sends the program id and kind in a header, the package as the body');
}
// FX.771: an add-on's declaration (hosts it downloads from, the {data} folder) reaches Rust unchanged; Rust (engines.rs validate_addon_run) is the authority, the bridge only carries it
{
  const decl = { addon: 'modelicalink', name: 'OpenModelica link', programs: ['node'], script: 'engine/cc-openmodelica-get.mjs', args: ['{script}', '{job}', '{data}'], fetch: ['build.openmodelica.org', 'archive.ubuntu.com'] };
  const f = await d.engines.addonFind(decl);
  const hf = JSON.parse(decodeURIComponent(calls.filter((x) => x.cmd === 'cc_engine_addon_find').pop().opts.headers['x-cc-engine']));
  ok(f.found === true && f.fetchAllowed === false && hf.fetch.join() === 'build.openmodelica.org,archive.ubuntu.com' && hf.args[2] === '{data}', 'addonFind carries the declared hosts and {data}, and hands back fetchAllowed');
  const id = await d.engines.addonStart(decl, new Uint8Array([1, 2, 3]), {});
  const hs = JSON.parse(decodeURIComponent(calls.filter((x) => x.cmd === 'cc_engine_addon_start').pop().opts.headers['x-cc-engine']));
  ok(id === 7 && hs.fetch.length === 2 && hs.script === 'engine/cc-openmodelica-get.mjs' && typeof hs.settings === 'object', 'addonStart carries the same declaration (the package is the body, never the hosts)');
}
// 0.8 SU.858 step 5: the PLC socket (plc.rs) — start / poll / respond / stop, frames as byte lists
{
  ok(Object.isFrozen(d.plc) && ['start', 'poll', 'respond', 'stop'].every((k) => typeof d.plc[k] === 'function'), 'plc API present and frozen');
  ok((await d.plc.start('5020.7')).port === 5021, 'start takes a whole port number');
  const f = await d.plc.poll();
  ok(f.length === 1 && f[0].id === 3 && f[0].bytes.length === 12, 'poll hands over the waiting frames');
  await d.plc.respond(3, new Uint8Array([0, 1, 0, 0, 0, 4, 1, 1, 1, 0]));
  const r = calls.filter((x) => x.cmd === 'cc_plc_respond').pop();
  ok(r.args.id === 3 && Array.isArray(r.args.bytes) && r.args.bytes.length === 10 && r.args.bytes.every((b) => b >= 0 && b < 256), 'respond sends the answer as bytes');
  await d.plc.respond(4, null);
  ok(calls.filter((x) => x.cmd === 'cc_plc_respond').pop().args.bytes === null, 'respond with null means no answer');
  // 0.9 SU.858 REAL mode: connect out to a PLC, exchange whole frames, disconnect
  ok(['connect', 'exchange', 'disconnect'].every((k) => typeof d.plc[k] === 'function'), 'plc client API present');
  await d.plc.connect(' 192.168.1.20', '502.2');
  const cc = calls.filter((x) => x.cmd === 'cc_plc_connect').pop();
  ok(cc.args.host === ' 192.168.1.20' && cc.args.port === 502, 'connect sends host and a whole port');
  const ans = await d.plc.exchange(new Uint8Array([0, 7, 0, 0, 0, 6, 1, 1, 0, 0, 0, 1]));
  const ex = calls.filter((x) => x.cmd === 'cc_plc_exchange').pop();
  ok(Array.isArray(ex.args.bytes) && ex.args.bytes.length === 12 && ans[1] === 7, 'exchange sends the frame as bytes and returns the answer frame');
  ok((await d.plc.disconnect()) === null, 'disconnect');
}
// 0.8 AC.11: bring your own key — set / has / delete, a call made natively, and no way to read a key back
{
  ok(Object.isFrozen(d.ask) && (await d.ask.keyHas('anthropic-main')) === true && (await d.ask.keyHas('x')) === false && (await d.ask.keySet('anthropic-main', 'sk-test-12345678')) === null && (await d.ask.keyDelete('anthropic-main')) === null, 'ask.keySet / keyHas / keyDelete reach the shell');
  ok(!('keyGet' in d.ask) && !('get' in d.ask) && !('key' in d.ask), 'no getter for keys');
  const r = await d.ask.call({ provider: 'anthropic', keyName: 'anthropic-main', path: '/v1/messages', headers: { 'anthropic-version': '2023-06-01' }, body: { model: 'm' } });
  const sent = calls.filter((c) => c.cmd === 'cc_ask_call').pop().args;
  ok(r.status === 200 && sent.keyName === 'anthropic-main' && sent.baseUrl === '' && sent.request.path === '/v1/messages' && sent.request.body.model === 'm', 'ask.call names the provider and the key, never carries one');
}
const cj = await d.cloud.request({ method: 'POST', path: '/api/v1/sync/projects', body: { workspace: 'w', name: 'n' } });
ok(calls.filter((c) => c.cmd === 'cc_cloud_request').pop().opts.headers['x-cc-content-type'] === 'application/json' && cj.status === 200, 'an object body goes as JSON');
let seen = null;
d.account.onChange((st) => { seen = st; });
window.__ccDesktopAccount({ state: 'signed_in' });
ok(seen && seen.state === 'signed_in', 'account.onChange hears the shell');

document.fullscreenElement = {};
fire('fullscreenchange');
ok(calls.some((c) => c.cmd === 'cc_set_fullscreen' && c.args.on === true), 'fullscreenchange → the window follows');

// macOS (flags.nativeFullscreen, GH.1): the page's full screen is the window's own, never WebKit's element fullscreen
// with the window toggled on top of it. A small DOM stand-in: Element/Document prototypes with WebKit's own methods.
{
  const fcalls = [];
  let winFull = false;          // the window's full screen, as the shell reports it
  let webkitAsked = 0;
  const finvoke = async (cmd, args) => {
    fcalls.push({ cmd, args });
    if (cmd === 'cc_set_fullscreen') { winFull = !!args.on; return null; }
    if (cmd === 'cc_is_fullscreen') return winFull;
    if (cmd === 'cc_info') return { platform: 'macos' };
    return null;
  };
  class Ev { constructor(type, o = {}) { this.type = type; this.bubbles = !!o.bubbles; } }
  class El { constructor(doc) { this.doc = doc; } dispatchEvent(ev) { if (ev.bubbles) this.doc.dispatchEvent(ev); return true; } }
  El.prototype.requestFullscreen = function () { webkitAsked++; return Promise.resolve(); };
  class Doc {
    constructor() { this.ls = {}; this.documentElement = new El(this); }
    addEventListener(t, f) { (this.ls[t] = this.ls[t] || []).push(f); }
    dispatchEvent(ev) { (this.ls[ev.type] || []).forEach((f) => f(ev)); return true; }
  }
  Object.defineProperty(Doc.prototype, 'fullscreenElement', { configurable: true, get() { return null; } });
  Doc.prototype.exitFullscreen = function () { return Promise.reject(new TypeError('webkit: not in full screen')); };
  const fdoc = new Doc();
  const wls = {};
  const fw = { __TAURI_INTERNALS__: { invoke: finvoke }, __ccShellFlags: { nativeFullscreen: true }, Element: El, Document: Doc,
    addEventListener: (t, f) => { (wls[t] = wls[t] || []).push(f); }, open() {} };
  fw.top = fw;
  vm.runInContext(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8'), vm.createContext({ window: fw, document: fdoc,
    Event: Ev, setTimeout, clearTimeout, setInterval, clearInterval, Promise, Uint8Array, ArrayBuffer, DataView, Error, TypeError,
    Object, Array, String, JSON, encodeURIComponent, TextEncoder, TextDecoder }));
  let changes = 0;
  fdoc.addEventListener('fullscreenchange', () => { changes++; });
  ok(fw.cadcraftDesktop && !fdoc.ls.fullscreenchange.some((f) => /cc_set_fullscreen/.test(String(f))),
    'macOS: no element-fullscreen → window toggle (the GH.1 double path)');
  ok(fdoc.fullscreenEnabled === true && fdoc.fullscreenElement === null, 'macOS: fullscreenEnabled, nothing full screen yet');
  const root = fdoc.documentElement;
  const p1 = root.requestFullscreen({ navigationUI: 'hide' });
  const p2 = root.requestFullscreen();
  ok(p1 === p2, 'macOS: a second request while one is on its way is the same request');
  await p1;
  ok(winFull && fcalls.some((c) => c.cmd === 'cc_set_fullscreen' && c.args.on === true), 'macOS: requestFullscreen → the window\'s own full screen');
  ok(webkitAsked === 0, 'macOS: WebKit\'s element fullscreen is not used for the document');
  ok(fdoc.fullscreenElement === root && changes === 1, 'macOS: fullscreenElement = the document element, one fullscreenchange');
  await new Promise((r) => setTimeout(r, 1100));
  ok(fdoc.fullscreenElement === root && changes === 1, 'macOS: it stays full screen (no immediate exit)');
  await fdoc.exitFullscreen();
  ok(!winFull && fdoc.fullscreenElement === null && changes === 2, 'macOS: exitFullscreen → window back, fullscreenchange');
  let rej = null;
  try { await fdoc.exitFullscreen(); } catch (x) { rej = x; }
  ok(rej instanceof TypeError, 'macOS: exitFullscreen when not full screen rejects, as in a browser');
  // The person leaves with the green button / Window menu: noticed on the resize and reported.
  await root.requestFullscreen();
  winFull = false;
  wls.resize.forEach((f) => f());
  await new Promise((r) => setTimeout(r, 400));
  ok(fdoc.fullscreenElement === null && changes === 4, 'macOS: leaving with the green button → fullscreenchange, fullscreenElement null');
  // Without a resize the one-second check notices too.
  await root.requestFullscreen();
  winFull = false;
  await new Promise((r) => setTimeout(r, 1200));
  ok(fdoc.fullscreenElement === null && changes === 6, 'macOS: and without a resize, within a second');
  // Esc leaves full screen.
  await root.requestFullscreen();
  wls.keydown.forEach((f) => f({ key: 'Escape' }));
  await new Promise((r) => setTimeout(r, 20));
  ok(!winFull && fdoc.fullscreenElement === null && changes === 8, 'macOS: Esc leaves full screen');
  wls.keydown.forEach((f) => f({ key: 'Escape' }));
  ok(changes === 8, 'macOS: Esc when not full screen does nothing');
  // A window that never goes full screen: the request is refused (app-shell.js says so) and nothing changes.
  const stuck = async (cmd, args) => (cmd === 'cc_is_fullscreen' ? false : finvoke(cmd, args));
  fw.__TAURI_INTERNALS__.invoke = stuck;
  rej = null;
  try { await root.requestFullscreen(); } catch (x) { rej = x; }
  fw.__TAURI_INTERNALS__.invoke = finvoke;
  ok(rej instanceof TypeError && fdoc.fullscreenElement === null && changes === 8, 'macOS: a window that does not go full screen → rejected, no change');
  // Other elements keep WebKit's own element fullscreen.
  await new El(fdoc).requestFullscreen();
  ok(webkitAsked === 1, 'macOS: other elements → WebKit\'s own element fullscreen');
}

// 0.15.1: on Android the bridge answers SpeechRecognition.available() and install() itself, before any page script. The system web
// view (145) has both with no service behind them; reaching the real ones ends the page's process and Android then ends Studio.
{
  const run = (ua) => {
    let reached = 0;
    const SR = function () {}; SR.available = async () => { reached++; return 'available'; }; SR.install = async () => { reached++; return true; };
    const w = { __TAURI_INTERNALS__: { invoke }, __ccShellFlags: {}, SpeechRecognition: SR, webkitSpeechRecognition: SR };
    w.window = w;
    vm.runInContext(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8'),
      vm.createContext({ window: w, navigator: { userAgent: ua }, document: { addEventListener() {} }, Uint8Array, ArrayBuffer, DataView, Error, TypeError, Object, Array, String, JSON, Promise, encodeURIComponent, TextEncoder, TextDecoder }));
    return { SR, reached: () => reached };
  };
  const a = run('Mozilla/5.0 (Linux; Android 16; Pixel Tablet; wv) AppleWebKit/537.36 Chrome/145.0.7632.218 Safari/537.36');
  ok(await a.SR.available({ langs: ['en-US'], processLocally: true }) === 'unavailable' && await a.SR.install({ langs: ['en-US'] }) === false && a.reached() === 0,
    'Android: SpeechRecognition.available() says unavailable and install() false, and the web view\'s own are never reached');
  const d = run('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/145.0.0.0 Safari/537.36');
  ok(await d.SR.available({}) === 'available' && d.reached() === 1, 'not Android: SpeechRecognition.available() is left alone');
}

// A build without sign-in (shell.json account:false → window.__ccShellFlags) has no account or cloud.
{
  const w2 = { __TAURI_INTERNALS__: { invoke }, __ccShellFlags: { account: false } };
  w2.top = w2;
  vm.runInContext(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8'),
    vm.createContext({ window: w2, document: { addEventListener() {} }, Uint8Array, ArrayBuffer, DataView, Error, TypeError, Object, Array, String, JSON, encodeURIComponent, TextEncoder, TextDecoder }));
  ok(w2.cadcraftDesktop && w2.cadcraftDesktop.version === 1 && !('account' in w2.cadcraftDesktop) && !('cloud' in w2.cadcraftDesktop),
    'account:false → no account, no cloud (files still there)');
}

// Studio (suite + live): cadcraftDesktop.live against a stand-in shell — an echo connection through the long poll, sends in
// order one batch at a time, the close record, and signIn through cloud.request.
{
  const lcalls = [];
  const queue = [];        // records waiting for cc_live_recv
  let wake = null, inFlight = 0, maxInFlight = 0;
  const rec = (k, b = new Uint8Array(0)) => { const r = new Uint8Array(5 + b.length); r[0] = k; new DataView(r.buffer).setUint32(1, b.length); r.set(b, 5); return r; };
  const push = (r) => { queue.push(r); if (wake) { const w = wake; wake = null; w(); } };
  const linvoke = async (cmd, args, opts) => {
    lcalls.push({ cmd, args, opts });
    switch (cmd) {
      case 'cc_live_open': setTimeout(() => push(rec(0)), 0); return 7;
      case 'cc_live_recv': {
        if (!queue.length) await new Promise((r) => { wake = r; });
        const all = queue.splice(0); const n = all.reduce((a, b) => a + b.length, 0); const u = new Uint8Array(n); let p = 0;
        for (const r of all) { u.set(r, p); p += r.length; }
        return u.buffer;
      }
      case 'cc_live_send': {
        inFlight++; maxInFlight = Math.max(maxInFlight, inFlight);
        await new Promise((r) => setTimeout(r, 5));
        const u = new Uint8Array(args); const dv = new DataView(u.buffer);
        for (let p = 0; p < u.length;) { const n = dv.getUint32(p); push(rec(1, u.slice(p + 4, p + 4 + n))); p += 4 + n; }
        inFlight--; return null;
      }
      case 'cc_live_close': push(rec(2, new TextEncoder().encode(JSON.stringify({ reason: 'closed', code: 0 })))); return null;
      case 'cc_live_session': return { running: true, port: 5000, addrs: ['192.168.1.20'], app: 'cadcraft' };
      case 'cc_live_browse': return [{ addr: '192.168.1.20', port: 5000, app: 'cadcraft' }];
      case 'cc_live_advertise': case 'cc_live_unadvertise': case 'cc_live_relay': case 'cc_live_relay_stop': return null;
      case 'cc_cloud_request': {
        const path = opts.headers['x-cc-path'];
        const json = path === '/api/v1/live/assertion' ? { data: { assertion: 'v1.a.b', picture_sha256: 'ab' } } : null;
        const body = json ? new TextEncoder().encode(JSON.stringify(json)) : new Uint8Array([82, 73, 70, 70]);
        const head = new TextEncoder().encode('{}');
        const out = new Uint8Array(6 + head.length + body.length);
        new DataView(out.buffer).setUint16(0, 200); new DataView(out.buffer).setUint32(2, head.length);
        out.set(head, 6); out.set(body, 6 + head.length);
        return out.buffer;
      }
      default: return invoke(cmd, args, opts);
    }
  };
  const mkWin = (flags) => {
    const w = { __TAURI_INTERNALS__: { invoke: linvoke }, __ccShellFlags: flags };
    w.top = w;
    vm.runInContext(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8'),
      vm.createContext({ window: w, document: { addEventListener() {} }, Uint8Array, ArrayBuffer, DataView, Error, TypeError, Object, Array, String, JSON, encodeURIComponent, TextEncoder, TextDecoder, Math, Number, setTimeout, Promise }));
    return w.cadcraftDesktop;
  };
  console.log('cadcraftDesktop.live (Studio)');
  ok(!('live' in mkWin({ account: true, suite: true, live: false })) && !('live' in mkWin({ account: true, suite: false, live: true })), 'live only in Studio builds with the live feature');
  const L = mkWin({ account: true, suite: true, live: true }).live;
  ok(L && Object.isFrozen(L) && L.encrypts === false && typeof L.transport === 'function', 'live present, frozen, encrypts false');
  const got = []; let opened = 0, closedWith = null;
  const t = L.transport('local', { app: 'cadcraft', schema: 1 })({ open: () => opened++, message: (b) => got.push(b[0]), close: (r, c) => { closedWith = [r, c]; } });
  for (let i = 1; i <= 20; i++) t.send(new Uint8Array([i]));
  const t0 = Date.now();
  while (got.length < 20 && Date.now() - t0 < 3000) await new Promise((r) => setTimeout(r, 5));
  ok(opened === 1 && got.join() === Array.from({ length: 20 }, (_, i) => i + 1).join(), 'open, then 20 messages back in order', got.join());
  ok(maxInFlight === 1 && lcalls.filter((c) => c.cmd === 'cc_live_send').length < 20, 'one send batch in flight at a time');
  const op = lcalls.find((c) => c.cmd === 'cc_live_open');
  ok(op.args.args.kind === 'local' && op.args.args.app === 'cadcraft' && op.args.args.schema === 1, 'open carries kind, app, schema');
  t.close();
  ok(lcalls.some((c) => c.cmd === 'cc_live_close' && c.args.id === 7) && closedWith === null, 'close() tells the shell (and no close event back to the page that closed it)');
  ok((await L.session()).port === 5000 && (await L.browse('K7', 1500))[0].addr === '192.168.1.20', 'session() and browse()');
  await L.advertise({ room: 'K7QX9M2B' }, { app: 'cadcraft' });
  const ad = lcalls.filter((c) => c.cmd === 'cc_live_advertise').pop();
  ok(ad.args.args.room === 'K7QX9M2B' && !ad.args.args.tag && ad.args.args.app === 'cadcraft', 'advertise({room}) passes the room (the shell makes its tag)');
  await L.browse('K7', 99999);
  ok(lcalls.filter((c) => c.cmd === 'cc_live_browse').pop().args.args.ms === 5000, 'browse waits at most 5 s');
  const si = await L.signIn('A'.repeat(43));
  const cr2 = lcalls.filter((c) => c.cmd === 'cc_cloud_request');
  ok(si && si.assertion === 'v1.a.b' && si.picture instanceof Uint8Array && si.picture.length === 4, 'signIn → the assertion and the 64 × 64 picture');
  ok(cr2[0].opts.headers['x-cc-path'] === '/api/v1/live/assertion' && cr2[1].opts.headers['x-cc-path'] === '/api/v1/me/avatar?size=64', 'signIn asks the assertion, then the picture');
  ok(!('signIn' in mkWin({ account: false, suite: true, live: true }).live), 'a build without sign-in has no signIn');
}

// LAN render nodes (0.7 CU.7): cadcraftDesktop.renderNodes on two bridges joined by a stand-in network — a node that
// advertises and accepts, a client that connects, bytes both ways, order, buffering before onmessage, one close, no
// renderNodes outside Studio's desktop windows.
{
  console.log('cadcraftDesktop.renderNodes (Studio)');
  const net = { nextId: 1, conns: new Map(), nodes: new Map(), nodeWait: null, ads: [] };
  const rec = (k, b = new Uint8Array(0)) => { const r = new Uint8Array(5 + b.length); r[0] = k; new DataView(r.buffer).setUint32(1, b.length); r.set(b, 5); return r; };
  const q = () => { const o = { items: [], wake: null, push(x) { o.items.push(x); if (o.wake) { const w = o.wake; o.wake = null; w(); } }, async take() { if (!o.items.length) await new Promise((r) => { o.wake = r; }); return o.items.splice(0); } }; return o; };
  const shell = (name) => {
    const calls = [];
    const mine = new Set();
    const invoke2 = async (cmd, args, opts) => {
      calls.push({ cmd, args, opts });
      switch (cmd) {
        case 'cc_render_advertise': net.ads.push({ name, tag: args.args.tag }); net.nodes.set(name, { accept: q() }); return { port: 9000 };
        case 'cc_render_unadvertise': { const n = net.nodes.get(name); if (n) { n.accept.push(null); net.nodes.delete(name); } return null; }
        case 'cc_render_accept': { const n = net.nodes.get(name); if (!n) return null; const [id] = await n.accept.take(); return id; }
        case 'cc_render_browse': return [{ tag: 'K7', name: 'K7', host: '192.168.1.20', port: 9000 }];
        case 'cc_render_connect': {
          if (args.args.host === '8.8.8.8') throw 'not_allowed: this network\'s computers only';
          const a = net.nextId++, b = net.nextId++;   // a = the client's end, b = the node's
          const ca = { inbox: q(), peer: b, owner: name }, cb = { inbox: q(), peer: a, owner: 'node' };
          net.conns.set(a, ca); net.conns.set(b, cb);
          ca.inbox.push(rec(0)); cb.inbox.push(rec(0));
          net.nodes.get('node').accept.push(b);
          mine.add(a); return a;
        }
        case 'cc_render_recv': {
          const c = net.conns.get(args.id); if (!c) return rec(2, new TextEncoder().encode('{"reason":"gone","code":0}')).buffer;
          const all = await c.inbox.take(); const n = all.reduce((x, y) => x + y.length, 0); const u = new Uint8Array(n); let p = 0;
          for (const r of all) { u.set(r, p); p += r.length; }
          return u.buffer;
        }
        case 'cc_render_send': {
          const c = net.conns.get(Number(opts.headers['x-cc-render'])); if (!c) throw 'closed: no such connection';
          await new Promise((r) => setTimeout(r, 3));
          net.conns.get(c.peer).inbox.push(rec(1, new Uint8Array(args)));
          return null;
        }
        case 'cc_render_close': { const c = net.conns.get(args.id); if (c) { net.conns.delete(args.id); const o = net.conns.get(c.peer); if (o) o.inbox.push(rec(2, new TextEncoder().encode('{"reason":"closed","code":1000}'))); } return null; }
        default: return invoke(cmd, args, opts);
      }
    };
    return { calls, invoke2 };
  };
  const mkRn = (flags, sh) => {
    const w = { __TAURI_INTERNALS__: { invoke: sh.invoke2 }, __ccShellFlags: flags };
    w.top = w;
    vm.runInContext(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8'),
      vm.createContext({ window: w, document: { addEventListener() {} }, Uint8Array, ArrayBuffer, DataView, Error, TypeError, Object, Array, String, JSON, encodeURIComponent, TextEncoder, TextDecoder, Math, Number, setTimeout, setInterval, clearInterval, Promise }));
    return w.cadcraftDesktop;
  };
  const wait = async (f, ms = 3000) => { const t0 = Date.now(); while (!f() && Date.now() - t0 < ms) await new Promise((r) => setTimeout(r, 5)); return f(); };
  const studio = { account: true, suite: true, live: true };
  ok(!('renderNodes' in mkRn({ account: true, suite: false, live: true }, shell('x'))) && !('renderNodes' in mkRn({ account: true, suite: true, live: false }, shell('x'))), 'renderNodes only in Studio builds with the live feature');
  // Tablets run the bridge's hub-side view code, which needs a page: test/tablet.mjs covers that in Chromium; here the source.
  ok(/mobile\) delete bridge\.renderNodes/.test(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8')), 'and the bridge removes it on tablets (computers only; the Rust side is cfg(desktop) too)');

  const nodeSh = shell('node'), cliSh = shell('client');
  const N = mkRn(studio, nodeSh).renderNodes, C = mkRn(studio, cliSh).renderNodes;
  ok(Object.isFrozen(N) && ['advertise', 'stopAdvertising', 'onConnection', 'browse', 'onNodes', 'connect'].every((k) => typeof N[k] === 'function'), 'the contract: six functions, frozen');

  // The node offers; a connection that arrives before anyone listens waits for the first listener.
  await N.advertise('k7');
  ok(nodeSh.calls.find((c) => c.cmd === 'cc_render_advertise').args.args.tag === 'k7', 'advertise passes the tag (the shell checks and upper-cases it)');
  const t = await C.connect({ host: '192.168.1.20', port: 9000 });
  ok(cliSh.calls.find((c) => c.cmd === 'cc_render_connect').args.args.host === '192.168.1.20' && cliSh.calls.find((c) => c.cmd === 'cc_render_connect').args.args.port === 9000, 'connect passes host and port');
  const nodeEnd = []; let nodeT = null;
  const off = N.onConnection((tr) => { nodeT = tr; tr.onmessage = (b) => nodeEnd.push(Array.from(b).join('.')); });
  ok(await wait(() => nodeT), 'the node\'s page is handed the transport (a late listener still gets it)');
  const back = []; t.onmessage = (b) => back.push(b[0]);

  // Bytes: order kept, one send in flight at a time, both ways.
  for (let i = 1; i <= 12; i++) t.send(new Uint8Array([i, 0, 255]));
  ok(await wait(() => nodeEnd.length === 12), 'twelve messages reach the node');
  ok(nodeEnd.map((x) => Number(x.split('.')[0])).join() === Array.from({ length: 12 }, (_, i) => i + 1).join() && nodeEnd[0] === '1.0.255', 'in order, bytes untouched');
  nodeT.send(new Uint8Array([42]));
  ok(await wait(() => back.length === 1) && back[0] === 42, 'and back to the client');

  // The first client leaves; the next one connects (the node hands its page a new transport for it).
  const sendsBefore = cliSh.calls.filter((c) => c.cmd === 'cc_render_send').length;
  t.close(); t.send(new Uint8Array([9]));
  ok(cliSh.calls.filter((c) => c.cmd === 'cc_render_send').length === sendsBefore && cliSh.calls.some((c) => c.cmd === 'cc_render_close'), 'close() tells the shell; nothing is sent after it');
  const first = nodeT;
  const lateSh = shell('late'); const LN = mkRn(studio, lateSh).renderNodes;
  const t2 = await LN.connect({ host: '10.0.0.5', port: 9000 });
  ok(await wait(() => nodeT !== first), 'a second peer → a second transport for the node\'s page');
  // Messages that arrive before onmessage is set wait for it; the close comes after the last of them, once.
  nodeT.send(new Uint8Array([7])); nodeT.send(new Uint8Array([8]));
  await new Promise((r) => setTimeout(r, 40));
  const early = []; let closes = 0, closedAfter = null;
  t2.onclose = () => { closes++; closedAfter = early.length; };
  nodeT.close();
  await new Promise((r) => setTimeout(r, 40));
  ok(closes === 0, 'onclose waits while messages are still undelivered');
  t2.onmessage = (b) => early.push(b[0]);
  ok(await wait(() => closes === 1), 'the other end leaving → onclose');
  ok(early.join() === '7,8' && closedAfter === 2, 'the early messages arrive first, the close after the last one');
  await new Promise((r) => setTimeout(r, 40));
  ok(closes === 1, 'onclose fires once');

  // Errors carry the shell's code; browse and onNodes.
  let err = null; try { await C.connect({ host: '8.8.8.8', port: 9000 }); } catch (e) { err = e; }
  ok(err && err.code === 'not_allowed', 'a refusal from the shell → err.code', err && err.message);
  ok((await C.browse())[0].tag === 'K7', 'browse() → the nodes found');
  const lists = []; const unsub = C.onNodes((l) => lists.push(l));
  ok(await wait(() => lists.length === 1) && lists[0][0].host === '192.168.1.20', 'onNodes delivers the first list at once');
  unsub();
  off();
  await N.stopAdvertising();
  ok(nodeSh.calls.some((c) => c.cmd === 'cc_render_unadvertise'), 'stopAdvertising reaches the shell');
}

// 3D mice and MIDI controllers (0.8 ID.8): cadcraftDesktop.devices carries the page's ten calls to devices.rs; Studio on computers only.
{
  console.log('cadcraftDesktop.devices (Studio)');
  const src = fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8');
  const mk = (flags, answers = {}) => {
    const calls = [];
    const w = { __TAURI_INTERNALS__: { invoke: async (cmd, args) => { calls.push([cmd, args]); if (answers[cmd] instanceof Error) throw answers[cmd].message; return answers[cmd]; } }, __ccShellFlags: flags };
    w.top = w;
    vm.runInContext(src, vm.createContext({ window: w, document: { addEventListener() {} }, Uint8Array, ArrayBuffer, DataView, Error, TypeError, Object, Array, String, JSON, encodeURIComponent, TextEncoder, TextDecoder, Math, Number, setTimeout, setInterval, clearInterval, Promise }));
    return { d: w.cadcraftDesktop.devices, calls };
  };
  const row = { id: 'hid:256f:c635:0', vendorId: 0x256f, productId: 0xc635, productName: 'SpaceMouse Compact', usagePage: 1, usage: 8 };
  const { d, calls } = mk({ suite: true }, { cc_hid_list: [row], cc_hid_blocked: 2, cc_hid_rule: 'KERNEL=="hidraw*"', cc_hid_recv: [{ reportId: 1, bytes: [1, 2] }], cc_midi_list: null, cc_midi_recv: [{ bytes: [176, 7, 100], t: 0 }] });
  ok(d && Object.keys(d).sort().join() === 'hidBlocked,hidClose,hidList,hidOpen,hidRecv,hidRule,midiClose,midiList,midiOpen,midiRecv', 'the ten calls, frozen: ' + (d && Object.isFrozen(d)));
  ok((await d.hidList())[0].productName === 'SpaceMouse Compact' && (await d.hidBlocked()) === 2 && /hidraw/.test(await d.hidRule()), 'hidList / hidBlocked / hidRule answer the shell\'s rows, count and rule text');
  await d.hidOpen(row.id); const reps = await d.hidRecv(row.id); await d.hidClose(row.id);
  ok(reps[0].reportId === 1 && calls.filter((c) => /^cc_hid_(open|recv|close)$/.test(c[0])).every((c) => c[1].id === row.id), 'hidOpen / hidRecv / hidClose carry the device id');
  ok(Array.isArray(await d.midiList()) && (await d.midiList()).length === 0, 'midiList is a list even when the shell answers nothing');
  await d.midiOpen('midi:1'); const msgs = await d.midiRecv('midi:1'); await d.midiClose('midi:1');
  ok(msgs[0].bytes.join() === '176,7,100' && calls.some((c) => c[0] === 'cc_midi_close' && c[1].id === 'midi:1'), 'midiOpen / midiRecv / midiClose carry the input id');
  const gone = mk({ suite: true }, { cc_hid_recv: new Error('gone: the device was unplugged') });
  let err = null; try { await gone.d.hidRecv('x'); } catch (e) { err = e; }
  ok(err && err.code === 'gone' && /^gone\b/.test(err.message), 'an unplugged device answers an error the page reads as "gone"');
  ok(mk({ suite: false }).d === undefined && /\(mobile \|\| flags\.suite !== true\) delete bridge\.devices/.test(src), 'no devices outside Studio, none on tablets');
  // every command the bridge calls is registered in lib.rs and written in devices.rs
  const lib = fs.readFileSync(path.join(HERE, '../src-tauri/src/lib.rs'), 'utf8'), rs = fs.readFileSync(path.join(HERE, '../src-tauri/src/devices.rs'), 'utf8');
  const cmds = [...new Set(src.match(/'cc_(?:hid|midi)_[a-z]+'/g).map((s) => s.slice(1, -1)))];
  ok(cmds.length === 10 && cmds.every((c) => lib.includes(`devices::${c},`) && new RegExp(`fn ${c}\\b`).test(rs)), 'the ten commands are registered in lib.rs: ' + cmds.join(' '));
  ok(/app\.manage\(devices::Devices::default\(\)\)/.test(lib) && /devices::on_window_destroyed/.test(lib), 'lib.rs keeps the device state and closes a window\'s devices when it ends');
  // nothing is ever written to a device
  ok(!/\.write\(|send_feature_report|MidiOutput|write_all\(/.test(rs.split('#[cfg(test)]')[0]), 'devices.rs never writes to a device (input only)');
}

// 0.10 PERF.18 + UI.4: the start-up log and the torn-off windows' restore list.
{
  console.log('cadcraftDesktop.startLog / popups');
  const src = fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8');
  const mk = (flags, answers = {}) => {
    const calls = [];
    const w = { __TAURI_INTERNALS__: { invoke: async (cmd, args) => { calls.push([cmd, args]); return answers[cmd]; } }, __ccShellFlags: flags };
    w.top = w;
    vm.runInContext(src, vm.createContext({ window: w, document: { addEventListener() {} }, Uint8Array, ArrayBuffer, DataView, Error, TypeError, Object, Array, String, JSON, encodeURIComponent, TextEncoder, TextDecoder, Math, Number, setTimeout, setInterval, clearInterval, Promise }));
    return { b: w.cadcraftDesktop, calls };
  };
  const sum = { windowBuiltMs: 420, firstRequestMs: 380, pageLoadedMs: 900, moduleRunningMs: 1500, firstPaintMs: 2100, totalMs: 2100, windowWithinBudget: true, usableWithinBudget: true };
  const { b, calls } = mk({ suite: true }, { cc_startlog_summary: JSON.stringify(sum), cc_startlog_text: 'CadCraft Studio start-up log.\n+ 0 ms [main] run: begin', cc_startlog_mark: true, cc_popup_restore: ['Toolbox', 7] });
  ok(b.startLog && Object.keys(b.startLog).sort().join() === 'mark,summary,text' && Object.isFrozen(b.startLog), 'startLog: mark, summary, text, frozen');
  ok((await b.startLog.summary()).totalMs === 2100 && (await b.startLog.summary()).usableWithinBudget === true, 'summary parses the shell\'s one line of JSON');
  ok(/^CadCraft Studio start-up log/.test(await b.startLog.text()) && (await b.startLog.mark('first drawing paint')) === true, 'text and mark');
  await b.startLog.text(true);
  ok(calls.some((c) => c[0] === 'cc_startlog_mark' && c[1].stage === 'first drawing paint') && calls.some((c) => c[0] === 'cc_startlog_text' && c[1].previous === true), 'the calls carry the stage and the "previous" flag');
  ok((await mk({ suite: true }, { cc_startlog_summary: 'not json' }).b.startLog.summary()) === null, 'a broken summary is null, not a throw');
  ok((await b.popups.restore()).join() === 'Toolbox,7', 'popups.restore lists the block titles as strings');
  ok(Array.isArray(await mk({}, {}).b.popups.restore()) && (await mk({}, {}).b.popups.restore()).length === 0, 'nothing out: an empty list');
  ok(/if \(mobile\) delete bridge\.popups/.test(src), 'no pop-up list on tablets (the tablet bridge has one web view)');
  const lib = fs.readFileSync(path.join(HERE, '../src-tauri/src/lib.rs'), 'utf8');
  ok(['windows::cc_popup_restore,', 'windows::cc_startlog_mark,', 'windows::cc_startlog_summary,', 'windows::cc_startlog_text,'].every((c) => lib.includes(c)), 'the four commands are registered in lib.rs');
}

// 0.13 AC.24: the hub's request listener gets a fourth argument, progress(note), which reaches cc_control_progress with the message's id
// until the answer is sent; after the answer it sends nothing more.
{
  console.log('control.onRequest progress (AC.24)');
  const src = fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8');
  const calls = [];
  const w = { __TAURI_INTERNALS__: { invoke: async (cmd, args) => { calls.push([cmd, args]); return null; } }, __ccShellFlags: { suite: true } };
  w.top = w;
  vm.runInContext(src, vm.createContext({ window: w, document: { addEventListener() {} }, Uint8Array, ArrayBuffer, DataView, Error, TypeError, Object, Array, String, JSON, encodeURIComponent, TextEncoder, TextDecoder, Math, Number, setTimeout, setInterval, clearInterval, Promise }));
  let got = null;
  w.cadcraftDesktop.control.onRequest((msg, session, reply, progress) => { got = { msg, session, reply, progress }; });
  w.__ccDesktopControl(41, { jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'cad_check', _meta: { progressToken: 'p' } } }, { id: 's1' });
  ok(got && typeof got.progress === 'function', 'the listener gets progress() as its fourth argument');
  got.progress({ jsonrpc: '2.0', method: 'notifications/progress', params: { progressToken: 'p', progress: 1, total: 4 } });
  got.progress('not a note');
  await new Promise((r) => setTimeout(r, 0));
  const pc = calls.filter((c) => c[0] === 'cc_control_progress');
  ok(pc.length === 1 && pc[0][1].id === 41 && pc[0][1].note.params.progress === 1, 'a note reaches cc_control_progress with the message id; a non-object is dropped');
  got.reply({ jsonrpc: '2.0', id: 3, result: {} });
  got.progress({ params: { progress: 2 } });
  await new Promise((r) => setTimeout(r, 0));
  ok(calls.filter((c) => c[0] === 'cc_control_progress').length === 1 && calls.some((c) => c[0] === 'cc_control_reply' && c[1].id === 41), 'after the answer no more progress is sent');
  const lib = fs.readFileSync(path.join(HERE, '../src-tauri/src/lib.rs'), 'utf8');
  ok(/control::cc_control_progress,/.test(lib), 'cc_control_progress is registered in lib.rs');
}

// 0.11 ORS.27: the drawing lock's two shell needs — the computer's name, and the lock file beside an opened drawing.
{
  console.log('cadcraftDesktop.deviceName / the drawing lock beside a granted file / sync.state');
  const src = fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8');
  const mk = (answers = {}) => {
    const calls = [];
    const w = { __TAURI_INTERNALS__: { invoke: async (cmd, args) => { calls.push([cmd, args]); return answers[cmd]; } }, __ccShellFlags: { suite: true } };
    w.top = w;
    vm.runInContext(src, vm.createContext({ window: w, document: { addEventListener() {} }, Uint8Array, ArrayBuffer, DataView, Error, TypeError, Object, Array, String, JSON, encodeURIComponent, TextEncoder, TextDecoder, Math, Number, setTimeout, setInterval, clearInterval, Promise }));
    return { b: w.cadcraftDesktop, calls };
  };
  const { b, calls } = mk({ cc_device_name: 'DRAFT-07' });
  ok(typeof b.deviceName === 'function' && (await b.deviceName()) === 'DRAFT-07' && calls.some((c) => c[0] === 'cc_device_name'), 'deviceName() asks the shell and answers its name');
  ok((await mk({ cc_device_name: null }).b.deviceName()) === '', 'no name: an empty string, never null');
  const lib = fs.readFileSync(path.join(HERE, '../src-tauri/src/lib.rs'), 'utf8');
  ok(/\n\s+cc_device_name,\n/.test(lib) && /fn cc_device_name\(\) -> String/.test(lib), 'cc_device_name is registered in lib.rs');
  const files = fs.readFileSync(path.join(HERE, '../src-tauri/src/files.rs'), 'utf8');
  {
    const r = mk({ cc_sync_badge: true });
    ok(r.b.sync && Object.isFrozen(r.b.sync) && (await r.b.sync.state({ state: 'saving', waiting: 3.7, problems: -2 })) === true, 'sync.state() reaches the shell (0.11 SCF.9)');
    const c = r.calls.find((x) => x[0] === 'cc_sync_badge');
    ok(c && c[1].state === 'saving' && c[1].waiting === 3 && c[1].problems === 0, 'numbers are whole and never negative');
    await r.b.sync.state();
    ok(r.calls.filter((x) => x[0] === 'cc_sync_badge')[1][1].state === 'off', 'no state = off (clears the sign)');
    ok(/if \(mobile\) delete bridge\.sync/.test(src) && /windows::cc_sync_badge,/.test(lib) && /mod sync_badge;/.test(lib), 'registered in lib.rs; none on tablets');
  }
  {
    const r = mk({ cc_live_net_open: 7, cc_live_net_recv: [1, 2, 300], cc_live_net_close: true });
    ok(r.b.liveNet && Object.isFrozen(r.b.liveNet) && (await r.b.liveNet.open({ protocol: 'modbus', host: '192.168.1.20' })) === 7, 'liveNet.open() answers the connection id (0.11 XE.9)');
    await r.b.liveNet.send(7, [0, 1, 256 + 3]);
    const got = await r.b.liveNet.recv(7, 99999);
    ok(got instanceof Uint8Array && got.join() === '1,2,44', 'recv gives bytes');
    const by = (c) => r.calls.find((x) => x[0] === c)[1];
    ok(by('cc_live_net_open').port === null && by('cc_live_net_send').bytes.join() === '0,1,3' && by('cc_live_net_recv').waitMs === 5000, 'no port = the protocol default; bytes are bytes; the wait is at most 5 s');
    ok(/if \(mobile\) delete bridge\.liveNet/.test(src) && ['live_net::cc_live_net_open,', 'live_net::cc_live_net_send,', 'live_net::cc_live_net_recv,', 'live_net::cc_live_net_close,'].every((c) => lib.includes(c)) && /app\.manage\(live_net::Live::default\(\)\)/.test(lib), 'registered in lib.rs with its state; none on tablets');
  }
  {
    const r = mk({ cc_live_net_writers: [{ name: 'Press 3', host: '192.168.1.20', port: 502 }], cc_live_net_writer_ask: { name: 'Press 3', host: '192.168.1.20', port: 502 }, cc_live_net_writer_revoke: true, cc_live_net_write_log: [] });
    const w = r.b.liveNet.writers, by = (c) => r.calls.find((x) => x[0] === c)[1];
    ok(w && Object.isFrozen(w) && (await w.list())[0].name === 'Press 3', 'liveNet.writers.list() answers the devices writes are on for (0.12 EC.19)');
    await w.ask({ name: 'Press 3', host: '192.168.1.20' }); await w.revoke({ host: '192.168.1.20', port: 502 }); await w.log(99999);
    ok(by('cc_live_net_writer_ask').port === null && by('cc_live_net_writer_ask').name === 'Press 3' && by('cc_live_net_writer_revoke').port === 502 && by('cc_live_net_write_log').limit === 500, 'ask names the device; revoke and log are bounded');
    ok(['writers', 'writer_ask', 'writer_revoke', 'write_log'].every((n) => lib.includes('live_net::cc_live_net_' + n + ',')), 'the four write-permission commands are registered in lib.rs');
  }
  ok(/window\.ccEdition=window\.ccEdition\|\|/.test(lib) && /fn add_on_edition\(store: bool\)/.test(lib) && ['"desktop"', '"ms_store"', '"apple_store"', '"android_store"'].every((w) => lib.includes(w)), 'the flags script sets window.ccEdition before the page scripts (0.11 AK.1; the Library\'s edition words)');
  ok(/lock_ops::lock_target\(&n\)\.is_some_and\(\|base\| l\.files\.iter\(\)\.any\(\|f\| f == base\)\)/.test(files), 'Grants::allows lets a granted file\'s own .cclock through (and only a granted FILE: folders already cover their contents)');
}

// The Scan button's network scanners (Super 0.1, scanner.rs): browse() and request() over the shell's framed answer
// [status u16][header length u32][headers JSON][body]; only where the live feature (mDNS) is in, never on tablets.
{
  console.log('cadcraftDesktop.scanners');
  const seen = [];
  const frame = (status, headers, body) => { const h = new TextEncoder().encode(JSON.stringify(headers)); const u = new Uint8Array(6 + h.length + body.length); const dv = new DataView(u.buffer); dv.setUint16(0, status); dv.setUint32(2, h.length); u.set(h, 6); u.set(body, 6 + h.length); return u.buffer; };
  const inv = async (cmd, args) => {
    seen.push({ cmd, args });
    if (cmd === 'cc_scanners_browse') return [{ id: 'u-1', name: 'Office Copier', host: '192.168.1.9', port: 80, rs: 'eSCL', sources: 'platen,adf', colors: 'color,grayscale', formats: 'image/jpeg' }];
    if (cmd === 'cc_scanner_request') return frame(201, { location: '/eSCL/ScanJobs/7', 'content-type': '' }, Uint8Array.of(1, 2, 3));
    return invoke(cmd, args);
  };
  const mk = (flags) => {
    const w = { __TAURI_INTERNALS__: { invoke: inv }, __ccShellFlags: flags };
    w.top = w;
    vm.runInContext(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8'),
      vm.createContext({ window: w, document: { addEventListener() {} }, Uint8Array, ArrayBuffer, DataView, Error, TypeError, Object, Array, String, JSON, encodeURIComponent, TextEncoder, TextDecoder, Math, Number, setTimeout, setInterval, clearInterval, Promise }));
    return w.cadcraftDesktop;
  };
  ok(!('scanners' in mk({ account: true, suite: true, live: false })), 'no scanners without the live feature (no mDNS code)');
  ok(/mobile\) delete bridge\.scanners/.test(fs.readFileSync(path.join(HERE, '../bridge/bridge.js'), 'utf8')), 'and none on tablets');
  const S = mk({ account: true, suite: false, live: true }).scanners;
  ok(S && Object.isFrozen(S) && typeof S.browse === 'function' && typeof S.request === 'function', 'every desktop app with the live feature has browse() and request()');
  const l = await S.browse(99999);
  ok(l.length === 1 && l[0].rs === 'eSCL' && seen.at(-1).args.args.ms === 8000, 'browse() lists what the shell found; the wait is capped at 8 s');
  const r = await S.request('u-1', 'POST', '/eSCL/ScanJobs', '<x/>');
  ok(r.status === 201 && r.headers.location === '/eSCL/ScanJobs/7' && r.body.length === 3 && r.body[2] === 3, 'request() unpacks status, headers and body');
  const a = seen.at(-1).args.args;
  ok(a.id === 'u-1' && a.method === 'POST' && a.path === '/eSCL/ScanJobs' && a.body === '<x/>', 'and passes the scanner id, never a host or URL');
}

// host.js on top of the bridge (skipped without the site: set CADCRAFT_SITE, or CADCRAFT_HOST_JS to any copy).
if (!HOST || !fs.existsSync(HOST)) {
  console.log(`(${HOST ? 'host.js not found at ' + HOST : 'CADCRAFT_SITE / CADCRAFT_HOST_JS not set'}: the host.js checks are skipped)\n\n${pass} passed, ${fail} failed`);
  process.exit(fail ? 1 : 0);
}
console.log('host.js on the bridge');
const { getHost } = await import(HOST);
const host = getHost({ app: 'cadcraft', desktop: d, win: null });
ok(host.kind === 'desktop' && host.caps.saveInPlace && host.caps.saveDialog, 'kind desktop, can save in place');
answer = ['/home/me/a.dwg'];
const [f] = await host.openFile({ types: [{ description: 'Drawings', extensions: ['.dwg', '.dxf'] }] });
const od = calls.filter((c) => c.cmd === 'cc_open_dialog').pop();
ok(JSON.stringify(od.args.opts.filters) === JSON.stringify([{ name: 'Drawings', extensions: ['dwg', 'dxf'] }]), 'open filters reach the shell without dots');
ok(f && f.path === '/home/me/a.dwg' && (await f.bytes()).length === 2, 'openFile → a HostFile read through the bridge');
const r = await host.save({ target: f, data: new Uint8Array([5, 5, 5]), name: 'a.dwg' });
ok(r.ok && r.how === 'written' && disk.get('/home/me/a.dwg').length === 3, 'save() writes in place');
answer = ['/home/me/new.dxf'];
const r2 = await host.saveAs({ data: 'DXF', name: 'new.dxf', types: [{ description: 'DXF', extensions: ['.dxf'] }] });
ok(r2.ok && r2.path === '/home/me/new.dxf' && new TextDecoder().decode(disk.get('/home/me/new.dxf')) === 'DXF', 'saveAs() → dialog + write');
answer = null;
const r3 = await host.saveAs({ data: 'x', name: 'x.dxf' });
ok(!r3.ok && r3.cancelled, 'a cancelled save dialog → cancelled');
const lf = await host.launchFiles();
ok(lf.length === 1 && lf[0].path === '/home/me/a.dwg', 'launchFiles() → HostFiles');

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
