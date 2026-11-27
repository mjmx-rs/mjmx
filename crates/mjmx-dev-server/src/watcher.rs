//! Filesystem watcher that drives hot-reload.
//!
//! `notify` delivers change events on a synchronous callback, so the watch loop runs
//! on a dedicated OS thread rather than a tokio task. It watches the target file
//! *and* its parent directory (non-recursively) so that same-directory
//! `<mj-include>` partials — and atomic saves, which replace the file's inode — are
//! still observed.
//!
//! # Why rebuilds must not feed themselves
//!
//! Every rebuild re-reads the file via [`mjmx::render_file`], and so does every
//! `/preview` request. If any of that read activity is mistaken for a change, the
//! watcher retriggers itself and rebuilds forever at one per debounce window. Three
//! independent layers prevent that, in order of strictness:
//!
//! 1. **Event kind** ([`is_content_kind`]) — only real content mutations count:
//!    `Modify(Data)`, `Modify(Name)` (editors rename a temp file into place),
//!    `Create` and `Remove`. `Access`, `Modify(Metadata)` (atime/mtime touches) and
//!    the catch-all `EventKind::Any` are rejected; the inotify backend reports plenty
//!    of read-side and bookkeeping activity through those.
//! 2. **Path** ([`is_watched_path`]) — only the target file and sibling `.mjml`
//!    files; editor scratch files (`.foo.swp`, `foo~`, vim's `4913` probe, dotfiles)
//!    and `sed -i`'s unsuffixed temp files are ignored.
//! 3. **Build output** ([`ContentGuard`]) — the decisive one. Each candidate event
//!    renders once and hashes the *result*; the browser is only told to reload when
//!    that result differs from the last one shown. This makes the loop impossible
//!    regardless of which events a platform's backend emits, so it is kept even
//!    though layer 1 alone appears sufficient. Fingerprinting the render output
//!    rather than the entry file's bytes is what lets an edit to an
//!    `<mj-include>` partial reload the browser: the entry file is untouched, but
//!    the rendered HTML changes.
//!
//! Bursts are debounced: after the first event the channel is drained until it stays
//! quiet for [`DEBOUNCE`], then the burst is processed at most once.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mjmx::{RenderOptions, Severity};
use mjmx_plugin_host::{HostSlot, Restart};
use notify::event::ModifyKind;
use notify::{Event, EventKind, RecursiveMode, Watcher};
use tokio::sync::broadcast;

/// How long the file must stay quiet before a burst of events is treated as done.
const DEBOUNCE: Duration = Duration::from_millis(150);

/// What a file event means for the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    None,
    Input,
    Config,
}

impl Change {
    /// The stronger of two changes: a config change also rebuilds the input.
    fn max_with(self, other: Self) -> Self {
        match (self, other) {
            (Self::Config, _) | (_, Self::Config) => Self::Config,
            (Self::Input, _) | (_, Self::Input) => Self::Input,
            _ => Self::None,
        }
    }
}

/// Spawn the watcher on a dedicated OS thread.
///
/// The thread owns the `notify` watcher for its whole lifetime and publishes reload
/// notifications on `reload_tx`. It exits (logging any setup error) if the watcher
/// cannot be created; a failed watch never brings the server down. `host` is the
/// session's plugin host, restarted here when the config changes or the host died.
pub fn spawn(
    path: PathBuf,
    options: RenderOptions,
    reload_tx: broadcast::Sender<()>,
    host: Arc<Mutex<HostSlot>>,
) {
    std::thread::spawn(move || {
        if let Err(err) = watch_loop(&path, &options, &reload_tx, &host) {
            eprintln!("mjmx dev: watcher error: {err}");
        }
    });
}

/// Watch `path`'s directory, ignoring a path with none.
fn arm_dir(watcher: &mut impl Watcher, path: &Path) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = watcher.watch(parent, RecursiveMode::NonRecursive);
        }
    }
}

/// The blocking watch loop; returns on watcher setup failure or channel disconnect.
fn watch_loop(
    path: &Path,
    options: &RenderOptions,
    reload_tx: &broadcast::Sender<()>,
    host: &Mutex<HostSlot>,
) -> notify::Result<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |res| {
        // If the receiver is gone the loop has ended; dropping the event is fine.
        let _ = tx.send(res);
    })?;

    arm_file_watch(&mut watcher, path);
    // Also watch the parent directory: sibling `<mj-include>` partials live there,
    // and atomic saves land as a rename into the directory rather than a write to
    // the file we are watching.
    arm_dir(&mut watcher, path);
    let config = lock_config(host);
    if let Some(config) = &config {
        arm_dir(&mut watcher, config);
    }

    // What the browser already shows at startup is the baseline: the first reload
    // only happens once a build produces something different.
    let mut guard = ContentGuard {
        last: Some(build(path, options, host, Restart::IfNeeded).fingerprint),
    };

    while let Ok(first) = rx.recv() {
        let mut change = classify(&first, path, config.as_deref());
        while let Ok(event) = rx.recv_timeout(DEBOUNCE) {
            change = change.max_with(classify(&event, path, config.as_deref()));
        }
        if change == Change::None {
            continue;
        }

        // An atomic save replaces the inode, leaving our file watch pointed at a
        // deleted one; re-arm so direct writes keep being seen.
        arm_file_watch(&mut watcher, path);

        // The decisive check: rebuild, and stay silent unless the result actually
        // differs, so read-triggered or bookkeeping events cannot sustain a loop.
        let restart = if change == Change::Config {
            Restart::Now
        } else {
            Restart::IfNeeded
        };
        let build = build(path, options, host, restart);
        if !guard.accept(Some(build.fingerprint)) {
            continue;
        }

        println!("mjmx dev: {}", build.status);
        // A dropped notification only matters if there are no receivers (no browser
        // connected), in which case there is nothing to reload.
        let _ = reload_tx.send(());
    }

    Ok(())
}

/// (Re-)watch the target file, ignoring errors from a stale or absent watch.
fn arm_file_watch(watcher: &mut impl Watcher, path: &Path) {
    let _ = watcher.unwatch(path);
    let _ = watcher.watch(path, RecursiveMode::NonRecursive);
}

/// Remembers the last build's result so an unchanged result never reloads twice.
///
/// This is the layer that makes a self-feeding rebuild loop impossible: no matter how
/// many events a backend emits for reads, metadata or its own bookkeeping, a reload
/// only happens when the build output actually changes.
struct ContentGuard {
    /// Fingerprint of the last accepted build.
    last: Option<u64>,
}

impl ContentGuard {
    /// The comparison core, split out so it can be tested without touching the disk.
    fn accept(&mut self, fingerprint: Option<u64>) -> bool {
        if fingerprint == self.last {
            return false;
        }
        self.last = fingerprint;
        true
    }
}

/// The outcome of one rebuild: what to log, and a fingerprint of what it produced.
struct Build {
    /// Hash of the rendered HTML, or of the diagnostics when the render failed.
    fingerprint: u64,
    /// The human-readable status line for this build.
    status: String,
}

/// Render the file, returning a status line and a fingerprint of the result.
///
/// The fingerprint covers the *rendered output*, so it changes when any input does —
/// including an `<mj-include>` partial that leaves the entry file untouched. Failed
/// builds are fingerprinted over their diagnostics (with a different domain tag), so
/// ok→error and error→different-error both reload, while the same error twice does
/// not. A host start failure is one error diagnostic, so it reloads the same way.
fn build(path: &Path, options: &RenderOptions, host: &Mutex<HostSlot>, restart: Restart) -> Build {
    match crate::page::render_in_slot(path, options, host, restart) {
        Ok(html) => Build {
            fingerprint: fingerprint(b"ok", html.as_bytes()),
            status: "rebuilt ok".to_string(),
        },
        Err(diagnostics) => {
            let errors = diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count();
            let mut text = String::new();
            for diagnostic in &diagnostics {
                text.push_str(&diagnostic.to_string());
                text.push('\n');
            }
            Build {
                fingerprint: fingerprint(b"err", text.as_bytes()),
                status: format!("rebuild failed ({errors} error(s))"),
            }
        }
    }
}

/// Hash `bytes` within a `domain`, so a success and a failure never collide.
fn fingerprint(domain: &[u8], bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    domain.hash(&mut hasher);
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// The slot's config path, read once: it never changes for a session.
fn lock_config(host: &Mutex<HostSlot>) -> Option<PathBuf> {
    let slot = host
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    slot.config_path().map(Path::to_path_buf)
}

/// Whether `path` names `canonical`. The file may be gone (a rename), so its directory
/// is canonicalized and its name compared, which also matches macOS's `/private` paths.
fn same_file(path: &Path, canonical: &Path) -> bool {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    dir.canonicalize()
        .is_ok_and(|dir| dir.join(name) == canonical)
}

/// What an event means: the plugin config changed (compared by canonical path, before
/// the dotfile filter that would drop `.mjmlconfig`), the file or a partial changed,
/// or nothing to act on.
fn classify(event: &notify::Result<Event>, target: &Path, config: Option<&Path>) -> Change {
    let Ok(inner) = event else {
        return Change::None;
    };
    if !is_content_kind(inner.kind) {
        return Change::None;
    }
    if let Some(config) = config {
        if inner.paths.iter().any(|path| same_file(path, config)) {
            return Change::Config;
        }
    }
    if is_change_event(event, target) {
        Change::Input
    } else {
        Change::None
    }
}

/// Whether an event is a candidate change: right kind *and* a path we care about.
fn is_change_event(event: &notify::Result<Event>, target: &Path) -> bool {
    let Ok(event) = event else {
        return false;
    };
    is_content_kind(event.kind) && event.paths.iter().any(|path| is_watched_path(path, target))
}

/// Whether an event kind represents a real content mutation.
///
/// Deliberately excludes `EventKind::Any`, `Access(..)`, `Modify(Metadata(..))` and
/// `Modify(Any)`: those cover reads and bookkeeping, which a rebuild's own file read
/// would otherwise regenerate forever.
fn is_content_kind(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_)
            | EventKind::Remove(_)
            | EventKind::Modify(ModifyKind::Data(_))
            | EventKind::Modify(ModifyKind::Name(_))
    )
}

/// Whether a path from an event should be acted on.
///
/// The target file itself, or any sibling `.mjml` (an `<mj-include>` partial).
/// Editor scratch files are rejected first so a save's temp churn stays quiet.
fn is_watched_path(path: &Path, target: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };

    // vim swapfiles (`.foo.swp`) and dotfiles, backup copies (`foo~`), and vim's
    // `4913` inotify probe file. `sed -i`'s `sedXXXXXX` temp file has no `.mjml`
    // extension and is rejected by the extension check below.
    if name.starts_with('.') || name.ends_with('~') || name == "4913" {
        return false;
    }

    if target.file_name().is_some_and(|target| target == name) {
        return true;
    }

    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mjml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{
        AccessKind, AccessMode, CreateKind, DataChange, MetadataKind, RemoveKind, RenameMode,
    };

    #[test]
    fn content_mutations_are_candidate_changes() {
        assert!(is_content_kind(EventKind::Modify(ModifyKind::Data(
            DataChange::Content
        ))));
        assert!(is_content_kind(EventKind::Modify(ModifyKind::Data(
            DataChange::Any
        ))));
        assert!(is_content_kind(EventKind::Modify(ModifyKind::Name(
            RenameMode::To
        ))));
        assert!(is_content_kind(EventKind::Create(CreateKind::File)));
        assert!(is_content_kind(EventKind::Remove(RemoveKind::File)));
    }

    /// Regression: reads, metadata touches and the catch-all `Any` must not count.
    /// Every rebuild and every `/preview` request reads the file, so accepting any of
    /// these lets the watcher feed itself in an endless rebuild loop.
    #[test]
    fn reads_metadata_and_any_are_not_changes() {
        assert!(!is_content_kind(EventKind::Any));
        assert!(!is_content_kind(EventKind::Other));
        assert!(!is_content_kind(EventKind::Access(AccessKind::Read)));
        assert!(!is_content_kind(EventKind::Access(AccessKind::Open(
            AccessMode::Read
        ))));
        assert!(!is_content_kind(EventKind::Access(AccessKind::Close(
            AccessMode::Read
        ))));
        assert!(!is_content_kind(EventKind::Modify(ModifyKind::Metadata(
            MetadataKind::Any
        ))));
        assert!(!is_content_kind(EventKind::Modify(ModifyKind::Metadata(
            MetadataKind::AccessTime
        ))));
        assert!(!is_content_kind(EventKind::Modify(ModifyKind::Any)));
    }

    fn no_host() -> Mutex<HostSlot> {
        Mutex::new(HostSlot::new(None))
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/slice.mjml")
    }

    /// Regression for the self-feeding loop: the same result twice must report
    /// "no change" the second time, so a rebuild's own read can never cause another.
    #[test]
    fn content_guard_rejects_repeated_identical_results() {
        let mut guard = ContentGuard { last: None };
        assert!(guard.accept(Some(7)), "first sighting is a change");
        assert!(!guard.accept(Some(7)), "identical result must not reload");
        assert!(!guard.accept(Some(7)), "and must stay quiet forever");
    }

    #[test]
    fn content_guard_accepts_real_edits() {
        let mut guard = ContentGuard { last: Some(1) };
        assert!(guard.accept(Some(2)));
        assert!(!guard.accept(Some(2)));
        assert!(guard.accept(Some(3)));
    }

    /// The end-to-end loop guarantee: rebuilding an untouched file over and over
    /// yields the same fingerprint, so a primed guard never reports a change. This
    /// is what stops a rebuild's own file read from triggering the next rebuild.
    #[test]
    fn repeated_builds_of_an_untouched_file_never_report_a_change() {
        let path = fixture();
        let options = RenderOptions::default();
        let host = no_host();
        let mut guard = ContentGuard {
            last: Some(build(&path, &options, &host, Restart::IfNeeded).fingerprint),
        };
        for _ in 0..5 {
            let build = build(&path, &options, &host, Restart::IfNeeded);
            assert!(!guard.accept(Some(build.fingerprint)));
        }
    }

    #[test]
    fn build_reports_status_and_distinguishes_success_from_failure() {
        let options = RenderOptions::default();
        let host = no_host();
        let ok = build(&fixture(), &options, &host, Restart::IfNeeded);
        assert_eq!(ok.status, "rebuilt ok");

        let missing = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/nope.mjml");
        let failed = build(&missing, &options, &host, Restart::IfNeeded);
        assert!(failed.status.starts_with("rebuild failed"));
        assert_ne!(ok.fingerprint, failed.fingerprint);
    }

    #[test]
    fn watches_target_and_sibling_mjml_partials() {
        let target = Path::new("/w/mail.mjml");
        assert!(is_watched_path(Path::new("/w/mail.mjml"), target));
        assert!(is_watched_path(Path::new("/w/header.mjml"), target));
        assert!(is_watched_path(Path::new("/w/Footer.MJML"), target));
    }

    #[test]
    fn ignores_editor_scratch_files_and_unrelated_paths() {
        let target = Path::new("/w/mail.mjml");
        assert!(!is_watched_path(Path::new("/w/.mail.mjml.swp"), target));
        assert!(!is_watched_path(Path::new("/w/mail.mjml~"), target));
        assert!(!is_watched_path(Path::new("/w/4913"), target));
        assert!(!is_watched_path(Path::new("/w/.hidden"), target));
        assert!(!is_watched_path(Path::new("/w/sedA1b2C3"), target));
        assert!(!is_watched_path(Path::new("/w/out.html"), target));
    }

    /// Kind and path must *both* match for an event to be a candidate.
    #[test]
    fn change_event_requires_both_kind_and_path() {
        let target = Path::new("/w/mail.mjml");
        let data = EventKind::Modify(ModifyKind::Data(DataChange::Content));

        let hit = Ok(Event::new(data).add_path(target.to_path_buf()));
        assert!(is_change_event(&hit, target));

        let wrong_path = Ok(Event::new(data).add_path(PathBuf::from("/w/out.html")));
        assert!(!is_change_event(&wrong_path, target));

        let wrong_kind =
            Ok(Event::new(EventKind::Access(AccessKind::Read)).add_path(target.to_path_buf()));
        assert!(!is_change_event(&wrong_kind, target));
    }
    #[test]
    fn config_events_outrank_input_events() {
        let dir = std::env::temp_dir().join(format!("mjmx-dev-classify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let config = dir.join(".mjmlconfig");
        std::fs::write(&config, "{}").expect("config");
        let config = config.canonicalize().expect("canonical");
        let target = dir.join("mail.mjml");
        let data = EventKind::Modify(ModifyKind::Data(DataChange::Content));

        let on_config = Ok(Event::new(data).add_path(dir.join(".mjmlconfig")));
        let on_input = Ok(Event::new(data).add_path(target.clone()));
        let read = Ok(Event::new(EventKind::Access(AccessKind::Read)).add_path(config.clone()));
        assert_eq!(classify(&on_config, &target, Some(&config)), Change::Config);
        assert_eq!(
            classify(&on_config, &target, None),
            Change::None,
            "a dotfile without plugins"
        );
        assert_eq!(classify(&on_input, &target, Some(&config)), Change::Input);
        assert_eq!(classify(&read, &target, Some(&config)), Change::None);
        assert_eq!(Change::Input.max_with(Change::Config), Change::Config);
        assert_eq!(Change::None.max_with(Change::Input), Change::Input);

        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_failed_host_start_fails_the_build() {
        let missing = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/plugins/_host/none/.mjmlconfig");
        let host = Mutex::new(HostSlot::new(Some(mjmx_plugin_host::HostConfig::new(
            missing,
        ))));
        let options = RenderOptions::default();
        let failed = build(&fixture(), &options, &host, Restart::IfNeeded);
        assert_eq!(failed.status, "rebuild failed (1 error(s))");
        let ok = build(&fixture(), &options, &no_host(), Restart::IfNeeded);
        assert_ne!(ok.fingerprint, failed.fingerprint);
    }
}
