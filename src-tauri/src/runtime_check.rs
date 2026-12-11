// SPDX-License-Identifier: Apache-2.0
//! Windows, 0.14 (owner 2026-12-06): no package carries Microsoft's WebView2 runtime any more. The installer puts the
//! Evergreen runtime in when it is missing; the portable zip has no install step, and anyone can remove the runtime later.
//! So before the first window: is a runtime there? If not, one plain message with Microsoft's download, then the program
//! ends, instead of a window that never draws.

/// Microsoft's own download of the runtime's small setup program (the one the installer runs); also in portable/layout.mjs.
pub const DOWNLOAD_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// The words of the message (kept apart so they are tested on every system).
pub fn message(name: &str) -> String {
    format!(
        "{name} needs the Microsoft Edge WebView2 Runtime to draw its windows, and this PC does not have it.\n\n\
         Choose OK to open Microsoft's download, run the small file it gives you, then start {name} again.\n\
         Choose Cancel to close."
    )
}

/// True when a WebView2 runtime answers with a version (the Evergreen runtime, or a folder named by
/// WEBVIEW2_BROWSER_EXECUTABLE_FOLDER, which the loader reads itself).
#[cfg(windows)]
pub fn present() -> bool {
    use ::windows::core::{PCWSTR, PWSTR};
    use webview2_com::Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString;
    let mut version = PWSTR::null();
    let ok = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version) }.is_ok();
    // The few bytes of the version text are left to the process: it is asked once per start.
    ok && !version.is_null() && unsafe { *version.0 } != 0
}

/// Called first thing in `run()`. Returns false when the program must end (the person was told).
#[cfg(windows)]
pub fn ensure(name: &str) -> bool {
    use ::windows::core::{w, HSTRING, PCWSTR};
    use ::windows::Win32::UI::Shell::ShellExecuteW;
    use ::windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDOK, MB_ICONINFORMATION, MB_OKCANCEL, SW_SHOWNORMAL};
    if present() {
        return true;
    }
    crate::startlog::mark("no WebView2 runtime on this PC: telling the person, then ending");
    let text = HSTRING::from(message(name));
    let title = HSTRING::from(name);
    let answer = unsafe { MessageBoxW(None, &text, &title, MB_OKCANCEL | MB_ICONINFORMATION) };
    if answer == IDOK {
        let url = HSTRING::from(DOWNLOAD_URL);
        let _ = unsafe { ShellExecuteW(None, w!("open"), &url, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_the_program_and_what_to_do() {
        let m = message("CadCraft Studio");
        assert!(m.starts_with("CadCraft Studio needs the Microsoft Edge WebView2 Runtime"));
        assert!(m.contains("Choose OK") && m.contains("Choose Cancel"));
        assert!(DOWNLOAD_URL.starts_with("https://go.microsoft.com/"));
    }
}
