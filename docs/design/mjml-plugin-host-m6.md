# Plugin host, milestone 6: head plugins, mj-class map, plugin media queries

Implementation plan for milestone 6 of `mjml-plugin-host.md`. Status:
implemented, after two review rounds (findings and resolution in
`mjml-plugin-host-review.md`). Byte check: 86 fixtures at V4 and V5 identical.
Wasm: 461,911 to 462,418 bytes (+507). Deviations:

- The first build grew wasm by 16,130 bytes: the `BTreeMap` class map was
  11.6 KB of it. `ClassMap` became a sorted `Vec` of pairs (the host turns it
  into a JSON object), and the head pass and class map sit behind a new
  `mjmx-codegen` feature `plugins` (on for tests and for `mjmx-plugin-host`,
  off for wasm), as the architecture doc first proposed.
- The `ividence-mjml` golden failed only on whitespace in plugin CSS that
  js-beautify reformats. `mjmx-html-compare` now drops whitespace next to
  `{ } ; ,`, after `:` and before `!` inside `<style>` text, keeping
  descendant combinator spaces; tests first.
- A head failure's node index travels as a new `node` field on
  `HostError::Plugin`.

## Goal

Three corpus packages render html-compare equal to `mjml@5.4.0`, and plugins
can add media queries:

| package | what it needs | read from |
| --- | --- | --- |
| `@ividence/mjml@1.2312.3` | `mj-ividence`, a `HeadComponent` whose `handler()` writes a module level store (`lib/utils/store.js`); the body tags (`mj-ividence-tag`, `-skin`, `-open`) extend `IPEComponent`, whose `getAttribute` returns the stored value when the attribute is unset or equals the class default (`lib/utils/ipe.js:52-66`); `mj-ividence-tag` has `headStyle = (breakpoint) => …` | `lib/components/*.js` |
| `mjml-bar-chart@3.1.0` | reads `this.context.globalData.classes` (the `mj-class` map) in its constructor and spreads `classes['mjbc__title']` etc. into its styles, looked up by name; content is JSON on a non ending tag | `build/cjs/index.js:32, 71, 113-118` |
| `mjml-image-hover@1.0.5` | leaf with `componentHeadStyle`; matches today apart from whitespace (html-compare tolerance confirmed when its golden lands in step 3). Its `index.js` is ESM inside a CommonJS package, so a config names `lib/MjImageHover.js` | `components/MjImageHover.js` |

Checked by running each through real mjml 5.4.0 and today's mjmx:

- **ividence**: the body tags render with the package's default host
  (`ipe.programatik.email`) instead of the head's `host="ads.x.test"` and
  `context-id`, because no head handler ran.
- **bar-chart**: `<td class="mjbc__title" …>` lacks the `color:#ff0000` from
  `<mj-class name="mjbc__title" color="#ff0000">`: the host passes no
  `globalData.classes`.
- **Plugin media queries**: a plugin that subclasses `mjml-column` calls
  `addMediaQuery` (5b's `mj-cellcol` case); the host refuses with
  "milestone 6".

## How mjml runs the head

- `mjml-core/lib/index.js:799-800`: the head is processed before the body,
  with `parseMJML = identity` (`index.js:680-690`): no attribute cascade. A
  head component sees only its inline attributes (`mj-class` kept as an
  ordinary attribute) with empty `globalAttributes` and `rawAttrs`;
  `mjml-parser-xml` still converts `"true"`/`"false"` to booleans there.
- `HeadComponent.handlerChildren` (`createComponent.js:253-271`) builds each
  child through `initComponent` with the head context, calls `handler()`,
  then collects any `render()` output into `globalData.headRaw`.
- The head context carries `globalData` and `add(attr, ...params)`, which
  writes `globalData`. `@ividence/mjml`'s handler calls no `add`. Head
  children run in order, so a head plugin sees only what earlier siblings set;
  mjmx sends the final `breakpoint` and `classes` once (harmless for the
  corpus).
- `globalData.classes` maps each `mj-class` name to its attributes
  (`mjml-head-attributes`); body components see the same `globalData`.

## Codegen changes

1. **Head plugin hook.** `ComponentLookup` gains

   ```rust
   /// Registered head tags (mjml `HeadComponent`s). Empty by default.
   fn head_tags(&self) -> Vec<&str> { Vec::new() }
   /// Run the head plugins, in document order, before the body renders.
   fn run_head_plugins(&self, nodes: &[HostNode<'_>], globals: &PluginGlobals<'_>)
       -> Result<(), HeadPluginError> { Ok(()) }
   ```

   with `pub struct PluginGlobals<'c> { pub breakpoint: u32, pub classes:
   &'c ClassMap }` and `pub struct HeadPluginError { pub index: Option<usize>,
   pub diagnostic: Diagnostic }`. `render_impl` runs the pass after the
   `<mj-breakpoint>` override (`document.rs:227-229`) and before the body pass:
   it collects every **direct** element child of `mj-head` that is `Unknown`
   and in `head_tags()`, serializes each with a head serializer (inline
   attributes only, `mj-class` kept, empty global and raw layers, content by
   the `mjml_content` rule, id `-1`: head nodes are never requested back, so
   they take no `host_nodes` slot), and calls `run_head_plugins` once, skipped
   when there are none. The returned diagnostic is labelled on
   `nodes[index]`'s element when `index` is set, else on `mj-head`.
2. **Ending tags.** The umbrella's parse passes head tags too
   (`ending_tags` includes them), so a head plugin's body is kept verbatim.
3. **`mj-class` map.** `pub type ClassMap = BTreeMap<String, BTreeMap<String,
   String>>` (sorted keys: the registry is a `HashMap` and `serde_json` sorts
   object keys, so mjml's insertion order cannot be kept; bar-chart looks keys
   up by name). Built by `Semantic::class_map()` through a new accessor on
   `AttributesRegistry` (`attributes.rs`), computed once per render and only
   when a registry is attached, kept on `RenderContext`, read through
   `ComponentCx::class_map(&self) -> &ClassMap`. Recorded gaps: a valueless
   attribute is `""` in mjml but skipped here; an `mj-class` without `name`
   is stored under `"undefined"` in mjml; `classesDefault` (`mj-class`
   children) is not sent; booleans are converted in the host, as for nodes.
4. **Media queries.** `ComponentCx::add_media_query(&mut self, class: &str,
   width: &str, unit: &str)` registers mjml's column rule body (`width:
   {width}{unit} !important;\n        max-width: {width}{unit};`, the
   `ColumnWidth::media_query_body` format) through
   `RenderContext::add_media_query`. mjml keeps the last rule written for a
   class, mjmx the first (an existing behaviour, recorded).
5. Exports: `ClassMap`, `PluginGlobals`, `HeadPluginError` from codegen and the
   umbrella.

## Linter

`mjmx-linter` gains `lint_with_plugins(document, body: &BTreeSet<&str>, head:
&BTreeSet<&str>)`; `lint_with_components` calls it with an empty head set. A
registered head tag as a **direct** child of `mj-head` is valid; anywhere else
it is an error (`head plugin '<x>' is only valid directly inside <mj-head>`).
An `<mj-attributes>` row named after a head tag is a valid row (mjml's
`validTag` accepts any registered component). An unregistered unknown head
tag stays the unknown component error, and a head plugin tag in the body is a
render error too. The umbrella passes `head_tags()`. The full plugin linter
(types, `dependencies`) stays in milestone 8.

## Host crate changes

1. `HostHandle` keeps the `head` tags from `hello` and implements `head_tags`
   and `run_head_plugins`: one `head { nodes, globalData: { breakpoint:
   "{n}px", classes } }` request, expecting `ok {}`, with an `on_node` that
   refuses (as `init` does). An `err` reply carries `index` (the failing node)
   and `tagName`; the diagnostic is `<{tag}>: {err}` with the stack as help, as
   for body plugins. Host exit, timeout or a reply other than `ok {}` become
   `HeadPluginError { index: None, … }`.
2. `render` requests gain `globalData: { classes }`; host.mjs puts it on the
   render context's `globalData` beside `breakpoint`. Every other `globalData`
   field stays undefined, as today. Nested requests resend the map.
3. host.mjs `head`: for each node (booleans converted), the head class is
   constructed with `{ attributes, globalAttributes: {}, rawAttrs: {}, content,
   children, context: headContext, props: {} }` and `handler()` called, in
   order; then, if the class defines `render`, a non empty result throws
   `head plugin render() output is not supported`. The head context has
   `globalData` and `components`, and an `add(attr)` that throws `head plugin
   add('<attr>') is not supported`.
4. `addMediaQuery(className, { parsedWidth, unit })` records `{ width:
   String(parsedWidth), unit: String(unit) }` (so `NaN` stays `NaN`); a spec
   with no width or unit throws `a plugin media query needs a width`. The reply
   carries `mediaQueries: { class: { width, unit } }`, `PluginComponent` calls
   `cx.add_media_query`, and host.mjs's `mediaQueryRule` goes. The plugin
   render context sets no `gutter`, so mjml's gutter `padding` never appears.
   The "milestone 6" refusal in `plugin.rs` goes.
5. Recorded order gap: plugin media queries register after the round trip, so
   builtin children rendered during it register theirs first, where mjml
   registers the container's first. Same shape as the head style order gap.

## Fixtures and tests

- `npm install --save-exact @ividence/mjml@1.2312.3 mjml-bar-chart@3.1.0
  mjml-image-hover@1.0.5`.
- Corpus: `ividence-mjml/`: `mj-ividence` in the head with `context-id` and
  `host`, `mj-ividence-tag` (responsive) in a column, `mj-ividence-open` under
  the body, none setting `host` themselves; `mjml-bar-chart/`: an `mj-class`
  row for `mjbc__title` and a chart with two series; `mjml-image-hover/`: two
  hover images with different `hover-name`s.
- `_host/layout`: `mj-cellcol` (a `mjml-column` subclass) returns under a
  group, restoring 5b's `getWidthAsPixel` branch and plugin media queries in
  the golden.
- `_host/media`: becomes a positive test, its plugin registering `mj-x-50`
  through `addMediaQuery` and the output asserting the rule; a second plugin
  calls `addMediaQuery('y', {})` and asserts the width error.
  `plugin_media_queries_are_not_supported_yet` is replaced.
- `_host/head`: `mj-head-thing` becomes a handler storing
  `this.getAttribute('label')` in a module variable that body tag `mj-ok`
  echoes; `mj-head-add` calls `add('style', 'x')`; `mj-head-raw` renders
  `'<style>x</style>'`. Tests: the echo shows the label, also under
  `ValidationLevel::Strict`; `mj-head-add` and `mj-head-raw` give their errors
  labelled on their own element; `head_tags()` lists the three and `names()`
  none of them. `head_plugins_stay_unknown_while_body_tags_load` is replaced.
- Codegen unit tests: `run_head_plugins` receives only registered direct head
  children, in order, inline attributes only (an `mj-attributes` row for the
  tag does not reach it, `mj-class` stays), and is not called without any; an
  error with `index` is labelled on that element, without on `mj-head`;
  `class_map` with two rows, a repeated name and an empty registry;
  `add_media_query` emits the column rule format.
- Linter tests: a registered head tag directly in the head is clean; nested
  deeper or in the body, an error; a row named after it is clean;
  `lint_with_components` unchanged.
- Protocol tests: the head request sends `globalData.breakpoint` as `"{n}px"`;
  `err` with `index` maps to `HeadPluginError { index: Some(i) }`; exit,
  timeout and a non empty `ok` map to `index: None`; a `renderNode` during it
  is refused.
- Byte check identical; wasm size recorded, stop above 1,024 bytes growth.

## Steps

0. Byte and wasm baselines.
1. Codegen and linter (head hook, head serializer, class map, media queries,
   `lint_with_plugins`), with unit and linter tests. Verify: clippy, `cargo
   test --workspace`.
2. Host (head request, globals, media query replies) with protocol tests;
   `_host/head`, `_host/media`, `_host/layout` changes and goldens. Verify:
   `make plugin-test`.
3. Install the three packages; corpus fixtures; `make plugin-goldens`.
   Verify: `make plugin-test`.
4. Byte check, wasm, docs: `docs/plugins.md` (head plugins, `globalData.classes`,
   media queries; `add` and head `render()` unsupported; image-hover's config
   path; the order and class map gaps; plugin module state persists across
   documents in one host, as in one Node process); architecture doc
   (milestone 6 points here; its `writes`/`HeadOverrides`, keyed
   `head_styles`, snapshot accessors and plugin head names in
   `build_with_fonts` are not needed by the corpus; `django-block` inside
   `mj-head`, deferred from 5a, is not planned); `CLAUDE.md`. Verify: `make
   preflight`.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-codegen/src/custom.rs` | modify: `head_tags`, `run_head_plugins`, head serializer, `class_map`, `add_media_query`, types |
| `crates/mjmx-codegen/src/{document,context,lib}.rs` | modify: head pass, class map on the context, exports |
| `crates/mjmx-semantic/src/{lib,attributes}.rs` | modify: `class_map`, registry accessor |
| `crates/mjmx-linter/src/lib.rs` | modify: `lint_with_plugins`, tests |
| `crates/mjmx/src/lib.rs` | modify: head tags to the parser and linter, exports |
| `crates/mjmx-plugin-host/src/{lib,plugin,protocol}.rs`, `host/host.mjs`, `tests/host.rs` | modify |
| `fixtures/plugins/{package.json,package-lock.json}`, three corpus dirs, `_host/{head,media,layout}/` | create, modify |
| `docs/plugins.md`, `docs/design/mjml-plugin-host.md`, `CLAUDE.md` | modify |

## Out of scope

Head `add()` and head `render()` output (no corpus user); head style and media
query order inside plugin containers; mjml's grouping of identical media query
rules and its `[owa]` block (existing gaps that also reach plugin rules);
preprocessors (milestone 7); the plugin linter's types and `dependencies`
(milestone 8).
