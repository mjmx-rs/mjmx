//! The CLI with plugins: discovery of `.mjmlconfig`, the refusals, and a real render.
//!
//! The render tests need their runtime (`node`, `bun`, `deno`) and
//! `fixtures/plugins/node_modules`; without them they print why and pass, unless
//! `MJMX_REQUIRE_NODE=1` (`make plugin-test`) or `MJMX_REQUIRE_RUNTIMES=1`
//! (`make plugin-runtimes`).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FIXTURE: &str = "mjml-msobutton";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture_dir() -> PathBuf {
    repo().join("fixtures/plugins").join(FIXTURE)
}

fn mjmx(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mjmx"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("mjmx runs")
}

fn node_ready() -> bool {
    let node = Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    let installed = repo().join("fixtures/plugins/node_modules").is_dir();
    if node && installed {
        return true;
    }
    assert!(
        std::env::var("MJMX_REQUIRE_NODE").as_deref() != Ok("1"),
        "node or fixtures missing"
    );
    eprintln!("skipped: node or fixtures/plugins/node_modules missing");
    false
}

/// stdout without mjml's `<!-- FILE: ... -->` header line.
fn html(output: &Output) -> String {
    let text = String::from_utf8_lossy(&output.stdout);
    text.strip_prefix("<!-- FILE:")
        .and_then(|rest| rest.split_once('\n'))
        .map_or_else(|| text.to_string(), |(_, html)| html.to_string())
}

#[test]
fn renders_a_plugin_fixture_from_its_directory() {
    if !node_ready() {
        return;
    }
    let output = mjmx(&fixture_dir(), &["input.mjml"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let golden = std::fs::read_to_string(fixture_dir().join("expected.html")).expect("golden");
    if let Err(mismatch) = mjmx_html_compare::compare(&golden, &html(&output)) {
        panic!("CLI output does not match mjml.\n{mismatch}");
    }
}

const WAIT: std::time::Duration = std::time::Duration::from_secs(10);
const POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// A `mjmx --watch` session in a scratch copy inside `fixtures/plugins` (so
/// `node_modules` resolves). Dropping it kills the process and removes the copy, so
/// a failed assertion leaks nothing.
struct WatchSession {
    dir: PathBuf,
    child: std::process::Child,
    stderr: std::sync::mpsc::Receiver<String>,
}

impl WatchSession {
    fn start() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = repo()
            .join("fixtures/plugins")
            .join(format!("_watch-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        for name in [".mjmlconfig", "input.mjml"] {
            std::fs::copy(fixture_dir().join(name), dir.join(name)).expect("copy fixture");
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_mjmx"))
            .args(["input.mjml", "--watch", "-o", "out.html"])
            .current_dir(&dir)
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("mjmx --watch runs");
        let pipe = child.stderr.take().expect("stderr");
        let (tx, stderr) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        Self { dir, child, stderr }
    }

    /// Wait for the next `compiled` status line, keeping the lines seen.
    fn wait_compiled(&self) -> Vec<String> {
        let mut seen = Vec::new();
        let deadline = std::time::Instant::now() + WAIT;
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            match self.stderr.recv_timeout(left) {
                Ok(line) => {
                    let done = line.starts_with("mjmx: compiled");
                    seen.push(line);
                    if done {
                        return seen;
                    }
                }
                Err(_) => break,
            }
        }
        panic!("no compiled line within {WAIT:?}: {seen:?}");
    }

    /// Replace `name` atomically: write a temp file, then rename it over.
    fn replace(&self, name: &str, contents: &str) {
        let temp = self.dir.join(format!("{name}.tmp"));
        std::fs::write(&temp, contents).expect("write temp");
        std::fs::rename(&temp, self.dir.join(name)).expect("rename");
    }

    /// Poll `out.html` until it contains `needle`.
    fn wait_output(&self, needle: &str) -> String {
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            let html = std::fs::read_to_string(self.dir.join("out.html")).unwrap_or_default();
            if html.contains(needle) {
                return html;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "out.html never contained {needle:?}; stderr so far: {:?}",
                self.stderr.try_iter().collect::<Vec<_>>()
            );
            std::thread::sleep(POLL);
        }
    }
}

impl Drop for WatchSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn watch_rebuilds_and_restarts_the_host_on_a_config_change() {
    if !node_ready() {
        return;
    }
    let session = WatchSession::start();
    session.wait_compiled();
    let golden = std::fs::read_to_string(fixture_dir().join("expected.html")).expect("golden");
    let first = std::fs::read_to_string(session.dir.join("out.html")).expect("out.html");
    if let Err(mismatch) = mjmx_html_compare::compare(&golden, &first) {
        panic!("first watch build does not match mjml.\n{mismatch}");
    }

    let input = std::fs::read_to_string(session.dir.join("input.mjml")).expect("input");
    session.replace("input.mjml", &input.replace("<b>now</b>", "<b>later</b>"));
    session.wait_output("<b>later</b>");

    let fragment = host_case("fragment").join("plugin.js");
    let config = format!(
        r#"{{ "packages": ["mjml-msobutton", {}] }}"#,
        json_string(
            &fragment
                .canonicalize()
                .expect("plugin path")
                .display()
                .to_string()
        )
    );
    session.replace(
        "input.mjml",
        "<mjml><mj-body><mj-section><mj-column><mj-frag-text>restarted</mj-frag-text></mj-column></mj-section></mj-body></mjml>",
    );
    session.replace(".mjmlconfig", &config);
    session.wait_output(">restarted</div>");
}

/// A JSON string literal for `value` (paths may hold backslashes on Windows).
fn json_string(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

#[test]
fn a_missing_config_file_fails() {
    let output = mjmx(
        &repo(),
        &["fixtures/slice.mjml", "--config", "no/such/.mjmlconfig"],
    );
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("config not found"), "{stderr}");
}

const MARKER_DOC: &str = "<mjml><mj-body><mj-section><mj-column><mj-text>@@x@@</mj-text></mj-column></mj-section></mj-body></mjml>";

/// Run mjmx in `dir` with `args`, MJML on stdin.
fn mjmx_stdin(dir: &Path, args: &[&str], source: &str) -> Output {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_mjmx"))
        .args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("mjmx runs");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(source.as_bytes())
        .expect("write stdin");
    child.wait_with_output().expect("mjmx exits")
}

fn host_case(name: &str) -> PathBuf {
    repo().join("fixtures/plugins/_host").join(name)
}

#[test]
fn a_named_mjmlconfig_js_runs_its_preprocessors() {
    if !node_ready() {
        return;
    }
    let output = mjmx_stdin(
        &host_case("preprocess"),
        &["--config", ".mjmlconfig.js"],
        MARKER_DOC,
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains(">X12</div>"), "{stdout}");
}

#[test]
fn a_discovered_mjmlconfig_js_is_not_loaded() {
    let output = mjmx_stdin(&host_case("preprocess"), &[], MARKER_DOC);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains(">@@x@@</div>"), "{stdout}");
}

#[test]
fn a_discovered_config_skips_its_preprocessors_with_a_note() {
    if !node_ready() {
        return;
    }
    let output = mjmx_stdin(&host_case("preprocess-json"), &[], MARKER_DOC);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("run only with --config, as in mjml"),
        "{stderr}"
    );
    assert!(stdout.contains(">@@x@@</div>"), "{stdout}");
}

#[test]
fn no_plugins_renders_builtins_as_without_a_config() {
    let slice = repo().join("fixtures/slice.mjml");
    let slice = slice.to_str().expect("utf8 path");
    let with_flag = mjmx(&fixture_dir(), &[slice, "--no-plugins"]);
    let without_config = mjmx(&repo(), &[slice]);
    assert!(
        with_flag.status.success(),
        "{}",
        String::from_utf8_lossy(&with_flag.stderr)
    );
    assert_eq!(html(&with_flag), html(&without_config));
}

fn in_column(body: &str) -> String {
    format!(
        "<mjml><mj-body><mj-section><mj-column>{body}</mj-column></mj-section></mj-body></mjml>"
    )
}

#[test]
fn fmt_keeps_a_plugin_ending_body() {
    if !node_ready() {
        return;
    }
    let body = "<mj-frag-text><b>hi</b> there</mj-frag-text>";
    let output = mjmx_stdin(
        &host_case("fragment"),
        &["fmt", "--config", ".mjmlconfig"],
        &in_column(body),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains(body), "{stdout}");
}

#[test]
fn fmt_never_runs_preprocessors() {
    if !node_ready() {
        return;
    }
    let output = mjmx_stdin(
        &host_case("preprocess"),
        &["fmt", "--config", ".mjmlconfig.js"],
        &in_column("<mj-text>@@x@@</mj-text>"),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stdout.contains("@@x@@"), "{stdout}");
    assert!(!stderr.contains("run only with --config"), "{stderr}");
}

#[test]
fn lint_knows_plugin_tags() {
    if !node_ready() {
        return;
    }
    let ok = mjmx_stdin(
        &host_case("fragment"),
        &["lint", "--config", ".mjmlconfig"],
        &in_column("<mj-frag-text>x</mj-frag-text>"),
    );
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );

    let head = "<mjml><mj-head><mj-head-thing label=\"x\" /></mj-head><mj-body></mj-body></mjml>";
    let clean = mjmx_stdin(
        &host_case("head"),
        &["lint", "--config", ".mjmlconfig"],
        head,
    );
    assert!(
        clean.status.success(),
        "{}",
        String::from_utf8_lossy(&clean.stderr)
    );
    let misplaced = mjmx_stdin(
        &host_case("head"),
        &["lint", "--config", ".mjmlconfig"],
        &in_column("<mj-head-thing />"),
    );
    assert!(!misplaced.status.success());
    assert!(
        String::from_utf8_lossy(&misplaced.stderr).contains("only valid directly inside <mj-head>"),
        "{}",
        String::from_utf8_lossy(&misplaced.stderr)
    );
}

#[test]
fn lint_runs_preprocessors_with_config() {
    if !node_ready() {
        return;
    }
    let source = in_column("<mj-x-marker />");
    let without = mjmx_stdin(&host_case("preprocess-tag"), &["lint"], &source);
    assert!(
        !without.status.success(),
        "the marker is unknown without --config"
    );
    let with = mjmx_stdin(
        &host_case("preprocess-tag"),
        &["lint", "--config", ".mjmlconfig.js"],
        &source,
    );
    assert!(
        with.status.success(),
        "{}",
        String::from_utf8_lossy(&with.stderr)
    );
}

#[test]
fn lint_and_fmt_fail_on_a_missing_config() {
    for command in ["lint", "fmt"] {
        let output = mjmx_stdin(
            &repo(),
            &[command, "--config", "no/such/.mjmlconfig"],
            &in_column(""),
        );
        assert!(!output.status.success(), "{command}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("plugin host: config not found"),
            "{command}: {stderr}"
        );
    }
}

#[test]
fn dev_fails_on_a_missing_config_before_serving() {
    let output = mjmx(
        &repo(),
        &[
            "dev",
            "fixtures/slice.mjml",
            "--config",
            "no/such/.mjmlconfig",
        ],
    );
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("plugin host: config not found"), "{stderr}");
}

#[test]
fn http_includes_work_with_plugins() {
    if !node_ready() {
        return;
    }
    let output = mjmx(&fixture_dir(), &["input.mjml", "--allow-http-includes"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if cfg!(feature = "http-loader") {
        assert!(output.status.success(), "{stderr}");
        let golden = std::fs::read_to_string(fixture_dir().join("expected.html")).expect("golden");
        if let Err(mismatch) = mjmx_html_compare::compare(&golden, &html(&output)) {
            panic!("HTTP include render does not match mjml.\n{mismatch}");
        }
    } else {
        assert!(
            stderr.contains("built without HTTP include support"),
            "{stderr}"
        );
    }
    let stdin = mjmx_stdin(&fixture_dir(), &["--allow-http-includes"], &in_column(""));
    assert!(!stdin.status.success());
    assert!(
        String::from_utf8_lossy(&stdin.stderr)
            .contains("--allow-http-includes requires a file input"),
        "{}",
        String::from_utf8_lossy(&stdin.stderr)
    );
}

/// `mjmx` with `MJMX_JS_RUNTIME` set to `runtime`, or cleared.
fn mjmx_env(dir: &Path, args: &[&str], runtime: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mjmx"));
    command.args(args).current_dir(dir);
    match runtime {
        Some(path) => command.env("MJMX_JS_RUNTIME", path),
        None => command.env_remove("MJMX_JS_RUNTIME"),
    };
    command.output().expect("mjmx runs")
}

/// Whether `binary` is on `PATH` and the fixtures are installed; with
/// `MJMX_REQUIRE_RUNTIMES=1` (set by `make plugin-runtimes`) their absence fails.
fn runtime_ready(binary: &str) -> bool {
    let found = Command::new(binary)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    let ready = found && repo().join("fixtures/plugins/node_modules").is_dir();
    assert!(
        ready || std::env::var("MJMX_REQUIRE_RUNTIMES").as_deref() != Ok("1"),
        "{binary} or fixtures/plugins/node_modules missing"
    );
    ready
}

fn renders_under(runtime: &str) {
    let dir = repo().join("fixtures/plugins/mjml-qr-code");
    let output = mjmx_env(&dir, &["input.mjml", "--js-runtime", runtime], None);
    assert!(
        output.status.success(),
        "{runtime}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let golden = std::fs::read_to_string(dir.join("expected.html")).expect("golden");
    if let Err(mismatch) = mjmx_html_compare::compare(&golden, &html(&output)) {
        panic!("{runtime}: CLI output does not match mjml.\n{mismatch}");
    }
}

#[test]
fn bun_renders_a_plugin_fixture() {
    if runtime_ready("bun") {
        renders_under("bun");
    }
}

#[test]
fn deno_renders_a_plugin_fixture() {
    if runtime_ready("deno") {
        renders_under("deno");
    }
}

#[test]
fn an_unknown_runtime_is_refused() {
    let output = mjmx_env(
        &fixture_dir(),
        &["input.mjml", "--js-runtime", "nodejs"],
        None,
    );
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("node, bun or deno"), "{stderr}");
}

#[test]
fn a_missing_runtime_binary_is_named_with_a_hint() {
    let output = mjmx_env(&fixture_dir(), &["input.mjml"], Some("/no/such/bun"));
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("/no/such/bun"), "{stderr}");
    assert!(stderr.contains("--js-runtime"), "{stderr}");
}

#[test]
fn a_runtime_path_and_flag_that_disagree_fail() {
    let output = mjmx_env(
        &fixture_dir(),
        &["input.mjml", "--js-runtime", "deno"],
        Some("/no/such/bun"),
    );
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("MJMX_JS_RUNTIME names bun but --js-runtime is deno"),
        "{stderr}"
    );
}

/// A `.mjmlconfig` in the current directory runs code; lint never loads it unnamed,
/// and says how to load it.
#[test]
fn lint_ignores_a_discovered_config_with_a_note() {
    let source = in_column("<mj-frag-text>hi</mj-frag-text>");
    let output = mjmx_stdin(&host_case("fragment"), &["lint"], &source);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        format!("{stdout}{stderr}").contains("mj-frag-text"),
        "the plugin tag is unknown: {stdout}{stderr}"
    );
    assert!(
        stderr.contains("ignoring .mjmlconfig in the current directory; pass --config .mjmlconfig"),
        "{stderr}"
    );
}

/// fmt never loads an unnamed config either, and stays silent about it.
#[test]
fn fmt_ignores_a_discovered_config_silently() {
    let body = "<mj-frag-text><b>hi</b> there</mj-frag-text>";
    let output = mjmx_stdin(&host_case("fragment"), &["fmt"], &in_column(body));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !stdout.contains(body),
        "the ending body is formatted as markup: {stdout}"
    );
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
