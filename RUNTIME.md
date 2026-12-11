# WebView2 on Windows: the installer and the portable zip

**Since 0.14 (owner 2026-12-06) the Windows installer carries no WebView2 runtime.** It was about 300 MB of every
`setup.exe`. The installer now does what Microsoft describes for the Evergreen runtime:

1. It reads the runtime's registry entry (`…\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}`, `pv`, machine and user).
2. Present (every Windows 11, nearly every Windows 10) → nothing to do, the install goes on.
3. Missing → it runs Microsoft's bootstrapper, which sits inside the installer (about 2 MB):
   `MicrosoftEdgeWebview2Setup.exe /silent /install`. The bootstrapper downloads the right runtime, so **this one case needs the
   internet during the install**.
4. It waits for the bootstrapper to end and reads its result; a failure stops the install with the reason in the progress list.
5. The install goes on.

Nothing is shown about it except **one status line in the install's progress list** ("Installing WebView2..."): no window
of Microsoft's, no message box. "Silent" only means the bootstrapper shows no wizard; Windows' own security rules and an
organization's restrictions still apply, and where those block it the install stops at step 4.

How it is built: `build.mjs` sets `bundle.windows.webviewInstallMode = { type: 'embedBootstrapper', silent: true }`; the
steps above are Tauri's NSIS template (`Section WebView2`). The build fetches the bootstrapper from Microsoft, so the build
machine needs the network. The Evergreen runtime **updates itself** (Microsoft's updater), so Chromium security fixes reach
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
