# CadCraft desktop shell

The desktop app for each CadCraft app (docs/0.4-PART2.md track W): **the app's browser edition, unchanged, in a system
webview window.** Windows uses WebView2 (part of Windows 10/11, Edge's Chromium); Linux uses WebKitGTK; macOS will use
WKWebView. The shell is Tauri 2 (Apache-2.0 OR MIT). No web server, no port, no app code in the shell.

Website: https://getcadcraft.com. Every CadCraft repo: https://github.com/getcadcraft

```
desktop-shell/
  src-tauri/            the shell (Rust): window, the cadcraft protocol, the file bridge, downloads, single instance
    src/lib.rs          `run()`: window, pop-ups, navigation, downloads → "Save as", second start → open in the running
                        window; desktop-only parts behind cfg(desktop) (src/main.rs only calls it; Android/iPad load the
                        library: track TB)
    src/mobile.rs       tablets: the shell's own plugin (documents, file descriptors, the token's Keystore, Android TLS)
    src/protocol.rs     serves app/ from the install folder: http://cadcraft.localhost/ (Windows) · cadcraft://localhost/
    src/files.rs        window.cadcraftDesktop's commands + the grant list (only files the person chose)
    src/account.rs      sign-in with a short code (C.2): token only in the OS credential store; cloud.request → sync API
    src/updates.rs      updates (W.7; 0.7 one endpoint): the Tauri updater (installer, .deb, AppImage), tell-only (portable),
                        Windows' own route for an MSIX (package.rs); always asks; last check kept for Settings › Updates
    src/package.rs      0.7 MSIX: package identity, App Installer (website package) and StoreContext (Store) updates
    src/windows.rs      suite mode (Studio): the hub + app windows, per-app window places
                        0.10: also the pop-up glue (popup_hook / popup_titled / cc_popup_restore) and the start-up log commands
                        (cc_startlog_mark / _summary / _text)
    src/popup_places.rs 0.10 UI.4: torn-off windows remembered per monitor (key = app + the title the page gives the window),
                        put back on the next start if a connected screen still shows the place, closed with their app window
                        and offered back (cadcraftDesktop.popups.restore); std-only core, tested alone with rustc --test
    src/secret_store.rs FX.1210: where the sign-in token, the person's AI key and a machine key live. Linux: the Secret Service, then the
                        kernel key store ("this session only", the window says so), never a file; reads look in both, delete clears both; the
                        cause of a refusal (no keyring service / locked / Flatpak without the permission) picks the sign-in window's words
                        (desktop.reason.keystore_*). Other systems keep their one store. Tested alone: rustc --test --cfg standalone
    src/startlog.rs     the start-up log (0.9 FX.29; 0.10 PERF.18: first page request, a line per app window, the two page stages,
                        summary() with the budget, text() for About's Copy / Save; 0.11: Studio's hub marks its stages, Settings shows the total)
    src/sync_badge.rs   0.11 SCF.9: the sync state outside the page (cadcraftDesktop.sync.state from the main window): dock label
                        (macOS), taskbar overlay dot (Windows), launcher count (Linux, where the desktop has one); std-only core
    src/live_net.rs     0.11 XE.9: device sockets for live data (cadcraftDesktop.liveNet): Modbus TCP, MQTT subscribe, BACnet Who-Is/ReadProperty,
                        0.12 EC.19: OPC UA binary (security None); every byte the page sends is checked, a device off the private networks needs a yes.
                        Read-only, except to a device the person NAMED and approved (address + port, a Studio dialog the page cannot answer; off by
                        default; kept in live-writers.txt; every write logged to live-writes.log): Modbus 5/6/15/16 and the OPC UA Write service.
                        Page side: liveNet.writers.{list,ask,revoke,log}. The protocols are the page's own codecs (lib/live, lib/opcuabin);
                        std-only core, tested alone with rustc --test --cfg standalone
    src/lock_ops.rs     strict vault locks (0.8 SU.1058); 0.11 ORS.27: a granted file's own `<file>.cclock` is reachable (lock_target)
    src/control.rs      Studio's local MCP server (X.5): 127.0.0.1, token, Origin/Host rules → the hub window
    src/links.rs        Studio: ccstudio://join/… invite links and --app=<slug> shortcuts, handed to the hub (0.5)
    src/carry.rs        Studio's first start: the separate 0.4 apps' data comes over (0.5 SD.8; page bridge/carry.html)
    src/render_nodes.rs LAN render nodes (0.7 CU.7): `_ccrender._tcp` mDNS + a `/render` WebSocket for the pages' own sealed
                        frames; bytes only, private peers only, one at a time (cadcraftDesktop.renderNodes)
    src/portable.rs     the portable zip (0.7 D7.53): shell.json "portable": true → data/ beside the program, the web view's profile there, no updater
    src/linux.rs        Linux: WEBKIT_DISABLE_DMABUF_RENDERER=1 for NVIDIA / virtual graphics or an unreadable /sys/class/drm,
                        unless the person set it (no black window, 0.7 D7.57; AMD/Intel keep the fast renderer, FX.145; CC_WEBKIT_DMABUF=1|0)
    src/live/           Studio Live (live-core, live-relay): built with --features live until it is wired in
    gen/android/        the Android project (cargo tauri android init, then edited; committed): CadcraftPlugin.kt,
                        manifest, ProGuard rules, the upload-key signing config
  android/              what the Android build carries besides gen/android: maven/ (rustls-platform-verifier's AAR, vendored)
  ios/plugin/           the iPad half of the shell's plugin (Swift package; build.rs links it on a Mac); IPAD.md = the routine
  src-tauri/Info.ios.plist, tauri.ios.conf.json, tauri.android.conf.json   the tablets' bundle id, names and system keys
  patches/              our own stand-ins for crates whose license may not ship (option-ext MPL, webpki-root-certs and
                        webpki-roots CDLA)
  licenses.mjs          the shell's crate license gate + THIRD_PARTY.md (build.mjs runs it first)
  bridge/bridge.js      window.cadcraftDesktop, injected before the page (host.js's desktop half)
  bridge/*.html         the shell's own pages (.shell/account.html sign-in, .shell/carry.html), words via shell-i18n.js
  lang/                 the shell's own words: en.json + es-MX.json and id.json (drafts), keys desktop.*
  macos/                Studio's Info.plist keys + Mac App Store entitlements (not built yet: S.5/S.6 need a Mac)
  webview2.mjs          the runtime-age rule of 0.13 and older (no build uses it since 0.14; RUNTIME.md)
  SIGNING.md            code signing (W.6): what the owner provides, how builds sign; sign-preflight.mjs = what is missing
  updater-feed.mjs      the update entries (one per signed file and edition) the site's update endpoint serves (add / list / check)
  updater-key.pub       the owner's updater public key (the private key: /var/www/CADCRAFT/secrets/updater, never here)
  msix/                 CadCraft Studio as MSIX: Store + website packages (manifest, layout, pack.mjs = a Linux packer,
                        appinstaller.mjs, PACK.md; 0.7)
  apps.json             per app: file types (own / polite / open with)
  build.mjs             edition → stage/<slug>/ → installer in out/ (+ SHA256SUMS)
  make-icon.py          the app's icon: the CadCraft mark on its layer colour
  test/bridge.test.mjs  bridge + host.js, no webview          node test/bridge.test.mjs
  test/handoff.test.mjs open/drop/start-up log wiring (source)  node test/handoff.test.mjs
  test/e2e.mjs          the real shell on WebKitGTK via WebDriver   dbus-run-session -- xvfb-run -a node test/e2e.mjs
  frontend/             a one-line page compiled in, shown only when an install has lost its app folder
```

## How it fits together

- **The app** is the browser edition the site's own packer makes (`devshell/pack.php <slug> … --edition browser`, session
  `edition` D.1), copied in as `app/` next to the executable with `shell.json` (`{app, name, version, headers}`).
  `build.mjs` packs it, so the license/secrets gate runs on exactly what ships, and refuses to build when the gate fails.
- **The origin never changes**: `http://cadcraft.localhost` on Windows, `cadcraft://localhost` elsewhere. Settings,
  recent files and autosave live in its storage.
- **Files** go through `window.cadcraftDesktop` (contract in the site's `assets/js/host.js`, which the apps call):
  native open/save/folder dialogs, `readFile`, `writeFile` (temp file + rename), `stat`, `listDir`, `launchFiles`,
  `onOpenFiles`, `info`. The shell refuses any path the person did not open, save, or pick a folder for
  (`not_allowed`); grants are remembered in the app's data folder so recent files reopen after a restart.
- **Downloads** (apps that still use `<a download>`) open a "Save as" dialog instead of landing in Downloads. The page's
  own data (blob:, data:) is saved by the bridge through the page's save dialog (`cc_save_dialog`, off the UI thread);
  on Linux a download the page did not make (a file from the site) lands in a temporary folder first and the dialog
  plugin asks where to keep it once it has arrived (0.10 FX.311: the synchronous dialog inside WebKitGTK's download
  decision froze the window under Wayland). Windows and macOS keep rfd's synchronous dialog for those.
- **Links** that leave the app open in the person's browser. The app's own pop-ups (the panels window) are real windows.
- **Double-click** a file while the app runs: the second start hands the path to the running window and exits.
- **Element fullscreen** (the app bar's screen modes) takes the window fullscreen with it. On macOS the page's request
  goes straight to the window's own full screen (the green button's) instead of WKWebView's element fullscreen, and the
  bridge reports it back through the standard API (`flags.nativeFullscreen`, `cc_is_fullscreen`; GH.1, issue #1).
- **shell.json** (written by build.mjs): `{app, name, version, headers, suite?, account?, updates?}`. `account: false` (store
  builds until decision 11) removes sign-in and the cloud; `suite: true` is Studio; `updates {endpoint, pubkey, auto, edition}` only with the owner's key (an MSIX: `edition` alone).
- **Studio (suite mode):** the hub is the main window and opens each app in windows of its own
  (`cadcraftDesktop.windows.*`); files opened at launch go to the hub, which routes them. The hub can run the local MCP
  server (`cadcraftDesktop.control.*`), whose rules match `mcp/live-server.mjs` in the public [getcadcraft/mcp](https://github.com/getcadcraft/mcp) repository (the hub's reference server).

## Tablets: Studio on Android and iPad (docs/0.5-PART3.md track TB)

The same library is Studio on tablets: Studio only, never the eight apps one by one. A tablet has **one web view**, so the
hub is the page and each app opens as a full-screen **view** inside it (a same-origin iframe made by bridge.js; the hub and
the apps are unchanged): `windows.open/list/focus/focusHub/onChange` as on the desktop plus `windows.close(id[, {force}])`;
the system Back gesture returns to the hub; the app bar's Studio button too. `info().platform` is `android`/`ios` and
`info().mobile` is true. Off on tablets: the updater (the stores update Studio), single instance, window places, pop-up
windows, the assistants' local MCP server, carrying 0.4 per-app data.

- **Files are documents, never paths**: Android's Storage Access Framework through CadcraftPlugin.kt (lasting permissions,
  so recent files reopen), iPad's document picker with security-scoped bookmarks (TB.3). The page gets
  `cc-doc:/<key>/<name>` (inside a chosen folder `cc-doc:/<key>/<folder>/<path>`); `files.rs` keeps key → uri and refuses
  anything else, as on the desktop. Saving writes the document in place (truncate + write: a provider can't rename over it).
  `<a download>` asks where to save; links that leave Studio open in the browser.
- **Sign-in**: the same device flow; the token in the Android Keystore (an AES key that never leaves it seals the token) or
  the iPad Keychain. Store builds (`--release`) have no sign-in until decision 11, like `--store` on the desktop.
- **TLS on Android** is rustls checked by Android's own trust manager (rustls-platform-verifier; no CA list ships).
- **The suite on Android** is in the APK's assets and is read in place (protocol.rs, NDK AssetManager).

## Opening files, drops and the start-up log (0.9)

- **One hand-off.** Everything that asks Studio to open something ends in `files::Launch::add` (src-tauri/src/files.rs): the command
  line at start and a second start (`hand_over` in lib.rs), macOS's Apple event and Android's VIEW intent (tauri's `RunEvent::Opened`,
  `files::open_urls`), and a file dropped on a window (`files::drop_on_window`, from `WindowEvent::DragDrop`). A dropped add-on package
  (`*.ccaddon.json`) goes to the page's `window.ccAddonsFromFile` instead. Android's manifest lists VIEW filters for the suite's own
  file types (`modelcraft`, `ccsheets`; apps.json `files.own`).
- **Start-up log.** Each start writes `startup.log` in the app-data folder (portable copy: `data/`; macOS
  `~/Library/Application Support/com.getcadcraft.studio/`; Windows `%APPDATA%\com.getcadcraft.studio\`; Linux
  `~/.local/share/com.getcadcraft.studio/`) and keeps the start before as `startup.previous.log`: one line per stage, a line when the main page
  has not finished loading 20 s after the window was built, and any panic. No file names, passwords or account data. Ask a person whose
  Studio will not start for both files.
  0.10 (PERF.18) adds the first page request, a line per app window (`app-cadcraft-2 page finished loading`), and the two stages only the
  page knows (`cadcraftDesktop.startLog.mark('app module running')`, `…('first drawing paint')`; nothing else a page sends is written).
  `cadcraftDesktop.startLog.summary()` answers the stages in milliseconds and the budget (window under 1 s, app usable under 3 s warm);
  `startLog.text(previous)` is the log's words for About's Copy / Save.
- **Torn-off windows (0.10 UI.4).** A block torn off in an app window is a real window (the pop-up is built on `about:blank`, the engine
  loads the page into it). Its place is kept in `popup-windows.txt` beside the log (app, block title, four numbers; nothing else), put
  back on the next start if a connected screen still shows it, and the pop-ups close with their app window; `cadcraftDesktop.popups.restore()`
  lists the block titles that were out, once, so the page can open them again without a click. Hand test on two monitors: below.
- `node test/handoff.test.mjs` checks these are wired (source contracts; what a build must show is in docs/0.9-sessions/studio-fix-09.md).

## Studio with no display on Linux (`--headless`)

`cadcraft-studio --headless [--allow=read,edit,save,export] [--apps=part,detail,cad,markup | all] [--root=<folder>]... [--open=<app>]... [--port=<n>] [--print-token]`
starts the real Studio on a machine with no screen and no person: for an AI agent that drives the apps through the assistant server.
Spec: getcadcraft.com `docs/AGENTS-SPEC.md` § 9f; help topic "Run Studio on a server with no display". The words are `cadcraft-mcp`'s
(`--root` repeatable, `--allow` default `read`, `--k=v` and `--k v`); environment twins `CADCRAFT_HEADLESS=1`, `CADCRAFT_HEADLESS_ALLOW`,
`_APPS`, `_ROOTS` (separated by `:`), `_PORT`. A flag replaces its twin. Linux only; on Windows or macOS it says so and exits 2.

- **Where it lives.** `src-tauri/src/headless.rs`: the parsing (std only, `rustc --edition 2021 --test src/headless.rs` runs its tests alone),
  the private Xvfb and the signals. `run()` calls `headless::begin()` first, before `linux::guard()`.
- **A private display, always** (also when a desktop session exists): `Xvfb -displayfd <fd> -screen 0 1600x1000x24 -nolisten tcp -noreset`; the
  server picks the number (no fixed one, no lock clash), `DISPLAY` is set, `WAYLAND_DISPLAY` removed, `GDK_BACKEND=x11`. Also, where the person set
  nothing: `WEBKIT_DISABLE_DMABUF_RENDERER=1`, `LIBGL_ALWAYS_SOFTWARE=1`, `NO_AT_BRIDGE=1` (there is no GPU or accessibility bus on that display).
  The child ends with Studio: the kernel kills it when Studio dies for any reason (`PR_SET_PDEATHSIG`, set between fork and exec), and a clean
  exit or a stop signal ends it first with SIGTERM. No Xvfb on PATH: the sentence says `apt install xvfb` / `dnf install xorg-x11-server-Xvfb`, exit 3.
- **Its own data.** The headless profile is `<normal app-data folder>/headless` and is used through the portable-copy switch (`portable::init_in`):
  web data, places, grants, update state, the start-up log (`startup.log`, and Xvfb's `xvfb.log`) all live there, so a headless run never changes
  the same person's desktop Studio settings (assistants stay off there). `connect.json` stays at its normal path (`XDG_CONFIG_HOME/cadcraft-studio/`),
  so `npx @getcadcraft/mcp connect` works unchanged.
- **Left out.** No single-instance hand-over (a headless start never hands its arguments to a desktop Studio, and a server often has no session
  bus), no update check, no carry page, no files from the command line (`--root` folders are granted for this run only, never written to `grants.json`).
- **The pages.** `window.__ccShellFlags.headless` is `null`, or a frozen `{ allow, apps, roots, open }` (apps as slugs, roots as absolute folders).
  The hub page (studio/hub) reads it, writes each app's Settings > Assistants rule and starts the server (`cc_control_start`).
- **When the server is up** (`control.rs`): one line of JSON on stdout, `{"cadcraft":"studio","headless":true,"version","mcp","connect","allow","apps","roots"}`
  (`"token"` only with `--print-token`), and plain sentences on stderr about what the assistant may touch. `--port` takes exactly that port (taken:
  exit 4); without it the usual 47615, else the next free one. SIGTERM and SIGINT close the server, remove `connect.json` and end Xvfb.
- **In a container.** `stores/linux/headless/` (Dockerfile and README): the release .deb, Xvfb, the libraries and fonts, Node for the bridge.
- **The launcher.** `npx @getcadcraft/studio --headless …` passes everything through, needs no display or terminal (it checks for Xvfb first),
  and hands SIGTERM/SIGINT on to Studio (`npm/studio`).

## Build

```
node build.mjs cadcraft                 # dev build of CadCraft → out/CadCraft-dev-setup.exe
node build.mjs all --build 0.4          # every app's 0.4 release (refuses an app whose edition fails the gate)
node build.mjs cadcraft --edition <dir> # an edition folder packed already
node build.mjs cadcraft --target linux  # unbundled Linux binary (tests)
node build.mjs studio --edition <suite> # Studio: hub + eight apps (the studio repo's pack/suite.mjs)
node build.mjs cadcraft --store --edition <store edition zip>   # store package: no sign-in, no update feed
node build.mjs studio --edition <suite> --portable --packed-app   # + out/<Name>-<v>-portable.zip: unpack and run, data beside it (portable/layout.mjs)
node build.mjs studio --edition <suite> --store --msix            # the Store's .msix (packed here; msix/PACK.md)
node build.mjs studio --edition <suite> --msix                    # the website's .msix + .appinstaller (signed with CC_MSIX_SIGN_COMMAND)
node build.mjs studio --edition <suite> --target android          # tablets: a test APK (debug-signed, with sign-in)
node build.mjs studio --edition <suite> --target android --release   # the Google Play AAB (CC_ANDROID_KEYSTORE…: the owner's key)
node build.mjs studio --edition <suite> --target ios [--release]     # on a Mac (IPAD.md): a test .ipa, or the App Store Connect export
```

Since 0.14 the installer carries no WebView2: it uses the system's Evergreen runtime and, when that is missing, runs
Microsoft's bootstrapper silently (one status line, no message; `RUNTIME.md`). The portable zip carries none either: its README and the
download page say it needs WebView2, and the program offers Microsoft's download when it is missing (`runtime_check.rs`).
`--webview2-fixed` is ignored now.

Needs: Rust + `cargo tauri` + `cargo-xwin` (Windows cross-compile), NSIS (`makensis`), Python 3 + Pillow, and for
Linux/tests `libwebkit2gtk-4.1-dev`, `webkit2gtk-driver`, `xvfb`, `matchbox-window-manager`. MSI and code signing need
Windows (WiX, signtool / Azure Trusted Signing): `.github/workflows/windows.yml`. Android: the SDK (`ANDROID_HOME`, platform
37, build-tools 37), its NDK (`NDK_HOME`, 27), Java 17, the Rust targets `aarch64-linux-android`, `armv7-linux-androideabi`,
`x86_64-linux-android`; Gradle fetches its own dependencies on the first build. iPad: a Mac with Xcode (IPAD.md).

## The site's checkout

Packing an edition, the end-to-end test and two opt-in checks need the getcadcraft.com site's own checkout, which is
not part of this repo. They find it only through environment variables, and stop with a message when one is needed
and unset:

| Variable | What it points at | Used by |
|---|---|---|
| `CADCRAFT_SITE` | the site's folder | `build.mjs` without `--edition` (its packer), `test/e2e.mjs`, `cargo test -- --ignored mcp_checker`, `test/bridge.test.mjs` (host.js) |
| `CADCRAFT_HOST_JS` | any copy of `host.js` (e.g. an edition's) | `test/bridge.test.mjs`, instead of the site's |
| `CADCRAFT_STUDIO` | the studio repo's folder | `test/e2e.mjs` (Studio checks; unset = skipped) |

With `--edition <dir|zip>`, `build.mjs` needs none of them (that is how CI builds).

## Tests

- `cargo test` (in `src-tauri/`): the protocol never leaves the app folder; grants (incl. a sheet set's folder); atomic
  writes; launch arguments; window labels; tokens. Opt-in: `cargo test -- --ignored` = a live device code over the OS's
  TLS, a credential-store round trip (needs a Secret Service on Linux), and agents' MCP checker against control.rs
  (needs `CADCRAFT_SITE`).
- `node test/bridge.test.mjs`: the bridge against a stand-in shell, and the site's `host.js` on top of it (with
  `CADCRAFT_SITE` or `CADCRAFT_HOST_JS` set; without them the host.js checks skip).
- `CADCRAFT_SITE=… node test/fullscreen-mac.mjs`: the site's app-shell.js screen modes on top of the bridge with the macOS
  flag, in Chromium with a stand-in shell (button, Ctrl+Shift+F, Esc, leaving with the green button). Not a Mac: the
  real check is by hand on one.
- `node test/portable.test.mjs`: the portable zip's folder (flag, no feed, no data shipped); `cargo test --lib portable`: the flag is read from shell.json.
- `node test/webview2.test.mjs`: the runtime-age rule on a stand-in feed (no network).
- `node test/feed.test.mjs` (the update entries, the gate), `node test/msix.test.mjs` (manifest, layouts, the packer, .appinstaller),
  `node test/preflight.test.mjs` (what signing is missing), `node test/apple.test.mjs` (the Apple project).
- The Linux packages (.deb, AppImage) are built by `stores/linux/build.mjs` in the site's checkout, not here; `.github/workflows/linux.yml`
  keeps the shell building and tested on Linux.
- `node test/lang.test.mjs`: the shell's language files and their loader.
- `CADCRAFT_STUDIO=… CADCRAFT_SITE=… node test/tablet.mjs [--shots dir]`: Studio as a tablet runs it, in Chromium at tablet
  size with touch (bridge.js in every frame with `flags.mobile`, a stand-in shell): views, Back, documents through host.js,
  `<a download>`, links out, the sign-in page as a view.
- `dbus-run-session -- xvfb-run -a node test/e2e.mjs [--signin] [--shots dir] [--fullscreen]`: the debug shell on
  WebKitGTK with a real edition and a real DWG (files, grants, downloads, layout across a restart, updates, account:false),
  Studio from `$CADCRAFT_STUDIO/out/studio-suite/vdev` (routing, windows, BroadcastChannel, places, the MCP server
  through agents' checker), and with `--signin` the live sign-in on getcadcraft.com (its test member is set up by a helper
  that stays with the site, `$CADCRAFT_SITE/tools/desktop-test/device-helper.php`).
  `CC_E2E_BIN` runs a copy of the binary (so the build can go on meanwhile). Debug builds only: dialogs take their answers
  from the file named by `CC_TEST_ANSWERS`.
- Windows itself (WebView2, the installer, Explorer's file types, SmartScreen) is checked by hand on clean Windows 10
  and 11 machines: docs W.8.
