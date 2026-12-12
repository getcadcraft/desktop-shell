# WebView2 on Windows: the installer and the portable zip

**Since 0.14 (owner 2026-12-06) the Windows installer carries no WebView2 runtime.** It was about 300 MB of every
`setup.exe`. The installer now does what Microsoft describes for the Evergreen runtime:

1. The install's own step (POSTINSTALL hook in `build.mjs`, `webview2Hook()`) looks for the runtime in the machine and the
   user registry (`…\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}`, `pv`), in the 64-bit and the 32-bit view, and for
   `Microsoft\EdgeWebView\Application` under Program Files.
2. Found (every Windows 11, nearly every Windows 10) -> one status line "already installed", the install goes on.
3. Missing -> it downloads Microsoft's small setup (`https://go.microsoft.com/fwlink/p/?LinkId=2124703`, with Windows' own
   `curl.exe`) and runs `MicrosoftEdgeWebview2Setup.exe /silent /install`. **This one case needs the internet during the install.**
4. It looks again. Whatever the result, **the install is never stopped over WebView2** (fixed 2026-12-12: a tester with the
   runtime already installed got Microsoft's "installation failed, already installed" window and an aborted step, because
   Tauri's own check misses a runtime registered another way). If it is still missing, the program says so at start
   (`runtime_check.rs`).

How it is built: `build.mjs` sets `bundle.windows.webviewInstallMode = { type: 'skip' }` (Tauri's own step is off) and the steps above are our hook; nothing is
fetched at build time, the installer carries no bootstrapper. The Evergreen runtime **updates itself** (Microsoft's updater), so Chromium security fixes reach
installed copies without a new Studio installer: the routine below is no longer needed for the installer.

**The portable zip carries no runtime either** (owner 2026-12-06: "say WebView2 required and a link to it on the page ...
this way we don't have to be carrying it around anymore"). It has no install step, so:

- its `README.txt` and the download page say it needs the Microsoft Edge WebView2 Runtime, with Microsoft's link;
- the program checks at start (`src-tauri/src/runtime_check.rs`, installed copies too, in case the runtime was removed):
  no runtime → one message naming what is missing, OK opens Microsoft's download
  (`https://go.microsoft.com/fwlink/p/?LinkId=2124703`, the same small setup program the installer runs), then it ends.

`build.mjs --webview2-fixed <dir>` and `--webview2-unchecked` are accepted and ignored with a note, so older run sheets
still run. `webview2.mjs` (the runtime-age rule) and the archive of Fixed Version runtimes under `refs/webview2` are no
longer used by any build; they are kept for rebuilding 0.13 and older exactly.

## Before 0.14 (history)

Studio 0.4.1 to 0.13 carried Microsoft's WebView2 Fixed Version runtime in the installer and the portable zip (`webview2\`
beside the program, about 300 MB compressed), which never updated itself: every Chromium security fix needed a new Studio
package. That routine (get the cab, archive it, rebuild, check, publish) ended with 0.14.

## What else to know

- An update from 0.13 or older removes that install's `webview2\` folder and `WebView2-NOTICE.txt` (the install hook).
- **A headless run on Linux** (`--headless`, README § Studio with no display) uses the same system WebKitGTK as a desktop run, on a private
  Xvfb display it starts itself, drawn in software (Mesa, `libgl1-mesa-dri`). The machine needs `xvfb` and the Mesa software driver
  installed; the .deb's dependencies do not name them. `stores/linux/headless/Dockerfile` installs both.
