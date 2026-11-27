# Plugin host, milestone 4: renderMJML fragments

Implementation plan for milestone 4 of `mjml-plugin-host.md`. Status:
implemented, after two review rounds (findings and resolution in
`mjml-plugin-host-review.md`). Byte check: 86 fixtures at V4 and V5 identical.
Wasm: 460,662 to 460,671 bytes (+9). All four goldens matched with no head
order fallout, so none moved to milestone 6. Deviation: the `_host/fragment`
plugins share one file with a small class factory.

## Goal

A plugin that returns `this.renderMJML(str)` renders, and the output is
html-compare equal to `mjml@5.4.0`. Targets, read from their published source
(checked again against the installed copies in step 3):

| package | call | where it sits |
| --- | --- | --- |
| `mjml-qr-code@2.0.1` (`lib/MjQrCode.js`) | `renderMJML('<mj-image …></mj-image>')` | `mj-column` |
| `mjml-chartjs@1.0.0` (`lib/MjChartjs.js`) | `renderMJML('<mj-image …></mj-image>')` | `mj-column` |
| `mjml-chart@6.1.381` (`lib/index.js`) | `renderMJML('<mj-image … />')` | `mj-column` |
| `mjml-signoff@1.2.3` (`lib/index.js`) | `renderMJML('<mj-section mj-class="signoff" …>…</mj-section>')` | `mj-body` |

qr-code and chartjs have no `main`; a config names the file
(`"mjml-qr-code/lib/MjQrCode.js"`). All four depend on `mjml-core@^4`, so each
brings its own `mjml-core` copy, as `mjml-marketo` does.

`mjml-bullet-list` moves to milestone 5: its fragment is a bare `<mj-column>`
with no section around it. Run through real mjml 5.4.0, that column gets no
`props` (`nonRawSiblings` undefined), so its class is `mj-column-px-NaN` and
its children see `containerWidth: "NaNpx"`. Matching that needs milestone 5's
child props with an "absent" state.

## How mjml does it

- `renderMJML(mjml, options = {})` on mjml-core's `Component`
  (`createComponent.js:84-94`, same in 4.18.0): for a string, it parses
  `<fragment>${mjml}</fragment>` with `{ ...options, components, ignoreIncludes:
  true }`, so plugin ending tags keep their bodies and the document's
  `keepComments` never applies (the parser default, keep, does). It returns the
  concatenated `this.context.processing(child, this.context)` of the fragment's
  children. For an object it returns `this.context.processing(mjml,
  this.context)`.
- `context.processing` is the body processor (`mjml-core/lib/index.js:680-699,
  771`): `applyAttributes` (the `mj-attributes` row, `mj-class`, inline), then
  `initComponent` and `render()`. No wrapper is written: a fragment `mj-image`
  returns mjml's `render()` output, the cell coming only from the column around
  the plugin. Verified on `mjml-qr-code`: its `<img>` sits in exactly one
  `<td style="font-size:0px;word-break:break-word;">`.
- Children get the plugin's own `context`, so `containerWidth` is the plugin's.
- A comment in the fragment becomes `mj-raw` with `<!--data-->`; `mj-include`
  is dropped at any depth (`mjml-parser-xml/lib/index.js:282`).

## Deliberate divergences

mjmx's rule is strict with a good diagnostic (`CLAUDE.md`, custom components),
so inside a fragment:

- an unknown tag is an error; mjml's `initComponent` returns `null` and the tag
  renders as nothing;
- a parse error (an unclosed tag) is an error; htmlparser2 repairs silently;
- a non empty `options` argument to `renderMJML` is an error in the host
  (`renderMJML options are not supported`); no corpus package passes one.

## Codegen changes

1. **Allocator.** `RenderContext` gains `pub(crate) allocator: Option<&'a
   Allocator>` and `pub fn set_allocator(&mut self, allocator: &'a Allocator)`,
   mirroring `set_components`. `render_impl` and
   `render_document_with_inline_css_and_components` gain a last parameter
   `allocator: Option<&'a Allocator>`; `render_document_with_inline_css`,
   `render_document` and `render_document_with_sourcemap` pass `None`, and the
   umbrella's `render_source` passes `Some(&allocator)`, the arena it already
   parses into. `mjmx-allocator` and `mjmx-parser` become normal dependencies of
   `mjmx-codegen` (both are already in the wasm build through the umbrella).
2. **Fragment state.** `RenderContext` gains `pub(crate) fragment_depth: u32`.
   `const MAX_FRAGMENT_DEPTH: u32 = 32`.
3. **Rendering a fragment.**

   ```rust
   /// Render `mjml` as mjml's `renderMJML` would, for plugin `tag` running
   /// under the element this `cx` wraps: parsed inside `<fragment>`, each child
   /// rendered with no wrapper at `container_width` (mjml's `containerWidth`).
   pub fn render_mjml(&mut self, tag: &str, mjml: &str, container_width: &str)
       -> Result<String, Diagnostic>;
   ```

   `tag` is the plugin that called `renderMJML`. It is the `cx` element's own
   tag, except for a plugin child that milestone 3 renders inside Node, whose
   request reaches the outer plugin's round trip.

   - Errors, each relabelled as below: no allocator (`renderMJML needs the
     umbrella render path`); `fragment_depth` at `MAX_FRAGMENT_DEPTH`
     (`renderMJML nested more than 32 levels`); a width with no leading digit
     (`parse_width`, milestone 3); the first of `parse_with`'s errors.
   - The text `<fragment>` + `mjml` + `</fragment>` is copied into the arena
     with `alloc_str` and parsed with `parse_with`, `extra_ending` = the
     registry's `ending_tags()`.
   - While rendering, `fragment_depth` is incremented, `container_width` set to
     the parsed width, and `options.keep_comments` forced to `true` (mjml keeps
     comments in fragments whatever the document says); all three are restored
     on both paths. The fragment's children render through `render_children`
     with `ParentKind::Body` and `render_bare`. `mj-column` and `mj-group`
     children are an error (`columns at the top of a fragment arrive in
     milestone 5`). A plugin tag dispatches as usual, so it renders through the
     host again (nested).
   - `dispatch` gains an arm: `MjmlTag::MjInclude` renders nothing when
     `fragment_depth > 0`, so includes are dropped at any depth.
   - **Relabel.** A fragment has no place in the document source, so every
     diagnostic from the steps above, its own or a nested one, becomes: message
     prefixed `in MJML returned by <tag>: `, labels replaced by one label
     `plugin component` on this element's span, `help` kept. Nested fragments
     prefix once per level.
   - Fragment spans are offsets into the fragment text and are never shown:
     the relabel replaces them, and `render_document_with_sourcemap` takes no
     registry, so a fragment cannot reach a source map. The architecture doc's
     `base_offset` and `host_stack` are therefore not needed and are dropped.
4. The fragment's elements live in the document arena (`'a`), so a plugin
   container inside a fragment numbers its children into `host_nodes` like any
   other element.
5. `custom.rs` module and `ComponentCx` docs: the ABI now includes the plugin
   host hooks (`child_nodes`, `render_node`, `render_mjml`); the "nothing of
   mjml-core's plugin surface" sentence is rewritten to say these exist for the
   host and native components need none of them.

## Host crate changes

1. **Protocol.** `renderNode` carries exactly one of `node` (an id) and `mjml`
   (a string, with `tagName`); both or neither, or `mjml` without `tagName`, is
   a protocol error. `on_node` becomes `&mut dyn FnMut(NodeRef<'_>, &str) ->
   Result<String, Diagnostic>` with

   ```rust
   pub(crate) enum NodeRef<'s> { Id(i64), Mjml { tag: &'s str, mjml: &'s str } }
   ```

   `PluginComponent` maps `Id` to `cx.render_node` and `Mjml` to
   `cx.render_mjml`. The `init` closure in `lib.rs` answers both variants with
   an error.
2. **host.mjs.**
   - At load, for each plugin class, walk its prototype chain to the
     prototype named `BodyComponent`, take its parent (mjml-core's
     `Component.prototype` for that copy), and patch `renderMJML` there once
     per copy, never on the plugin class. A string sends
     `call("renderNode", { mjml, tagName: this.constructor.getTagName(),
     context: { containerWidth: String(this.context.containerWidth) } })` and
     returns its `html`; an object calls `this.context.processing(mjml,
     this.context)`; a non empty `options` throws.
   - The render `context` gains `processing(node, ctx)`, which sends
     `renderNode { mjml: jsonToXML({ attributes: {}, ...node }), tagName,
     context: { containerWidth: String((ctx || context).containerWidth) } }`
     with the main `mjml-core`'s `lib/helpers/jsonToXML` (present in 4.18.0 and
     5.4.0). `tagName` is the plugin being rendered. `jsonToXML` does not escape
     attribute values; a `"` in a value breaks the fragment parse (a known
     limit, as in mjml, whose `rawXML` path has the same flaw).

## Fixtures and tests

- `npm install --save-exact mjml-qr-code@2.0.1 mjml-chartjs@1.0.0
  mjml-chart@6.1.381 mjml-signoff@1.2.3` in `fixtures/plugins`.
- One corpus fixture per package (`input.mjml`, `.mjmlconfig`, `expected.html`
  from `make plugin-goldens`): qr-code and chartjs with an explicit `value` /
  `chart` and one image attribute override; chart with `cht`, `chd`, `chs`;
  signoff with `name`, `closing`, `image-src` and an `<mj-attributes><mj-class
  name="signoff" …>` row carrying attributes only (class defaults from
  `mj-class` children are milestone 5), so the fragment's `mj-class` resolves
  through the document's head. If a golden fails only on head style order, that
  package moves to milestone 6 and the plan records it.
- `_host/fragment`, one config of test plugins:
  - `mj-frag-text`: `renderMJML('<mj-text>' + content + '</mj-text>')`, ending
    tag;
  - `mj-frag-obj`: `renderMJML({ tagName: 'mj-text', attributes: {}, content:
    'obj' })`;
  - `mj-frag-ctx`: `this.context.processing({ tagName: 'mj-image', attributes:
    { src: 'https://x.test/i.png' } }, { ...this.context, containerWidth:
    '200px' })`;
  - `mj-frag-nest`: `renderMJML('<mj-frag-text>in</mj-frag-text>')`;
  - `mj-frag-box`: `renderMJML('<mj-frag-wrap><mj-text>boxed</mj-text></mj-frag-wrap>')`,
    where `mj-frag-wrap` is a container calling `renderChildren()`, so a
    fragment element is numbered and fetched back by id;
  - `mj-frag-throw`: `renderMJML('<mj-frag-boom />')`, where `mj-frag-boom`
    throws;
  - `mj-frag-self`: `renderMJML('<mj-frag-self />')`;
  - `mj-frag-col`: `renderMJML('<mj-column></mj-column>')`;
  - `mj-frag-bad`: `renderMJML('<mj-text>')`;
  - `mj-frag-unknown`: `renderMJML('<mj-nope />')`;
  - `mj-frag-opts`: `renderMJML('<mj-text>x</mj-text>', { keepComments: false })`;
  - `mj-frag-comment`: `renderMJML('<!-- c --><mj-section><mj-include
    path="x.mjml" /><mj-column><mj-text>t</mj-text></mj-column></mj-section>')`;
  - `mj-frag-img`: `renderMJML('<mj-image src="https://x.test/i.png" />')`.
- Tests in `tests/host.rs`:
  - text, object and nested fragments render under a column;
  - `mj-frag-ctx` gets `width="150"` (200px less 2 x 25px padding);
  - `mj-frag-box` output contains `boxed` inside the wrapper;
  - `mj-frag-img` in one of two columns of a 600px section gets `width="250"`
    (checked against real mjml when the test is written);
  - a fragment from a host rendered plugin child
    (`<mj-wrapbox-frag><mj-frag-col /></mj-wrapbox-frag>`, `mj-wrapbox-frag`
    calling `renderChildren()`) names `<mj-frag-col>`, not the wrapper;
  - `mj-frag-throw`, `-self`, `-col`, `-bad`, `-unknown`, `-opts`: one error
    each, prefixed `in MJML returned by <mj-frag-…>:`, labelled on the plugin
    tag in the document; `-self` stops at the depth cap;
  - `mj-frag-comment` keeps `<!-- c -->` even with `keep_comments` off, and
    drops the nested include.
- Codegen unit tests (`render.rs`): `render_mjml` of a text fragment equals the
  bare render of the same element; `container_width`, `parent`,
  `keep_comments` and `fragment_depth` restored on success and error; no
  allocator, a bad width and the depth cap are errors; relabel keeps `help`,
  puts one `plugin component` label on the component span and prefixes the
  message with the given tag; nested relabel prefixes twice; only the first
  parse error is returned.
- Protocol tests: `renderNode` with `mjml` and `tagName` calls `on_node` with
  `Mjml`; an `on_node` error for it is written as `err`; both `node` and `mjml`,
  neither, or `mjml` without `tagName` is a protocol error.
- Byte check (milestone 0) identical; wasm size recorded, stop for review above
  1,024 bytes growth.

## Steps

0. Byte and wasm baselines.
1. Codegen: allocator, fragment state, `render_mjml`, include arm, relabel,
   docs, tests. Verify: `cargo clippy --workspace --all-targets -- -D
   warnings`, `cargo test --workspace`.
2. Host: `NodeRef`, `renderMJML` and `processing` overrides, `_host/fragment`,
   protocol tests. Verify: `make plugin-test`.
3. Install the four packages, check their call sites, fixtures, goldens,
   corpus. Verify: `make plugin-test`.
4. Byte check, wasm, docs: `docs/plugins.md` (`renderMJML` works; the
   divergences; fragment columns and `mjml-bullet-list` in milestone 5;
   fragment errors point at the plugin tag); architecture doc (milestone 4
   points here; `base_offset` and `host_stack` dropped with the reason;
   `HostBridge` and the `plugins` feature not needed; milestone 5 gains
   `mjml-bullet-list` and fragment root columns); `CLAUDE.md` plugin paragraph.
   Verify: `make preflight`.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-codegen/Cargo.toml` | modify: `mjmx-allocator`, `mjmx-parser` normal deps |
| `crates/mjmx-codegen/src/context.rs` | modify: `allocator`, `set_allocator`, `fragment_depth` |
| `crates/mjmx-codegen/src/custom.rs` | modify: `render_mjml`, relabel helper, ABI docs |
| `crates/mjmx-codegen/src/document.rs` | modify: allocator parameter |
| `crates/mjmx-codegen/src/render.rs` | modify: include arm, tests |
| `crates/mjmx/src/lib.rs` | modify: pass the allocator |
| `crates/mjmx-plugin-host/src/{protocol,plugin,lib}.rs`, `host/host.mjs`, `tests/host.rs` | modify |
| `fixtures/plugins/{package.json,package-lock.json}`, four corpus dirs, `_host/fragment/` | modify, create |
| `docs/plugins.md`, `docs/design/mjml-plugin-host.md`, `CLAUDE.md` | modify |

## Out of scope

`mjml-bullet-list` and columns at the top of a fragment (milestone 5);
`renderChildren` with changed children (milestone 5); head plugins and the
fragment head style order (milestone 6); preprocessors (milestone 7);
fractional `containerWidth` (`321.9816px` arrives as `321px`, known gap).
