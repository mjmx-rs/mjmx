//! Real Node tests: the host process, the `_host` test plugins, and the corpus goldens.
//!
//! They need `node` on `PATH` and `fixtures/plugins/node_modules` (`make
//! plugin-fixtures`). Without them each test prints why and passes, unless
//! `MJMX_REQUIRE_NODE=1`, which `make plugin-test` sets, turns that into a failure.

use std::path::{Path, PathBuf};
use std::process::Command;

use mjmx::{ComponentLookup, RenderOptions, ValidationLevel};
use mjmx_plugin_host::{
    HostConfig, HostError, HostHandle, HostSlot, JsRuntime, PluginTags, Restart,
};

const REQUIRE_NODE: &str = "MJMX_REQUIRE_NODE";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/plugins")
}

/// Whether Node and the fixture install are there; with `MJMX_REQUIRE_NODE=1` a missing
/// prerequisite fails the test instead of skipping it.
fn node_ready() -> bool {
    let node = Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    let installed = fixtures().join("node_modules").is_dir();
    if node && installed {
        return true;
    }
    let reason = if node {
        "fixtures/plugins/node_modules missing (make plugin-fixtures)"
    } else {
        "node not on PATH"
    };
    assert!(
        std::env::var(REQUIRE_NODE).as_deref() != Ok("1"),
        "{reason}"
    );
    eprintln!("skipped: {reason}");
    false
}

const REQUIRE_RUNTIMES: &str = "MJMX_REQUIRE_RUNTIMES";

/// Whether `runtime` is on `PATH` and the fixture install is there; with
/// `MJMX_REQUIRE_RUNTIMES=1` a missing one fails the test instead of skipping it.
fn runtime_ready(runtime: JsRuntime) -> bool {
    let found = Command::new(runtime.binary())
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    let installed = fixtures().join("node_modules").is_dir();
    if found && installed {
        return true;
    }
    let reason = if found {
        "fixtures/plugins/node_modules missing (make plugin-fixtures)".to_string()
    } else {
        format!("{runtime} not on PATH")
    };
    assert!(
        std::env::var(REQUIRE_RUNTIMES).as_deref() != Ok("1"),
        "{reason}"
    );
    eprintln!("skipped: {reason}");
    false
}

fn config_for(runtime: JsRuntime, config: &Path) -> HostConfig {
    HostConfig {
        js_runtime: runtime,
        ..HostConfig::new(config)
    }
}

fn start(dir: &str) -> Result<Option<HostHandle>, HostError> {
    HostHandle::start(&HostConfig::new(
        fixtures().join("_host").join(dir).join(".mjmlconfig"),
    ))
}

fn in_column(body: &str) -> String {
    format!(
        "<mjml><mj-body><mj-section><mj-column>{body}</mj-column></mj-section></mj-body></mjml>"
    )
}

fn render(host: &HostHandle, body: &str) -> Result<String, Vec<mjmx::Diagnostic>> {
    mjmx::render_with_components_diagnostics(&in_column(body), &RenderOptions::default(), host)
        .map(|(html, _)| html)
}

#[test]
fn missing_runtime_is_reported() {
    let mut config = HostConfig::new(fixtures().join("_host/logs/.mjmlconfig"));
    config.runtime = Some(PathBuf::from("/no/such/node"));
    assert!(matches!(
        HostHandle::start(&config),
        Err(HostError::RuntimeNotFound(_))
    ));
}

#[test]
fn missing_config_is_reported() {
    let config = HostConfig::new(fixtures().join("_host/none/.mjmlconfig"));
    assert!(matches!(
        HostHandle::start(&config),
        Err(HostError::ConfigNotFound(_))
    ));
}

#[test]
fn empty_config_starts_no_host() {
    if !node_ready() {
        return;
    }
    assert!(start("empty").expect("starts").is_none());
}

#[test]
fn plugin_logs_stay_off_the_protocol() {
    if !node_ready() {
        return;
    }
    let host = start("logs").expect("starts").expect("host");
    let html = render(&host, "<mj-logs />").expect("renders");
    assert!(html.contains("<p>ok</p>"), "{html}");
}

#[test]
fn plugin_exception_becomes_a_diagnostic() {
    if !node_ready() {
        return;
    }
    let host = start("throws").expect("starts").expect("host");
    let errors = render(&host, "<mj-throws />").expect_err("throws");
    assert!(errors[0].message.contains("boom"), "{:?}", errors[0]);
}

#[test]
fn builtin_and_raw_plugins_are_refused() {
    if !node_ready() {
        return;
    }
    assert!(matches!(start("builtin"), Err(HostError::Refused(r)) if r.contains("mj-text")));
    assert!(matches!(start("raw"), Err(HostError::Refused(r)) if r.contains("raw element")));
}

#[test]
fn head_plugins_run_before_the_body() {
    if !node_ready() {
        return;
    }
    let host = start("head").expect("starts").expect("host");
    assert_eq!(host.names(), ["mj-ok"]);
    assert_eq!(
        host.head_tags(),
        ["mj-head-thing", "mj-head-add", "mj-head-raw"]
    );
    let src = "<mjml><mj-head><mj-head-thing label=\"from head\" /></mj-head><mj-body><mj-section><mj-column><mj-ok /></mj-column></mj-section></mj-body></mjml>";
    for level in [ValidationLevel::Soft, ValidationLevel::Strict] {
        let options = RenderOptions {
            validation_level: level,
            ..RenderOptions::default()
        };
        let (html, _) = mjmx::render_with_components_diagnostics(src, &options, &host)
            .unwrap_or_else(|e| panic!("{level:?}: {e:?}"));
        assert!(html.contains("<p>ok from head</p>"), "{html}");
    }
}

#[test]
fn unsupported_head_plugins_point_at_themselves() {
    if !node_ready() {
        return;
    }
    let host = start("head").expect("starts").expect("host");
    for (tag, message) in [
        ("mj-head-add", "head plugin add('style') is not supported"),
        (
            "mj-head-raw",
            "head plugin render() output is not supported",
        ),
    ] {
        let src = format!(
            "<mjml><mj-head><mj-head-thing label=\"x\" /><{tag} /></mj-head><mj-body></mj-body></mjml>"
        );
        let errors = render_doc(&host, &src).expect_err(tag);
        assert!(errors[0].message.contains(message), "{:?}", errors[0]);
        assert!(
            errors[0].message.starts_with(&format!("<{tag}>")),
            "{:?}",
            errors[0]
        );
        let start = errors[0].labels[0].span.start as usize;
        assert!(
            src[start..].starts_with(&format!("<{tag}")),
            "{:?}",
            errors[0]
        );
    }
}

#[test]
fn plugin_media_queries_reach_the_head() {
    if !node_ready() {
        return;
    }
    let host = start("media").expect("starts").expect("host");
    let html = render(&host, "<mj-media />").expect("media");
    assert!(
        html.contains(
            ".mj-x-50 {\n        width: 50% !important;\n        max-width: 50%;\n      }"
        ),
        "{html}"
    );
    let errors = render(&host, "<mj-media-empty />").expect_err("empty");
    assert!(
        errors[0]
            .message
            .contains("a plugin media query needs a width"),
        "{:?}",
        errors[0]
    );
}

fn render_doc(host: &HostHandle, src: &str) -> Result<String, Vec<mjmx::Diagnostic>> {
    mjmx::render_with_components_diagnostics(src, &RenderOptions::default(), host)
        .map(|(html, _)| html)
}

fn position(html: &str, needle: &str) -> usize {
    html.find(needle)
        .unwrap_or_else(|| panic!("{needle} missing from {html}"))
}

#[test]
fn a_container_plugin_that_ignores_children_renders() {
    if !node_ready() {
        return;
    }
    let host = start("container").expect("starts").expect("host");
    let html = render(&host, "<mj-box><mj-text>x</mj-text></mj-box>").expect("renders");
    assert!(
        html.contains("<td style=\"font-size:0px;word-break:break-word;\"><div>box</div></td>"),
        "{html}"
    );
    assert!(!html.contains(">x<"), "{html}");
}

#[test]
fn a_container_plugin_renders_builtin_children_through_mjmx() {
    if !node_ready() {
        return;
    }
    let host = start("nest").expect("starts").expect("host");
    let html = render_doc(
        &host,
        "<mjml><mj-body><mj-wrapbox><mj-section><mj-column><mj-pill /><mj-image src=\"https://x.test/i.png\" /></mj-column></mj-section></mj-wrapbox></mj-body></mjml>",
    )
    .expect("renders");
    let wrap = position(&html, "<div class=\"wb\">");
    let cell = wrap + position(&html[wrap..], "<td");
    assert!(position(&html, "<i>pill</i>") > cell, "{html}");
    assert_eq!(
        html.matches("table.mj-full-width-mobile").count(),
        1,
        "{html}"
    );
}

#[test]
fn plugin_children_of_a_plugin_render_in_the_host() {
    if !node_ready() {
        return;
    }
    let host = start("nest").expect("starts").expect("host");
    let html = render_doc(
        &host,
        "<mjml><mj-body><mj-wrapbox><mj-wrapbox><mj-pill /><!-- note --><mj-text>t</mj-text></mj-wrapbox></mj-wrapbox></mj-body></mjml>",
    )
    .expect("renders");
    assert!(
        html.contains("<div class=\"wb\"><div class=\"wb\"><i>pill</i><!-- note -->"),
        "{html}"
    );
    assert!(html.contains(">t</div>"), "{html}");
}

#[test]
fn changed_children_are_refused() {
    if !node_ready() {
        return;
    }
    let host = start("changes").expect("starts").expect("host");
    let errors = render_doc(
        &host,
        "<mjml><mj-body><mj-chg><mj-section><mj-column><mj-text>x</mj-text></mj-column></mj-section></mj-chg></mj-body></mjml>",
    )
    .expect_err("changed");
    assert!(
        errors[0]
            .message
            .contains("children changed by a plugin are not supported"),
        "{:?}",
        errors[0]
    );
}

#[test]
fn a_plugin_under_a_section_gets_the_section_cell() {
    if !node_ready() {
        return;
    }
    let host = start("logs").expect("starts").expect("host");
    let html = render_doc(
        &host,
        "<mjml><mj-body><mj-section><mj-logs /></mj-section></mj-body></mjml>",
    )
    .expect("renders");
    assert!(
        html.contains("<td class=\"\" style=\"\" ><![endif]--><p>ok</p>"),
        "{html}"
    );
}

#[test]
fn columns_under_a_plugin_share_its_width() {
    if !node_ready() {
        return;
    }
    let host = start("nest").expect("starts").expect("host");
    let html = render_doc(
        &host,
        "<mjml><mj-body><mj-wrapbox><mj-column><mj-text>a</mj-text></mj-column><mj-column><mj-text>b</mj-text></mj-column></mj-wrapbox></mj-body></mjml>",
    )
    .expect("renders");
    assert_eq!(
        html.matches("class=\"mj-column-per-50").count(),
        2,
        "{html}"
    );
}

#[test]
fn a_column_without_a_sibling_count_keeps_its_own_location() {
    if !node_ready() {
        return;
    }
    let host = start("layout").expect("starts").expect("host");
    let src = "<mjml><mj-body><mj-nprops><mj-column><mj-text>x</mj-text></mj-column></mj-nprops></mj-body></mjml>";
    let errors = render_doc(&host, src).expect_err("no props");
    assert!(
        errors[0].message.contains("needs a sibling count"),
        "{:?}",
        errors[0]
    );
    let start = errors[0].labels[0].span.start as usize;
    assert!(src[start..].starts_with("<mj-column"), "{:?}", errors[0]);
}

#[test]
fn a_plugin_that_throws_under_a_group_is_one_diagnostic() {
    if !node_ready() {
        return;
    }
    let host = start("throws").expect("starts").expect("host");
    let src = "<mjml><mj-body><mj-section><mj-group><mj-throws /></mj-group></mj-section></mj-body></mjml>";
    let errors = render_doc(&host, src).expect_err("throws");
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].message.contains("boom"), "{:?}", errors[0]);
    let start = errors[0].labels[0].span.start as usize;
    assert!(src[start..].starts_with("<mj-throws"), "{:?}", errors[0]);
}

/// A config in a fresh temp directory with no `node_modules`; with `deno_json`, a
/// `deno.json` there maps `mjml-core` to npm, which Deno would otherwise fetch.
/// The host must exit with status 2, and nothing may be installed.
fn check_missing_core(runtime: JsRuntime, deno_json: bool) {
    let dir = std::env::temp_dir().join(format!(
        "mjmx-no-core-{runtime}-{deno_json}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("dir");
    let config = dir.join(".mjmlconfig");
    std::fs::write(&config, r#"{ "packages": [] }"#).expect("config");
    if deno_json {
        let mapping =
            r#"{ "nodeModulesDir": "auto", "imports": { "mjml-core": "npm:mjml-core@5" } }"#;
        std::fs::write(dir.join("deno.json"), mapping).expect("deno.json");
    }
    let result = HostHandle::start(&config_for(runtime, &config));
    let installed = dir.join("node_modules").exists();
    std::fs::remove_dir_all(&dir).expect("cleanup");
    assert!(
        matches!(result, Err(HostError::Exited(Some(2)))),
        "{runtime}: {result:?}"
    );
    assert!(!installed, "{runtime} installed packages");
}

#[test]
fn missing_mjml_core_exits_with_status_2() {
    if !node_ready() {
        return;
    }
    check_missing_core(JsRuntime::Node, false);
}

/// The package dirs, and the `_host` cases, that have an `input.mjml` and a golden.
fn corpus_dirs() -> Vec<PathBuf> {
    let children = |dir: PathBuf| -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .expect("fixtures")
            .map(|entry| entry.expect("entry").path())
            .collect()
    };
    let packages = children(fixtures()).into_iter().filter(|dir| {
        dir.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| !n.starts_with('_'))
    });
    let host_cases = children(fixtures().join("_host"));
    packages
        .chain(host_cases)
        .filter(|dir| dir.join("input.mjml").is_file())
        .collect()
}

/// A case's config, as `generate.mjs` picks it: `.mjmlconfig.js` wins.
fn config_of(dir: &Path) -> PathBuf {
    let js = dir.join(".mjmlconfig.js");
    if js.is_file() {
        js
    } else {
        dir.join(".mjmlconfig")
    }
}

/// Every corpus case under `runtime` renders html-compare equal to mjml.
fn check_corpus(runtime: JsRuntime) {
    let mut checked = 0;
    for dir in corpus_dirs() {
        let name = format!("{runtime}: {}", dir.display());
        let host = HostHandle::start(&config_for(runtime, &config_of(&dir)))
            .expect("starts")
            .expect("host");
        let input = dir.join("input.mjml");
        let source = std::fs::read_to_string(&input).expect("input");
        let golden = std::fs::read_to_string(dir.join("expected.html")).expect("golden");
        // Strict: the corpus must also lint clean now that lint knows plugin tags.
        let options = RenderOptions {
            file_path: Some(input),
            ignore_includes: Some(false),
            validation_level: ValidationLevel::Strict,
            ..RenderOptions::default()
        };
        let (html, _) = mjmx::render_with_components_diagnostics(&source, &options, &host)
            .unwrap_or_else(|e| panic!("{name} renders: {e:?}"));
        if let Err(mismatch) = mjmx_html_compare::compare(&golden, &html) {
            panic!("{name}: rendered HTML does not match mjml.\n{mismatch}");
        }
        checked += 1;
    }
    assert!(checked > 0, "no corpus fixtures found");
}

#[test]
fn corpus_matches_mjml() {
    if !node_ready() {
        return;
    }
    check_corpus(JsRuntime::Node);
}

/// Host scripts staged in the temp directory.
fn staged_scripts() -> Vec<PathBuf> {
    std::fs::read_dir(std::env::temp_dir())
        .expect("temp dir")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("mjmx-host-"))
        })
        .collect()
}

#[test]
fn the_host_script_is_never_written_to_disk() {
    if !node_ready() {
        return;
    }
    for path in staged_scripts() {
        let _ = std::fs::remove_file(path);
    }
    let host = start("logs").expect("starts").expect("host");
    assert!(render(&host, "<mj-logs />").is_ok());
    assert_eq!(staged_scripts(), Vec::<PathBuf>::new());
}

fn fragment_error(body: &str) -> mjmx::Diagnostic {
    let host = start("fragment").expect("starts").expect("host");
    let source = in_column(body);
    let errors = render(&host, body).expect_err(body);
    assert_eq!(errors.len(), 1, "{errors:?}");
    let err = errors[0].clone();
    let start = err.labels[0].span.start as usize;
    let tag = body.split([' ', '>', '/']).next().unwrap_or_default();
    assert!(source[start..].starts_with(tag), "{err:?}");
    err
}

#[test]
fn fragments_render_under_a_column() {
    if !node_ready() {
        return;
    }
    let host = start("fragment").expect("starts").expect("host");
    let html = render(
        &host,
        "<mj-frag-text>hi</mj-frag-text><mj-frag-obj /><mj-frag-nest /><mj-frag-box />",
    )
    .expect("renders");
    for needle in [">hi</div>", ">obj</div>", ">in</div>", "<div class=\"fw\">"] {
        assert!(html.contains(needle), "{needle} in {html}");
    }
    let boxed = position(&html, "<div class=\"fw\">");
    assert!(position(&html, ">boxed</div>") > boxed, "{html}");
}

#[test]
fn fragment_width_follows_the_context() {
    if !node_ready() {
        return;
    }
    let host = start("fragment").expect("starts").expect("host");
    let html = render(&host, "<mj-frag-ctx />").expect("renders");
    assert!(html.contains("width=\"150\""), "{html}");

    let html = render_doc(
        &host,
        "<mjml><mj-body><mj-section><mj-column><mj-frag-img /></mj-column><mj-column><mj-text>x</mj-text></mj-column></mj-section></mj-body></mjml>",
    )
    .expect("renders");
    assert!(html.contains("width=\"250\""), "{html}");
}

#[test]
fn fragment_comments_stay_and_includes_go() {
    if !node_ready() {
        return;
    }
    let host = start("fragment").expect("starts").expect("host");
    let options = RenderOptions {
        keep_comments: false,
        ..RenderOptions::default()
    };
    let (html, _) = mjmx::render_with_components_diagnostics(
        &in_column("<mj-frag-comment />"),
        &options,
        &host,
    )
    .expect("renders");
    assert!(html.contains("<!-- c -->"), "{html}");
    assert!(html.contains(">t</div>"), "{html}");
}

#[test]
fn fragment_errors_point_at_the_plugin() {
    if !node_ready() {
        return;
    }
    for (body, message) in [
        (
            "<mj-frag-throw />",
            "in MJML returned by <mj-frag-throw>: <mj-frag-boom>: plugin error: boom from a fragment",
        ),
        (
            "<mj-frag-group />",
            "in MJML returned by <mj-frag-group>: a group at the top of a fragment is not supported",
        ),
        ("<mj-frag-bad />", "in MJML returned by <mj-frag-bad>: "),
        (
            "<mj-frag-unknown />",
            "in MJML returned by <mj-frag-unknown>: <mj-nope> is not a recognized",
        ),
        ("<mj-frag-opts />", "renderMJML options are not supported"),
        ("<mj-frag-self />", "renderMJML nested more than 32 levels"),
    ] {
        let err = fragment_error(body);
        assert!(err.message.contains(message), "{body}: {}", err.message);
    }
}

#[test]
fn a_fragment_from_a_host_rendered_child_names_that_child() {
    if !node_ready() {
        return;
    }
    let host = start("fragment").expect("starts").expect("host");
    let errors = render_doc(
        &host,
        "<mjml><mj-body><mj-wrapbox-frag><mj-frag-group /></mj-wrapbox-frag></mj-body></mjml>",
    )
    .expect_err("group fragment");
    assert!(
        errors[0]
            .message
            .starts_with("in MJML returned by <mj-frag-group>: "),
        "{:?}",
        errors[0]
    );
}

#[test]
fn a_non_ending_plugin_gets_its_text_content() {
    if !node_ready() {
        return;
    }
    let host = start("content").expect("starts").expect("host");
    let html = render(&host, "<mj-echo>  hi  </mj-echo>").expect("renders");
    assert!(html.contains("<p>[hi]</p>"), "{html}");
}

#[test]
fn true_and_false_attributes_arrive_as_booleans() {
    if !node_ready() {
        return;
    }
    let host = start("content").expect("starts").expect("host");
    let html = render(&host, "<mj-flag on=\"true\" />").expect("renders");
    assert!(html.contains("<p>boolean</p>"), "{html}");
}

#[test]
fn classes_nested_in_exports_load_like_mjml() {
    if !node_ready() {
        return;
    }
    let host = start("exports").expect("starts").expect("host");
    assert_eq!(host.names(), ["mj-deep"]);
}

fn host_case(dir: &str, config: &str) -> PathBuf {
    fixtures().join("_host").join(dir).join(config)
}

/// Render `body` in a column through the `_host/preprocess-throw` config, with the
/// case directory as the include base and includes on.
fn render_throwing(body: &str) -> Result<String, Vec<mjmx::Diagnostic>> {
    let config = host_case("preprocess-throw", ".mjmlconfig.js");
    let host = HostHandle::start(&HostConfig::new(&config))
        .expect("starts")
        .expect("host");
    let options = RenderOptions {
        file_path: Some(config.with_file_name("input.mjml")),
        ignore_includes: Some(false),
        ..RenderOptions::default()
    };
    mjmx::render_with_components_diagnostics(&in_column(body), &options, &host)
        .map(|(html, _)| html)
}

#[test]
fn preprocessors_run_on_the_source_in_order() {
    if !node_ready() {
        return;
    }
    let host = HostHandle::start(&HostConfig::new(host_case("preprocess", ".mjmlconfig.js")))
        .expect("starts")
        .expect("a config with only preprocessors still starts a host");
    let html = render(&host, "<mj-text>@@x@@</mj-text>").expect("renders");
    assert!(html.contains(">X12</div>"), "{html}");
}

#[test]
fn preprocessors_stay_off_for_a_discovered_config() {
    if !node_ready() {
        return;
    }
    let mut config = HostConfig::new(host_case("preprocess", ".mjmlconfig.js"));
    config.run_preprocessors = false;
    assert!(
        HostHandle::start(&config).expect("starts").is_none(),
        "no packages and no preprocessors to run means no host"
    );

    let mut json = HostConfig::new(host_case("preprocess-json", ".mjmlconfig"));
    json.run_preprocessors = false;
    assert!(HostHandle::start(&json).expect("starts").is_none());
}

#[test]
fn preprocessors_in_a_json_config_are_refused() {
    if !node_ready() {
        return;
    }
    match HostHandle::start(&HostConfig::new(host_case(
        "preprocess-json",
        ".mjmlconfig",
    ))) {
        Err(err @ HostError::InvalidPreprocessors(_)) => {
            assert!(err.to_string().contains(".mjmlconfig.js"), "{err}");
        }
        other => panic!("expected InvalidPreprocessors, got {other:?}"),
    }
}

#[test]
fn a_throwing_preprocessor_stops_the_render() {
    if !node_ready() {
        return;
    }
    for body in [
        "<mj-text>@@throw@@</mj-text>",
        "<mj-include path=\"./throw-part.mjml\" />",
    ] {
        let errors = render_throwing(body).expect_err(body);
        assert_eq!(errors.len(), 1, "{body}: {errors:?}");
        assert_eq!(
            errors[0].message, "preprocessor: boom from a preprocessor",
            "{body}"
        );
        assert!(
            errors[0]
                .help
                .as_deref()
                .is_some_and(|h| h.contains("boom from a preprocessor")),
            "{:?}",
            errors[0]
        );
    }
    let errors = render_throwing("<mj-text>@@undefined@@</mj-text>").expect_err("undefined");
    assert!(
        errors[0]
            .message
            .contains("a preprocessor returned undefined, not a string"),
        "{:?}",
        errors[0]
    );
}

fn slot_for(dir: &str) -> HostSlot {
    HostSlot::new(Some(HostConfig::new(host_case(dir, ".mjmlconfig"))))
}

#[test]
fn a_slot_without_config_has_no_host() {
    let mut slot = HostSlot::new(None);
    assert!(slot.prepare(Restart::IfNeeded).expect("no host").is_none());
    assert!(slot.config_path().is_none());
}

#[test]
fn a_failed_start_is_kept_until_retried() {
    let mut slot = slot_for("none");
    let first = slot.prepare(Restart::IfNeeded).expect_err("missing config");
    assert!(first.starts_with("plugin host:"), "{first}");
    assert_eq!(slot.prepare(Restart::Never).expect_err("kept"), first);
    assert!(slot.prepare(Restart::IfNeeded).is_err(), "IfNeeded retries");
}

#[test]
fn restart_now_replaces_the_host() {
    if !node_ready() {
        return;
    }
    let mut slot = slot_for("head");
    let with_label = "<mjml><mj-head><mj-head-thing label=\"x\" /></mj-head><mj-body><mj-section><mj-column><mj-ok /></mj-column></mj-section></mj-body></mjml>";
    let host = slot
        .prepare(Restart::IfNeeded)
        .expect("starts")
        .expect("host");
    assert!(
        render_doc(host, with_label)
            .expect("renders")
            .contains("<p>ok x</p>")
    );
    let host = slot.prepare(Restart::Now).expect("restarts").expect("host");
    let html = render(host, "<mj-ok />").expect("renders");
    assert!(
        html.contains("<p>ok unset</p>"),
        "a new process starts with fresh module state: {html}"
    );
}

#[test]
fn a_dead_host_is_restarted() {
    if !node_ready() {
        return;
    }
    let mut slot = slot_for("exit");
    let host = slot
        .prepare(Restart::IfNeeded)
        .expect("starts")
        .expect("host");
    assert!(
        render(host, "<mj-exit />").is_err(),
        "the host exits mid render"
    );
    assert!(host.is_dead());
    let host = slot
        .prepare(Restart::IfNeeded)
        .expect("restarts")
        .expect("host");
    assert!(!host.is_dead());
    let html = render(host, "<mj-alive />").expect("renders");
    assert!(html.contains("<p>alive</p>"), "{html}");
}

#[test]
fn tags_snapshot_lists_body_head_and_ending_tags() {
    if !node_ready() {
        return;
    }
    let host = start("head").expect("starts").expect("host");
    assert_eq!(
        host.tags(),
        PluginTags {
            body: vec!["mj-ok".into()],
            head: vec![
                "mj-head-thing".into(),
                "mj-head-add".into(),
                "mj-head-raw".into()
            ],
            ending: vec!["mj-ok".into()],
        }
    );
}

/// A throwing plugin is one diagnostic with its message, and the stack as help
/// (whatever the runtime's stack format).
fn check_plugin_error(runtime: JsRuntime) {
    let config = config_for(runtime, &host_case("throws", ".mjmlconfig"));
    let host = HostHandle::start(&config).expect("starts").expect("host");
    let errors = render(&host, "<mj-throws />").expect_err("throws");
    assert_eq!(errors.len(), 1, "{runtime}: {errors:?}");
    assert!(
        errors[0].message.contains("boom"),
        "{runtime}: {:?}",
        errors[0]
    );
    let help = errors[0].help.as_deref().unwrap_or("");
    assert!(
        !help.trim().is_empty(),
        "{runtime}: no stack: {:?}",
        errors[0]
    );
}

/// A host that exits mid render is restarted on the next `IfNeeded`.
fn check_dead_restart(runtime: JsRuntime) {
    let config = config_for(runtime, &host_case("exit", ".mjmlconfig"));
    let mut slot = HostSlot::new(Some(config));
    let host = slot
        .prepare(Restart::IfNeeded)
        .expect("starts")
        .expect("host");
    assert!(render(host, "<mj-exit />").is_err(), "{runtime}: exits");
    assert!(host.is_dead(), "{runtime}");
    let host = slot
        .prepare(Restart::IfNeeded)
        .expect("restarts")
        .expect("host");
    let html = render(host, "<mj-alive />").expect("renders");
    assert!(html.contains("<p>alive</p>"), "{runtime}: {html}");
}

#[test]
fn bun_corpus_matches_mjml() {
    if runtime_ready(JsRuntime::Bun) {
        check_corpus(JsRuntime::Bun);
    }
}

#[test]
fn deno_corpus_matches_mjml() {
    if runtime_ready(JsRuntime::Deno) {
        check_corpus(JsRuntime::Deno);
    }
}

#[test]
fn bun_never_installs_a_missing_mjml_core() {
    if runtime_ready(JsRuntime::Bun) {
        check_missing_core(JsRuntime::Bun, false);
    }
}

#[test]
fn deno_never_installs_a_missing_mjml_core() {
    if runtime_ready(JsRuntime::Deno) {
        check_missing_core(JsRuntime::Deno, false);
        check_missing_core(JsRuntime::Deno, true);
    }
}

#[test]
fn bun_plugin_errors_carry_a_stack() {
    if runtime_ready(JsRuntime::Bun) {
        check_plugin_error(JsRuntime::Bun);
    }
}

#[test]
fn deno_plugin_errors_carry_a_stack() {
    if runtime_ready(JsRuntime::Deno) {
        check_plugin_error(JsRuntime::Deno);
    }
}

#[test]
fn bun_dead_host_is_restarted() {
    if runtime_ready(JsRuntime::Bun) {
        check_dead_restart(JsRuntime::Bun);
    }
}

#[test]
fn deno_dead_host_is_restarted() {
    if runtime_ready(JsRuntime::Deno) {
        check_dead_restart(JsRuntime::Deno);
    }
}
