//! Runs mjml plugin components listed in a `.mjmlconfig`, in the user's Node, Bun or Deno, for
//! mjmx.
//!
//! [`HostHandle::start`] spawns the runtime with the embedded host script, which loads
//! the config's packages and reports their tags. The handle is a
//! [`ComponentLookup`]: pass it to `mjmx::render_with_components_diagnostics` and each
//! plugin tag renders through one round trip to the host. See `docs/plugins.md` for what
//! works today.

mod error;
mod plugin;
mod process;
mod protocol;
mod runtime;
mod slot;
mod tags;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mjmx_codegen::{ComponentLookup, CustomComponent, HeadPluginError, HostNode, PluginGlobals};
use mjmx_syntax::MjmlTag;
use serde_json::json;

pub use error::HostError;
pub use runtime::{JsRuntime, resolve_runtime, runtime_from_env};
pub use slot::{HostSlot, Restart};
pub use tags::PluginTags;

use mjmx_diagnostics::Diagnostic;
use plugin::PluginComponent;
use protocol::Session;

/// mjml's config file name, looked up in a directory.
pub const CONFIG_FILE: &str = ".mjmlconfig";
/// The default per request timeout.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
/// Names the JavaScript runtime binary the host runs, in place of a `PATH` lookup; read by
/// every front end (CLI, language server) so they all start the same runtime.
pub const JS_RUNTIME_ENV: &str = "MJMX_JS_RUNTIME";
/// The host's exit status when the config's preprocessors are not functions.
const EXIT_INVALID_PREPROCESSORS: i32 = 3;
/// The body tags mjmx renders, which the host maps to classes that call back into mjmx.
const BUILTINS: [&str; 23] = [
    "mj-body",
    "mj-section",
    "mj-column",
    "mj-group",
    "mj-wrapper",
    "mj-text",
    "mj-button",
    "mj-image",
    "mj-divider",
    "mj-spacer",
    "mj-raw",
    "mj-table",
    "mj-social",
    "mj-social-element",
    "mj-navbar",
    "mj-navbar-link",
    "mj-hero",
    "mj-carousel",
    "mj-carousel-image",
    "mj-accordion",
    "mj-accordion-element",
    "mj-accordion-title",
    "mj-accordion-text",
];

/// How to start a plugin host.
#[derive(Debug, Clone)]
pub struct HostConfig {
    /// The config file (`.mjmlconfig`, or a `.mjmlconfig.js` named explicitly).
    pub config: PathBuf,
    /// The runtime binary to run; `None` means `js_runtime`'s binary on `PATH`.
    pub runtime: Option<PathBuf>,
    /// Which runtime it is, which decides how it is started.
    pub js_runtime: JsRuntime,
    /// How long to wait for `hello` and for each reply.
    pub timeout: Duration,
    /// Whether the config's preprocessors run. mjml runs them only for a config it
    /// was given (`mjmlConfigPath`), never for one it found in the current directory.
    pub run_preprocessors: bool,
    /// Keep the host from printing its note that preprocessors were skipped: for
    /// commands such as `fmt` that never run them, the note would be wrong.
    pub quiet: bool,
}

impl HostConfig {
    /// A config for `config` with Node on `PATH`, the default timeout, and
    /// preprocessors on (an explicitly named config, mjml's `mjmlConfigPath`).
    #[must_use]
    pub fn new(config: impl Into<PathBuf>) -> Self {
        Self {
            config: config.into(),
            runtime: None,
            js_runtime: JsRuntime::Node,
            timeout: DEFAULT_TIMEOUT,
            run_preprocessors: true,
            quiet: false,
        }
    }
}

/// A running plugin host and the plugin tags it serves.
pub struct HostHandle {
    components: Vec<PluginComponent>,
    /// Head plugin tags (mjml `HeadComponent`s), with whether each is an ending tag.
    head: Vec<(String, bool)>,
    /// How many preprocessors run; 0 when there are none or they are off.
    preprocessors: usize,
    session: Arc<Mutex<Session>>,
}

/// A preprocessor failure: the plugin's own message (not `plugin error:`) with the
/// stack's first lines as help, or the host failure.
fn preprocess_error(err: &HostError) -> Diagnostic {
    match err {
        HostError::Plugin { message, .. } => {
            let diag = Diagnostic::error(format!("preprocessor: {message}"));
            match plugin::stack_help(err) {
                Some(help) => diag.with_help(help),
                None => diag,
            }
        }
        other => Diagnostic::error(format!("preprocessor: {other}")),
    }
}

/// A host failure in a head run, labelled by codegen on the failing head node.
fn head_error(nodes: &[HostNode<'_>], err: &HostError) -> HeadPluginError {
    let index = match err {
        HostError::Plugin { node, .. } => node.filter(|i| *i < nodes.len()),
        _ => None,
    };
    let tag = index.map_or("mj-head", |i| nodes[i].tag);
    HeadPluginError {
        index,
        diagnostic: plugin::host_diagnostic(tag, err),
    }
}

impl fmt::Debug for HostHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostHandle")
            .field("tags", &self.names())
            .finish()
    }
}

/// Why a tag from `hello` cannot be served, if it cannot.
fn refusal(name: &str, raw: bool) -> Option<String> {
    if MjmlTag::from_str(name).is_some() {
        return Some(format!(
            "plugin tag <{name}> overrides a builtin, which is not supported"
        ));
    }
    raw.then(|| {
        format!("plugin tag <{name}> is a raw element; raw element plugins are not supported")
    })
}

impl HostHandle {
    /// Start the runtime and read `hello`.
    ///
    /// `Ok(None)` when the config loads no packages: the host is shut down and the
    /// caller renders without one.
    ///
    /// # Errors
    ///
    /// A missing config or runtime, a host that fails to start or speak the protocol,
    /// an unsupported `mjml-core`, or a plugin mjmx refuses to run.
    pub fn start(config: &HostConfig) -> Result<Option<Self>, HostError> {
        if !config.config.is_file() {
            return Err(HostError::ConfigNotFound(config.config.clone()));
        }
        let options = json!({
            "runPreprocessors": config.run_preprocessors,
            "quiet": config.quiet,
        })
        .to_string();
        let (child, stdin, lines) = process::spawn(
            config.js_runtime,
            config.runtime.as_deref(),
            &config.config,
            &options,
        )?;
        let mut session =
            Session::from_parts(Box::new(stdin), lines, config.timeout).with_child(child);
        let hello = session.read_hello().map_err(|err| match err {
            HostError::Exited(Some(EXIT_INVALID_PREPROCESSORS)) => {
                HostError::InvalidPreprocessors(config.config.clone())
            }
            other => other,
        })?;
        let preprocessors = if config.run_preprocessors {
            hello.preprocessor_count
        } else {
            0
        };
        if hello.package_count == 0 && preprocessors == 0 {
            session.shutdown();
            return Ok(None);
        }
        for tag in &hello.tags {
            if let Some(reason) = refusal(&tag.name, tag.raw_element) {
                return Err(HostError::Refused(reason));
            }
        }

        let session = Mutex::new(session);
        protocol::request(
            &session,
            "init",
            json!({ "builtins": BUILTINS }),
            &mut |target, _| {
                Err(Diagnostic::error(format!(
                    "renderNode {target:?} during init"
                )))
            },
        )?;

        let session = Arc::new(session);
        let components = hello
            .tags
            .iter()
            .filter(|tag| tag.kind == "body")
            .map(|tag| PluginComponent::new(tag, Arc::clone(&session)))
            .collect();
        let head = hello
            .tags
            .iter()
            .filter(|tag| tag.kind == "head")
            .map(|tag| (tag.name.clone(), tag.ending_tag))
            .collect();
        Ok(Some(Self {
            components,
            head,
            preprocessors,
            session,
        }))
    }

    /// The host's tag lists, kept after the host is gone (the language server lints
    /// and formats with them and never renders).
    #[must_use]
    pub fn tags(&self) -> PluginTags {
        let owned = |tags: Vec<&str>| tags.into_iter().map(str::to_string).collect();
        PluginTags {
            body: owned(self.names()),
            head: owned(self.head_tags()),
            ending: owned(self.ending_tags()),
        }
    }

    /// Whether the host is gone for good: a timeout or crash ends the session, and
    /// every later render fails until a new host starts.
    #[must_use]
    pub fn is_dead(&self) -> bool {
        self.session
            .lock()
            .map_or(true, |session| session.is_dead())
    }

    /// The `.mjmlconfig` in `dir`, mjml's directory rule. A `.mjmlconfig.js` loads only
    /// when named explicitly.
    #[must_use]
    pub fn discover(dir: &Path) -> Option<PathBuf> {
        let path = dir.join(CONFIG_FILE);
        path.is_file().then_some(path)
    }
}

impl ComponentLookup for HostHandle {
    fn get(&self, tag: &str) -> Option<&dyn CustomComponent> {
        self.components
            .iter()
            .find(|component| component.name() == tag)
            .map(|component| component as &dyn CustomComponent)
    }

    fn names(&self) -> Vec<&str> {
        self.components.iter().map(PluginComponent::name).collect()
    }

    fn ending_tags(&self) -> Vec<&str> {
        let body = self
            .components
            .iter()
            .filter(|component| component.is_ending())
            .map(PluginComponent::name);
        let head = self
            .head
            .iter()
            .filter(|(_, ending)| *ending)
            .map(|(name, _)| name.as_str());
        body.chain(head).collect()
    }

    fn preprocess(&self, source: &str) -> Option<Result<String, Diagnostic>> {
        if self.preprocessors == 0 {
            return None;
        }
        let reply = protocol::request(
            &self.session,
            "preprocess",
            json!({ "source": source }),
            &mut |target, _| {
                Err(Diagnostic::error(format!(
                    "renderNode {target:?} during preprocessing"
                )))
            },
        );
        Some(match reply {
            Ok(value) => value
                .get("source")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| {
                    preprocess_error(&HostError::Protocol(format!(
                        "preprocess reply without source: {value}"
                    )))
                }),
            Err(err) => Err(preprocess_error(&err)),
        })
    }

    fn head_tags(&self) -> Vec<&str> {
        self.head.iter().map(|(name, _)| name.as_str()).collect()
    }

    fn run_head_plugins(
        &self,
        nodes: &[HostNode<'_>],
        globals: &PluginGlobals<'_>,
    ) -> Result<(), HeadPluginError> {
        let request = json!({
            "nodes": nodes.iter().map(plugin::node_json).collect::<Vec<_>>(),
            "globalData": {
                "breakpoint": format!("{}px", globals.breakpoint),
                "classes": protocol::classes_json(globals.classes),
            },
        });
        let reply = protocol::request(&self.session, "head", request, &mut |target, _| {
            Err(Diagnostic::error(format!(
                "renderNode {target:?} during the head"
            )))
        })
        .map_err(|err| head_error(nodes, &err))?;
        if reply.as_object().is_some_and(serde_json::Map::is_empty) {
            return Ok(());
        }
        Err(head_error(
            nodes,
            &HostError::Protocol(format!("unexpected head reply: {reply}")),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_are_exactly_the_body_tags() {
        for name in BUILTINS {
            let tag = MjmlTag::from_str(name).expect(name);
            assert!(tag.is_body_element(), "{name}");
        }
        let mut sorted = BUILTINS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), BUILTINS.len());
    }

    use std::io::{self, Write};
    use std::sync::mpsc::{Sender, channel};

    use mjmx_codegen::ClassMap;
    use mjmx_semantic::SplitAttrs;
    use serde_json::Value;

    const TIMEOUT: Duration = Duration::from_millis(200);

    /// The requests a handle wrote, readable after the session took the writer.
    #[derive(Clone, Default)]
    struct Written(Arc<Mutex<Vec<u8>>>);

    impl Write for Written {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("written").extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Written {
        fn first(&self) -> Value {
            let bytes = self.0.lock().expect("written").clone();
            let text = String::from_utf8(bytes).expect("utf8");
            serde_json::from_str(text.lines().next().expect("a request")).expect("json")
        }
    }

    /// A handle with two head tags over an in memory session.
    fn in_memory() -> (HostHandle, Sender<io::Result<String>>, Written) {
        in_memory_with(0)
    }

    /// [`in_memory`] running `preprocessors` preprocessors.
    fn in_memory_with(preprocessors: usize) -> (HostHandle, Sender<io::Result<String>>, Written) {
        let (tx, rx) = channel();
        let written = Written::default();
        let session = Session::from_parts(Box::new(written.clone()), rx, TIMEOUT);
        let handle = HostHandle {
            components: Vec::new(),
            head: vec![("mj-a".into(), false), ("mj-b".into(), true)],
            preprocessors,
            session: Arc::new(Mutex::new(session)),
        };
        (handle, tx, written)
    }

    #[test]
    fn no_preprocessors_sends_no_request() {
        let (handle, _tx, written) = in_memory();
        assert!(handle.preprocess("x").is_none());
        assert!(written.0.lock().expect("written").is_empty());
    }

    #[test]
    fn preprocess_round_trip() {
        let (handle, tx, written) = in_memory_with(2);
        send(&tx, r#"{"re":1,"ok":{"source":"after"}}"#);
        let text = handle.preprocess("before").expect("runs").expect("ok");
        assert_eq!(text, "after");
        let request = written.first();
        assert_eq!(request["kind"], "preprocess");
        assert_eq!(request["source"], "before");
    }

    #[test]
    fn preprocess_failures_are_preprocessor_errors() {
        let (handle, tx, _) = in_memory_with(1);
        send(
            &tx,
            r#"{"re":1,"err":{"message":"boom","stack":"Error: boom\n at pre"}}"#,
        );
        let err = handle.preprocess("x").expect("runs").expect_err("boom");
        assert_eq!(err.message, "preprocessor: boom");
        assert!(err.help.expect("stack").contains("at pre"));

        let (handle, tx, _) = in_memory_with(1);
        send(&tx, r#"{"re":1,"ok":{}}"#);
        let err = handle
            .preprocess("x")
            .expect("runs")
            .expect_err("no source");
        assert!(err.message.starts_with("preprocessor: "), "{}", err.message);

        let (handle, _tx, _) = in_memory_with(1);
        let err = handle.preprocess("x").expect("runs").expect_err("timeout");
        assert!(err.message.starts_with("preprocessor: "), "{}", err.message);

        let (handle, tx, _) = in_memory_with(1);
        drop(tx);
        let err = handle.preprocess("x").expect("runs").expect_err("exited");
        assert!(err.message.starts_with("preprocessor: "), "{}", err.message);
    }

    fn node(tag: &str) -> HostNode<'_> {
        HostNode {
            id: -1,
            tag,
            attrs: SplitAttrs::default(),
            content: String::new(),
            children: Vec::new(),
        }
    }

    fn run(handle: &HostHandle) -> Result<(), HeadPluginError> {
        let classes = ClassMap::new();
        let globals = PluginGlobals {
            breakpoint: 480,
            classes: &classes,
        };
        handle.run_head_plugins(&[node("mj-a"), node("mj-b")], &globals)
    }

    fn send(tx: &Sender<io::Result<String>>, line: &str) {
        tx.send(Ok(line.to_string())).expect("send");
    }

    #[test]
    fn head_tags_and_ending_tags_include_head_plugins() {
        let (handle, _, _) = in_memory();
        assert_eq!(handle.head_tags(), ["mj-a", "mj-b"]);
        assert_eq!(handle.ending_tags(), ["mj-b"]);
        assert!(handle.names().is_empty());
    }

    #[test]
    fn head_request_sends_nodes_and_globals() {
        let (handle, tx, written) = in_memory();
        send(&tx, r#"{"re":1,"ok":{}}"#);
        run(&handle).expect("ok");
        let request = written.first();
        assert_eq!(request["kind"], "head");
        assert_eq!(request["globalData"]["breakpoint"], "480px");
        assert_eq!(request["nodes"][1]["tagName"], "mj-b");
    }

    #[test]
    fn head_error_names_the_failing_node() {
        let (handle, tx, _) = in_memory();
        send(&tx, r#"{"re":1,"err":{"message":"boom","index":1}}"#);
        let err = run(&handle).expect_err("boom");
        assert_eq!(err.index, Some(1));
        assert!(
            err.diagnostic.message.starts_with("<mj-b>: "),
            "{:?}",
            err.diagnostic
        );
    }

    #[test]
    fn head_failures_without_a_node() {
        let (handle, tx, _) = in_memory();
        send(&tx, r#"{"re":1,"ok":{"x":1}}"#);
        assert_eq!(run(&handle).expect_err("bad ok").index, None);

        let (handle, tx, _) = in_memory();
        send(&tx, r#"{"re":1,"err":{"message":"boom","index":9}}"#);
        assert_eq!(run(&handle).expect_err("bad index").index, None);

        let (handle, _tx, _) = in_memory();
        assert_eq!(run(&handle).expect_err("timeout").index, None);

        let (handle, tx, _) = in_memory();
        drop(tx);
        assert_eq!(run(&handle).expect_err("exited").index, None);
    }

    #[test]
    fn render_node_during_the_head_is_refused() {
        let (handle, tx, written) = in_memory();
        send(
            &tx,
            r#"{"id":1,"kind":"renderNode","node":0,"context":{"containerWidth":"1px"}}"#,
        );
        send(&tx, r#"{"re":1,"ok":{}}"#);
        run(&handle).expect("ok");
        let bytes = written.0.lock().expect("written").clone();
        let text = String::from_utf8(bytes).expect("utf8");
        let refusal: Value =
            serde_json::from_str(text.lines().nth(1).expect("reply")).expect("json");
        assert!(
            refusal["err"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("during the head")),
            "{refusal}"
        );
    }
}
