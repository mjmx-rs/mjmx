//! The newline delimited JSON exchange with the host, independent of any process.
//!
//! Requests carry `id` and `kind`; replies carry `re` (the request's `id`) and either
//! `ok` or `err`. `hello` is the host's unsolicited first line. While mjmx waits for a
//! reply, the host may ask for a builtin child with `renderNode`; calls nest in both
//! directions and form one stack, so a reply always answers the innermost request.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::process::Child;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use mjmx_codegen::{ClassMap, NodeProps};
use mjmx_diagnostics::Diagnostic;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::HostError;

const SUPPORTED_MJML_CORE_MAJORS: [&str; 2] = ["4", "5"];
const SHUTDOWN_GRACE: Duration = Duration::from_secs(1);
const SHUTDOWN_POLL: Duration = Duration::from_millis(10);
const RENDER_NODE: &str = "renderNode";

/// One component class the host loaded.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TagInfo {
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) ending_tag: bool,
    pub(crate) raw_element: bool,
    #[serde(default)]
    pub(crate) default_attributes: BTreeMap<String, Value>,
}

/// The host's first line: what it loaded.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Hello {
    pub(crate) mjml_core: String,
    pub(crate) tags: Vec<TagInfo>,
    pub(crate) package_count: u32,
    #[serde(default)]
    pub(crate) preprocessor_count: usize,
}

/// The JSON for an mjml attribute map: a list of pairs becomes an object.
pub(crate) fn object<'s>(pairs: impl IntoIterator<Item = (&'s str, &'s str)>) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .map(|(name, value)| (name.to_string(), Value::String(value.to_string())))
            .collect(),
    )
}

/// mjml's `globalData.classes` as JSON: an object of class name to attribute object.
pub(crate) fn classes_json(classes: &ClassMap) -> Value {
    Value::Object(
        classes
            .iter()
            .map(|(name, attrs)| {
                let attrs = object(attrs.iter().map(|(k, v)| (k.as_str(), v.as_str())));
                (name.clone(), attrs)
            })
            .collect(),
    )
}

/// A connection to a host: where requests go and where its lines arrive.
pub(crate) struct Session {
    child: Option<Child>,
    writer: Box<dyn Write + Send>,
    lines: Receiver<io::Result<String>>,
    timeout: Duration,
    next_id: u64,
    dead: Option<HostError>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("next_id", &self.next_id)
            .field("dead", &self.dead.is_some())
            .finish_non_exhaustive()
    }
}

impl Session {
    /// A session over any writer and line channel; tests pass in memory ends.
    pub(crate) fn from_parts(
        writer: Box<dyn Write + Send>,
        lines: Receiver<io::Result<String>>,
        timeout: Duration,
    ) -> Self {
        Self {
            child: None,
            writer,
            lines,
            timeout,
            next_id: 1,
            dead: None,
        }
    }

    /// Attach the process this session talks to, so failures can kill and reap it.
    pub(crate) fn with_child(mut self, child: Child) -> Self {
        self.child = Some(child);
        self
    }

    /// Read and check the host's `hello`.
    pub(crate) fn read_hello(&mut self) -> Result<Hello, HostError> {
        let line = self.recv_line()?;
        let value: Value = serde_json::from_str(&line)
            .map_err(|err| self.fail(HostError::Protocol(format!("{err}: {line}"))))?;
        if value.get("kind").and_then(Value::as_str) != Some("hello") {
            return Err(self.fail(HostError::Protocol(format!("expected hello, got: {line}"))));
        }
        let hello: Hello = serde_json::from_value(value)
            .map_err(|err| self.fail(HostError::Protocol(format!("bad hello: {err}"))))?;
        let major = hello.mjml_core.split('.').next().unwrap_or_default();
        if !SUPPORTED_MJML_CORE_MAJORS.contains(&major) {
            return Err(self.fail(HostError::UnsupportedMjmlCore(hello.mjml_core.clone())));
        }
        Ok(hello)
    }

    /// The error a request on a dead session reports.
    fn check_alive(&self) -> Result<(), HostError> {
        match &self.dead {
            None => Ok(()),
            Some(HostError::Exited(code)) => Err(HostError::Exited(*code)),
            Some(_) => Err(HostError::Exited(None)),
        }
    }

    /// Write a request and return its id.
    fn send(&mut self, kind: &str, mut body: Value) -> Result<u64, HostError> {
        self.check_alive()?;
        let id = self.next_id;
        self.next_id += 1;
        if let Value::Object(map) = &mut body {
            map.insert("id".into(), json!(id));
            map.insert("kind".into(), json!(kind));
        }
        self.write_line(&body)?;
        Ok(id)
    }

    /// Parse a line, killing the session on bad JSON.
    fn parse(&mut self, line: &str) -> Result<Value, HostError> {
        serde_json::from_str(line)
            .map_err(|err| self.fail(HostError::Protocol(format!("{err}: {line}"))))
    }

    /// The payload of the reply to request `id`.
    fn finish(&mut self, id: u64, reply: &Value, line: &str) -> Result<Value, HostError> {
        if reply.get("re").and_then(Value::as_u64) != Some(id) {
            return Err(self.fail(HostError::Protocol(format!(
                "reply to request {id} expected, got: {line}"
            ))));
        }
        if let Some(err) = reply.get("err") {
            let field = |name: &str| err.get(name).and_then(Value::as_str).map(str::to_string);
            return Err(HostError::Plugin {
                message: field("message").unwrap_or_default(),
                stack: field("stack"),
                node: err
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|i| usize::try_from(i).ok()),
            });
        }
        reply
            .get("ok")
            .cloned()
            .ok_or_else(|| self.fail(HostError::Protocol(format!("reply without ok: {line}"))))
    }

    fn write_line(&mut self, value: &Value) -> Result<(), HostError> {
        let mut line = value.to_string();
        line.push('\n');
        let written = self
            .writer
            .write_all(line.as_bytes())
            .and_then(|()| self.writer.flush());
        written.map_err(|_| {
            let status = self.reap();
            self.fail(HostError::Exited(status))
        })
    }

    fn recv_line(&mut self) -> Result<String, HostError> {
        match self.lines.recv_timeout(self.timeout) {
            Ok(Ok(line)) => Ok(line),
            Ok(Err(err)) => Err(self.fail(HostError::Protocol(err.to_string()))),
            Err(RecvTimeoutError::Timeout) => Err(self.fail(HostError::Timeout)),
            Err(RecvTimeoutError::Disconnected) => {
                let status = self.reap();
                Err(self.fail(HostError::Exited(status)))
            }
        }
    }

    /// Wait for the exited child's status, when there is a child.
    fn reap(&mut self) -> Option<i32> {
        self.child
            .as_mut()
            .and_then(|child| child.wait().ok())
            .and_then(|status| status.code())
    }

    /// Mark the session dead and stop the process; later requests report `Exited`.
    fn fail(&mut self, err: HostError) -> HostError {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let code = match &err {
            HostError::Exited(code) => *code,
            _ => None,
        };
        self.dead = Some(HostError::Exited(code));
        err
    }

    /// Whether a failure ended the session; every later request reports `Exited`.
    pub(crate) fn is_dead(&self) -> bool {
        self.dead.is_some()
    }

    /// Ask the host to exit; give it a grace period, then kill it.
    pub(crate) fn shutdown(&mut self) {
        if self.dead.is_none() {
            let _ = self.write_line(&json!({ "id": 0, "kind": "shutdown" }));
        }
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            thread::sleep(SHUTDOWN_POLL);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn lock(session: &Mutex<Session>) -> Result<MutexGuard<'_, Session>, HostError> {
    session.lock().map_err(|_| HostError::Exited(None))
}

/// What a `renderNode` request asks mjmx to render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeRef<'s> {
    /// A child mjmx sent, by its `$id`, with the props `renderChildren` gave it.
    Id { id: i64, props: Option<NodeProps> },
    /// MJML text a plugin passed to `renderMJML`, and that plugin's tag.
    Mjml { tag: &'s str, mjml: &'s str },
}

/// A `renderNode` request's optional `props`: `Some(None)` when absent, `None` when
/// `nonRawSiblings` is not a whole number that fits `u32`.
fn node_props(message: &Value) -> Option<Option<NodeProps>> {
    let Some(props) = message.get("props") else {
        return Some(None);
    };
    let count = props.get("nonRawSiblings")?.as_u64()?;
    let non_raw_siblings = u32::try_from(count).ok()?;
    Some(Some(NodeProps { non_raw_siblings }))
}

/// A `renderNode` request's id, target and container width, if well formed: exactly
/// one of `node` and `mjml`, and `tagName` with `mjml`.
fn render_node_fields(message: &Value) -> Option<(u64, NodeRef<'_>, &str)> {
    let re = message.get("id")?.as_u64()?;
    let width = message.get("context")?.get("containerWidth")?.as_str()?;
    let target = match (message.get("node"), message.get("mjml")) {
        (Some(node), None) => NodeRef::Id {
            id: node.as_i64()?,
            props: node_props(message)?,
        },
        (None, Some(mjml)) => NodeRef::Mjml {
            tag: message.get("tagName")?.as_str()?,
            mjml: mjml.as_str()?,
        },
        _ => return None,
    };
    Some((re, target, width))
}

/// Send a request and wait for its `ok` payload, answering every `renderNode` the host
/// sends meanwhile with `on_node`.
///
/// The session is locked only to write or read one line, never while `on_node` runs, so
/// `on_node` may make a nested request on the same session.
pub(crate) fn request(
    session: &Mutex<Session>,
    kind: &str,
    body: Value,
    on_node: &mut dyn FnMut(NodeRef<'_>, &str) -> Result<String, Diagnostic>,
) -> Result<Value, HostError> {
    let id = lock(session)?.send(kind, body)?;
    loop {
        let (message, line) = {
            let mut guard = lock(session)?;
            let line = guard.recv_line()?;
            (guard.parse(&line)?, line)
        };
        if message.get("kind").and_then(Value::as_str) != Some(RENDER_NODE) {
            return lock(session)?.finish(id, &message, &line);
        }
        let Some((re, target, width)) = render_node_fields(&message) else {
            let mut guard = lock(session)?;
            return Err(guard.fail(HostError::Protocol(format!("bad renderNode: {line}"))));
        };
        let reply = match on_node(target, width) {
            Ok(html) => json!({ "re": re, "ok": { "html": html } }),
            Err(diag) => json!({ "re": re, "err": { "message": diag.message } }),
        };
        let mut guard = lock(session)?;
        guard.check_alive()?;
        guard.write_line(&reply)?;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex};

    use super::*;

    const TIMEOUT: Duration = Duration::from_millis(200);
    const HELLO: &str = r#"{"id":0,"kind":"hello","mjmlCore":"5.4.0","tags":[{"name":"mj-x","kind":"body","endingTag":true,"rawElement":false,"defaultAttributes":{"align":"center"}}],"dependencies":{},"packageCount":1,"preprocessorCount":0,"hasOptions":false}"#;

    /// A writer the test can read back after the session took ownership of it.
    #[derive(Clone, Default)]
    struct SharedBuf(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedBuf {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("buf").extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl SharedBuf {
        fn lines(&self) -> Vec<Value> {
            let bytes = self.0.lock().expect("buf").clone();
            String::from_utf8(bytes)
                .expect("utf8")
                .lines()
                .map(|line| serde_json::from_str(line).expect("json"))
                .collect()
        }
    }

    fn session() -> (Mutex<Session>, Sender<io::Result<String>>, SharedBuf) {
        let (tx, rx) = channel();
        let buf = SharedBuf::default();
        let session = Session::from_parts(Box::new(buf.clone()), rx, TIMEOUT);
        (Mutex::new(session), tx, buf)
    }

    fn no_node(target: NodeRef<'_>, _: &str) -> Result<String, Diagnostic> {
        panic!("unexpected renderNode {target:?}")
    }

    fn ask(session: &Mutex<Session>, body: Value) -> Result<Value, HostError> {
        request(session, "render", body, &mut no_node)
    }

    fn send(tx: &Sender<io::Result<String>>, line: &str) {
        tx.send(Ok(line.to_string())).expect("send");
    }

    #[test]
    fn hello_is_parsed() {
        let (session, tx, _) = session();
        send(&tx, HELLO);
        let hello = session
            .lock()
            .expect("session")
            .read_hello()
            .expect("hello");
        assert_eq!(hello.mjml_core, "5.4.0");
        assert_eq!(hello.package_count, 1);
        assert_eq!(hello.tags[0].name, "mj-x");
        assert!(hello.tags[0].ending_tag);
        assert_eq!(hello.tags[0].default_attributes["align"], "center");
    }

    #[test]
    fn missing_hello_is_a_protocol_error() {
        let (session, tx, _) = session();
        send(&tx, r#"{"re":1,"ok":{}}"#);
        assert!(matches!(
            session.lock().expect("session").read_hello(),
            Err(HostError::Protocol(_))
        ));
    }

    #[test]
    fn mjml_core_3_is_rejected() {
        let (session, tx, _) = session();
        send(&tx, &HELLO.replace("5.4.0", "3.3.5"));
        assert!(matches!(
            session.lock().expect("session").read_hello(),
            Err(HostError::UnsupportedMjmlCore(v)) if v == "3.3.5"
        ));
    }

    #[test]
    fn request_is_serialized_with_id_and_kind() {
        let (session, tx, buf) = session();
        send(&tx, r#"{"re":1,"ok":{"html":"<p>x</p>"}}"#);
        let ok = ask(&session, json!({ "node": { "tagName": "mj-x" } })).expect("ok");
        assert_eq!(ok["html"], "<p>x</p>");
        let written = buf.lines();
        assert_eq!(written[0]["id"], 1);
        assert_eq!(written[0]["kind"], "render");
        assert_eq!(written[0]["node"]["tagName"], "mj-x");
    }

    #[test]
    fn wrong_reply_id_is_a_protocol_error() {
        let (session, tx, _) = session();
        send(&tx, r#"{"re":7,"ok":{}}"#);
        assert!(matches!(
            ask(&session, json!({})),
            Err(HostError::Protocol(_))
        ));
    }

    #[test]
    fn malformed_json_is_a_protocol_error() {
        let (session, tx, _) = session();
        send(&tx, "not json");
        assert!(matches!(
            ask(&session, json!({})),
            Err(HostError::Protocol(_))
        ));
    }

    #[test]
    fn err_reply_is_a_plugin_error() {
        let (session, tx, _) = session();
        send(
            &tx,
            r#"{"re":1,"err":{"message":"boom","stack":"Error: boom\n at x"}}"#,
        );
        match ask(&session, json!({})) {
            Err(HostError::Plugin { message, stack, .. }) => {
                assert_eq!(message, "boom");
                assert!(stack.expect("stack").contains("at x"));
            }
            other => panic!("expected a plugin error, got {other:?}"),
        }
    }

    #[test]
    fn timeout_kills_the_session() {
        let (session, _tx, _) = session();
        assert!(matches!(ask(&session, json!({})), Err(HostError::Timeout)));
        assert!(matches!(
            ask(&session, json!({})),
            Err(HostError::Exited(_))
        ));
    }

    #[test]
    fn closed_channel_is_exited() {
        let (session, tx, _) = session();
        drop(tx);
        assert!(matches!(
            ask(&session, json!({})),
            Err(HostError::Exited(None))
        ));
    }

    const RENDER_NODE_LINE: &str =
        r#"{"id":1,"kind":"renderNode","node":4,"context":{"containerWidth":"552px"}}"#;

    #[test]
    fn render_node_is_answered_while_waiting() {
        let (session, tx, buf) = session();
        send(&tx, RENDER_NODE_LINE);
        send(&tx, r#"{"re":1,"ok":{"html":"outer"}}"#);
        let mut seen = Vec::new();
        let ok = request(&session, "render", json!({}), &mut |target, width| {
            seen.push((
                target == NodeRef::Id { id: 4, props: None },
                width.to_string(),
            ));
            Ok("<p>child</p>".into())
        })
        .expect("ok");
        assert_eq!(ok["html"], "outer");
        assert_eq!(seen, [(true, "552px".to_string())]);
        let written = buf.lines();
        assert_eq!(
            written[1],
            json!({ "re": 1, "ok": { "html": "<p>child</p>" } })
        );
    }

    #[test]
    fn render_node_error_is_written_as_err() {
        let (session, tx, buf) = session();
        send(&tx, RENDER_NODE_LINE);
        send(&tx, r#"{"re":1,"err":{"message":"nested"}}"#);
        let result = request(&session, "render", json!({}), &mut |_, _| {
            Err(Diagnostic::error("no such node"))
        });
        assert!(matches!(result, Err(HostError::Plugin { message, .. }) if message == "nested"));
        assert_eq!(buf.lines()[1]["err"]["message"], "no such node");
    }

    #[test]
    fn render_node_may_make_a_nested_request() {
        let (session, tx, buf) = session();
        send(&tx, RENDER_NODE_LINE);
        send(&tx, r#"{"re":2,"ok":{"html":"<i>in</i>"}}"#);
        send(&tx, r#"{"re":1,"ok":{"html":"outer"}}"#);
        let ok = request(&session, "render", json!({}), &mut |_, _| {
            let inner = ask(&session, json!({})).expect("inner");
            Ok(inner["html"].as_str().unwrap_or_default().to_string())
        });
        assert_eq!(ok.expect("ok")["html"], "outer");
        let written = buf.lines();
        assert_eq!(written[1]["id"], 2);
        assert_eq!(
            written[2],
            json!({ "re": 1, "ok": { "html": "<i>in</i>" } })
        );
    }

    #[test]
    fn nested_failure_ends_the_outer_request() {
        let (session, tx, _) = session();
        send(&tx, RENDER_NODE_LINE);
        let result = request(&session, "render", json!({}), &mut |_, _| match ask(
            &session,
            json!({}),
        ) {
            Err(HostError::Timeout) => Err(Diagnostic::error("timed out")),
            other => panic!("expected a timeout, got {other:?}"),
        });
        assert!(matches!(result, Err(HostError::Exited(_))), "{result:?}");
    }

    #[test]
    fn malformed_render_node_is_a_protocol_error() {
        let (session, tx, _) = session();
        send(&tx, r#"{"id":1,"kind":"renderNode","node":"x"}"#);
        assert!(matches!(
            ask(&session, json!({})),
            Err(HostError::Protocol(_))
        ));
        assert!(matches!(
            ask(&session, json!({})),
            Err(HostError::Exited(_))
        ));
    }

    #[test]
    fn render_node_with_mjml_names_the_plugin() {
        let (session, tx, buf) = session();
        send(
            &tx,
            r#"{"id":1,"kind":"renderNode","mjml":"<mj-text>x</mj-text>","tagName":"mj-q","context":{"containerWidth":"300px"}}"#,
        );
        send(&tx, r#"{"re":1,"ok":{"html":"outer"}}"#);
        let mut seen = None;
        request(&session, "render", json!({}), &mut |target, width| {
            if let NodeRef::Mjml { tag, mjml } = target {
                seen = Some((tag.to_string(), mjml.to_string(), width.to_string()));
            }
            Err(Diagnostic::error("bad fragment"))
        })
        .expect("ok");
        assert_eq!(
            seen,
            Some(("mj-q".into(), "<mj-text>x</mj-text>".into(), "300px".into()))
        );
        assert_eq!(buf.lines()[1]["err"]["message"], "bad fragment");
    }

    #[test]
    fn render_node_props_reach_on_node() {
        let (session, tx, _) = session();
        send(
            &tx,
            r#"{"id":1,"kind":"renderNode","node":2,"props":{"nonRawSiblings":3},"context":{"containerWidth":"600px"}}"#,
        );
        send(&tx, r#"{"re":1,"ok":{"html":"outer"}}"#);
        let mut seen = None;
        request(&session, "render", json!({}), &mut |target, _| {
            seen = Some(
                target
                    == NodeRef::Id {
                        id: 2,
                        props: Some(NodeProps {
                            non_raw_siblings: 3,
                        }),
                    },
            );
            Ok(String::new())
        })
        .expect("ok");
        assert_eq!(seen, Some(true));
    }

    #[test]
    fn bad_render_node_props_are_protocol_errors() {
        for count in [r#""2""#, "-1", "1.5", "4294967296"] {
            let (session, tx, _) = session();
            send(
                &tx,
                &format!(
                    r#"{{"id":1,"kind":"renderNode","node":2,"props":{{"nonRawSiblings":{count}}},"context":{{"containerWidth":"600px"}}}}"#
                ),
            );
            assert!(
                matches!(ask(&session, json!({})), Err(HostError::Protocol(_))),
                "{count}"
            );
        }
    }

    #[test]
    fn render_node_needs_exactly_one_target() {
        for line in [
            r#"{"id":1,"kind":"renderNode","node":1,"mjml":"x","tagName":"t","context":{"containerWidth":"1px"}}"#,
            r#"{"id":1,"kind":"renderNode","context":{"containerWidth":"1px"}}"#,
            r#"{"id":1,"kind":"renderNode","mjml":"x","context":{"containerWidth":"1px"}}"#,
        ] {
            let (session, tx, _) = session();
            send(&tx, line);
            assert!(
                matches!(ask(&session, json!({})), Err(HostError::Protocol(_))),
                "{line}"
            );
        }
    }
}
