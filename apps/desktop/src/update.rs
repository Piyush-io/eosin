//! Updates, through Rune's self-updater (`rune-update`).
//!
//! A release build checks `latest.json` on the GitHub releases of `Piyush-io/eosin` as soon
//! as the first frame is up and every five minutes after. Out of focus for half an hour, it waits, and checks
//! the moment the window is back in front. The manifest must carry an Ed25519 signature by the
//! release key (its public half is below); the payload's SHA-256 is in the signed manifest.
//! A newer release downloads in the background and is unpacked and checked beside the app.
//! Then the titlebar shows "Restart to update": the new bundle swaps in and opens. Quitting with
//! one staged also installs it, and the next launch is the new version.
//!
//! The check is a plain download from GitHub: it sends nothing but what any download sends.
//! It never runs headless (captures, tests), outside a release bundle (`cargo run`, or a
//! developer install whose bundle version isn't the binary's), or with `WSI_NO_UPDATE=1`.
//! Updates are macOS-only for now; elsewhere `Updater` stays `Off`.

use crate::prefs::Prefs;
use rune::Tx;

/// What the titlebar shows of the updater.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    /// No updater in this run.
    #[default]
    Off,
    /// Running, nothing to show.
    Idle,
    Checking,
    /// A newer release downloading, with how much has arrived (when its size is known).
    Downloading { version: String, fraction: Option<f64> },
    /// A newer release staged and verified: restart to use it.
    Ready(String),
    /// A newer release this copy can't replace itself (run from the disk image, or a folder it
    /// can't write): its page opens to download it.
    Download(String),
    /// The swap began; the app quits.
    Installing(String),
}

/// The updater as the app holds it: what it shows, and the service behind it.
#[derive(Default)]
pub struct Updater {
    status: Status,
    backend: backend::Backend,
    /// Wakes the app when the service has news (`App::poll` takes it).
    waker: Option<rune::Waker>,
}

impl Updater {
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// For `state` (agents, scripts): what the updater is doing, and the release it concerns.
    pub fn describe(&self) -> serde_json::Value {
        let (status, version) = match &self.status {
            Status::Off => ("off", None),
            Status::Idle => ("idle", None),
            Status::Checking => ("checking", None),
            Status::Downloading { version, .. } => ("downloading", Some(version)),
            Status::Ready(v) => ("ready", Some(v)),
            Status::Download(v) => ("download", Some(v)),
            Status::Installing(v) => ("installing", Some(v)),
        };
        serde_json::json!({ "status": status, "version": version, "current": env!("CARGO_PKG_VERSION") })
    }

    pub fn set_waker(&mut self, waker: rune::Waker) {
        self.waker = Some(waker);
    }

    /// Starts the service, after the first frame. Does nothing when updates are off for this
    /// run (see the module's notes) or already started.
    pub fn start(&mut self, prefs: &Prefs) {
        let Some(waker) = self.waker.clone() else { return };
        if self.backend.running() || !allowed() {
            return;
        }
        if self.backend.start(waker) {
            self.status = Status::Idle;
            self.follow(prefs);
        }
    }

    /// Does as the settings say: whether it checks by itself, and installs as Eosin quits.
    pub fn follow(&mut self, prefs: &Prefs) {
        self.backend.follow(prefs);
    }

    /// "Check for Updates…": checks now. Returns what to tell the reader when there's no
    /// updater to ask.
    pub fn check_now(&mut self) -> Option<&'static str> {
        if !self.backend.running() {
            return Some("Updates are off in this copy of Eosin.");
        }
        self.backend.check();
        None
    }

    /// "Restart to update" (or the download page, for a copy that can't replace itself).
    pub fn install(&mut self) {
        if matches!(self.status, Status::Ready(_) | Status::Download(_)) {
            self.backend.install();
        }
    }

    /// The service moved on: take its state, approve the quit it asks for (Eosin keeps no
    /// unsaved work) and quit for the swap. Returns whether the view must rebuild, and a line
    /// for the reader (a manual check's answer, or a failure).
    pub fn poll(&mut self, tx: &mut Tx) -> (bool, Option<String>) {
        let Some(polled) = self.backend.poll() else {
            return (false, None);
        };
        if polled.quit {
            tx.quit();
        }
        if polled.cancel_quit {
            tx.cancel_quit();
        }
        let changed = polled.status != self.status;
        self.status = polled.status;
        (changed, polled.notice)
    }

    /// The window gained or lost focus: checks pause while the app is left alone, and one that
    /// fell due runs as it comes back.
    pub fn focused(&mut self, focused: bool) {
        self.backend.focused(focused);
    }

    /// The app quits: a staged release installs on the way out.
    pub fn quitting(&mut self) {
        self.backend.quitting();
    }

    /// A capture shows the chip without a service behind it.
    pub fn show(&mut self, status: Status) {
        self.status = status;
    }
}

/// Whether this process may run the updater: not headless or under a scratch root
/// (`rune_update`'s start policy), and not turned off with `WSI_NO_UPDATE=1`.
fn allowed() -> bool {
    if std::env::var("WSI_NO_UPDATE").is_ok_and(|v| v.trim() == "1") {
        return false;
    }
    backend::policy_allows()
}

/// What one poll of the service found.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Polled {
    status: Status,
    notice: Option<String>,
    quit: bool,
    cancel_quit: bool,
}

#[cfg(target_os = "macos")]
mod backend {
    use super::{Polled, Prefs, Status};
    use rune_update::config::UpdaterConfig;
    use rune_update::engine::UpdateEngine;
    use rune_update::feed::GitHubReleasesFeed;
    use rune_update::hooks::DefaultHooks;
    use rune_update::machine::View;
    use rune_update::macos::{MacPlatform, MacUpdateConfig};
    use rune_update::model::BuildChannel;
    use rune_update::platform::Platform;
    use rune_update::policy::{StartInputs, decide};
    use rune_update::service::{Answer, Ticket, UpdaterService};
    use rune_update::store::FileUpdateStore;
    use rune_update::transport::UreqTransport;
    use rune_update::trust::{MacTeamPolicy, SignatureMode, TrustPolicy};
    use std::sync::Arc;
    use std::time::Duration;

    /// Where releases come from: the repository's latest release, its `latest.json` asset.
    const OWNER: &str = "Piyush-io";
    const REPO: &str = "eosin";
    /// The Ed25519 public key release manifests are signed with (`scripts/release-mac.sh`
    /// signs with its private half, kept outside the repository).
    const RELEASE_KEY: [u8; 32] = [
        0xe3, 0xab, 0x22, 0x74, 0x70, 0x4c, 0x82, 0xa1, 0x2b, 0x3f, 0x21, 0xa0, 0x3a, 0x15, 0xa5, 0x25, 0x89, 0xec, 0xe1, 0xa3, 0x11, 0x29,
        0xf7, 0x8f, 0xab, 0xb4, 0x84, 0xa4, 0xea, 0xf3, 0x76, 0x74,
    ];
    /// A release reaches an open app within minutes. A check is one small file, read off the UI
    /// thread; the service starts after the first frame, so the first needs no wait.
    const FIRST_CHECK: Duration = Duration::ZERO;
    const EVERY: Duration = Duration::from_secs(5 * 60);
    /// The viewer, the one GUI binary in the bundle; the `eosin` command (agents, MCP) beside
    /// it is never quit for an update.
    const GUI_EXE: &str = "eosin-viewer";
    const CLI_EXE: &str = "eosin";

    pub(super) fn policy_allows() -> bool {
        let rooted = std::env::var_os("RUNE_DIRS_ROOT").is_some_and(|v| !v.is_empty());
        decide(StartInputs { headless: rune::is_headless(), rooted, harness_writes: false, opt_in: false }).allowed()
    }

    #[derive(Default)]
    pub(super) struct Backend {
        service: Option<UpdaterService>,
        /// Manual checks whose answer the reader is waiting for.
        asked: Vec<Ticket>,
        installs: Vec<Ticket>,
    }

    impl Backend {
        pub(super) fn running(&self) -> bool {
            self.service.is_some()
        }

        pub(super) fn start(&mut self, waker: rune::Waker) -> bool {
            let config = config();
            if config.validate().is_err() {
                return false;
            }
            let make_config = config.clone();
            // The service's worker builds the platform off the UI thread: it reads the bundle
            // and sweeps old stages.
            let make: rune_update::service::MakePlatform = Box::new(move || platform(make_config));
            self.service = Some(UpdaterService::start(&config, make, None, None, None, Some(waker)));
            true
        }

        pub(super) fn follow(&mut self, prefs: &Prefs) {
            if let Some(svc) = &mut self.service {
                svc.set_auto_check_enabled(prefs.check_updates);
                svc.set_install_on_quit(prefs.install_on_quit);
            }
        }

        pub(super) fn check(&mut self) {
            if let Some(svc) = &mut self.service {
                self.asked.push(svc.check());
            }
        }

        pub(super) fn install(&mut self) {
            if let Some(svc) = &mut self.service {
                self.installs.push(svc.install());
            }
        }

        pub(super) fn focused(&mut self, focused: bool) {
            if let Some(svc) = &mut self.service {
                svc.set_app_focused(focused);
            }
        }

        pub(super) fn quitting(&mut self) {
            if let Some(svc) = &mut self.service {
                for t in self.asked.drain(..).chain(self.installs.drain(..)) {
                    svc.forget(t);
                }
                svc.quitting();
            }
        }

        pub(super) fn poll(&mut self) -> Option<Polled> {
            let svc = self.service.as_mut()?;
            svc.poll();
            // Eosin keeps no unsaved work, so the quit an install asks for is always fine.
            if let Some(attempt) = svc.pending_quit_consent() {
                svc.approve_quit(attempt);
                svc.poll();
            }
            let mut notice = None;
            let mut cancel_quit = false;
            let mut waiting = Vec::with_capacity(self.asked.len());
            for t in self.asked.drain(..) {
                match svc.take_answer(t) {
                    Some(Answer::Checked(view)) => notice = checked(&view, &svc.snapshot().version),
                    Some(Answer::Installed(_)) => {}
                    None => waiting.push(t),
                }
            }
            self.asked = waiting;
            let mut waiting = Vec::with_capacity(self.installs.len());
            for t in self.installs.drain(..) {
                match svc.take_answer(t) {
                    Some(Answer::Installed(Err(why))) => {
                        cancel_quit = true;
                        if why != "Update cancelled" {
                            notice = Some(format!("Couldn't install the update: {why}"));
                        }
                    }
                    Some(_) => {}
                    None => waiting.push(t),
                }
            }
            self.installs = waiting;
            if let Some(why) = svc.take_apply_error() {
                notice = Some(format!("The last update didn't install: {why}"));
            }
            let snap = svc.snapshot();
            let status = match &snap.state {
                View::Checking => Status::Checking,
                View::Downloading(v) => Status::Downloading { version: v.clone(), fraction: snap.progress.and_then(|p| p.fraction()) },
                View::Ready(v) => Status::Ready(v.clone()),
                View::DownloadRequired(v) => Status::Download(v.clone()),
                View::Installing(v) => Status::Installing(v.clone()),
                // Failures are said once, as notices; the chip goes away.
                View::Starting | View::Disabled | View::Idle | View::UpToDate | View::Installed(_) | View::Error(_) => Status::Idle,
            };
            let quit = svc.take_handoff_quit();
            Some(Polled { status, notice, quit, cancel_quit })
        }
    }

    /// Debug builds only, to test an update end to end: `WSI_UPDATE_FEED` is a loopback web
    /// base standing in for `https://github.com`, `WSI_UPDATE_DIR` the updater's own folder (so
    /// a test's release sequence never reaches the real one's). Release builds ignore both.
    fn test_env(name: &str) -> Option<String> {
        if !cfg!(debug_assertions) {
            return None;
        }
        std::env::var(name).ok().filter(|v| !v.trim().is_empty())
    }

    /// The answer to "Check for Updates…".
    fn checked(view: &View, current: &str) -> Option<String> {
        match view {
            View::UpToDate | View::Idle => Some(format!("Eosin {current} is the latest version.")),
            View::Error(why) => Some(format!("Couldn't check for updates: {why}")),
            View::Disabled => Some("Updates are off in this copy of Eosin.".into()),
            _ => None,
        }
    }

    fn config() -> UpdaterConfig {
        let mut c = UpdaterConfig::new(crate::NAME, env!("CARGO_PKG_VERSION"))
            .with_channels(BuildChannel::Stable, "stable")
            .with_trust(TrustPolicy {
                ed25519_public_keys: vec![RELEASE_KEY],
                signature_mode: SignatureMode::Required,
                enforce_monotonic_sequence: true,
                // Not notarized yet: the manifest's signature is the trust.
                mac_team: MacTeamPolicy::Disabled,
                ..TrustPolicy::default()
            });
        c.bundle_id = crate::BUNDLE_ID.to_owned();
        if let Some(dir) = test_env("WSI_UPDATE_DIR") {
            c = c.with_updates_dir(dir);
        }
        c.initial_delay = FIRST_CHECK;
        c.check_interval = EVERY;
        c.install_on_quit = true;
        c.gui_exe_names = vec![GUI_EXE.to_owned()];
        c.excluded_sibling_binaries = vec![CLI_EXE.to_owned()];
        c
    }

    /// The updater for this bundle, or none: not inside a `.app`, another app's bundle, or a
    /// developer install whose bundle version isn't this binary's (it would "update" to the
    /// release it was built from).
    fn platform(config: UpdaterConfig) -> Option<Arc<dyn Platform>> {
        let exe = std::env::current_exe().ok()?;
        let updates = config.updates_dir.clone().unwrap_or_else(|| rune_update::macos::receipt::default_updates_dir(&config.bundle_id));
        let store = Arc::new(FileUpdateStore::new(updates.join("updater-store.json")));
        let mut feed = GitHubReleasesFeed::latest_download(OWNER, REPO);
        if let Some(base) = test_env("WSI_UPDATE_FEED") {
            feed = feed.with_web_base(base);
        }
        let feed = Arc::new(feed);
        let transport = Arc::new(UreqTransport::new().with_timeout(config.effective_manifest_timeout()));
        let engine = Arc::new(UpdateEngine::new(config.clone(), feed, transport, store));
        let mac = MacUpdateConfig { require_gatekeeper: Some(false), ..MacUpdateConfig::default() };
        let p = MacPlatform::with_engine(&exe, config.clone(), mac, engine, Arc::new(DefaultHooks))?;
        (p.bundle().version == config.current_version).then(|| Arc::new(p) as Arc<dyn Platform>)
    }
}

/// No updater off macOS yet: there's no release to update to.
#[cfg(not(target_os = "macos"))]
mod backend {
    use super::{Polled, Prefs};

    pub(super) fn policy_allows() -> bool {
        false
    }

    #[derive(Default)]
    pub(super) struct Backend;

    impl Backend {
        pub(super) fn running(&self) -> bool {
            false
        }
        pub(super) fn start(&mut self, _waker: rune::Waker) -> bool {
            false
        }
        pub(super) fn follow(&mut self, _: &Prefs) {}
        pub(super) fn check(&mut self) {}
        pub(super) fn install(&mut self) {}
        pub(super) fn focused(&mut self, _: bool) {}
        pub(super) fn quitting(&mut self) {}
        pub(super) fn poll(&mut self) -> Option<Polled> {
            None
        }
    }
}

/// Before the window: a process the updater started to swap bundles (`--apply-update`) does
/// that and exits, and an update's readiness handshake begins.
pub fn intercept() {
    #[cfg(target_os = "macos")]
    rune_update::macos::run_if_asked(|| None);
    rune::handoff::Handoff::new().init();
}

/// After the first frame: tells a waiting update supervisor the new version is up.
pub fn first_frame() {
    rune::handoff::signal_ready();
}
