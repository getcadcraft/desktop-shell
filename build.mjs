// SPDX-License-Identifier: Apache-2.0
// build.mjs — desktop installers (docs/0.4-PART2.md W.3/W.4/W.5): one shell build + one app's browser edition + a small
// per-app config. No app code lives in the shell; the app is copied in as `app/` beside the executable.
//
//   node build.mjs <slug…|all> [--build dev|x.y] [--edition <dir>] [--target windows|linux] [--allow-gate]
//   node build.mjs studio --edition <suite folder|zip>     Studio: the hub + eight apps in one install (suite mode, hub H.9;
//                                                          the suite comes from the studio repo's pack/suite.mjs)
//
//   --build      which app build to pack (default dev). The edition comes from the site's own packer:
//                sudo -u www-data php devshell/pack.php <slug> … --edition browser --build <b>
//                (needs CADCRAFT_SITE = the site's folder; with --edition the site is not needed)
//   --edition    use an edition already packed: a folder, or a release zip (one slug only) — how CI gets it
//   --target     windows (default: NSIS .exe cross-compiled with cargo-xwin) | linux (unbundled binary, for tests)
//                | macos (on a Mac only, S.5/S.6 as Studio: universal .app + .dmg; Studio's Info.plist keys from macos/,
//                file types with macOS ranks; signed and notarized when APPLE_* are set — NOT RUN YET, no Mac here)
//                | android (Studio only, TB.2: a debug APK to try on a tablet or the emulator; with --release an AAB for
//                Google Play, signed with the owner's upload key from CC_ANDROID_KEYSTORE, CC_ANDROID_KEYSTORE_PASSWORD,
//                CC_ANDROID_KEY_ALIAS, CC_ANDROID_KEY_PASSWORD — unset = unsigned; needs ANDROID_HOME, the NDK, Java 17)
//                | ios (Studio only, TB.3 + 0.6 IPH.1: iPad and iPhone in one app, on a Mac with Xcode — see IPAD.md;
//                --sim = a simulator build, no device or team needed; --sim-device "<name>" picks the one the run line boots)
//   --release    android/ios: the store build (shell.json store:true; sign-in is ON, owner 2026-12-11) instead of a test build
//   --apk        android: the website's APK (owner, 2026-10-15: published on /download for sideloading) — a release APK with
//                sign-in like the desktop download, signed with CC_ANDROID_KEYSTORE… (refused without it: an APK signed
//                with another key could never be updated in place) → out/<Name>-<release>.apk
//   --asset-pack android --release: the suite as an install-time asset pack (module gen/android/suite) instead of the base
//                module's assets: Google Play refuses a base module over 500 MB (decimal) download (PLAY-AAB-DESIGN.md
//                stage 2). Play installs the pack with the app; the shell reads it as before. Never for the website APK.
//   --version-code N   android: Play's versionCode instead of Tauri's x*1000000+y*1000+z (a rebuild of one version: 0.14.0 → 14001)
//   (16 KB pages, owner 2026-12-11) every Android build links the Rust library with 16 KB pages (src-tauri/.cargo/config.toml) and
//                checks each APK/AAB after packaging (android/check-16k.mjs): a 64-bit .so LOAD-aligned below 0x4000, or an APK that
//                fails `zipalign -c -P 16 4`, fails the build. Play's "Proceed anyway" is never used: rebuild instead.
//   --abi        android: the Rust targets, comma-separated (default aarch64,x86_64; --release aarch64,armv7,x86_64)
//   --allow-gate build even when the license/secrets gate fails (spikes only; the result must never ship)
//   --store      a store package (S.3): shell.json store:true, never an update feed. Sign-in is ON (owner 2026-12-11; it was off until decision 11)
//                (the store updates it), out/<Name>-<release>-store-setup.exe. Give it the store edition with --edition.
//   (WebView2, 0.14, owner 2026-12-06) no Windows package carries Microsoft's WebView2 runtime any more (it was ~300 MB of every
//                setup.exe and zip). The installer uses the system's Evergreen runtime and, when that is missing, runs Microsoft's
//                bootstrapper silently (RUNTIME.md). The portable zip says "needs WebView2" (README.txt, the download page) and the
//                program shows one message with the download link when it is missing (runtime_check.rs). `--webview2-fixed <dir>`
//                and `--webview2-unchecked` from older run sheets are accepted and ignored, with a note.
//   --strict-hosts  (NET.3) shell.json carries a Content-Security-Policy connect-src from hosts.json: pages reach only the listed hosts
//   --portable   (0.7 D7.53) also the portable Windows zip: the program, app/, shell.json with "portable": true, the notices;
//                unpack anywhere and run (needs the system's WebView2 since 0.14). Its data (settings, recovery copies, recent files,
//                window places) stays in data/ beside the program. With a feed it only TELLS about a newer version (edition
//                portable: "download it"), never replaces itself. Not with --store.
//                → out/<Name>-<version>-portable.zip
//   --msix       (0.7) Studio as an MSIX too: with --store the Microsoft Store package (Partner Center's identity MSIX_*, the
//                Store signs it, updates from the Store); without, the website's package (identity MSIX_WEB_*, signed by us with
//                CC_MSIX_SIGN_COMMAND — the Azure certificate; never published unsigned or self-signed — updates through its
//                .appinstaller). Packed here with msix/pack.mjs → out/<Name>-<version>[-store].msix (+ .appinstaller for web).
//   --update-test   a TEST build for the updater on a test machine: CC_UPDATE_ENDPOINT may be http://127.0.0.1:<port>/… (the
//                plugin's insecure-transport switch is set in this build only), shell.json updates.test, outputs in
//                out/update-test/ (never where Downloads looks). Never publish one.
//   --version x.y.z   installer version + file name instead of the release's (e.g. 0.4.1 = the 0.4 apps, new installer)
//   --no-live    leave Studio Live out of the shell (cargo --no-default-features), e.g. for 0.4.1
//   --with-engines blender[,cantera]   (0.8 RE.3 / RE.4) opt in to outside-program engines: their cargo features, and their scripts from ./engines/<id>/
//                (kept in step with the site by tools/render/engines/sync.mjs). Off in every build we ship; engines.rs knows nothing of Blender without it.
//
// Out: out/<Name>-<version>-setup.exe (+ <Name>-<version>.msi when built on Windows) + out/SHA256SUMS (real checksums).
// On Linux: NSIS only, cross-compiled with cargo-xwin. On Windows (CI, .github/workflows/windows.yml): NSIS + MSI (WiX).
// Signing (W.6): set CC_SIGN_COMMAND to a command Tauri runs per file, %1 = the file (e.g. Azure Trusted Signing:
//   trusted-signing-cli -e <endpoint> -a <account> -c <profile> -d CadCraft %1). Unset = unsigned (SmartScreen warns).
// Updates (W.7; 0.7 one endpoint), off unless CC_UPDATE_PUBKEY is set (the owner's updater public key; the key pair lives in
// /var/www/CADCRAFT/secrets/updater/, `set -a; . secrets/updater/credentials.env; set +a` — SIGNING.md § Updates): shell.json
// gets updates {endpoint, pubkey, auto, edition}. The endpoint is getcadcraft.com's one update service,
// https://getcadcraft.com/api/v1/updates/{{target}}/{{arch}}/{{current_version}}?edition={edition}, or CC_UPDATE_ENDPOINT
// ({slug} replaced here, {edition} by the shell at run time, {{…}} by Tauri). Automatic checks are on by default, once a day (decision 10, owner
// 2026-10-24; CC_UPDATE_AUTO=0 starts them off). TAURI_SIGNING_PRIVATE_KEY (+ _PASSWORD) signs each updatable file and records its entry
// (updater-feed.mjs → out/updates/<slug>-<version>/), which the site publishes with the file (Downloads::publish). CC_UPDATE_NOTES
// = the release notes Studio shows beside the version on offer (else the site's default line).

import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { planEngines } from './engines-build.mjs';
import { addEntry as feedEntry } from './updater-feed.mjs';
import { pack as msixPack, unpackCheck as msixUnpackCheck } from './msix/pack.mjs';
import { appInstaller as msixAppInstaller } from './msix/appinstaller.mjs';
import { buildFolder as portableFolder, checkFolder as portableCheck } from './portable/layout.mjs';
import { buildLayout as msixLayout, checkLayout as msixCheck, identityFrom as msixIdentity } from './msix/layout.mjs';
import { shellJson } from './shell-json.mjs';
import { strictHeaders } from './hosts.mjs';
import { check16k } from './android/check-16k.mjs';

const HERE = path.dirname(new URL(import.meta.url).pathname);
// The site's folder, only needed to pack an edition (no --edition). No default: the site is not part of this repo.
const site = () => {
  const s = process.env.CADCRAFT_SITE;
  if (!s) throw new Error('CADCRAFT_SITE is not set: point it at the site\'s folder to pack an edition, or pass --edition <dir|zip>');
  return s;
};
const ALL = ['cadcraft', 'bimcraft', 'modelcraft', 'markupcraft', 'takeoffcraft', 'civilcraft', 'detailcraft', 'partcraft'];

const argv = process.argv.slice(2);
const opt = (k, d) => { const i = argv.indexOf(k); return i >= 0 ? argv.splice(i, 2)[1] : d; };
const flag = (k) => { const i = argv.indexOf(k); return i >= 0 ? (argv.splice(i, 1), true) : false; };
const BUILD = opt('--build', 'dev');
const EDITION = opt('--edition', null);
const TARGET = opt('--target', 'windows');
const ALLOW_GATE = flag('--allow-gate');
const STORE = flag('--store');
// --msix (0.7): after the Windows store build, also the folder MakeAppx packs into Studio's .msix (msix/PACK.md). Needs --store.
const MSIX = flag('--msix');
const WV2_FIXED = opt('--webview2-fixed', null);
if (WV2_FIXED || flag('--webview2-unchecked')) console.log('== note: --webview2-fixed / --webview2-unchecked are ignored since 0.14: no Windows package carries the WebView2 runtime (RUNTIME.md)');
const UPDATE_TEST = flag('--update-test');
if (UPDATE_TEST && (STORE || !process.env.CC_UPDATE_PUBKEY)) { console.error('--update-test: not with --store, and with CC_UPDATE_PUBKEY (a test feed needs the key)'); process.exit(1); }
if (!UPDATE_TEST && /^http:/.test(process.env.CC_UPDATE_ENDPOINT || '')) { console.error('CC_UPDATE_ENDPOINT is http: only an --update-test build may use one'); process.exit(1); }
// Where the files land: out/, or out/update-test/ for a test build (Downloads::sources never looks there).
const ASSET_PACK = flag('--asset-pack');
// The Play bundle goes to out/play/ (stores/play/upload.mjs looks there first), never over the release's own files in out/.
const OUT = UPDATE_TEST ? path.join(HERE, 'out', 'update-test') : ASSET_PACK ? path.join(HERE, 'out', 'play') : path.join(HERE, 'out');
const PORTABLE = flag('--portable');
// NET.3 (Lucas, Discord 2026-11-12): pages may reach only the hosts in hosts.json (CSP connect-src in shell.json). Off by default: servers the
// person types in (CivilCraft map servers) and add-ons added later from the Library are not on the list and would be refused.
const STRICT_HOSTS = flag('--strict-hosts');
// --packed-app: the installer carries the app folder as ONE zip (app.zip) that the install hook unpacks into $INSTDIR\app, so NSIS
// sees about 0.35 GB of app data instead of 1.5 GB (makensis on Linux crashes once its uncompressed input passes about 2 GB;
// 0.9: 1.5 GB suite + 0.7 GB WebView2). Windows installer only; the portable zip still takes the plain folder.
const PACKED_APP = flag('--packed-app');
if (PACKED_APP && (TARGET !== 'windows' || UPDATE_TEST)) { console.error('--packed-app: Windows installers only, not with --update-test'); process.exit(1); }
if (PORTABLE && (STORE || MSIX || TARGET !== 'windows')) { console.error('--portable: Windows, not with --store / --msix'); process.exit(1); }
const VERSION = opt('--version', null);
// --no-live: build the shell without Studio Live (cargo --no-default-features): 0.4.x point releases.
const NO_LIVE = flag('--no-live');
// --with-engines blender[,cantera]: the opt-in outside-program engines (0.8 RE.3 / RE.4, engines-build.mjs). None in any build we ship.
const WITH_ENGINES = (opt('--with-engines', '') || '').split(',').map((x) => x.trim()).filter(Boolean);
const ENGINE_PLAN = planEngines(WITH_ENGINES, { root: HERE });
if (ENGINE_PLAN.problems.length) { for (const p of ENGINE_PLAN.problems) console.error(p); process.exit(1); }
// Tablets (docs/0.5-PART3.md track TB): Studio only.
const MOBILE = TARGET === 'android' || TARGET === 'ios';
const RELEASE = flag('--release');
// ios: --sim builds for the Simulator on the Mac (Apple silicon) instead of a device: no iPad/iPhone and no signing team needed.
// One build runs on both (TARGETED_DEVICE_FAMILY "1,2"); --sim-device only names the simulator in the printed run line.
const SIM = flag('--sim');
const SIM_DEVICE = opt('--sim-device', 'iPad Pro 13-inch (M4)');
const SIDELOAD = flag('--apk');
if (ASSET_PACK && !(TARGET === 'android' && RELEASE)) { console.error('--asset-pack: --target android --release only (asset packs exist only in a Play bundle)'); process.exit(1); }
if (SIDELOAD && (TARGET !== 'android' || RELEASE)) { console.error('--apk: --target android, without --release (that is the store AAB)'); process.exit(1); }
const ABI = opt('--abi', null);
// --version-code N (android): Play's versionCode instead of Tauri's (major*1000000 + minor*1000 + patch, 0.14.0 = 14000). A rebuild
// of the same version for Play needs a higher one (owner 2026-12-11: 0.14.0 rebuilt with 16 KB pages = 14001); versionName stays x.y.z.
const VERSION_CODE = opt('--version-code', null);
if (VERSION_CODE && (TARGET !== 'android' || !/^[1-9]\d{0,9}$/.test(VERSION_CODE))) { console.error('--version-code: --target android, a positive whole number'); process.exit(1); }
const featureArgs = NO_LIVE || ENGINE_PLAN.features.length ? ['--', ...(NO_LIVE ? ['--no-default-features'] : []), ...(ENGINE_PLAN.features.length ? ['--features', ENGINE_PLAN.features.join(',')] : [])] : [];
if (VERSION && !/^\d+\.\d+\.\d+$/.test(VERSION)) { console.error('--version takes x.y.z'); process.exit(1); }
// The folder an install of 0.13 or older kept its own WebView2 runtime in (removed on update, below).
const WV2_DIR = 'webview2';
// Before 0.14 the installer carried the runtime through a symlink here; a stale one must not reach tauri-build.
fs.rmSync(path.join(HERE, 'src-tauri', WV2_DIR), { force: true });
const slugs = argv.includes('all') ? ALL : argv;
if (slugs.includes('studio') && (slugs.length !== 1 || !EDITION)) { console.error('studio builds alone, from --edition <suite>'); process.exit(1); }
if (!slugs.length || slugs.some((s) => !ALL.includes(s) && s !== 'studio')) {
  console.error('usage: node build.mjs <slug…|all> [--build dev|x.y] [--edition <dir>] [--target windows|linux] [--allow-gate]');
  process.exit(1);
}
if (EDITION && slugs.length !== 1) { console.error('--edition takes one slug'); process.exit(1); }
if (MOBILE && (slugs.length !== 1 || slugs[0] !== 'studio')) { console.error(`--target ${TARGET}: Studio only (node build.mjs studio --edition <suite> --target ${TARGET})`); process.exit(1); }
if (TARGET === 'ios' && process.platform !== 'darwin') { console.error('--target ios builds on a Mac only (Xcode): see IPAD.md'); process.exit(1); }
if (!EDITION) try { site(); } catch (e) { console.error(e.message); process.exit(1); }

const APPS = JSON.parse(fs.readFileSync(path.join(HERE, 'apps.json'), 'utf8'));
// Studio registers every app's types once: own ones as the default, polite ones when free, the rest (.pdf too) Open with.
{
  const own = new Set(), polite = new Set(), all = new Set();
  for (const a of ALL) {
    const f = APPS[a].files;
    f.own.forEach((x) => own.add(x)); f.polite.forEach((x) => polite.add(x));
    [...f.own, ...f.polite, ...f.openWith].forEach((x) => all.add(x));
  }
  for (const x of own) polite.delete(x);
  APPS.studio = { files: { own: [...own], polite: [...polite], openWith: [...all].filter((x) => !own.has(x) && !polite.has(x)) } };
}
const SHELL_VERSION = JSON.parse(fs.readFileSync(path.join(HERE, 'src-tauri/tauri.conf.json'), 'utf8')).version;
const run = (cmd, args, o = {}) => {
  const r = spawnSync(cmd, args, { stdio: 'inherit', ...o });
  if (r.status !== 0 && !o.allowFail) throw new Error(`${cmd} ${args.join(' ')} → exit ${r.status}`);
  return r.status;
};
// The Python that draws the icons (make-icon.py needs Pillow). PYTHON picks another one; on a Mac /usr/bin/python3 is only a
// launcher, and the Python it starts may not be the one Pillow was installed for (owner's Mac mini, 2026-10-15).
const PYTHON = process.env.PYTHON || 'python3';
{
  const probe = spawnSync(PYTHON, ['-c', 'import PIL'], { stdio: 'ignore' });
  if (probe.status !== 0 && !argv.includes('--help')) {
    const exe = spawnSync(PYTHON, ['-c', 'import sys; print(sys.executable)'], { encoding: 'utf8' }).stdout?.trim() || PYTHON;
    console.error(`Pillow is missing for ${exe} (the icons need it). Install it for that Python:\n  ${exe} -m pip install --user pillow\nor point PYTHON at a Python that has it: PYTHON=/path/to/python3 node build.mjs …`);
    process.exit(1);
  }
}
/** The one update endpoint (0.7, owner 2026-10-24): {slug} here, {edition} by the shell, {{target}} {{arch}} {{current_version}} by Tauri. */
const updateEndpoint = (slug) => (process.env.CC_UPDATE_ENDPOINT || 'https://getcadcraft.com/api/v1/updates/{{target}}/{{arch}}/{{current_version}}?app={slug}&edition={edition}').replaceAll('{slug}', slug);
const cargoEnv = { ...process.env, PATH: `${process.env.HOME}/.cargo/bin:${process.env.PATH}`, XWIN_ACCEPT_LICENSE: '1' };

/** The browser edition for one app: packed by the site's own packer (and its license/secrets gate). */
function edition(slug) {
  if (EDITION && /\.zip$/i.test(EDITION)) {
    const dir = path.join(HERE, 'stage', '_zip', slug);
    fs.rmSync(dir, { recursive: true, force: true });
    fs.mkdirSync(dir, { recursive: true });
    if (process.platform === 'win32') run('tar', ['-xf', path.resolve(EDITION), '-C', dir]);
    else run('unzip', ['-q', path.resolve(EDITION), '-d', dir]);
    const find = (d) => fs.existsSync(path.join(d, 'index.html')) && fs.existsSync(path.join(d, 'release.json')) ? d
      : fs.readdirSync(d, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => find(path.join(d, e.name))).find(Boolean);
    const root = find(dir);
    if (!root) throw new Error(`${slug}: no edition (index.html + release.json) in ${EDITION}`);
    return root;
  }
  if (EDITION) return path.resolve(EDITION);
  const SITE = site();
  const out = path.join(SITE, 'tmp/desktop-editions', slug);
  const status = run('sudo', ['-u', 'www-data', 'php', path.join(SITE, 'devshell/pack.php'), slug, out, '--edition', 'browser', '--build', BUILD, '--force'], { allowFail: true });
  if (status === 2 && !ALLOW_GATE) throw new Error(`${slug}: the license/secrets gate failed — not building an installer from it`);
  if (status !== 0 && status !== 2) throw new Error(`${slug}: pack failed (${status})`);
  const dir = path.join(out, 'browser-edition', `v${BUILD}`);
  if (!fs.existsSync(path.join(dir, 'index.html'))) throw new Error(`${slug}: no edition at ${dir}`);
  return dir;
}

/** Version for the installer: a release "0.4" → 0.4.0; dev builds carry the shell's version and say "dev" in the file name. */
const semver = (release) => (/^\d+\.\d+(\.\d+)?$/.test(release) ? (release.split('.').length === 2 ? `${release}.0` : release) : SHELL_VERSION);

/** NSIS hook, Studio only (docs/0.5-PLAN.md SD.8): before Studio's files go in, the separate per-app installs it
 *  replaces (0.4: CadCraft-0.4-setup.exe …) are found and, after one question, removed with their own uninstaller,
 *  silently. Only ours: the uninstall entry's Publisher is CadCraft and the folder holds shell.json. Their data stays
 *  (a silent Tauri uninstall never ticks "Delete the application data"): Studio carries it over at its first start
 *  (src-tauri/src/carry.rs; checked by test/e2e.mjs on Linux). An app that is open is never closed for the person: they close it and retry, or it stays.
 *  Silent (/S) and passive (/P) installs remove without asking and skip open apps. Runs before POSTINSTALL, so the old
 *  apps give back .dwg/.ifc/… before Studio's polite types look for a free default. */
function replaceHooks(names) {
  const U = 'Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall';
  const L = ['Var CcOldDir', 'Var CcOldNames', 'Var CcOldRun'];
  // $CcOldDir = the folder of our own per-app install of NAME, else "".
  L.push('!macro CcOldFind NAME',
    '  StrCpy $CcOldDir ""',
    `  ReadRegStr $R0 HKCU "${U}\\\${NAME}" "Publisher"`,
    `  ReadRegStr $R1 HKCU "${U}\\\${NAME}" "InstallLocation"`,
    '  StrCpy $R2 $R1 1',
    "  ${If} $R2 == '\"'",
    '    StrCpy $R1 $R1 -1 1',
    '  ${EndIf}',
    '  ${If} $R0 == "CadCraft"',
    '  ${AndIf} $R1 != ""',
    '  ${AndIf} $R1 != $INSTDIR',
    '  ${AndIf} ${FileExists} "$R1\\shell.json"',
    '  ${AndIf} ${FileExists} "$R1\\uninstall.exe"',
    '    StrCpy $CcOldDir $R1',
    '  ${EndIf}',
    '!macroend');
  // $CcOldRun = 1 when EXE is running (the Restart Manager check Tauri's own CheckIfAppIsRunning uses, without the kill).
  L.push('!macro CcOldRunning EXE',
    '  StrCpy $CcOldRun 0',
    '  !insertmacro RestartManager_StartSession $R0',
    '  ${If} $R0 != ""',
    '    !insertmacro RestartManager_RegisterFile $R0 "${EXE}"',
    '    ${If} $0 = 0',
    "      System::Call 'RSTRTMGR::RmGetList(p R0, *i .r1, *i .r2, p 0, *i .r3) i .r0'",
    '      ${If} $0 = ${ERROR_MORE_DATA}',
    '        StrCpy $CcOldRun 1',
    '      ${EndIf}',
    '    ${EndIf}',
    '    !insertmacro RestartManager_EndSession $R0',
    '  ${EndIf}',
    '!macroend');
  // _?= runs the uninstaller in place and waits for it (otherwise it copies itself to TEMP and returns at once).
  L.push('!macro CcOldRemove NAME',
    '  !insertmacro CcOldFind "${NAME}"',
    '  ${If} $CcOldDir != ""',
    '    cc_old_check_${NAME}:',
    '    !insertmacro CcOldRunning "$CcOldDir\\${NAME}.exe"',
    '    ${If} $CcOldRun = 1',
    '      IfSilent cc_old_skip_${NAME}',
    '      StrCmp $PassiveMode 1 cc_old_skip_${NAME}',
    '      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${NAME} is open. Save your work and close ${NAME}, then choose Retry.$\\r$\\n$\\r$\\nCancel keeps ${NAME} installed beside Studio." IDRETRY cc_old_check_${NAME}',
    '      Goto cc_old_skip_${NAME}',
    '    ${EndIf}',
    '    DetailPrint "Removing ${NAME}: it is part of CadCraft Studio now"',
    "    ExecWait '\"$CcOldDir\\uninstall.exe\" /S _?=$CcOldDir' $R0",
    '    ${If} $R0 = 0',
    '      Delete "$CcOldDir\\uninstall.exe"',
    '      RMDir "$CcOldDir"',
    '    ${EndIf}',
    '    cc_old_skip_${NAME}:',
    '  ${EndIf}',
    '!macroend');
  L.push('!macro NSIS_HOOK_PREINSTALL');
  for (const r of ['$0', '$1', '$2', '$3', '$R0', '$R1', '$R2']) L.push(`  Push ${r}`);
  L.push('  StrCpy $CcOldNames ""');
  for (const n of names) {
    L.push(`  !insertmacro CcOldFind "${n}"`, '  ${If} $CcOldDir != ""', `    StrCpy $CcOldNames "$CcOldNames, ${n}"`, '  ${EndIf}');
  }
  L.push('  ${If} $CcOldNames != ""',
    '    StrCpy $CcOldNames $CcOldNames "" 2',
    '    IfSilent cc_old_go',
    '    StrCmp $PassiveMode 1 cc_old_go',
    '    MessageBox MB_YESNO|MB_ICONQUESTION "CadCraft Studio has all eight apps in one install.$\\r$\\n$\\r$\\nRemove the separate apps installed before ($CcOldNames)? Your settings, recent files and recovery copies come over to Studio." IDYES cc_old_go',
    '    Goto cc_old_done',
    '    cc_old_go:');
  for (const n of names) L.push(`    !insertmacro CcOldRemove "${n}"`);
  L.push('    cc_old_done:', '  ${EndIf}');
  for (const r of ['$R2', '$R1', '$R0', '$3', '$2', '$1', '$0']) L.push(`  Pop ${r}`);
  L.push('!macroend');
  return L;
}

/** NSIS hook: polite file associations (W.4). Every type → "Open with"; `own` types → our default; `polite` types → our
 *  default only when nothing else claimed them. Uninstall takes back only what is still ours. */
/** Paths under dir that Windows cannot create or would merge (same rules as the site's devshell/edition.php edition_unportable_names). */
function unportableNames(dir) {
  const bad = [], seen = new Map();
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const full = path.join(d, e.name), rel = path.relative(dir, full);
      if (/[<>:"|?*\\\x00-\x1f]/.test(e.name)) bad.push(`${rel} (a character Windows does not allow)`);
      else if (/^(con|prn|aux|nul|com[0-9]|lpt[0-9])(\..*)?$/i.test(e.name)) bad.push(`${rel} (a reserved Windows name)`);
      else if (/[. ]$/.test(e.name)) bad.push(`${rel} (ends in a dot or a space)`);
      if (rel.length > 180) bad.push(`${rel} (path over 180 characters)`);
      const k = rel.toLowerCase();
      if (seen.has(k)) bad.push(`${rel} (differs only by case from ${seen.get(k)})`);
      seen.set(k, rel);
      if (e.isDirectory()) walk(full);
    }
  };
  if (fs.existsSync(dir)) walk(dir);
  return bad;
}

/** NSIS lines (inside NSIS_HOOK_POSTINSTALL): is the Evergreen WebView2 runtime there? If not, fetch Microsoft's small setup and
 *  run it. Looks in the machine and user registry, in the 64-bit and the 32-bit view, and for the runtime's program on disk, so a
 *  runtime registered any usual way counts. Every failure is a status line, never an Abort. */
function webview2Hook() {
  const G = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
  const K = `SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\${G}`;
  const L = [];
  // $R8 = 1 when the runtime is found. Registers are saved and restored around the block.
  const probe = (tag) => [
    '  StrCpy $R8 0',
    ...['64', '32'].flatMap((v) => [`  SetRegView ${v}`, ...['HKLM', 'HKCU'].flatMap((h, i) => [
      `  ReadRegStr $R9 ${h} "${K}" "pv"`,
      `  StrCmp $R9 "" wv2_${tag}_${v}_${i}`,
      `  StrCmp $R9 "0.0.0.0" wv2_${tag}_${v}_${i}`,
      '  StrCpy $R8 1',
      `  wv2_${tag}_${v}_${i}:`,
    ])]),
    '  SetRegView 32',
    '  ${If} $R8 = 0',
    '    ${If} ${FileExists} "$PROGRAMFILES32\\Microsoft\\EdgeWebView\\Application\\*.*"',
    '      StrCpy $R8 1',
    '    ${ElseIf} ${FileExists} "$PROGRAMFILES64\\Microsoft\\EdgeWebView\\Application\\*.*"',
    '      StrCpy $R8 1',
    '    ${EndIf}',
    '  ${EndIf}',
  ];
  L.push('  Push $R8', '  Push $R9', '  Push $1');
  L.push(...probe('a'));
  L.push('  ${If} $R8 = 0',
    '    DetailPrint "Installing the Microsoft Edge WebView2 Runtime..."',
    '    Delete "$TEMP\\MicrosoftEdgeWebview2Setup.exe"',
    '    nsExec::ExecToLog \'"$SYSDIR\\curl.exe" -L -s -f -o "$TEMP\\MicrosoftEdgeWebview2Setup.exe" "https://go.microsoft.com/fwlink/p/?LinkId=2124703"\'',
    '    Pop $1',
    '    ${If} $1 = 0',
    '      ExecWait \'"$TEMP\\MicrosoftEdgeWebview2Setup.exe" /silent /install\' $1',
    '    ${EndIf}',
    '    Delete "$TEMP\\MicrosoftEdgeWebview2Setup.exe"');
  L.push(...probe('b').map((s) => '  ' + s));
  L.push('    ${If} $R8 = 1',
    '      DetailPrint "WebView2 Runtime: ready."',
    '    ${Else}',
    '      DetailPrint "WebView2 Runtime could not be installed here. CadCraft Studio will say what to install when it starts."',
    '    ${EndIf}',
    '  ${Else}',
    '    DetailPrint "WebView2 Runtime: already installed."',
    '  ${EndIf}',
    '  Pop $1', '  Pop $R9', '  Pop $R8');
  return L;
}

function hooks(slug, name, exe, apps = [], packed = false) {
  const f = APPS[slug].files;
  const types = APPS._types;
  const all = [...f.own, ...f.polite, ...f.openWith];
  const cls = (ext) => `CadCraft.${slug}.${ext}`;
  const L = [];
  L.push('; Generated by desktop-shell/build.mjs — file types for ' + name + ' (docs/0.4-PART2.md W.4).');
  // SD.8 (Studio): the separate 0.4 apps it replaces are removed first (after one question), before POSTINSTALL claims types.
  if (apps.length) L.push(...replaceHooks(apps.map((a) => a.name)));
  L.push('!macro NSIS_HOOK_POSTINSTALL');
  L.push(...webview2Hook());
  // 0.14: an update over 0.13 or older leaves that install's own WebView2 runtime behind (about 700 MB on disk): the new program
  // uses the system's, so the old folder and its notice go. Nothing to do on a first install.
  L.push(`  RMDir /r "$INSTDIR\\${WV2_DIR}"`);
  L.push('  Delete "$INSTDIR\\WebView2-NOTICE.txt"');
  if (packed) {
    // --packed-app: app.zip (the whole app folder) is the one resource; unpack it beside the program. The path goes in through an
    // environment variable so a quote in the install path cannot break the command. A failed unpack stops the install.
    // 2026-11-30 (owner, a tester's "could not unpack its files (code 1)" on Windows): the unpack overwrites what RMDir could not remove
    // (a file held by a scanner or a still-closing Studio), falls back to Windows' own tar.exe when PowerShell is blocked or fails, and the
    // message says why. PowerShell's `$` is written `$$` (NSIS's literal dollar); no single quote inside the command (NSIS's delimiter).
    L.push('  DetailPrint "Unpacking the apps…"',
      '  RMDir /r "$INSTDIR\\app"',
      '  CreateDirectory "$INSTDIR\\app"',
      '  System::Call \'Kernel32::SetEnvironmentVariable(t "CC_APP_ZIP", t "$INSTDIR\\app.zip")\'',
      '  System::Call \'Kernel32::SetEnvironmentVariable(t "CC_APP_DIR", t "$INSTDIR\\app")\'',
      `  nsExec::ExecToStack 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "try { Add-Type -AssemblyName System.IO.Compression.FileSystem; $$z = [System.IO.Compression.ZipFile]::OpenRead($$env:CC_APP_ZIP); try { foreach ($$e in $$z.Entries) { $$p = [System.IO.Path]::Combine($$env:CC_APP_DIR, $$e.FullName); if ($$e.FullName.EndsWith([char]47)) { [void][System.IO.Directory]::CreateDirectory($$p); continue }; [void][System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($$p)); [System.IO.Compression.ZipFileExtensions]::ExtractToFile($$e, $$p, $$true) } } finally { $$z.Dispose() } } catch { Write-Output $$_.Exception.Message; exit 1 }"'`,
      '  Pop $R0',
      '  Pop $R1',
      '  ${If} $R0 != 0',
      '    DetailPrint "PowerShell could not unpack the apps ($R0): $R1. Trying tar."',
      '    nsExec::ExecToStack \'"$SYSDIR\\tar.exe" -xf "$INSTDIR\\app.zip" -C "$INSTDIR\\app"\'',
      '    Pop $R0',
      '    Pop $R2',
      '    ${If} $R0 != 0',
      '      StrCpy $R1 "$R1 / tar: $R2"',
      '    ${EndIf}',
      '  ${EndIf}',
      '  Delete "$INSTDIR\\app.zip"',
      '  ${If} $R0 != 0',
      '    RMDir /r "$INSTDIR\\app"',
      `    MessageBox MB_OK|MB_ICONSTOP "${name} could not unpack its files (code $R0).$\\r$\\n$\\r$\\n$R1$\\r$\\n$\\r$\\nThe install did not finish. Close ${name} if it is open, then run the installer again."`,
      '    Abort',
      '  ${EndIf}');
  }
  L.push(`  WriteRegStr SHCTX "Software\\Classes\\Applications\\${exe}.exe" "FriendlyAppName" "${name}"`);
  L.push(`  WriteRegStr SHCTX "Software\\Classes\\Applications\\${exe}.exe\\shell\\open\\command" "" '"$INSTDIR\\${exe}.exe" "%1"'`);
  for (const ext of all) {
    L.push(`  WriteRegStr SHCTX "Software\\Classes\\${cls(ext)}" "" "${types[ext] || ext.toUpperCase() + ' file'}"`);
    L.push(`  WriteRegStr SHCTX "Software\\Classes\\${cls(ext)}\\DefaultIcon" "" '"$INSTDIR\\${exe}.exe",0'`);
    L.push(`  WriteRegStr SHCTX "Software\\Classes\\${cls(ext)}\\shell\\open" "" "Open with ${name}"`);
    L.push(`  WriteRegStr SHCTX "Software\\Classes\\${cls(ext)}\\shell\\open\\command" "" '"$INSTDIR\\${exe}.exe" "%1"'`);
    L.push(`  WriteRegStr SHCTX "Software\\Classes\\.${ext}\\OpenWithProgids" "${cls(ext)}" ""`);
    L.push(`  WriteRegStr SHCTX "Software\\Classes\\Applications\\${exe}.exe\\SupportedTypes" ".${ext}" ""`);
  }
  for (const ext of f.own) L.push(`  WriteRegStr SHCTX "Software\\Classes\\.${ext}" "" "${cls(ext)}"`);
  for (const ext of f.polite) {
    L.push(`  ReadRegStr $R0 HKCR ".${ext}" ""`);
    L.push(`  StrCmp $R0 "" 0 +2`);
    L.push(`    WriteRegStr SHCTX "Software\\Classes\\.${ext}" "" "${cls(ext)}"`);
  }
  if (slug === 'studio') {
    // ccstudio:// links (LV.25: "Open in Studio" on getcadcraft.com/live/<room>): the browser starts Studio with the link.
    L.push(`  WriteRegStr SHCTX "Software\\Classes\\ccstudio" "" "URL:${name} link"`);
    L.push(`  WriteRegStr SHCTX "Software\\Classes\\ccstudio" "URL Protocol" ""`);
    L.push(`  WriteRegStr SHCTX "Software\\Classes\\ccstudio\\DefaultIcon" "" '"$INSTDIR\\${exe}.exe",0'`);
    L.push(`  WriteRegStr SHCTX "Software\\Classes\\ccstudio\\shell\\open\\command" "" '"$INSTDIR\\${exe}.exe" "%1"'`);
    // Studio Live (LV.13): let Studio host on private networks only, for this program only (no port: the session
    // server binds a free one). Needs an elevated installer; a per-user install isn't, so this fails quietly and
    // Windows asks once instead, the first time Studio hosts ("allow on private networks").
    L.push(`  nsExec::Exec 'netsh advfirewall firewall delete rule name="${name}" program="$INSTDIR\\${exe}.exe"'`);
    L.push('  Pop $R0');
    L.push(`  nsExec::Exec 'netsh advfirewall firewall add rule name="${name}" dir=in action=allow program="$INSTDIR\\${exe}.exe" profile=private enable=yes'`);
    L.push('  Pop $R0');
  }
  if (apps.length) {
    // SD.6: a Start menu shortcut per app ("CadCraft", "BimCraft", …) that opens Studio straight into it, in a folder of
    // its own so it never collides with a 0.4 per-app install's own shortcut.
    L.push(`  CreateDirectory "$SMPROGRAMS\\${name}"`);
    for (const a of apps) L.push(`  CreateShortCut "$SMPROGRAMS\\${name}\\${a.name}.lnk" "$INSTDIR\\${exe}.exe" "--app=${a.slug}" "$INSTDIR\\appicons\\${a.slug}.ico" 0`);
  }
  L.push(`  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'`);
  L.push('!macroend');
  L.push('!macro NSIS_HOOK_PREUNINSTALL');
  if (packed) L.push('  RMDir /r "$INSTDIR\\app"');   // unpacked at install, so not in the uninstaller's file list
  for (const ext of all) {
    L.push(`  ReadRegStr $R0 SHCTX "Software\\Classes\\.${ext}" ""`);
    L.push(`  StrCmp $R0 "${cls(ext)}" 0 +2`);
    L.push(`    DeleteRegValue SHCTX "Software\\Classes\\.${ext}" ""`);
    L.push(`  DeleteRegValue SHCTX "Software\\Classes\\.${ext}\\OpenWithProgids" "${cls(ext)}"`);
    L.push(`  DeleteRegKey /ifempty SHCTX "Software\\Classes\\.${ext}\\OpenWithProgids"`);
    L.push(`  DeleteRegKey /ifempty SHCTX "Software\\Classes\\.${ext}"`);
    L.push(`  DeleteRegKey SHCTX "Software\\Classes\\${cls(ext)}"`);
  }
  L.push(`  DeleteRegKey SHCTX "Software\\Classes\\Applications\\${exe}.exe"`);
  if (apps.length) {
    for (const a of apps) L.push(`  Delete "$SMPROGRAMS\\${name}\\${a.name}.lnk"`);
    L.push(`  RMDir "$SMPROGRAMS\\${name}"`);   // only when empty
  }
  if (slug === 'studio') {
    // The firewall rule (only there if the install was elevated) and any rule Windows' own prompt made for this program.
    L.push(`  nsExec::Exec 'netsh advfirewall firewall delete rule name=all program="$INSTDIR\\${exe}.exe"'`);
    L.push('  Pop $R0');
  }
  if (slug === 'studio') {   // only while it is still ours (another Studio install may have taken it over)
    L.push(`  ReadRegStr $R0 SHCTX "Software\\Classes\\ccstudio\\shell\\open\\command" ""`);
    L.push(`  StrCmp $R0 '"$INSTDIR\\${exe}.exe" "%1"' 0 +2`);
    L.push(`    DeleteRegKey SHCTX "Software\\Classes\\ccstudio"`);
  }
  L.push(`  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'`);
  L.push('!macroend');
  return L.join('\r\n') + '\r\n';
}

/** iPad + iPhone (TB.3, 0.6 IPH.1; on a Mac with Xcode; IPAD.md): the suite and shell.json as the app bundle's resources (plain files there,
 *  read by protocol.rs like the desktop's app/ folder), the Xcode project in src-tauri/gen/apple (made once on the Mac by
 *  `cargo tauri ios init`, then committed). Test build: a development-signed build for a device; --release: the App Store
 *  Connect export (TestFlight). Signing: the owner's team (APPLE_DEVELOPMENT_TEAM, or the project's own setting). */
/** D7.53: the portable zip next to the installer (portable/layout.mjs): the folder, its check, then `zip`. */
function portableZip({ slug, name, exe, fileVersion, version, release, stage, exePath, updates }) {
  const out = OUT;
  const dir = portableFolder({ out, name, version: fileVersion, exe, updates, from: { exePath, stage, shellDir: HERE } });
  const problems = portableCheck(dir, { exe });
  if (problems.length) throw new Error(`the portable folder is wrong:\n  - ${problems.join('\n  - ')}`);
  const zip = path.join(out, `${name}-${fileVersion}-portable.zip`);
  fs.rmSync(zip, { force: true });
  run('zip', ['-qr', '-X', zip, path.basename(dir)], { cwd: path.dirname(dir) });
  fs.rmSync(path.dirname(dir), { recursive: true, force: true });
  console.log(`   → ${path.relative(HERE, zip)} (${(fs.statSync(zip).size / 1048576).toFixed(1)} MB, portable)`);
  // Its update entry: the portable copy never installs it, but the endpoint answers with the file and its signature like any
  // other edition (the signature also lets anyone check the zip with the public key).
  if (updates && process.env.TAURI_SIGNING_PRIVATE_KEY) {
    signFile(zip);
    const r = feedEntry({ out, slug, version, edition: 'portable', target: 'windows', arch: 'x86_64', published: path.basename(zip).replace(/ /g, '-'), file: zip, sig: zip + '.sig', notes: process.env.CC_UPDATE_NOTES || undefined });
    console.log(`   → ${path.relative(HERE, r.file)} (update entry: portable)`);
  }
}

/** Sign a file for the updater with the owner's key (`tauri signer sign` → <file>.sig). The CLI's sign command wants the key's
 *  text, not its path, in TAURI_SIGNING_PRIVATE_KEY; the path form (credentials.env) is read here. */
function signFile(file) {
  const k = process.env.TAURI_SIGNING_PRIVATE_KEY;
  const key = fs.existsSync(k) ? fs.readFileSync(k, 'utf8').trim() : k;
  run('cargo', ['tauri', 'signer', 'sign', file], { cwd: path.join(HERE, 'src-tauri'), env: { ...cargoEnv, TAURI_SIGNING_PRIVATE_KEY: key }, stdio: ['ignore', 'ignore', 'inherit'] });
  if (!fs.existsSync(file + '.sig')) throw new Error(`no signature written for ${file}`);
}

function buildIos({ slug, ed, name, release, version, fileVersion, stage, tauriDir }) {
  if (!fs.existsSync(path.join(tauriDir, 'gen/apple'))) throw new Error('no src-tauri/gen/apple: run `cargo tauri ios init` once on the Mac and commit it (IPAD.md)');
  fs.mkdirSync(stage, { recursive: true });
  const app = path.join(stage, 'app');
  if (!fs.existsSync(path.join(app, 'index.html'))) fs.cpSync(ed, app, { recursive: true, dereference: true });
  for (const f of ['.htaccess', 'web.config', 'INSTALL.md', 'sw.js']) fs.rmSync(path.join(app, f), { force: true });
  const manifests = fs.readdirSync(path.join(app, 'apps')).flatMap((a) => {
    const d = path.join(app, 'apps', a, 'assets/apps', a);
    return fs.existsSync(d) ? fs.readdirSync(d).map((v) => path.join(d, v, 'manifest.json')).filter((f) => fs.existsSync(f)) : [];
  });
  const isolate = manifests.map((f) => JSON.parse(fs.readFileSync(f, 'utf8')).isolate).find(Boolean);
  const headers = { ...(isolate ? { 'Cross-Origin-Opener-Policy': 'same-origin', 'Cross-Origin-Embedder-Policy': isolate } : {}), ...(STRICT_HOSTS ? strictHeaders(slug) : {}) };
  fs.writeFileSync(path.join(stage, 'shell.json'), JSON.stringify({ app: slug, name, version: release, headers, suite: true,
    ...(RELEASE ? { store: true } : {}) }, null, 2));
  const rel2 = (p) => path.relative(tauriDir, p);
  const cfgFile = path.join(stage, 'tauri.override.json');
  fs.writeFileSync(cfgFile, JSON.stringify({ version, bundle: { resources: {
    [rel2(app) + '/']: 'app/', [rel2(path.join(stage, 'shell.json'))]: 'shell.json',
    [rel2(THIRD_PARTY)]: 'THIRD_PARTY.md', [rel2(path.join(HERE, 'LICENSE'))]: 'LICENSE',
  } } }, null, 2));
  run(PYTHON, [path.join(HERE, 'make-icon.py'), slug, path.join(stage, 'icon.png')]);
  run('cargo', ['tauri', 'icon', path.join(stage, 'icon.png'), '-o', path.join(stage, 'icons')], { cwd: tauriDir, env: cargoEnv, stdio: 'ignore' });
  const iosIcons = path.join(stage, 'icons/ios');
  const appIcon = path.join(tauriDir, 'gen/apple/Assets.xcassets/AppIcon.appiconset');
  if (fs.existsSync(iosIcons) && fs.existsSync(appIcon)) for (const f of fs.readdirSync(iosIcons)) fs.copyFileSync(path.join(iosIcons, f), path.join(appIcon, f));
  if (SIM) {
    // The Simulator (owner, 2026-10-15: no iPad to test on). A debug build for aarch64-sim; the .app goes to out/ and is
    // installed with simctl on any iPad or iPhone simulator. If this Tauri CLI can't make a simulator build, `cargo tauri ios
    // dev` with the same config runs it.
    run('cargo', ['tauri', 'ios', 'build', '--debug', '--target', 'aarch64-sim', '--config', cfgFile, ...featureArgs], { cwd: HERE, env: cargoEnv, allowFail: true });
    const apps = [];
    const walk = (d, depth = 0) => {
      if (!fs.existsSync(d) || depth > 6) return;
      for (const e of fs.readdirSync(d, { withFileTypes: true })) {
        const p = path.join(d, e.name);
        if (e.isDirectory() && e.name.endsWith('.app')) apps.push(p); else if (e.isDirectory()) walk(p, depth + 1);
      }
    };
    walk(path.join(tauriDir, 'gen/apple/build'));
    const built = apps.filter((a) => /sim/i.test(a)).sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)[0];
    if (!built) {
      console.error(`No simulator .app found. Run it on the simulator directly instead:\n  cargo tauri ios dev --config ${cfgFile} "${SIM_DEVICE}"\n(list simulators: xcrun simctl list devices available | grep -E 'iPad|iPhone')`);
      throw new Error(`${slug}: no simulator build`);
    }
    const dest = path.join(OUT, `${name.replace(/ /g, '-')}-${fileVersion}-ios-simulator.app`);
    fs.rmSync(dest, { recursive: true, force: true });
    fs.cpSync(built, dest, { recursive: true });
    checkAppleBundle(dest);
    console.log(`   → ${path.relative(HERE, dest)}\n   Run it:  open -a Simulator;  xcrun simctl boot "${SIM_DEVICE}";  xcrun simctl install booted "${dest}";  xcrun simctl launch booted com.getcadcraft.studio`);
    return;
  }
  run('cargo', ['tauri', 'ios', 'build', ...(RELEASE ? ['--export-method', 'app-store-connect'] : ['--debug']), '--target', 'aarch64',
    '--config', cfgFile, ...featureArgs], { cwd: HERE, env: cargoEnv });
  const outDir = path.join(tauriDir, 'gen/apple/build/arm64');
  const ipa = fs.existsSync(outDir) ? fs.readdirSync(outDir).filter((f) => f.endsWith('.ipa')).map((f) => path.join(outDir, f))[0] : null;
  if (!ipa) throw new Error(`${slug}: no .ipa under ${outDir}`);
  const dest = path.join(OUT, `${name.replace(/ /g, '-')}-${fileVersion}${RELEASE ? '' : '-ios-test'}.ipa`);
  fs.copyFileSync(ipa, dest);
  checkAppleBundle(dest);
  console.log(`   → ${path.relative(HERE, dest)} (${(fs.statSync(dest).size / 1048576).toFixed(1)} MB)`);
}

/** IPH.1: what Xcode actually wrote into the app (Mac only: plutil). iPhone + iPad, the orientations, the local network keys and
 *  the privacy manifest must all be in the built bundle; a project that drifted (a re-run `cargo tauri ios init`, an Xcode edit)
 *  fails here instead of in App Store review. An .ipa is a zip with Payload/<app>.app inside. */
function checkAppleBundle(appOrIpa) {
  let app = appOrIpa, tmp = null;
  if (appOrIpa.endsWith('.ipa')) {
    tmp = fs.mkdtempSync(path.join(HERE, 'stage', 'ipa-check-'));
    run('unzip', ['-q', appOrIpa, '-d', tmp]);
    const pay = path.join(tmp, 'Payload');
    app = path.join(pay, fs.readdirSync(pay).find((f) => f.endsWith('.app')));
  }
  try {
    const r = spawnSync('plutil', ['-convert', 'json', '-o', '-', path.join(app, 'Info.plist')], { encoding: 'utf8' });
    if (r.status !== 0) throw new Error(`plutil could not read ${app}/Info.plist`);
    const info = JSON.parse(r.stdout);
    const bad = [];
    const fam = (info.UIDeviceFamily || []).map(Number).sort().join(',');
    if (fam !== '1,2') bad.push(`UIDeviceFamily is [${fam}], want iPhone + iPad [1,2]`);
    const phone = info.UISupportedInterfaceOrientations || [];
    for (const o of ['UIInterfaceOrientationPortrait', 'UIInterfaceOrientationLandscapeLeft', 'UIInterfaceOrientationLandscapeRight']) if (!phone.includes(o)) bad.push(`iPhone orientations lack ${o}`);
    if ((info['UISupportedInterfaceOrientations~ipad'] || []).length !== 4) bad.push('iPad needs all four orientations (Split View)');
    if (!info.NSLocalNetworkUsageDescription || !(info.NSBonjourServices || []).includes('_ccstudio._tcp')) bad.push('local network keys missing (Studio Live)');
    if (!fs.existsSync(path.join(app, 'PrivacyInfo.xcprivacy'))) bad.push('PrivacyInfo.xcprivacy is not in the bundle');
    if (bad.length) throw new Error(`the built app is not what the project says:\n  - ${bad.join('\n  - ')}`);
    console.log(`   ✓ bundle: iPhone + iPad, orientations, local network keys, privacy manifest`);
  } finally {
    if (tmp) fs.rmSync(tmp, { recursive: true, force: true });
  }
}

/** The Android SDK, its NDK and Java 17 for `cargo tauri android build`. */
function androidEnv() {
  const home = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT || (fs.existsSync('/opt/android-sdk') ? '/opt/android-sdk' : '');
  if (!home) throw new Error('ANDROID_HOME is not set (the Android SDK)');
  const ndks = path.join(home, 'ndk');
  const ndk = process.env.NDK_HOME || (fs.existsSync(ndks) ? path.join(ndks, fs.readdirSync(ndks).sort().pop()) : '');
  if (!ndk) throw new Error('NDK_HOME is not set (the Android NDK)');
  let java = process.env.JAVA_HOME || '';
  if (!java) {
    const r = spawnSync('sh', ['-c', 'readlink -f "$(command -v java)"'], { encoding: 'utf8' });
    if (r.status === 0 && r.stdout.trim()) java = path.dirname(path.dirname(r.stdout.trim()));
  }
  return { ...cargoEnv, ANDROID_HOME: home, NDK_HOME: ndk, ...(java ? { JAVA_HOME: java } : {}) };
}

/** Tablets (TB.2 Android, TB.3 iPad): Studio's suite as the app's own files, one window, the stores' builds. Android: the
 *  suite goes into the APK's assets (read in place, protocol.rs), the Gradle project is src-tauri/gen/android (committed). */
function buildMobile({ slug, ed, rel, name, release, version, fileVersion, stage }) {
  const tauriDir = path.join(HERE, 'src-tauri');
  if (TARGET === 'ios') return buildIos({ slug, ed, name, release, version, fileVersion, stage, tauriDir });
  const gen = path.join(tauriDir, 'gen/android');
  if (!fs.existsSync(path.join(gen, 'app/build.gradle.kts'))) throw new Error('no src-tauri/gen/android: it is committed with the shell (cargo tauri android init made it)');
  // The Kotlin half of rustls-platform-verifier is vendored (android/maven): its version must be the Rust crate's.
  const lock = fs.readFileSync(path.join(tauriDir, 'Cargo.lock'), 'utf8');
  const want = lock.match(/name = "rustls-platform-verifier-android"\nversion = "([^"]+)"/)?.[1];
  const aar = want && path.join(HERE, 'android/maven/org/rustls/rustls-platform-verifier', want, `rustls-platform-verifier-${want}.aar`);
  if (!want || !fs.existsSync(aar)) throw new Error(`android/maven has no rustls-platform-verifier ${want} (Cargo.lock): see android/README.md`);
  const gradleApp = fs.readFileSync(path.join(gen, 'app/build.gradle.kts'), 'utf8');
  if (!gradleApp.includes(`org.rustls:rustls-platform-verifier:${want}`)) throw new Error(`gen/android/app/build.gradle.kts must name rustls-platform-verifier ${want}`);

  // The suite and its shell.json as assets; a store build signs in like every other build (owner 2026-12-11).
  const assets = path.join(gen, 'app/src/main/assets');
  fs.rmSync(path.join(assets, 'app'), { recursive: true, force: true });
  fs.mkdirSync(assets, { recursive: true });
  // --asset-pack (Play): app/ goes into the :suite asset-pack module instead; settings.gradle and app/build.gradle.kts
  // include the module only while its assets/app folder is there, so it is cleared for every other build.
  const packSrc = path.join(gen, 'suite/src');
  fs.rmSync(packSrc, { recursive: true, force: true });
  const suiteDir = ASSET_PACK ? path.join(packSrc, 'main/assets/app') : path.join(assets, 'app');
  fs.mkdirSync(path.dirname(suiteDir), { recursive: true });
  fs.cpSync(ed, suiteDir, { recursive: true, dereference: true });
  for (const f of ['.htaccess', 'web.config', 'INSTALL.md', 'sw.js']) fs.rmSync(path.join(suiteDir, f), { force: true });
  const manifests = fs.readdirSync(path.join(suiteDir, 'apps')).flatMap((a) => {
    const d = path.join(suiteDir, 'apps', a, 'assets/apps', a);
    return fs.existsSync(d) ? fs.readdirSync(d).map((v) => path.join(d, v, 'manifest.json')).filter((f) => fs.existsSync(f)) : [];
  });
  const isolate = manifests.map((f) => JSON.parse(fs.readFileSync(f, 'utf8')).isolate).find(Boolean);
  const headers = { ...(isolate ? { 'Cross-Origin-Opener-Policy': 'same-origin', 'Cross-Origin-Embedder-Policy': isolate } : {}), ...(STRICT_HOSTS ? strictHeaders(slug) : {}) };
  fs.writeFileSync(path.join(assets, 'shell.json'), JSON.stringify({ app: slug, name, version: release, headers, suite: true,
    ...(RELEASE ? { store: true } : {}) }, null, 2));
  fs.copyFileSync(THIRD_PARTY, path.join(assets, 'THIRD_PARTY.md'));
  fs.copyFileSync(path.join(HERE, 'LICENSE'), path.join(assets, 'LICENSE'));

  // Icons: the CadCraft mark on Studio's ink, as Android's launcher icons.
  fs.mkdirSync(stage, { recursive: true });
  run(PYTHON, [path.join(HERE, 'make-icon.py'), slug, path.join(stage, 'icon.png')]);
  run('cargo', ['tauri', 'icon', path.join(stage, 'icon.png'), '-o', path.join(stage, 'icons')], { cwd: tauriDir, env: cargoEnv, stdio: 'ignore' });
  const res = path.join(stage, 'icons/android');
  if (fs.existsSync(res)) fs.cpSync(res, path.join(gen, 'app/src/main/res'), { recursive: true });

  const cfgFile = path.join(stage, 'tauri.override.json');
  fs.writeFileSync(cfgFile, JSON.stringify({ version, ...(VERSION_CODE ? { bundle: { android: { versionCode: Number(VERSION_CODE) } } } : {}) }, null, 2));
  // The owner's upload key (release only), for the Gradle signing config; removed again whatever happens.
  const keyFile = path.join(gen, 'keystore.properties');
  const k = process.env;
  if (SIDELOAD && !k.CC_ANDROID_KEYSTORE) throw new Error('--apk needs the release key: CC_ANDROID_KEYSTORE, _PASSWORD, CC_ANDROID_KEY_ALIAS, CC_ANDROID_KEY_PASSWORD');
  if ((RELEASE || SIDELOAD) && k.CC_ANDROID_KEYSTORE) {
    for (const v of ['CC_ANDROID_KEYSTORE_PASSWORD', 'CC_ANDROID_KEY_ALIAS', 'CC_ANDROID_KEY_PASSWORD']) if (!k[v]) throw new Error(`CC_ANDROID_KEYSTORE needs ${v} too`);
    const esc = (v) => String(v).replace(/\\/g, '\\\\');
    fs.writeFileSync(keyFile, `storeFile=${esc(path.resolve(k.CC_ANDROID_KEYSTORE))}\nstorePassword=${esc(k.CC_ANDROID_KEYSTORE_PASSWORD)}\nkeyAlias=${esc(k.CC_ANDROID_KEY_ALIAS)}\nkeyPassword=${esc(k.CC_ANDROID_KEY_PASSWORD)}\n`, { mode: 0o600 });
  }
  const signed = (RELEASE || SIDELOAD) && fs.existsSync(keyFile);
  // Gradle's incremental packaging rewrites a debug APK in place and leaves the old bytes as dead space: start clean.
  fs.rmSync(path.join(gen, 'app/build/outputs'), { recursive: true, force: true });
  fs.rmSync(path.join(gen, 'app/build/intermediates/apk'), { recursive: true, force: true });
  const abis = (ABI || (RELEASE || SIDELOAD ? 'aarch64,armv7,x86_64' : 'aarch64,x86_64')).split(',').map((x) => x.trim()).filter(Boolean);
  try {
    run('cargo', ['tauri', 'android', 'build', ...(RELEASE ? ['--aab'] : SIDELOAD ? ['--apk'] : ['--debug', '--apk']), ...abis.flatMap((a) => ['--target', a]),
      '--config', cfgFile, ...featureArgs], { cwd: HERE, env: {
      ...androidEnv(),
      // The test APK: Gradle's debug variant (debug-signed, installable next to nothing else), but the Rust library
      // optimized and without debug info — ~200 MB per ABI otherwise, and a tablet should feel like the real thing.
      ...(RELEASE || SIDELOAD ? {} : { CARGO_PROFILE_DEV_OPT_LEVEL: 's', CARGO_PROFILE_DEV_DEBUG: '0', CARGO_PROFILE_DEV_STRIP: 'symbols', CARGO_PROFILE_DEV_INCREMENTAL: 'false' }),
    } });
  } finally {
    fs.rmSync(keyFile, { force: true });
  }
  const outs = path.join(gen, 'app/build/outputs');
  const built = RELEASE ? path.join(outs, 'bundle/universalRelease/app-universal-release.aab')
    : path.join(outs, SIDELOAD ? 'apk/universal/release/app-universal-release.apk' : 'apk/universal/debug/app-universal-debug.apk');
  if (!fs.existsSync(built)) throw new Error(`${slug}: nothing at ${built}`);
  const base = `${name.replace(/ /g, '-')}-${fileVersion}`;
  const file = RELEASE ? `${base}${signed ? '' : '-unsigned'}.aab` : SIDELOAD ? `${base}.apk` : `${base}-android-test.apk`;
  const dest = path.join(OUT, file);
  fs.copyFileSync(built, dest);
  // Google Play's 16 KB page rule (owner 2026-12-11): every 64-bit library LOAD-aligned to 0x4000+, an APK's libraries zip-aligned
  // (src-tauri/.cargo/config.toml links them so). A miss fails the build and the file is renamed so nothing uploads or publishes it.
  const pages = check16k(dest);
  for (const l of pages.lines) console.log('   ' + l);
  if (!pages.ok) {
    fs.renameSync(dest, `${dest}.rejected-16k`);
    throw new Error(`${file}: not 16 KB page aligned (Google Play refuses it; never "Proceed anyway"): see the FAIL lines above; kept as ${file}.rejected-16k`);
  }
  console.log(`   ✓ 16 KB pages: every 64-bit library LOAD-aligned to 0x4000 or more${SIDELOAD || !RELEASE ? ', zip alignment checked' : ''}`);
  console.log(`   → ${path.relative(HERE, dest)} (${(fs.statSync(dest).size / 1048576).toFixed(1)} MB)${RELEASE && !signed ? ' — unsigned: Google Play needs the owner\'s upload key (CC_ANDROID_KEYSTORE…)' : ''}`);
}

// The shell's own license gate (its Rust crates) before anything is built; writes THIRD_PARTY.md for the install.
if (TARGET === 'macos' && process.platform !== 'darwin') { console.error('--target macos builds on a Mac only (Apple\'s tools)'); process.exit(1); }
const triple = { windows: 'x86_64-pc-windows-msvc', macos: 'aarch64-apple-darwin', android: 'aarch64-linux-android', ios: 'aarch64-apple-ios' }[TARGET] || 'x86_64-unknown-linux-gnu';
// Tablets: their own crate list (rustls, the platform verifier, the NDK glue), beside the build, not over the desktop's file.
const THIRD_PARTY = MOBILE ? path.join(HERE, 'stage', `THIRD_PARTY-${TARGET}.md`) : path.join(HERE, 'THIRD_PARTY.md');
if (MOBILE) fs.mkdirSync(path.dirname(THIRD_PARTY), { recursive: true });
run('node', [path.join(HERE, 'licenses.mjs'), '--target', triple, '--out', THIRD_PARTY, ...(NO_LIVE ? ['--no-default-features'] : [])]);

const sha256 = (file) => crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
fs.mkdirSync(OUT, { recursive: true });

const failed = [];
for (const slug of slugs) {
  try {
  const ed = edition(slug);
  const rel = JSON.parse(fs.readFileSync(path.join(ed, 'release.json'), 'utf8'));
  // A test build has its own name and identifier (its own install folder, data folder and uninstall entry), so it never
  // upgrades, takes over or uninstalls a real Studio on the test machine.
  const name = UPDATE_TEST ? `${rel.name} Update Test` : rel.name;
  const release = String(rel.release);
  const version = VERSION || semver(release);
  const fileVersion = VERSION || release; // the name on the installer: CadCraft-0.4-setup.exe, CadCraft-0.4.1-setup.exe
  const exe = name; // CadCraft.exe, BimCraft.exe, …
  console.log(`== ${slug}: ${name} ${release} (installer version ${version})`);

  // Stage: app/ + shell.json + icons + hooks + the Tauri config merged over src-tauri/tauri.conf.json.
  const stage = path.join(HERE, 'stage', slug);
  fs.rmSync(stage, { recursive: true, force: true });
  fs.mkdirSync(stage, { recursive: true });
  fs.cpSync(ed, path.join(stage, 'app'), { recursive: true, dereference: true });
  // Web-server files mean nothing inside the desktop app (the service worker is refused on the shell's origin anyway).
  for (const f of ['.htaccess', 'web.config', 'INSTALL.md', 'sw.js']) fs.rmSync(path.join(stage, 'app', f), { force: true });
  const suite = rel.format === 'cadcraft-suite';
  if (suite !== (slug === 'studio')) throw new Error(`${slug}: ${suite ? 'a suite folder needs the slug studio' : 'studio needs a suite folder'}`);
  if (MOBILE) { buildMobile({ slug, ed, rel, name, release, version, fileVersion, stage }); continue; }
  // Headers for the whole origin: one app's manifest, or (Studio) any of the suite's apps that wants isolation.
  const manifests = suite
    ? fs.readdirSync(path.join(stage, 'app/apps')).flatMap((a) => {
      const d = path.join(stage, 'app/apps', a, 'assets/apps', a);
      return fs.existsSync(d) ? fs.readdirSync(d).map((v) => path.join(d, v, 'manifest.json')).filter((f) => fs.existsSync(f)) : [];
    })
    : [path.join(stage, 'app/assets/apps', slug, release, 'manifest.json')];
  const isolate = manifests.map((f) => JSON.parse(fs.readFileSync(f, 'utf8')).isolate).find(Boolean);
  const headers = { ...(isolate ? { 'Cross-Origin-Opener-Policy': 'same-origin', 'Cross-Origin-Embedder-Policy': isolate } : {}), ...(STRICT_HOSTS ? strictHeaders(slug) : {}) };
  const updates = !STORE && process.env.CC_UPDATE_PUBKEY ? {
    endpoint: updateEndpoint(slug),
    pubkey: process.env.CC_UPDATE_PUBKEY,
    auto: process.env.CC_UPDATE_AUTO !== '0',   // decision 10, owner 2026-10-24: on, once a day; CC_UPDATE_AUTO=0 starts it off
    edition: TARGET === 'macos' ? 'dmg' : 'installer',
    ...(UPDATE_TEST ? { test: true } : {}),
  } : STORE && MSIX ? { edition: 'msix-store' } : undefined;
  // Owner 2026-12-11: Studio's store builds sign in. The eight single apps' store builds stay without (their listings say "No account, no sign-in").
  const account = STORE && !suite ? false : undefined;
  fs.writeFileSync(path.join(stage, 'shell.json'), JSON.stringify({ app: slug, name, version: release, headers, updates, account, suite: suite || undefined, store: STORE || undefined }, null, 2));
  run(PYTHON, [path.join(HERE, 'make-icon.py'), slug, path.join(stage, 'icon.png')]);
  run('cargo', ['tauri', 'icon', path.join(stage, 'icon.png'), '-o', path.join(stage, 'icons')], { cwd: path.join(HERE, 'src-tauri'), env: cargoEnv, stdio: 'ignore' });
  // Studio: each app's own icon for its Start menu shortcut (SD.6), from the suite's app list.
  const suiteApps = suite ? (rel.apps || []).filter((a) => ALL.includes(a.slug)) : [];
  if (suiteApps.length) {
    fs.mkdirSync(path.join(stage, 'appicons'), { recursive: true });
    for (const a of suiteApps) {
      const png = path.join(stage, 'appicons', `${a.slug}.png`);
      run(PYTHON, [path.join(HERE, 'make-icon.py'), a.slug, png]);
      run('python3', ['-c', 'import sys; from PIL import Image; Image.open(sys.argv[1]).save(sys.argv[2], sizes=[(16,16),(24,24),(32,32),(48,48),(64,64),(128,128),(256,256)])', png, png.replace(/\.png$/, '.ico')]);
      fs.rmSync(png);
    }
  }
  // FX.709 (0.12.0 and 0.12.1: apps/bimcraft/assets/help/img/addon:plant/ stopped every Windows install at the unpack): no package is
  // built from an app folder that holds a name Windows cannot create. Every target, so the platforms never differ.
  { const bad = unportableNames(path.join(stage, 'app'));
    if (bad.length) throw new Error(`the app folder holds names Windows cannot create (fix them in the edition, then rebuild):\n  - ${bad.slice(0, 20).join('\n  - ')}`); }
  fs.writeFileSync(path.join(stage, 'hooks.nsh'), hooks(slug, name, exe, suiteApps, PACKED_APP));
  if (PACKED_APP) {
    run('zip', ['-qr', '-X', path.join(stage, 'app.zip'), '.'], { cwd: path.join(stage, 'app') });
    console.log(`   app.zip ${(fs.statSync(path.join(stage, 'app.zip')).size / 1048576).toFixed(0)} MB (installer carries the app folder as one zip; unpacked by the install hook)`);
    // FX.709: the unpack step runs on real Windows before the installer is made (in WSL on a Windows PC; elsewhere it says "not checked").
    // CC_SKIP_UNPACK_CHECK=1 skips it. A failed check stops the build: an installer that cannot unpack must never be staged.
    if (process.env.CC_SKIP_UNPACK_CHECK !== '1') {
      const uc = spawnSync('bash', [path.join(HERE, 'win-unpack-check.sh'), stage], { stdio: 'inherit' });
      if (uc.status === 1) throw new Error('the Windows unpack check failed (win-unpack-check.sh): see the lines above');
      if (uc.status !== 0) console.log('   !! the unpack step was NOT run on Windows here: run win-unpack-check.sh on a Windows PC before this installer is staged');
    }
  }
  const rel2 = (p) => path.relative(path.join(HERE, 'src-tauri'), p);
  const config = {
    productName: name,
    mainBinaryName: exe,
    version,
    identifier: `${APPS[slug].identifier || `com.getcadcraft.${slug}`}${UPDATE_TEST ? '.updatetest' : ''}`,
    bundle: {
      ...(process.env.TAURI_SIGNING_PRIVATE_KEY ? { createUpdaterArtifacts: true } : {}),
      shortDescription: name,
      icon: ['32x32.png', '128x128.png', 'icon.ico'].map((f) => rel2(path.join(stage, 'icons', f))),
      resources: {
        ...(PACKED_APP ? { [rel2(path.join(stage, 'app.zip'))]: 'app.zip' } : { [rel2(path.join(stage, 'app')) + '/']: 'app/' }),
        [rel2(path.join(stage, 'shell.json'))]: 'shell.json',
        [rel2(path.join(HERE, 'THIRD_PARTY.md'))]: 'THIRD_PARTY.md',
        [rel2(path.join(HERE, 'LICENSE'))]: 'LICENSE',
        ...ENGINE_PLAN.resources,   // 0.8 RE.3 / RE.4: only with --with-engines
        ...(suiteApps.length ? { [rel2(path.join(stage, 'appicons')) + '/']: 'appicons/' } : {}),
      },
      windows: {
        // 0.14 carried Microsoft's Evergreen bootstrapper inside the installer and let Tauri's NSIS step run it.
        // 2026-12-12 (a tester: 0.14's installer offered Microsoft's setup although WebView2 was installed, and Microsoft's window
        // said "installation failed: already installed"): Tauri's own check reads one machine key and one user key, misses a runtime
        // registered another way, then aborts the install when the bootstrapper refuses. So Tauri's step is off ('skip') and the
        // POSTINSTALL hook (hooks(), below) does the check in every registry view and on disk, downloads the bootstrapper only when
        // the runtime is truly missing, and NEVER stops the install over it: the program's own start-up check (runtime_check.rs)
        // names the missing runtime if it is still not there.
        webviewInstallMode: { type: 'skip' },
        // A test build carries no install hooks: no file types claimed, no 0.4 apps removed, no Start menu tiles per app.
        nsis: { installMode: 'currentUser', ...(UPDATE_TEST ? {} : { installerHooks: rel2(path.join(stage, 'hooks.nsh')) }) },
        ...(process.env.CC_SIGN_COMMAND ? { signCommand: process.env.CC_SIGN_COMMAND } : {}),
      },
    },
  };
  // Signing for the updater needs the public key in the bundler's config too (the shell itself reads shell.json).
  if (process.env.TAURI_SIGNING_PRIVATE_KEY && !STORE) {
    if (!updates) throw new Error('TAURI_SIGNING_PRIVATE_KEY without CC_UPDATE_PUBKEY: set both, or neither');
    config.plugins = { updater: { pubkey: updates.pubkey, endpoints: [] } };
  }
  // A test build's http feed on the test machine (the plugin refuses http otherwise). Only --update-test sets this.
  if (UPDATE_TEST) config.plugins = { ...(config.plugins || {}), updater: { ...((config.plugins || {}).updater || { pubkey: updates.pubkey, endpoints: [] }), dangerousInsecureTransportProtocol: true } };
  if (TARGET === 'linux' && APPS[slug].linuxTypes) {
    // Linux (opt-in per app: apps.json "linuxTypes": true): the app's OWN types only, each with its own MIME type, so the .deb's desktop entry lists them and
    // a double-click opens the app. Polite and Open-with types are left to the desktop's own choices (no claim on a type another program has).
    const f = APPS[slug].files, T = APPS._types;
    config.bundle.fileAssociations = f.own.map((ext) => ({ ext: [ext], name: T[ext] || `${ext.toUpperCase()} file`, role: 'Editor', mimeType: `application/x-${ext}` }));
  }
  if (TARGET === 'macos') {
    // macOS registers file types through the bundle's Info.plist (Tauri's fileAssociations; Windows keeps its own polite
    // NSIS hook): own types Owner, polite ones Default (used only when nothing else claims them), the rest Alternate.
    const f = APPS[slug].files, T = APPS._types;
    const assoc = (exts, rank) => exts.map((ext) => ({ ext: [ext], name: T[ext] || `${ext.toUpperCase()} file`, role: 'Editor', rank }));
    config.bundle.fileAssociations = [...assoc(f.own, 'Owner'), ...assoc(f.polite, 'Default'), ...assoc(f.openWith, 'Alternate')];
    config.bundle.macOS = {
      minimumSystemVersion: '13.3',   // SU.1061: the suite's regex lookbehind needs Safari 16.4's WebKit = macOS 13.3 (studio/tools/browser-floor.mjs)
      // No Developer ID (test builds): sign ad hoc ("-"), so the bundle's signature is whole — Apple silicon refuses to run
      // an unsigned or broken one. Gatekeeper still asks (Privacy & Security › Open Anyway the first time); never publish such a build.
      ...(process.env.APPLE_SIGNING_IDENTITY ? {} : { signingIdentity: '-' }),
      ...(suite ? { infoPlist: rel2(path.join(HERE, 'macos/Studio.Info.plist')) } : {}),
      // Mac App Store (S.6): sandboxed, files through the open/save panels, network client + server (Studio Live).
      ...(STORE ? { entitlements: rel2(path.join(HERE, 'macos/Studio.MAS.entitlements')) } : {}),
    };
  }
  const cfgFile = path.join(stage, 'tauri.override.json');
  fs.writeFileSync(cfgFile, JSON.stringify(config, null, 2));

  const tauriDir = path.join(HERE, 'src-tauri');
  if (TARGET === 'windows') {
    const native = process.platform === 'win32';
    // MSI (WiX) needs a numeric version: only releases get one.
    const bundles = native && /^\d+\.\d+(\.\d+)?$/.test(release) ? 'nsis,msi' : 'nsis';
    const args = native ? ['tauri', 'build', '--bundles', bundles, '--config', cfgFile, ...featureArgs]
      : ['tauri', 'build', '--runner', 'cargo-xwin', '--target', 'x86_64-pc-windows-msvc', '--bundles', bundles, '--config', cfgFile, ...featureArgs];
    const base0 = path.join(tauriDir, native ? 'target/release/bundle' : 'target/x86_64-pc-windows-msvc/release/bundle');
    for (const sub of ['nsis', 'msi']) { // signatures from an earlier signed build must never be mistaken for this one's
      const d = path.join(base0, sub);
      if (fs.existsSync(d)) for (const f of fs.readdirSync(d)) if (f.endsWith('.sig')) fs.rmSync(path.join(d, f));
    }
    run('cargo', args, { cwd: tauriDir, env: cargoEnv });
    const base = path.join(tauriDir, native ? 'target/release/bundle' : 'target/x86_64-pc-windows-msvc/release/bundle');
    const pick = (sub, ext) => {
      const dir = path.join(base, sub);
      return fs.existsSync(dir) ? fs.readdirSync(dir).filter((f) => f.endsWith(ext) && f.startsWith(name + '_' + version)).map((f) => path.join(dir, f))[0] : null;
    };
    const exeOut = pick('nsis', '.exe');
    if (!exeOut) throw new Error(`${slug}: no NSIS installer under ${base}`);
    const tagOut = STORE ? '-store' : '';
    const outs = [[exeOut, `${name}-${fileVersion}${tagOut}-setup.exe`]];
    if (bundles.includes('msi')) {
      const msi = pick('msi', '.msi');
      if (!msi) throw new Error(`${slug}: no MSI under ${base}`);
      outs.push([msi, `${name}-${fileVersion}${tagOut}.msi`]);
    }
    // An --msix run builds the program for the package; its NSIS installer (no fixed runtime) is a by-product and is not put
    // in out/, so it can never be mistaken for the website's installer (that one carries the runtime).
    if (!MSIX) for (const [from, to] of outs) {
      const dest = path.join(OUT, to);
      fs.copyFileSync(from, dest);
      console.log(`   → ${path.relative(HERE, dest)} (${(fs.statSync(dest).size / 1048576).toFixed(1)} MB)`);
    }
    if (PORTABLE) {
      if (slug !== 'studio') throw new Error('--portable is Studio only');
      portableZip({ slug, name, exe, fileVersion, version, release, stage, exePath: path.join(base, '..', `${exe}.exe`), updates });
    }
    if (MSIX) {
      if (slug !== 'studio') throw new Error('--msix is Studio only');
      const iconDir = path.join(stage, 'msix-icons');
      fs.mkdirSync(iconDir, { recursive: true });
      const iconFor = (s) => {
        if (!s) return path.join(stage, 'icon.png');
        const f = path.join(iconDir, `${s}.png`);
        if (!fs.existsSync(f)) run(PYTHON, [path.join(HERE, 'make-icon.py'), s, f]);
        return f;
      };
      const T = APPS._types, f = APPS.studio.files;
      const fileTypes = [...f.own, ...f.polite, ...f.openWith].map((ext) => ({ ext, label: T[ext] || `${ext.toUpperCase()} file` }));
      const kind = STORE ? 'store' : 'web';
      const identity = msixIdentity(process.env, kind);
      // The website package: the installer's shell.json with sign-in, edition msix-web (App Installer updates it; no endpoint
      // or key needed in the package — Windows has the source). The Store package keeps the store build's shell.json.
      const shell = kind === 'web' ? { ...JSON.parse(fs.readFileSync(path.join(stage, 'shell.json'), 'utf8')), updates: { edition: 'msix-web', auto: process.env.CC_UPDATE_AUTO !== '0', ...(UPDATE_TEST ? { test: true } : {}) } } : null;
      const layout = msixLayout({
        out: OUT, name, version, exe: `${exe}.exe`, kind, shell,
        exePath: path.join(base, '..', `${exe}.exe`), stage,
        // The Store allows 8 <Application> entries; the hub plus a tile per app is 9, so the Store package has the hub only
        // (Studio's home screen opens every app). The website package keeps a Start tile per app.
        apps: kind === 'store' ? [] : suiteApps, fileTypes, shellDir: HERE, iconFor, identity,
      });
      const problems = msixCheck(layout, kind);
      if (problems.length) throw new Error(`the MSIX layout is wrong:\n  - ${problems.join('\n  - ')}`);
      console.log(`   → ${path.relative(HERE, layout)} (MSIX layout, ${kind})`);
      if (!identity.reserved) console.warn(kind === 'store'
        ? '   !! no MSIX_IDENTITY_NAME / MSIX_PUBLISHER / MSIX_PUBLISHER_DISPLAY: the identity is a stand-in. Partner Center rejects it; reserve the name first.'
        : '   !! no MSIX_WEB_PUBLISHER (the signing certificate\'s subject): the identity is a stand-in; never publish this package.');
      // Pack (msix/pack.mjs, the Linux route; makeappx on Windows does the same) and, for the website, sign + .appinstaller.
      const msixFile = path.join(OUT, `${name}-${fileVersion}${kind === 'store' ? '-store' : ''}.msix`);
      const pk = msixPack(layout, msixFile);
      const bad = msixUnpackCheck(msixFile);
      if (bad.length) throw new Error(`the packed MSIX does not read back:\n  - ${bad.join('\n  - ')}`);
      console.log(`   → ${path.relative(HERE, msixFile)} (${pk.files} files, ${(pk.bytes / 1048576).toFixed(1)} MB, ${kind === 'store' ? 'unsigned: the Store signs it' : 'unsigned so far'})`);
      if (kind === 'web') {
        if (process.env.CC_MSIX_SIGN_COMMAND) {
          const [cmd, ...args] = process.env.CC_MSIX_SIGN_COMMAND.split(' ').map((a) => (a === '%1' ? msixFile : a));
          run(cmd, args);
          console.log('   ✓ signed with CC_MSIX_SIGN_COMMAND (the site publishes it only with a real, non-self-signed certificate)');
        } else console.warn('   !! the website MSIX is NOT signed (CC_MSIX_SIGN_COMMAND): Windows refuses to install it, and the site refuses to publish it');
        const pub = path.basename(msixFile).replace(/ /g, '-');
        const base = (process.env.CC_MSIX_BASE_URL || `https://getcadcraft.com/downloads/${fileVersion}`).replace(/\/$/, '');
        const ai = msixAppInstaller({
          uri: process.env.CC_APPINSTALLER_URL || 'https://getcadcraft.com/api/v1/updates/studio.appinstaller',
          packageUri: `${base}/${encodeURIComponent(pub)}`, identityName: identity.identityName, publisher: identity.publisher, version,
          hours: process.env.CC_APPINSTALLER_HOURS ? Number(process.env.CC_APPINSTALLER_HOURS) : undefined,
        });
        const aiFile = msixFile.replace(/\.msix$/, '.appinstaller');
        fs.writeFileSync(aiFile, ai);
        console.log(`   → ${path.relative(HERE, aiFile)} (the site serves the live one from its update service)`);
      }
    }
    // The update entry (W.7; 0.7 one endpoint): only with the signing key, for the NSIS installer as /download publishes it.
    if (!STORE && !MSIX && process.env.TAURI_SIGNING_PRIVATE_KEY && fs.existsSync(exeOut + '.sig')) {
      const pub = `${name}-${fileVersion}-setup.exe`.replace(/ /g, '-');
      const r = feedEntry({ out: OUT, slug, version, edition: 'installer', target: 'windows', arch: 'x86_64', published: pub, file: exeOut, sig: exeOut + '.sig', notes: process.env.CC_UPDATE_NOTES || undefined });
      fs.copyFileSync(exeOut + '.sig', path.join(OUT, `${name}-${fileVersion}-setup.exe.sig`));
      console.log(`   → ${path.relative(HERE, r.file)} (update entry: installer)`);
    }
  } else if (TARGET === 'macos') {
    // Universal (Apple silicon + Intel). Signing/notarizing: Tauri reads APPLE_CERTIFICATE (+ _PASSWORD), APPLE_SIGNING_IDENTITY,
    // APPLE_ID, APPLE_PASSWORD, APPLE_TEAM_ID from the environment (CI secrets; the owner's Apple Developer account).
    run('cargo', ['tauri', 'build', '--bundles', 'app,dmg', '--target', 'universal-apple-darwin', '--config', cfgFile, ...featureArgs], { cwd: tauriDir, env: cargoEnv });
    const dir = path.join(tauriDir, 'target/universal-apple-darwin/release/bundle/dmg');
    const dmg = fs.existsSync(dir) ? fs.readdirSync(dir).filter((f) => f.endsWith('.dmg')).map((f) => path.join(dir, f))[0] : null;
    if (!dmg) throw new Error(`${slug}: no .dmg under ${dir}`);
    const dest = path.join(OUT, `${name}-${fileVersion}${STORE ? '-store' : ''}.dmg`);
    fs.copyFileSync(dmg, dest);
    console.log(`   → ${path.relative(HERE, dest)} (${(fs.statSync(dest).size / 1048576).toFixed(1)} MB)`);
    // The updater's package (0.7 D7.54): the .app as a tarball + its signature, one universal file under both Mac names.
    const tgz = path.join(tauriDir, 'target/universal-apple-darwin/release/bundle/macos', `${name}.app.tar.gz`);
    if (!STORE && process.env.TAURI_SIGNING_PRIVATE_KEY && fs.existsSync(tgz) && fs.existsSync(tgz + '.sig')) {
      const asset = `${name}-${release}-mac.app.tar.gz`;
      fs.copyFileSync(tgz, path.join(OUT, asset));
      fs.copyFileSync(tgz + '.sig', path.join(OUT, asset + '.sig'));
      for (const arch of ['aarch64', 'x86_64']) feedEntry({ out: OUT, slug, version, edition: 'dmg', target: 'darwin', arch, published: asset.replace(/ /g, '-'), file: tgz, sig: tgz + '.sig', notes: process.env.CC_UPDATE_NOTES || undefined });
      console.log(`   → out/${asset} + its update entries (dmg; the site does not publish the tarball yet: the Mac gets 204 until it does)`);
    }
    // 0.6 SIGN: what the signature holds, checked with Apple's own tools. Ad hoc (no APPLE_SIGNING_IDENTITY) = a test build.
    const appDir = path.join(tauriDir, 'target/universal-apple-darwin/release/bundle/macos', `${name}.app`);
    const sh = (cmd, args) => spawnSync(cmd, args, { encoding: 'utf8' });
    const cs = sh('codesign', ['--verify', '--deep', '--strict', '--verbose=2', appDir]);
    if (cs.status !== 0) throw new Error(`codesign --verify failed: ${(cs.stderr || '').trim().split('\n').pop()}`);
    if (process.env.APPLE_SIGNING_IDENTITY && !STORE) {
      const info = sh('codesign', ['-dvv', appDir]).stderr || '';
      const team = info.match(/TeamIdentifier=(\S+)/)?.[1];
      if (!/Authority=Developer ID Application/.test(info)) throw new Error('signed, but not with a Developer ID Application certificate');
      if (process.env.APPLE_TEAM_ID && team !== process.env.APPLE_TEAM_ID) throw new Error(`signed by team ${team}, want ${process.env.APPLE_TEAM_ID}`);
      if (!/flags=.*runtime/.test(info)) throw new Error('no hardened runtime: notarization refuses it');
      const notarize = (process.env.APPLE_API_KEY && process.env.APPLE_API_ISSUER) || (process.env.APPLE_ID && process.env.APPLE_PASSWORD && process.env.APPLE_TEAM_ID);
      if (notarize) {
        const st = sh('xcrun', ['stapler', 'validate', appDir]);
        if (st.status !== 0) throw new Error('not notarized/stapled (xcrun stapler validate): Gatekeeper would refuse it on another Mac');
        const gk = sh('spctl', ['--assess', '--type', 'execute', '--verbose=2', appDir]);
        if (gk.status !== 0 || !/Notarized Developer ID/.test(gk.stderr || '')) throw new Error(`Gatekeeper: ${(gk.stderr || '').trim()}`);
        console.log(`   ✓ signed (Developer ID, team ${team}, hardened runtime), notarized and stapled; Gatekeeper accepts it`);
      } else console.warn('   !! signed with a Developer ID but NOT notarized (APPLE_API_KEY + APPLE_API_ISSUER + APPLE_API_KEY_PATH, or APPLE_ID + APPLE_PASSWORD + APPLE_TEAM_ID): never publish it');
    } else if (!process.env.APPLE_SIGNING_IDENTITY) console.warn('   !! ad hoc signature (a test build): Gatekeeper asks on first open; never publish it');
  } else {
    run('cargo', ['tauri', 'build', '--no-bundle', '--config', cfgFile, ...featureArgs], { cwd: tauriDir, env: cargoEnv });
  }
  } catch (e) {
    console.error(`!! ${slug}: ${e.message}`);
    failed.push(slug);
  }
}

const sums = fs.readdirSync(OUT).filter((f) => /\.(exe|msi|dmg|apk|aab|ipa|zip)$/.test(f)).sort()
  .map((f) => `${sha256(path.join(OUT, f))}  ${f}`);
fs.writeFileSync(path.join(OUT, 'SHA256SUMS'), sums.join('\n') + '\n');
console.log(sums.join('\n'));
if (failed.length) { console.error(`not built: ${failed.join(', ')}`); process.exit(1); }
