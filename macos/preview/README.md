# Drawing previews on macOS (ORS.33)

Finder icons, Quick Look thumbnails and the space-bar preview for `.dwg` and `.dxf`, from the picture CadCraft saves in the file
(ORS.19) or another program saved. No geometry is drawn; drawings with no stored picture keep the system icon.

- `../../cc-preview` — the Rust library (`libcc_preview.a`, C interface in `cc_preview.h`). Tested on Linux (`cargo test`).
- `Common.swift`, `Thumbnail.swift`, `Preview.swift` — the two extensions (thumbnail, preview). **Not built or run yet.**
- `Thumbnail.Info.plist`, `Preview.Info.plist`, `extension.entitlements` — extension bundles; sandboxed, read-only file access.
- `Studio.PreviewTypes.plist` — imported type declarations (`com.autodesk.dwg`, `com.autodesk.dxf`) to merge into Studio's Info.plist.
- `build-preview.sh <Studio.app> <version> [identity]` — builds both extensions (universal) and puts them in `Contents/PlugIns`.

## To do on the Mac (mac-builder lane, with the next Studio build)
1. Merge `Studio.PreviewTypes.plist` into the bundle's Info.plist (with `macos/Studio.Info.plist`).
2. Run `build-preview.sh` on the built `.app` BEFORE the app is signed; then sign and notarise as usual (extensions are covered).
3. Mac App Store build: the extensions carry their own sandbox entitlements (`extension.entitlements`); confirm App Store Connect accepts them.
4. Check by hand: save a DWG in CadCraft, find it in Finder (icon view, column view preview, space bar). Steps: `docs/community-tests/ORS.33-HAND.md`.

Only one app answers for a type: if another program already provides previews for `.dwg`, macOS picks one of them. We do not try to take it over.
