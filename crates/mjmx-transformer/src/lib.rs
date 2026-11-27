//! MJML-to-MJML transform passes for `mjmx`.
//!
//! The AST is immutable arena references, so a "transform" is a **rebuild**: the pass
//! walks the source tree and constructs a new one through
//! [`AstBuilder`](mjmx_ast::AstBuilder), splicing in replacement nodes where needed.
//! The new tree shares the same arena (lifetime `'a`) as the input, so loaded content
//! parsed into that arena can be spliced directly.
//!
//! The only pass today is [`resolve_includes`], which expands `<mj-include>`:
//!
//! - **`type="mjml"`** (default) — load the file, parse it as a *fragment* (partials
//!   usually have no `<mjml>` root), recursively resolve includes inside it (tracked
//!   against that file's own directory), and splice its nodes in place of the
//!   `<mj-include>`.
//! - **`type="html"`** — wrap the loaded text in an `<mj-raw>` so it is emitted
//!   verbatim (mjml's passthrough behavior).
//! - **`type="css"`** — wrap the loaded text in an `<mj-style>` so it lands in the
//!   head `<style>` block (mjml's behavior).
//!
//! Loading is delegated to an [`IncludeLoader`]. [`LocalLoader`] (filesystem) is
//! always available; [`HttpLoader`] and [`CombinedLoader`] exist only behind the
//! non-default `http-loader` feature — see the [`http`] module for the security
//! rationale. The pass **never panics**: missing files, read errors, and include
//! cycles are reported as [`Diagnostic`]s and the offending include is skipped.
//!
//! The second pass is [`migrate`], the MJML v3 → v4 source migration.

#[cfg(feature = "http-loader")]
pub mod http;
mod loader;
mod migrate;

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use mjmx_allocator::Vec as ArenaVec;
use mjmx_ast::{AstBuilder, Attribute, Document, Element, Node};
use mjmx_diagnostics::Diagnostic;
use mjmx_span::Span;
use mjmx_syntax::MjmlTag;
use mjmx_traverse::{Visit, walk_element};

#[cfg(feature = "http-loader")]
pub use http::{CombinedLoader, HttpFetch, HttpLoader, UreqFetch, is_http_url};
pub use loader::{IncludeBase, IncludeLoader, Loaded, LocalLoader};
pub use migrate::migrate;

/// Options that govern *how* includes resolve, beyond *where* their paths point.
///
/// The default (`sandbox: false`, no roots) is the pre-5.x behaviour: any readable path
/// resolves and a failure is a hard diagnostic. [`resolve_includes`] and
/// [`resolve_includes_from`] use it; the `*_with` variants take an explicit one.
#[derive(Clone, Default)]
pub struct IncludeOptions<'p> {
    /// Enforce mjml 5.4.0's path sandbox: an include that resolves outside the base
    /// directory (widened by [`roots`](Self::roots)) is *denied* — replaced with an
    /// `<!-- mj-include denied -->` comment and a soft warning, rather than resolved or
    /// hard-errored. Applies only to filesystem bases; URL bases are never sandboxed.
    pub sandbox: bool,
    /// Extra directories the sandbox permits, on top of the including file's own
    /// directory. mjml's `includePath`. Ignored when [`sandbox`](Self::sandbox) is off.
    pub roots: Vec<PathBuf>,
    /// mjml's preprocessors, run on each loaded mjml partial before it is parsed (never
    /// on `css` or `html` includes, which mjml reads raw). An error stops the render.
    pub preprocess: Option<&'p Preprocess<'p>>,
}

/// A preprocessor run on an included mjml partial's text.
pub type Preprocess<'p> = dyn Fn(&str) -> Result<String, Diagnostic> + 'p;

impl std::fmt::Debug for IncludeOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncludeOptions")
            .field("sandbox", &self.sandbox)
            .field("roots", &self.roots)
            .field("preprocess", &self.preprocess.is_some())
            .finish()
    }
}

/// The invariant part of an include pass — the loader and the sandbox options — bundled
/// so the walk carries one reference instead of two through every frame.
struct Env<'e> {
    loader: &'e dyn IncludeLoader,
    opts: &'e IncludeOptions<'e>,
}

/// Resolve every `<mj-include>` in `document`, returning a rebuilt document and any
/// diagnostics gathered along the way.
///
/// `root_dir` is the directory the top-level document lives in; the first level of
/// includes is resolved relative to it, and nested includes relative to their own
/// parent file. If the document contains no includes it is rebuilt shallowly and no
/// I/O happens. This function never panics.
///
/// Uses default [`IncludeOptions`] (no sandbox); pass [`resolve_includes_with`] for
/// mjml 5's sandbox. Use [`resolve_includes_from`] when the base is not a local directory.
#[must_use]
pub fn resolve_includes<'a>(
    builder: &AstBuilder<'a>,
    document: &Document<'a>,
    loader: &dyn IncludeLoader,
    root_dir: &Path,
) -> (Document<'a>, Vec<Diagnostic>) {
    resolve_includes_with(
        builder,
        document,
        loader,
        root_dir,
        &IncludeOptions::default(),
    )
}

/// [`resolve_includes`] with explicit [`IncludeOptions`] — pass `sandbox: true` for
/// mjml 5.4.0's include sandbox.
#[must_use]
pub fn resolve_includes_with<'a>(
    builder: &AstBuilder<'a>,
    document: &Document<'a>,
    loader: &dyn IncludeLoader,
    root_dir: &Path,
    opts: &IncludeOptions,
) -> (Document<'a>, Vec<Diagnostic>) {
    resolve_includes_from_with(builder, document, loader, &IncludeBase::dir(root_dir), opts)
}

/// Like [`resolve_includes`], but the top-level document's base is given explicitly.
///
/// Pass an [`IncludeBase::Url`] when the document itself came off the network, so
/// its relative includes resolve against that URL instead of the filesystem.
#[must_use]
pub fn resolve_includes_from<'a>(
    builder: &AstBuilder<'a>,
    document: &Document<'a>,
    loader: &dyn IncludeLoader,
    root: &IncludeBase,
) -> (Document<'a>, Vec<Diagnostic>) {
    resolve_includes_from_with(builder, document, loader, root, &IncludeOptions::default())
}

/// [`resolve_includes_from`] with explicit [`IncludeOptions`]. The most general entry
/// point: caller-chosen base *and* sandbox behaviour.
#[must_use]
pub fn resolve_includes_from_with<'a>(
    builder: &AstBuilder<'a>,
    document: &Document<'a>,
    loader: &dyn IncludeLoader,
    root: &IncludeBase,
    opts: &IncludeOptions,
) -> (Document<'a>, Vec<Diagnostic>) {
    let mut diagnostics = Vec::new();

    // Fast path: nothing to expand, so avoid a deep rebuild and all I/O.
    if !contains_include(document) {
        let children = builder.vec_from_iter(document.children.iter().copied());
        return (builder.document(children, document.span), diagnostics);
    }

    let env = Env { loader, opts };
    let mut stack: Vec<String> = Vec::new();
    let children = rebuild_nodes(
        builder,
        &document.children,
        &env,
        root,
        &mut stack,
        &mut diagnostics,
    );
    (builder.document(children, document.span), diagnostics)
}

/// Drop every `<mj-include>` from `document` instead of resolving it — mjml's
/// `ignoreIncludes`.
///
/// This is *removal*, not a no-op: upstream's parser returns before building the node
/// (`mjml-parser-xml/src/index.js:238`), so an ignored include leaves nothing behind —
/// neither the tag nor the content it would have pulled in. No I/O happens, and a
/// document without includes is rebuilt shallowly.
#[must_use]
pub fn strip_includes<'a>(builder: &AstBuilder<'a>, document: &Document<'a>) -> Document<'a> {
    if !contains_include(document) {
        let children = builder.vec_from_iter(document.children.iter().copied());
        return builder.document(children, document.span);
    }
    let children = strip_nodes(builder, &document.children);
    builder.document(children, document.span)
}

/// Rebuild a node list with every `<mj-include>` removed, recursing into elements.
fn strip_nodes<'a>(builder: &AstBuilder<'a>, nodes: &[Node<'a>]) -> ArenaVec<'a, Node<'a>> {
    let mut out = builder.vec();
    for node in nodes {
        match node {
            Node::Element(el) if el.tag == MjmlTag::MjInclude => {}
            Node::Element(el) => {
                let attributes = builder.vec_from_iter(el.attributes.iter().copied());
                let children = strip_nodes(builder, &el.children);
                let rebuilt = builder.element(el.tag, el.raw_tag, attributes, children, el.span);
                out.push(builder.element_node(rebuilt));
            }
            other => out.push(*other),
        }
    }
    out
}

/// Whether the document contains any `<mj-include>` element (at any depth).
fn contains_include(document: &Document<'_>) -> bool {
    struct Finder {
        found: bool,
    }
    impl<'a> Visit<'a> for Finder {
        fn visit_element(&mut self, element: &Element<'a>) {
            if element.tag == MjmlTag::MjInclude {
                self.found = true;
                return; // no need to descend further
            }
            walk_element(self, element);
        }
    }
    let mut finder = Finder { found: false };
    finder.visit_document(document);
    finder.found
}

/// Rebuild a node list, expanding any `<mj-include>` in place.
fn rebuild_nodes<'a>(
    builder: &AstBuilder<'a>,
    nodes: &[Node<'a>],
    env: &Env,
    from: &IncludeBase,
    stack: &mut Vec<String>,
    diags: &mut Vec<Diagnostic>,
) -> ArenaVec<'a, Node<'a>> {
    let mut out = builder.vec();
    for node in nodes {
        match node {
            Node::Element(el) if el.tag == MjmlTag::MjInclude => {
                resolve_include(builder, el, env, from, stack, &mut out, diags);
            }
            Node::Element(el) => {
                let rebuilt = rebuild_element(builder, el, env, from, stack, diags);
                out.push(builder.element_node(rebuilt));
            }
            // Text and comment nodes are `Copy` leaves; carry them over unchanged.
            other => out.push(*other),
        }
    }
    out
}

/// Rebuild a single element, recursing into its children (attributes are `Copy`).
fn rebuild_element<'a>(
    builder: &AstBuilder<'a>,
    el: &Element<'a>,
    env: &Env,
    from: &IncludeBase,
    stack: &mut Vec<String>,
    diags: &mut Vec<Diagnostic>,
) -> &'a Element<'a> {
    let attributes = builder.vec_from_iter(el.attributes.iter().copied());
    let children = rebuild_nodes(builder, &el.children, env, from, stack, diags);
    builder.element(el.tag, el.raw_tag, attributes, children, el.span)
}

/// Expand one `<mj-include>` element, pushing the replacement node(s) onto `out`.
fn resolve_include<'a>(
    builder: &AstBuilder<'a>,
    el: &Element<'a>,
    env: &Env,
    from: &IncludeBase,
    stack: &mut Vec<String>,
    out: &mut ArenaVec<'a, Node<'a>>,
    diags: &mut Vec<Diagnostic>,
) {
    let Some(path) = el.attr("path") else {
        diags.push(
            Diagnostic::error("<mj-include> is missing a `path` attribute").with_label(
                el.span,
                "add a path=\"...\" pointing at the file to include",
            ),
        );
        return;
    };

    // mjml 5.4.0's sandbox: validate the path against the allowed roots *before* any I/O.
    // A denied path becomes an `<!-- mj-include denied -->` comment plus a soft warning,
    // so rendering continues — this is mjml's `denyInclude`, not a hard error. The
    // sandbox is filesystem-only, so a URL base skips it (`as_dir()` is `None`).
    //
    // On success the *canonicalized* target — not the raw attribute string — is what we
    // load. That closes the check→read window (a symlink swapped after the containment
    // check cannot redirect the read, since the read follows the already-resolved real
    // path) and makes a percent-encoded path load the file it decoded to. Scoped to the
    // sandbox, so the non-sandbox (v4) path reads the raw path exactly as before.
    let load_path: Cow<'_, str> = if env.opts.sandbox {
        match from.as_dir() {
            Some(dir) => match loader::sandbox_check(path, dir, &env.opts.roots) {
                loader::IncludeVerdict::Denied => {
                    out.push(builder.element_node(wrap_raw_text(
                        builder,
                        MjmlTag::MjRaw,
                        "mj-raw",
                        builder.vec(),
                        "<!-- mj-include denied -->",
                        el.span,
                    )));
                    diags.push(
                        Diagnostic::warning(format!(
                            "<mj-include path=\"{path}\"> was denied: it resolves outside the \
                             allowed include directories"
                        ))
                        .with_label(el.span, "add its directory to `include_path` to allow it"),
                    );
                    return;
                }
                // Fall back to the raw path only if the canonical path is not valid UTF-8
                // (a loader input is `&str`); such a path still passed the containment
                // check, so this is a correctness fallback, not a sandbox hole.
                loader::IncludeVerdict::Allowed(real) => real
                    .into_os_string()
                    .into_string()
                    .map_or(Cow::Borrowed(path), Cow::Owned),
            },
            None => Cow::Borrowed(path),
        }
    } else {
        Cow::Borrowed(path)
    };
    let load_path = load_path.as_ref();

    let include_type = el.attr("type").unwrap_or("mjml");

    match include_type {
        // Raw HTML passthrough: wrap in <mj-raw> so codegen emits it verbatim.
        "html" => match env.loader.load(load_path, from) {
            Ok(loaded) => out.push(builder.element_node(wrap_raw_text(
                builder,
                MjmlTag::MjRaw,
                "mj-raw",
                builder.vec(),
                &loaded.contents,
                el.span,
            ))),
            Err(diag) => push_load_failure(builder, env, from, el, path, diag, out, diags),
        },
        // CSS: wrap in <mj-style> so it lands in the head <style> block — or, when the
        // include is marked `css-inline="inline"`, in the inline bucket. mjml's parser
        // does exactly this: `attrs['css-inline'] === 'inline' ? { inline: 'inline' } : {}`
        // (mjml-parser-xml/index.js), again an exact-string comparison.
        "css" => match env.loader.load(load_path, from) {
            Ok(loaded) => {
                let mut attributes = builder.vec();
                if el.attr("css-inline") == Some("inline") {
                    attributes.push(builder.attribute(
                        builder.atom("inline"),
                        Some(builder.atom("inline")),
                        el.span,
                    ));
                }
                out.push(builder.element_node(wrap_raw_text(
                    builder,
                    MjmlTag::MjStyle,
                    "mj-style",
                    attributes,
                    &loaded.contents,
                    el.span,
                )))
            }
            Err(diag) => push_load_failure(builder, env, from, el, path, diag, out, diags),
        },
        // Default: an MJML fragment, parsed and spliced (with cycle detection). `path` is
        // kept for diagnostics; `load_path` is what is actually read.
        _ => resolve_mjml_include(builder, el, path, load_path, env, from, stack, out, diags),
    }
}

/// Report a load failure for an include that passed the sandbox (or ran without one).
///
/// Under mjml 5's sandbox a read failure is soft: an `<!-- mj-include fails to read ...
/// -->` comment plus a warning, so the render continues (a sandbox-allowed path exists,
/// so this is rare — a permission error or a directory). Without the sandbox (pre-5.x)
/// it stays a hard, render-blocking error, as before.
#[allow(clippy::too_many_arguments)]
fn push_load_failure<'a>(
    builder: &AstBuilder<'a>,
    env: &Env,
    from: &IncludeBase,
    el: &Element<'a>,
    path: &str,
    diag: Diagnostic,
    out: &mut ArenaVec<'a, Node<'a>>,
    diags: &mut Vec<Diagnostic>,
) {
    if env.opts.sandbox {
        let abs = from
            .as_dir()
            .map_or_else(|| PathBuf::from(path), |dir| dir.join(path));
        let comment = format!(
            "<!-- mj-include fails to read file : {path} at {} -->",
            abs.display()
        );
        out.push(builder.element_node(wrap_raw_text(
            builder,
            MjmlTag::MjRaw,
            "mj-raw",
            builder.vec(),
            &comment,
            el.span,
        )));
        diags.push(
            Diagnostic::warning(format!("<mj-include path=\"{path}\"> could not be read"))
                .with_label(el.span, "the include was skipped"),
        );
    } else {
        diags.push(annotate(diag, el.span, path));
    }
}

/// Expand a `type="mjml"` include: load, parse as a fragment, recurse, splice.
///
/// `load_path` is the path actually read (canonicalized under the sandbox); `path` is
/// the raw attribute, kept for diagnostics.
#[allow(clippy::too_many_arguments)]
fn resolve_mjml_include<'a>(
    builder: &AstBuilder<'a>,
    el: &Element<'a>,
    path: &str,
    load_path: &str,
    env: &Env,
    from: &IncludeBase,
    stack: &mut Vec<String>,
    out: &mut ArenaVec<'a, Node<'a>>,
    diags: &mut Vec<Diagnostic>,
) {
    // The loader owns resolution, so it also owns the cycle identity: only it knows
    // how to canonicalize (a real path via the filesystem, a normalized absolute URL
    // over HTTP). That means the load happens first and the identity is checked
    // after — one redundant fetch/read closes a cycle, and recursion still stops
    // because the identity is already on the stack.
    let loaded = match env.loader.load(load_path, from) {
        Ok(loaded) => loaded,
        Err(diag) => {
            push_load_failure(builder, env, from, el, path, diag, out, diags);
            return;
        }
    };

    if stack.contains(&loaded.id) {
        diags.push(
            Diagnostic::error(format!("include cycle: {}", cycle_chain(stack, &loaded.id)))
                .with_label(
                    el.span,
                    "this <mj-include> re-enters a file already being resolved",
                )
                .with_help("break the cycle so the include graph is acyclic"),
        );
        return;
    }

    // mjml runs its preprocessors on every partial it parses. A failure is fatal there,
    // so it is an error here, kept apart from the sandbox's soft load failures.
    let contents = match env.opts.preprocess {
        None => loaded.contents,
        Some(preprocess) => match preprocess(&loaded.contents) {
            Ok(text) => text,
            Err(diag) => {
                let mut error = Diagnostic::error(diag.message)
                    .with_label(el.span, "preprocessing this partial failed");
                error.help = diag.help;
                diags.push(error);
                return;
            }
        },
    };

    // Copy the loaded source into the arena so the parsed nodes can share lifetime 'a.
    let source = builder.atom(&contents).as_str();
    let parsed = mjmx_parser::parse(source, builder.allocator());
    // Surface malformed-partial diagnostics (spans are relative to the partial).
    diags.extend(parsed.errors);

    stack.push(loaded.id);
    let children = rebuild_nodes(
        builder,
        &parsed.document.children,
        env,
        &loaded.base,
        stack,
        diags,
    );
    stack.pop();

    out.extend(children.iter().copied());
}

/// Build an element of `tag` whose single child is `content` as a verbatim text node.
fn wrap_raw_text<'a>(
    builder: &AstBuilder<'a>,
    tag: MjmlTag,
    raw_tag: &str,
    attributes: ArenaVec<'a, Attribute<'a>>,
    content: &str,
    span: Span,
) -> &'a Element<'a> {
    let text = builder.text(builder.atom(content), span);
    let children = builder.vec_from_iter([builder.text_node(text)]);
    builder.element(tag, builder.atom(raw_tag), attributes, children, span)
}

/// Attach the offending include's span to a loader diagnostic.
fn annotate(diag: Diagnostic, span: Span, path: &str) -> Diagnostic {
    diag.with_label(
        span,
        format!("<mj-include path=\"{path}\"> could not be resolved"),
    )
}

/// Render the current cycle as `a -> b -> a` using short names for readability.
fn cycle_chain(stack: &[String], repeated: &str) -> String {
    let mut parts: Vec<&str> = stack.iter().map(|id| display_name(id)).collect();
    parts.push(display_name(repeated));
    parts.join(" -> ")
}

/// A short label for an include identity: the last path/URL segment, else the whole
/// thing. Works for both local paths and URLs since both are `/`-separated.
fn display_name(id: &str) -> &str {
    id.rsplit('/').find(|s| !s.is_empty()).unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mjmx_allocator::Allocator;
    use mjmx_diagnostics::Severity;
    use std::collections::HashMap;
    use std::path::PathBuf;

    /// An in-memory loader for tests: maps an absolute path key to file contents.
    ///
    /// Paths are treated lexically (no real filesystem), and each file's directory is
    /// its parent, so relative nested includes resolve the same way the real loader
    /// would. Keys are the lexically-joined paths the transformer produces.
    struct MemLoader {
        files: HashMap<PathBuf, String>,
    }

    impl IncludeLoader for MemLoader {
        fn load(&self, path: &str, from: &IncludeBase) -> Result<Loaded, Diagnostic> {
            let from_dir = from
                .as_dir()
                .ok_or_else(|| Diagnostic::error("MemLoader needs a directory base"))?;
            let full = normalize(&from_dir.join(path));
            match self.files.get(&full) {
                Some(contents) => {
                    let dir = full.parent().unwrap_or(from_dir).to_path_buf();
                    Ok(Loaded {
                        contents: contents.clone(),
                        base: IncludeBase::Dir(dir),
                        id: full.display().to_string(),
                    })
                }
                None => Err(Diagnostic::error(format!(
                    "no such file: {}",
                    full.display()
                ))),
            }
        }
    }

    /// Lexically normalize `.`/`..` segments so join keys match (no I/O).
    fn normalize(p: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for comp in p.components() {
            use std::path::Component;
            match comp {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                other => out.push(other.as_os_str()),
            }
        }
        out
    }

    fn count_tag(nodes: &[Node<'_>], tag: MjmlTag) -> usize {
        nodes
            .iter()
            .filter_map(Node::as_element)
            .map(|el| {
                (if el.tag == tag { 1 } else { 0 })
                    + count_tag(&el.children.iter().copied().collect::<Vec<_>>(), tag)
            })
            .sum()
    }

    /// The first element with `tag` anywhere in the tree, depth-first.
    fn find_tag<'a>(nodes: &[Node<'a>], tag: MjmlTag) -> Option<&'a Element<'a>> {
        nodes.iter().filter_map(Node::as_element).find_map(|el| {
            if el.tag == tag {
                Some(el)
            } else {
                find_tag(&el.children.iter().copied().collect::<Vec<_>>(), tag)
            }
        })
    }

    /// Every text node's value, in tree order.
    fn all_text(nodes: &[Node<'_>], out: &mut String) {
        for node in nodes {
            match node {
                Node::Text(text) => out.push_str(text.value.as_str()),
                Node::Element(el) => {
                    all_text(&el.children.iter().copied().collect::<Vec<_>>(), out);
                }
                Node::Comment(_) => {}
            }
        }
    }

    fn marker_to_x(text: &str) -> Result<String, Diagnostic> {
        Ok(text.replace("@@x@@", "X"))
    }

    #[test]
    fn preprocess_runs_on_mjml_partials_only() {
        let alloc = Allocator::new();
        let builder = AstBuilder::new(&alloc);
        let files = HashMap::from([
            (
                PathBuf::from("/proj/part.mjml"),
                "<mj-text>part @@x@@</mj-text>".to_string(),
            ),
            (
                PathBuf::from("/proj/a.css"),
                ".a{content:'@@x@@'}".to_string(),
            ),
            (PathBuf::from("/proj/b.html"), "<p>@@x@@</p>".to_string()),
        ]);
        let loader = MemLoader { files };
        let ret = mjmx_parser::parse(
            "<mjml><mj-head><mj-include path=\"./a.css\" type=\"css\" /></mj-head><mj-body><mj-include path=\"./part.mjml\" /><mj-include path=\"./b.html\" type=\"html\" /></mj-body></mjml>",
            &alloc,
        );
        let opts = IncludeOptions {
            preprocess: Some(&marker_to_x),
            ..IncludeOptions::default()
        };
        let (doc, diags) =
            resolve_includes_with(&builder, &ret.document, &loader, Path::new("/proj"), &opts);
        assert!(diags.is_empty(), "{diags:?}");
        let mut text = String::new();
        all_text(&doc.children, &mut text);
        assert!(text.contains("part X"), "{text}");
        assert!(text.contains(".a{content:'@@x@@'}"), "{text}");
        assert!(text.contains("<p>@@x@@</p>"), "{text}");
    }

    #[test]
    fn a_preprocess_failure_is_an_error_even_in_the_sandbox() {
        let dir = std::env::temp_dir().join(format!("mjmx-pre-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("part.mjml"), "<mj-text>x</mj-text>").expect("part");
        let fail = |_: &str| -> Result<String, Diagnostic> {
            Err(Diagnostic::error("preprocessor: boom").with_help("at x"))
        };
        let alloc = Allocator::new();
        let builder = AstBuilder::new(&alloc);
        let ret = mjmx_parser::parse(
            "<mjml><mj-body><mj-include path=\"./part.mjml\" /></mj-body></mjml>",
            &alloc,
        );
        for sandbox in [false, true] {
            let opts = IncludeOptions {
                sandbox,
                preprocess: Some(&fail),
                ..IncludeOptions::default()
            };
            let (_, diags) =
                resolve_includes_with(&builder, &ret.document, &LocalLoader, &dir, &opts);
            assert_eq!(diags.len(), 1, "{diags:?}");
            assert_eq!(diags[0].severity, Severity::Error);
            assert_eq!(diags[0].message, "preprocessor: boom");
            assert_eq!(diags[0].help.as_deref(), Some("at x"));
            assert_eq!(diags[0].labels.len(), 1);
        }
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn nested_include_inlines() {
        let alloc = Allocator::new();
        let builder = AstBuilder::new(&alloc);
        let root = PathBuf::from("/proj");
        let files = HashMap::from([
            (
                PathBuf::from("/proj/inner.mjml"),
                "<mj-text>deep</mj-text>".to_string(),
            ),
            (
                PathBuf::from("/proj/outer.mjml"),
                "<mj-section><mj-column><mj-include path=\"./inner.mjml\" /></mj-column></mj-section>"
                    .to_string(),
            ),
        ]);
        let loader = MemLoader { files };

        let ret = mjmx_parser::parse(
            "<mjml><mj-body><mj-include path=\"./outer.mjml\" /></mj-body></mjml>",
            &alloc,
        );
        let (doc, diags) = resolve_includes(&builder, &ret.document, &loader, &root);

        assert!(diags.is_empty(), "expected no diagnostics, got {diags:?}");
        // The mj-include nodes are gone; the section + inner text are spliced in.
        assert_eq!(count_tag(&doc.children, MjmlTag::MjInclude), 0);
        assert_eq!(count_tag(&doc.children, MjmlTag::MjSection), 1);
        assert_eq!(count_tag(&doc.children, MjmlTag::MjText), 1);
    }

    #[test]
    fn cycle_is_reported_without_hanging() {
        let alloc = Allocator::new();
        let builder = AstBuilder::new(&alloc);
        let root = PathBuf::from("/proj");
        let files = HashMap::from([
            (
                PathBuf::from("/proj/a.mjml"),
                "<mj-include path=\"./b.mjml\" />".to_string(),
            ),
            (
                PathBuf::from("/proj/b.mjml"),
                "<mj-include path=\"./a.mjml\" />".to_string(),
            ),
        ]);
        let loader = MemLoader { files };

        let ret = mjmx_parser::parse("<mj-include path=\"./a.mjml\" />", &alloc);
        let (_doc, diags) = resolve_includes(&builder, &ret.document, &loader, &root);

        assert!(
            diags
                .iter()
                .any(|d| d.severity == Severity::Error && d.message.contains("cycle")),
            "expected a cycle diagnostic, got {diags:?}"
        );
    }

    #[test]
    fn missing_file_is_reported() {
        let alloc = Allocator::new();
        let builder = AstBuilder::new(&alloc);
        let root = PathBuf::from("/proj");
        let loader = MemLoader {
            files: HashMap::new(),
        };

        let ret = mjmx_parser::parse(
            "<mjml><mj-body><mj-include path=\"./nope.mjml\" /></mj-body></mjml>",
            &alloc,
        );
        let (doc, diags) = resolve_includes(&builder, &ret.document, &loader, &root);

        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Error);
        // The unresolved include is dropped, not left in the tree.
        assert_eq!(count_tag(&doc.children, MjmlTag::MjInclude), 0);
    }

    #[test]
    fn html_include_becomes_raw() {
        let alloc = Allocator::new();
        let builder = AstBuilder::new(&alloc);
        let root = PathBuf::from("/proj");
        let files = HashMap::from([(PathBuf::from("/proj/snippet.html"), "<p>hi</p>".to_string())]);
        let loader = MemLoader { files };

        let ret = mjmx_parser::parse(
            "<mjml><mj-body><mj-section><mj-column>\
             <mj-include path=\"./snippet.html\" type=\"html\" /></mj-column></mj-section></mj-body></mjml>",
            &alloc,
        );
        let (doc, diags) = resolve_includes(&builder, &ret.document, &loader, &root);

        assert!(diags.is_empty(), "got {diags:?}");
        assert_eq!(count_tag(&doc.children, MjmlTag::MjRaw), 1);
    }

    #[test]
    fn css_include_becomes_style() {
        let alloc = Allocator::new();
        let builder = AstBuilder::new(&alloc);
        let root = PathBuf::from("/proj");
        let files = HashMap::from([(
            PathBuf::from("/proj/theme.css"),
            ".a{color:red}".to_string(),
        )]);
        let loader = MemLoader { files };

        let ret = mjmx_parser::parse(
            "<mjml><mj-head><mj-include path=\"./theme.css\" type=\"css\" /></mj-head><mj-body></mj-body></mjml>",
            &alloc,
        );
        let (doc, diags) = resolve_includes(&builder, &ret.document, &loader, &root);

        assert!(diags.is_empty(), "got {diags:?}");
        assert_eq!(count_tag(&doc.children, MjmlTag::MjStyle), 1);
    }

    #[test]
    fn css_include_forwards_css_inline() {
        // mjml's parser: `attrs['css-inline'] === 'inline' ? { inline: 'inline' } : {}`,
        // so only the literal string marks the synthesised <mj-style> as inline.
        for (attr, expected) in [
            ("", None),
            (" css-inline=\"inline\"", Some("inline")),
            (" css-inline=\"true\"", None),
        ] {
            let alloc = Allocator::new();
            let builder = AstBuilder::new(&alloc);
            let root = PathBuf::from("/proj");
            let files = HashMap::from([(
                PathBuf::from("/proj/theme.css"),
                ".a{color:red}".to_string(),
            )]);
            let loader = MemLoader { files };

            let src = format!(
                "<mjml><mj-head><mj-include path=\"./theme.css\" type=\"css\"{attr} /></mj-head><mj-body></mj-body></mjml>"
            );
            let ret = mjmx_parser::parse(builder.atom(&src).as_str(), &alloc);
            let (doc, diags) = resolve_includes(&builder, &ret.document, &loader, &root);
            assert!(diags.is_empty(), "got {diags:?}");

            let style = find_tag(&doc.children, MjmlTag::MjStyle).expect("an <mj-style>");
            assert_eq!(style.attr("inline"), expected, "for `{attr}`");
        }
    }

    #[test]
    fn no_include_is_noop_passthrough() {
        let alloc = Allocator::new();
        let builder = AstBuilder::new(&alloc);
        let root = PathBuf::from("/proj");
        let loader = LocalLoader;

        let ret = mjmx_parser::parse(
            "<mjml><mj-body><mj-section><mj-column><mj-text>x</mj-text></mj-column></mj-section></mj-body></mjml>",
            &alloc,
        );
        let (doc, diags) = resolve_includes(&builder, &ret.document, &loader, &root);
        assert!(diags.is_empty());
        assert_eq!(count_tag(&doc.children, MjmlTag::MjText), 1);
    }
}
