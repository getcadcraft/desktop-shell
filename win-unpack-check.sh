#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# win-unpack-check.sh — run the Windows installer's own unpack step on real Windows, before anyone downloads it.
#
#   bash win-unpack-check.sh stage/<slug>          (in WSL on a Windows PC, after build.mjs … --packed-app staged it)
#
# Why: the 0.12.0 and 0.12.1 installers stopped on every PC with "could not unpack its files (code 1)". app.zip held a folder
# with a colon in its name; Linux packed it without complaint and no check ever ran the unpack on Windows (FX.709).
# What it does: takes the PowerShell command out of stage/<slug>/hooks.nsh exactly as the installer runs it, runs it with
# Windows PowerShell on stage/<slug>/app.zip into a scratch folder under C:\Users\Public, then
#   1. counts the files against the zip,
#   2. runs it a second time over the first result (an upgrade over leftovers must overwrite, not stop),
#   3. runs the fallback (Windows' own tar.exe) into a second folder and counts again.
# Nothing is installed and nothing outside the scratch folder is touched. Exit 0 = all three pass, 1 = a step failed,
# 3 = no Windows here (not checked).
set -u
ST=$(realpath "${1:?usage: win-unpack-check.sh stage/<slug>}")
PS=/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe
TAR=/mnt/c/Windows/System32/tar.exe
if [ ! -x "$PS" ]; then echo "win-unpack-check: no Windows on this machine (WSL only): NOT CHECKED"; exit 3; fi
if [ ! -f "$ST/app.zip" ] || [ ! -f "$ST/hooks.nsh" ]; then echo "win-unpack-check: $ST needs app.zip and hooks.nsh (a --packed-app stage)"; exit 1; fi

W=/mnt/c/Users/Public/cc-runs/unpack-check/$(basename "$ST")-$$
mkdir -p "$W" || exit 1
trap 'rm -rf "$W"' EXIT
cp "$ST/app.zip" "$W/app.zip" || exit 1
WW=$(wslpath -w "$W")
WANT=$(unzip -Z1 "$ST/app.zip" | grep -vc '/$')

# The command between -Command "…" on the hook's PowerShell line; NSIS writes a literal dollar as $$.
node -e '
  const t = require("fs").readFileSync(process.argv[1], "utf8");
  const m = t.split("\n").map((l) => l.match(/nsExec::ExecTo(?:Stack|Log) \x27powershell\.exe .*? -Command "(.*)"\x27\s*$/)).find(Boolean);
  if (!m) { console.error("no PowerShell unpack line in hooks.nsh"); process.exit(1); }
  process.stdout.write(m[1].replace(/\$\$/g, "$") + "\n");
' "$ST/hooks.nsh" > "$W/unpack.ps1" || { echo "win-unpack-check: FAIL could not read the unpack command from hooks.nsh"; exit 1; }

fail=0
run_ps() {   # $1 = label
  local out rc
  out=$(cd "$W" && { CC_APP_ZIP="$WW\\app.zip" CC_APP_DIR="$WW\\app" WSLENV=CC_APP_ZIP:CC_APP_DIR "$PS" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$WW\\unpack.ps1" 2>&1; echo "rc=$?"; } | tr -d '\r')
  rc=${out##*rc=}; out=${out%rc=*}
  local got; got=$(find "$W/app" -type f 2>/dev/null | wc -l)
  if [ "$rc" = 0 ] && [ "$got" = "$WANT" ]; then echo "ok   $1: $got of $WANT files"; else echo "FAIL $1: exit $rc, $got of $WANT files. Windows said: ${out:-nothing}"; fail=1; fi
}
run_ps "PowerShell unpack on Windows"
run_ps "the same again over the files already there"
if [ -x "$TAR" ]; then
  mkdir -p "$W/app-tar"
  out=$(cd "$W" && { "$TAR" -xf "$WW\\app.zip" -C "$WW\\app-tar" 2>&1; echo "rc=$?"; } | tr -d '\r')
  rc=${out##*rc=}; out=${out%rc=*}
  got=$(find "$W/app-tar" -type f | wc -l)
  if [ "$rc" = 0 ] && [ "$got" = "$WANT" ]; then echo "ok   tar.exe fallback: $got of $WANT files"; else echo "FAIL tar.exe fallback: exit $rc, $got of $WANT files. Windows said: $(echo "$out" | head -3)"; fail=1; fi
else
  echo "note no tar.exe on this Windows: fallback not checked"
fi
[ $fail = 0 ] && echo "win-unpack-check: PASS ($(basename "$ST"), $WANT files)" || echo "win-unpack-check: FAIL ($(basename "$ST"))"
exit $fail
