// SPDX-License-Identifier: Apache-2.0
// check-16k.mjs — Google Play's 16 KB page rule, checked on a built APK or AAB (owner 2026-12-11, after Play refused
// 0.14.0's bundle: every libcadcraft_desktop_lib.so had LOAD alignment 0x1000).
//
//   node android/check-16k.mjs <file.apk|file.aab> [...]      exit 1 when any file fails
//
// For every .so in the package: each 64-bit library's LOAD segments must be aligned to 16 KB (0x4000) or more; 32-bit
// libraries are exempt from Play's rule and only reported. For an APK also the zip alignment of uncompressed libraries
// (`zipalign -c -P 16 4`, Android SDK build-tools 35 or newer) when zipalign is found. build.mjs runs this after every
// Android build and fails the build on a miss. Never answer Play's warning with "Proceed anyway": rebuild.
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';

const PT_LOAD = 1;
const MIN = 0x4000;

/** The LOAD segments' alignments of one ELF file (a Buffer): { bits, aligns[] }, or null when it is not ELF. */
export function loadAligns(buf) {
  if (buf.length < 52 || buf.readUInt32BE(0) !== 0x7f454c46) return null;
  const bits = buf[4] === 2 ? 64 : 32;
  const le = buf[5] === 1;
  const u16 = (o) => (le ? buf.readUInt16LE(o) : buf.readUInt16BE(o));
  const u32 = (o) => (le ? buf.readUInt32LE(o) : buf.readUInt32BE(o));
  const u64 = (o) => Number(le ? buf.readBigUInt64LE(o) : buf.readBigUInt64BE(o));
  const phoff = bits === 64 ? u64(0x20) : u32(0x1c);
  const phentsize = u16(bits === 64 ? 0x36 : 0x2a);
  const phnum = u16(bits === 64 ? 0x38 : 0x2c);
  const aligns = [];
  for (let i = 0; i < phnum; i++) {
    const p = phoff + i * phentsize;
    if (u32(p) !== PT_LOAD) continue;
    aligns.push(bits === 64 ? u64(p + 48) : u32(p + 28));
  }
  return { bits, aligns };
}

function zipalignTool() {
  const home = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT || (fs.existsSync('/opt/android-sdk') ? '/opt/android-sdk' : '');
  const bt = home && path.join(home, 'build-tools');
  if (!bt || !fs.existsSync(bt)) return null;
  // -P (page alignment for uncompressed .so) exists from build-tools 35.
  const v = fs.readdirSync(bt).filter((d) => parseInt(d, 10) >= 35).sort((a, b) => a.localeCompare(b, 'en', { numeric: true })).pop();
  const z = v && path.join(bt, v, process.platform === 'win32' ? 'zipalign.exe' : 'zipalign');
  return z && fs.existsSync(z) ? z : null;
}

/** Checks one package; returns { ok, lines[] } (lines = what to print). */
export function check16k(file) {
  const lines = [];
  let ok = true;
  const list = spawnSync('unzip', ['-Z1', file], { encoding: 'utf8', maxBuffer: 256 * 1024 * 1024 });
  if (list.status !== 0) return { ok: false, lines: [`${file}: cannot list it (unzip -Z1: ${list.stderr.trim()})`] };
  const libs = list.stdout.split('\n').filter((n) => /\.so$/.test(n));
  if (!libs.length) return { ok: false, lines: [`${file}: no .so inside (expected the Rust library per ABI)`] };
  for (const name of libs) {
    const r = spawnSync('unzip', ['-p', file, name], { maxBuffer: 1024 * 1024 * 1024 });
    const info = r.status === 0 ? loadAligns(r.stdout) : null;
    if (!info || !info.aligns.length) { ok = false; lines.push(`FAIL ${name}: not a readable ELF library`); continue; }
    const min = Math.min(...info.aligns);
    const shown = [...new Set(info.aligns)].map((a) => '0x' + a.toString(16)).join(',');
    if (info.bits === 64 && min < MIN) { ok = false; lines.push(`FAIL ${name}: 64-bit, LOAD align ${shown} (Play needs 0x4000 or more)`); }
    else lines.push(`ok   ${name}: ${info.bits}-bit, LOAD align ${shown}${info.bits === 32 ? ' (32-bit: exempt)' : ''}`);
  }
  if (/\.apk$/i.test(file)) {
    const z = zipalignTool();
    if (!z) lines.push('note zip alignment not checked: no zipalign from build-tools 35+ (ANDROID_HOME)');
    else {
      const r = spawnSync(z, ['-c', '-P', '16', '4', file], { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
      if (r.status === 0) lines.push(`ok   zip alignment: zipalign -c -P 16 4 (${path.basename(path.dirname(z))}) passed`);
      else { ok = false; lines.push(`FAIL zip alignment: zipalign -c -P 16 4 failed: ${(r.stdout + r.stderr).trim().split('\n').slice(-3).join(' | ')}`); }
    }
  }
  return { ok, lines };
}

if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(new URL(import.meta.url).pathname)) {
  const files = process.argv.slice(2);
  if (!files.length) { console.error('usage: node android/check-16k.mjs <file.apk|file.aab> [...]'); process.exit(2); }
  let bad = 0;
  for (const f of files) {
    const { ok, lines } = check16k(f);
    console.log(`${ok ? 'PASS' : 'FAIL'} 16 KB pages: ${f}`);
    for (const l of lines) console.log('   ' + l);
    if (!ok) bad++;
  }
  process.exit(bad ? 1 : 0);
}
