// SPDX-License-Identifier: Apache-2.0
//! The one place that knows where this computer keeps the app's secrets (FX.1210): Studio's sign-in token (account.rs), the
//! person's own AI key (ask_keys.rs) and a machine's key (machines.rs).
//!
//! Linux has two stores, and the `keyring` crate's default entry (`Entry::new` in mode linux-native-sync-persistent) writes only
//! the first of them: the **Secret Service** (GNOME Keyring, KWallet, ...; needs a running keyring service on the session bus,
//! unlocked, and inside a Flatpak the permission to talk to it). When that is missing the sign-in used to fail with no way out. Now:
//!
//!   store  - the Secret Service first; when it refuses, the **kernel key store** (always there outside a Flatpak; it lasts until the
//!            person restarts the computer or logs out, so the caller is told `session_only` and says so). Both refuse = `Failure`
//!            with a `Cause` the window words and one next step.
//!   get    - the kernel store first (instant, no D-Bus), then the Secret Service: a sign-in saved by an older install is still found.
//!   delete - every place, always: sign out removes every copy it can reach.
//!
//! **There is no file fallback, no page storage, no environment variable, no settings value. Ever.** Both places refused = not signed in.
//! Windows (Credential Manager), macOS (Keychain), iOS and Android keep exactly the single store they had: there `kernel` is `None`
//! and every call is the same call the code made before.
//!
//! The decision logic is plain Rust over the `Backend` trait so it is tested with fake stores: `rustc --test --cfg standalone
//! src/secret_store.rs` (no crates needed; the real stores below are compiled out by `standalone`).

use std::path::Path;

/// Where a secret can live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The desktop's keyring service (Windows Credential Manager and the macOS Keychain are this slot too: the platform's one store).
    Platform,
    /// Linux only: the kernel key store (memory; gone after a restart).
    KernelKeys,
}

/// Why nothing would take the secret. Picks the words in the sign-in window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// No keyring service answers on this session (not installed, not started, no session bus).
    NoService,
    /// A keyring exists but is locked, or its unlock prompt was dismissed.
    Locked,
    /// Running inside a Flatpak without the permission to reach the keyring service.
    Sandbox,
    /// Anything else (the raw text is kept for the support line).
    Other,
}

impl Cause {
    /// The reason code the sign-in window words (lang key `desktop.reason.<code>`).
    pub fn reason(self) -> &'static str {
        match self {
            Cause::NoService => "keystore_none",
            Cause::Locked => "keystore_locked",
            Cause::Sandbox => "keystore_flatpak",
            Cause::Other => "keystore",
        }
    }
}

/// The reason code for a sign-in that did work but is kept for this session only (a note, not an error).
pub const REASON_SESSION_ONLY: &str = "keystore_session";

/// A secret that was saved.
#[derive(Debug, PartialEq, Eq)]
pub struct Saved {
    pub place: Place,
    /// True when only the kernel store holds it: it is lost at the next restart or log out.
    pub session_only: bool,
    /// Why the first choice was refused, when a later one took it (for the log / support line).
    pub first_refusal: Option<String>,
}

/// Nothing took the secret.
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub cause: Cause,
    /// The stores' own words, joined; safe to show for support (never contains the secret).
    pub detail: String,
}

/// What a delete did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Removal {
    /// Places that held a copy and no longer do.
    pub removed: Vec<Place>,
    /// Places that could not be reached or refused, with their words.
    pub failed: Vec<(Place, String)>,
}

impl Removal {
    /// Err only when a store refused and nothing was removed anywhere (so the caller can say "could not remove").
    pub fn into_result(self) -> Result<(), String> {
        if self.removed.is_empty() && !self.failed.is_empty() {
            Err(self.failed.iter().map(|(_, e)| e.as_str()).collect::<Vec<_>>().join("; "))
        } else {
            Ok(())
        }
    }
}

/// One store. Words in `Err` are the store's own.
pub trait Backend {
    fn set(&self, secret: &str) -> Result<(), String>;
    /// `Ok(None)` = the store works and holds nothing.
    fn get(&self) -> Result<Option<String>, String>;
    /// `Ok(true)` = a copy was removed, `Ok(false)` = there was none.
    fn delete(&self) -> Result<bool, String>;
}

pub struct SecretStore {
    platform: Box<dyn Backend>,
    /// Linux only. `None` everywhere else: the platform's one store, as before.
    kernel: Option<Box<dyn Backend>>,
    /// Inside a Flatpak (the sandbox hides the keyring service's name and refuses the kernel key calls).
    sandboxed: bool,
}

/// Sort the stores' words into a cause. Pure text matching on what the crates and D-Bus say (see tmp/msg1213b/ds for the real strings).
pub fn classify(platform_err: &str, kernel_err: Option<&str>, sandboxed: bool) -> Cause {
    let p = platform_err.to_ascii_lowercase();
    let k = kernel_err.map(str::to_ascii_lowercase).unwrap_or_default();
    if ["locked", "dismiss", "cancel", "prompt", "denied by user"].iter().any(|w| p.contains(w)) && !p.contains("permissiondenied") {
        return Cause::Locked;
    }
    // Inside a Flatpak the bus proxy answers "ServiceUnknown" for a name it was not told to pass, and the kernel calls are refused.
    let hidden_name = p.contains("serviceunknown") && !p.contains("not provided by any");
    // Only the bus's own answer says the sandbox is in the way. The kernel calls are refused in EVERY Flatpak, with the permission
    // or without it, so their refusal alone never means "grant the permission" (a host with no keyring service is `NoService`).
    let _ = &k;
    if sandboxed && (hidden_name || p.contains("permissiondenied")) {
        return Cause::Sandbox;
    }
    if ["autolaunch", "not provided by any", "did not receive a reply", "noreply", "serviceunknown", "no such file", "failed to connect", "connection refused", "could not connect", "no owner", "no_service", "no credential store"]
        .iter()
        .any(|w| p.contains(w))
    {
        return Cause::NoService;
    }
    Cause::Other
}

impl SecretStore {
    /// Tests, and anything that brings its own stores.
    pub fn with(platform: Box<dyn Backend>, kernel: Option<Box<dyn Backend>>, sandboxed: bool) -> Self {
        SecretStore { platform, kernel, sandboxed }
    }

    pub fn store(&self, secret: &str) -> Result<Saved, Failure> {
        let first = match self.platform.set(secret) {
            Ok(()) => {
                // A copy from an earlier session-only sign-in must not outlive the better one.
                if let Some(k) = &self.kernel {
                    let _ = k.delete();
                }
                return Ok(Saved { place: Place::Platform, session_only: false, first_refusal: None });
            }
            Err(e) => e,
        };
        // One store only (Windows, macOS, iOS): the Linux causes and their words never apply there.
        let Some(k) = &self.kernel else {
            return Err(Failure { cause: Cause::Other, detail: first });
        };
        match k.set(secret) {
            Ok(()) => Ok(Saved { place: Place::KernelKeys, session_only: true, first_refusal: Some(first) }),
            Err(second) => Err(Failure { cause: classify(&first, Some(&second), self.sandboxed), detail: format!("{first}; kernel key store: {second}") }),
        }
    }

    /// Every place a write may have gone, the kernel store first (instant, no D-Bus round trip).
    pub fn get(&self) -> Option<String> {
        if let Some(Ok(Some(v))) = self.kernel.as_ref().map(|k| k.get()) {
            return Some(v);
        }
        self.platform.get().ok().flatten()
    }

    pub fn delete(&self) -> Removal {
        let mut out = Removal::default();
        let mut one = |place: Place, r: Result<bool, String>| match r {
            Ok(true) => out.removed.push(place),
            Ok(false) => {}
            Err(e) => out.failed.push((place, e)),
        };
        if let Some(k) = &self.kernel {
            one(Place::KernelKeys, k.delete());
        }
        one(Place::Platform, self.platform.delete());
        out
    }
}

pub fn in_flatpak() -> bool {
    Path::new("/.flatpak-info").exists()
}

// ---------------------------------------------------------------------------------------------------------------------------
// The real stores (compiled out for the standalone test).
// ---------------------------------------------------------------------------------------------------------------------------

#[cfg(not(standalone))]
mod real {
    use super::*;

    /// A `keyring` entry as a store. A store that could not even be built answers every call with its words.
    struct Entry(Result<keyring::Entry, String>);

    impl Backend for Entry {
        fn set(&self, secret: &str) -> Result<(), String> {
            self.0.as_ref().map_err(Clone::clone)?.set_password(secret).map_err(|e| e.to_string())
        }
        fn get(&self) -> Result<Option<String>, String> {
            match self.0.as_ref().map_err(Clone::clone)?.get_password() {
                Ok(v) => Ok(Some(v)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(e.to_string()),
            }
        }
        fn delete(&self) -> Result<bool, String> {
            match self.0.as_ref().map_err(Clone::clone)?.delete_credential() {
                Ok(()) => Ok(true),
                Err(keyring::Error::NoEntry) => Ok(false),
                Err(e) => Err(e.to_string()),
            }
        }
    }

    impl SecretStore {
        /// Builds nothing that talks to a bus or a service (both are lazy), so it is safe on the UI thread.
        pub fn new(service: &str, user: &str) -> Self {
            #[cfg(target_os = "linux")]
            {
                // `Entry::new` in this crate mode is the Secret Service alone (keyring 3.6.3, keyutils_persistent.rs: the builder returns
                // an `SsCredential`), so the two halves are built by hand and tried one after the other here.
                let ss = keyring::secret_service::SsCredential::new_with_target(None, service, user)
                    .map(|c| keyring::Entry::new_with_credential(Box::new(c)))
                    .map_err(|e| e.to_string());
                let kernel = keyring::keyutils::KeyutilsCredential::new_with_target(None, service, user)
                    .map(|c| keyring::Entry::new_with_credential(Box::new(c)))
                    .map_err(|e| e.to_string());
                SecretStore::with(Box::new(Entry(ss)), Some(Box::new(Entry(kernel))), in_flatpak())
            }
            #[cfg(not(target_os = "linux"))]
            {
                SecretStore::with(Box::new(Entry(keyring::Entry::new(service, user).map_err(|e| e.to_string()))), None, false)
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A fake store: `up` = answers, otherwise every call fails with `why`. Holds one value.
    struct Fake {
        up: bool,
        why: &'static str,
        held: Rc<RefCell<Option<String>>>,
    }
    impl Backend for Fake {
        fn set(&self, s: &str) -> Result<(), String> {
            if !self.up { return Err(self.why.into()); }
            *self.held.borrow_mut() = Some(s.into());
            Ok(())
        }
        fn get(&self) -> Result<Option<String>, String> {
            if !self.up { return Err(self.why.into()); }
            Ok(self.held.borrow().clone())
        }
        fn delete(&self) -> Result<bool, String> {
            if !self.up { return Err(self.why.into()); }
            Ok(self.held.borrow_mut().take().is_some())
        }
    }
    type Held = Rc<RefCell<Option<String>>>;
    fn fake(up: bool, why: &'static str) -> (Box<dyn Backend>, Held) {
        let held: Held = Rc::new(RefCell::new(None));
        (Box::new(Fake { up, why, held: held.clone() }), held)
    }

    // The words the real stores gave in the reproduction (tmp/msg1213b/ds, 2026-12-13).
    const NO_SESSION: &str = "Platform secure storage failure: DBus error: Unable to autolaunch a dbus-daemon without a $DISPLAY for X11";
    const NO_SERVICE: &str = "Platform secure storage failure: DBus error: The name org.freedesktop.secrets was not provided by any .service files";
    const NO_REPLY: &str = "Platform secure storage failure: DBus error: Did not receive a reply. Possible causes include: the remote application did not send a reply";
    const LOCKED: &str = "Platform secure storage failure: DBus error: Cannot create an item in a locked collection";
    const FLATPAK_BUS: &str = "Platform secure storage failure: DBus error: org.freedesktop.DBus.Error.ServiceUnknown";
    const FLATPAK_KERNEL: &str = "Platform secure storage failure: PermissionDenied";

    #[test]
    fn classify_the_real_strings() {
        assert_eq!(classify(NO_SESSION, Some("x"), false), Cause::NoService);
        assert_eq!(classify(NO_SERVICE, None, false), Cause::NoService);
        assert_eq!(classify(NO_REPLY, None, false), Cause::NoService);
        assert_eq!(classify(LOCKED, None, false), Cause::Locked);
        assert_eq!(classify("DBus error: The prompt was dismissed", None, false), Cause::Locked);
        assert_eq!(classify(FLATPAK_BUS, Some(FLATPAK_KERNEL), true), Cause::Sandbox);
        assert_eq!(classify(FLATPAK_BUS, None, true), Cause::Sandbox);
        // Same bus word outside a Flatpak is just a service that is not there.
        assert_eq!(classify(FLATPAK_BUS, None, false), Cause::NoService);
        // In a Flatpak WITH the permission and a locked keyring: the person's fix is to unlock, not to grant.
        assert_eq!(classify(LOCKED, Some(FLATPAK_KERNEL), true), Cause::Locked);
        // In a Flatpak WITH the permission and no keyring service on the computer: the bus itself says the name has no owner. Not the
        // sandbox's fault (the kernel calls are refused in every Flatpak), so the advice is to install a keyring, not to grant again.
        assert_eq!(classify(NO_SERVICE, Some(FLATPAK_KERNEL), true), Cause::NoService);
        assert_eq!(classify("something odd", None, false), Cause::Other);
        for c in [Cause::NoService, Cause::Locked, Cause::Sandbox, Cause::Other] {
            assert!(c.reason().starts_with("keystore"));
        }
    }

    #[test]
    fn store_first_choice_wins_and_clears_a_stale_session_copy() {
        let (p, ph) = fake(true, "");
        let (k, kh) = fake(true, "");
        *kh.borrow_mut() = Some("old".into());
        let s = SecretStore::with(p, Some(k), false);
        let saved = s.store("ccu_new").unwrap();
        assert_eq!(saved, Saved { place: Place::Platform, session_only: false, first_refusal: None });
        assert_eq!(ph.borrow().as_deref(), Some("ccu_new"));
        assert_eq!(*kh.borrow(), None, "the older session-only copy is gone");
    }

    #[test]
    fn store_falls_back_to_the_kernel_store_and_says_session_only() {
        for why in [NO_SESSION, NO_SERVICE, NO_REPLY, LOCKED] {
            let (p, ph) = fake(false, why);
            let (k, kh) = fake(true, "");
            let s = SecretStore::with(p, Some(k), false);
            let saved = s.store("ccu_x").unwrap();
            assert_eq!(saved.place, Place::KernelKeys);
            assert!(saved.session_only);
            assert_eq!(saved.first_refusal.as_deref(), Some(why));
            assert_eq!(kh.borrow().as_deref(), Some("ccu_x"));
            assert_eq!(*ph.borrow(), None);
        }
    }

    #[test]
    fn store_both_refuse_gives_a_cause_and_the_words_of_both() {
        let (p, _) = fake(false, NO_SESSION);
        let (k, _) = fake(false, "Platform secure storage failure: boom");
        let f = SecretStore::with(p, Some(k), false).store("ccu_x").unwrap_err();
        assert_eq!(f.cause, Cause::NoService);
        assert!(f.detail.contains("autolaunch") && f.detail.contains("kernel key store: Platform secure storage failure: boom"), "{}", f.detail);
        assert!(!f.detail.contains("ccu_x"), "the secret is never in the words");

        let (p, _) = fake(false, LOCKED);
        let (k, _) = fake(false, "kernel says no");
        assert_eq!(SecretStore::with(p, Some(k), false).store("t").unwrap_err().cause, Cause::Locked);

        let (p, _) = fake(false, FLATPAK_BUS);
        let (k, _) = fake(false, FLATPAK_KERNEL);
        assert_eq!(SecretStore::with(p, Some(k), true).store("t").unwrap_err().cause, Cause::Sandbox);
    }

    #[test]
    fn other_platforms_keep_the_single_store() {
        let (p, ph) = fake(true, "");
        let s = SecretStore::with(p, None, false);
        assert_eq!(s.store("ccu_a").unwrap().place, Place::Platform);
        assert_eq!(s.get().as_deref(), Some("ccu_a"));
        assert_eq!(ph.borrow().as_deref(), Some("ccu_a"));
        // A refusal stays a refusal: no second place, no invented fallback.
        let (p, _) = fake(false, "credential store says no");
        let f = SecretStore::with(p, None, false).store("ccu_a").unwrap_err();
        assert_eq!(f.cause, Cause::Other);
        // Even words that would read as a Linux cause stay `Other` where there is one store: the old sentence, unchanged.
        let (p, _) = fake(false, "User canceled the operation; the keychain is locked");
        assert_eq!(SecretStore::with(p, None, false).store("ccu_a").unwrap_err().cause, Cause::Other);
        assert_eq!(f.detail, "credential store says no", "the words are the store's own, unchanged");
    }

    #[test]
    fn get_finds_every_place_a_write_may_have_gone() {
        // Only the Secret Service has it (an older install's sign-in).
        let (p, ph) = fake(true, "");
        let (k, _) = fake(true, "");
        *ph.borrow_mut() = Some("ccu_old".into());
        assert_eq!(SecretStore::with(p, Some(k), false).get().as_deref(), Some("ccu_old"));
        // Only the kernel store has it (session-only sign-in, keyring service still down).
        let (p, _) = fake(false, NO_SESSION);
        let (k, kh) = fake(true, "");
        *kh.borrow_mut() = Some("ccu_session".into());
        assert_eq!(SecretStore::with(p, Some(k), false).get().as_deref(), Some("ccu_session"));
        // The kernel store is refused (Flatpak) but the Secret Service has it.
        let (p, ph) = fake(true, "");
        let (k, _) = fake(false, FLATPAK_KERNEL);
        *ph.borrow_mut() = Some("ccu_ss".into());
        assert_eq!(SecretStore::with(p, Some(k), true).get().as_deref(), Some("ccu_ss"));
        // Both hold one: the kernel copy (the newer one, see store) answers.
        let (p, ph) = fake(true, "");
        let (k, kh) = fake(true, "");
        *ph.borrow_mut() = Some("ccu_a".into());
        *kh.borrow_mut() = Some("ccu_b".into());
        assert_eq!(SecretStore::with(p, Some(k), false).get().as_deref(), Some("ccu_b"));
        // Nothing anywhere, and a store that errors is "nothing", never a panic.
        let (p, _) = fake(false, NO_SESSION);
        let (k, _) = fake(true, "");
        assert_eq!(SecretStore::with(p, Some(k), false).get(), None);
        let (p, _) = fake(false, NO_SESSION);
        let (k, _) = fake(false, FLATPAK_KERNEL);
        assert_eq!(SecretStore::with(p, Some(k), true).get(), None);
    }

    #[test]
    fn delete_clears_every_copy() {
        let (p, ph) = fake(true, "");
        let (k, kh) = fake(true, "");
        *ph.borrow_mut() = Some("a".into());
        *kh.borrow_mut() = Some("b".into());
        let r = SecretStore::with(p, Some(k), false).delete();
        assert_eq!(r.removed, vec![Place::KernelKeys, Place::Platform]);
        assert!(r.failed.is_empty());
        assert_eq!((ph.borrow().clone(), kh.borrow().clone()), (None, None));
        assert_eq!(r.into_result(), Ok(()));
    }

    #[test]
    fn delete_keeps_going_when_one_place_refuses() {
        // The keyring is down: the kernel copy still goes, and the call is not an error (something was removed).
        let (p, _) = fake(false, NO_SESSION);
        let (k, kh) = fake(true, "");
        *kh.borrow_mut() = Some("b".into());
        let r = SecretStore::with(p, Some(k), false).delete();
        assert_eq!(r.removed, vec![Place::KernelKeys]);
        assert_eq!(r.failed.len(), 1);
        assert_eq!(*kh.borrow(), None);
        assert_eq!(r.into_result(), Ok(()));
        // The kernel store refuses (Flatpak) and the keyring holds it: removed there.
        let (p, ph) = fake(true, "");
        let (k, _) = fake(false, FLATPAK_KERNEL);
        *ph.borrow_mut() = Some("a".into());
        let r = SecretStore::with(p, Some(k), true).delete();
        assert_eq!(r.removed, vec![Place::Platform]);
        assert_eq!(*ph.borrow(), None);
        // Nothing stored and everything is up: Ok. Nothing removed and a store refused: the words come back as Err.
        let (p, _) = fake(true, "");
        let (k, _) = fake(true, "");
        assert_eq!(SecretStore::with(p, Some(k), false).delete().into_result(), Ok(()));
        let (p, _) = fake(false, NO_SESSION);
        let (k, _) = fake(true, "");
        let e = SecretStore::with(p, Some(k), false).delete().into_result().unwrap_err();
        assert!(e.contains("autolaunch"), "{e}");
    }

    #[test]
    fn round_trip_through_the_fallback() {
        let (p, _) = fake(false, NO_SERVICE);
        let (k, _) = fake(true, "");
        let s = SecretStore::with(p, Some(k), false);
        assert!(s.store("ccu_rt").unwrap().session_only);
        assert_eq!(s.get().as_deref(), Some("ccu_rt"));
        s.delete();
        assert_eq!(s.get(), None);
    }
}

/// The real stores on this computer: `cargo test --lib secret_store::real_tests -- --ignored --nocapture`. What it says depends on the
/// session (no keyring service: kernel store, session only; an unlocked keyring: the Secret Service; a locked one: kernel store).
#[cfg(all(test, not(standalone), target_os = "linux"))]
mod real_tests {
    use super::*;

    #[test]
    #[ignore]
    fn real_stores_round_trip() {
        let s = SecretStore::new("com.getcadcraft.test-secret-store", "getcadcraft.com");
        let saved = s.store("ccu_real_probe").expect("store: at least the kernel key store takes it outside a Flatpak");
        println!("saved: {saved:?}");
        assert_eq!(s.get().as_deref(), Some("ccu_real_probe"));
        println!("delete: {:?}", s.delete());
        assert_eq!(s.get(), None, "every copy is gone");
    }
}
