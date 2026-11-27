# Plugin host, milestone 3: plugin containers render builtin children

Implementation plan for milestone 3 of `mjml-plugin-host.md`. Status:
implemented, after two review rounds (findings and resolution in
`mjml-plugin-host-review.md`). Byte check: 86 fixtures at V4 and V5 identical.
Wasm: 460,141 to 460,662 bytes (+521). Deviations from the plan:

- `render_children` takes the `ParentKind` and sets and restores it for its
  loop, so every container (`mj-body` included) goes through one place instead
  of each component saving it.
- The host's change check runs in the proxy's `render()`, against the nodes of
  the current top level render; nested `render` requests share that map.

## Goal

A plugin that calls `renderChildren()` on builtin children renders them through
mjmx, and the output is html-compare equal to `mjml@5.4.0`. The target is
`mjml-marketo@1.0.12` (`mj-body` > `marketo-container` > `marketo-module` >
`mj-section`). Read from that package: `package.json` `main` is `lib/index.js`,
which exports `{ MarketoContainer, MarketoModule }`; `marketoContainer.js:55`
and `marketoModule.js:58` call `this.renderChildren()` with no arguments, so
mjml's default renderer (`component.render()`) applies. It is the first
milestone where the host calls back into mjmx in the middle of a render.

## Scope

In: plugin containers under `mj-body`, under another plugin, or under
`mj-column`/`mj-hero`; builtin children returned unchanged through
`renderNode`; plugin children of a plugin rendered inside the host; nested calls
in both directions.

Errors with a clear message until milestone 5 (the first targets that need
them, `mjml-mailchimp`, `mjml-cm`, `mjml-svelte`): plugins under `mj-section`,
`mj-group` or `mj-wrapper`; `mj-column` or `mj-group` directly under a plugin
(they need per child props); children a plugin changed (they need milestone 4's
fragment path). Also moved to milestone 5: `ChildPos`, `section_gutter`,
`container_width_exact`, `mj_class_stack`, `classes_default`.

## How mjml does it

- `renderChildren()` with no arguments instantiates each child of
  `this.props.children` through `context.components[tagName]` (4.18.0 and 5.4.0
  `createComponent.js`), passing `getChildContext()` and index props, and returns
  the concatenated `component.render()`; an `attributes` option is merged into
  each child's `attributes`.
- The default renderer writes no wrapper, so a builtin rendered for a plugin
  container is exactly mjml's `render()` output: milestone 0's `render_bare`.
- mjml's column and hero wrap every non raw child in a cell, plugin or not;
  `mj-body` and a plugin parent write no wrapper.
- `require('mjml')` registers mjml's builtin classes in `mjml-core`'s
  `components` export (`mjml/lib/index.js:12`).
- mjml-parser-xml builds a comment as `{ tagName: "mj-raw", content:
  "<!--" + data + "-->" }` and sets `content` on any element with non whitespace
  text, trimmed (`lib/index.js:335-347`).

## Codegen changes

1. **Parent kind.** `RenderContext` gains `pub(crate) parent: ParentKind` with
   `ParentKind { Body, Cell, Layout }` (default `Body`). `column.rs` and
   `hero.rs` set `Cell` around their child loops; `section.rs`, `group.rs` and
   `wrapper.rs` set `Layout`; `render_custom_container`, `render_custom_in_cell`
   (for the component's own children) and `render_node` set `Body`. Each saves
   the old value and restores it on every path.
2. **Cell for plugin tags decided by the parent.** `CustomComponent` gains

   ```rust
   /// Whether the parent decides the cell, as for mjml components: a cell under
   /// `mj-column` and `mj-hero`, none under `mj-body` or a plugin. `false` keeps
   /// today's `is_container` rule.
   fn cell_from_parent(&self) -> bool { false }
   ```

   The `MjmlTag::Unknown` arm, for a component with `cell_from_parent()`:
   `Cell` → `render_custom_in_cell`; `Body` → `render_custom_container`;
   `Layout` → error `plugins under mj-section, mj-group and mj-wrapper arrive in
   milestone 5`. Others keep the `is_container()` rule, so native output does not
   move. `writes_parent_cell`'s Unknown arm returns `ctx.parent == Cell` for
   `cell_from_parent` components, else `!is_container()`.
3. **Serializing children.** `mjmx-semantic`'s `SplitAttrs` derives `Default`.
   Codegen gains a plain data type (no serde):

   ```rust
   pub struct HostNode<'a> {
       pub id: i64,                  // index into host_nodes; -1 for comments
       pub tag: &'a str,
       pub attrs: SplitAttrs<'a>,
       pub content: String,
       pub children: Vec<HostNode<'a>>,
   }
   ```

   `RenderContext` gains `pub(crate) host_nodes: Vec<&'a Element<'a>>`.
   `ComponentCx::child_nodes(&mut self) -> Vec<HostNode<'a>>` walks the whole
   subtree of the element's children in pre order (an element before its
   children): each element is pushed to `host_nodes` and gets its index as `id`.
   `content` is the trimmed raw body for a builtin or registered ending tag, else
   the trimmed concatenation of the element's non whitespace text children.
   With `keep_comments` on, a comment becomes `HostNode { id: -1, tag: "mj-raw",
   attrs: SplitAttrs::default(), content: "<!--" + value + "-->", children:
   vec![] }`; whitespace text is skipped. Ids grow for the whole document render
   and die with the `RenderContext`.
4. **Rendering a node by id.**

   ```rust
   /// Render `host_nodes[id]` as mjml's `component.render()` would, for a plugin
   /// container's children. `container_width` is mjml's `containerWidth` string.
   pub fn render_node(&mut self, id: i64, container_width: &str) -> Result<String, Diagnostic>;
   ```

   It parses `container_width` with mjml's `parseInt` rule (leading digits,
   `"552px"` → 552); no leading digit is an error. An id that is negative,
   outside `host_nodes`, or names an `MjmlTag::Unknown` element (plugin children
   render inside the host) is an error; so is `mj-column` or `mj-group`
   (`columns directly under a plugin arrive in milestone 5`). Otherwise it saves
   `ctx.container_width` and `ctx.parent`, sets them (parsed, `Body`), calls
   `render_bare` into a fresh `String`, restores both on both paths, and returns
   the markup. The three milestone 0 `expect(dead_code)` attributes are removed.

## Host crate changes

1. **Reentrant requests.** `Session::request` becomes a free function:

   ```rust
   pub(crate) fn request(
       session: &Mutex<Session>,
       kind: &str,
       body: Value,
       on_node: &mut dyn FnMut(i64, &str) -> Result<String, Diagnostic>,
   ) -> Result<Value, HostError>
   ```

   It locks the session only to write a line and to read a line, never while
   `on_node` runs, so a nested plugin render inside `on_node` locks it again.
   While waiting, a line with `kind: "renderNode"` and body `{ node: <id>,
   context: { containerWidth } }` calls `on_node(node, containerWidth)` and
   writes `{ re, ok: { html } }`, or `{ re, err: { message } }` on `Err`. A line
   with `re` must equal the outstanding id. Any other line, or a `renderNode`
   without `node` or `context.containerWidth`, is a protocol error that kills
   the session. Calls form one stack across both processes, so replies always
   answer the innermost request. A nested fatal `HostError` kills the session;
   the outer request then reports `Exited`.
2. **init.** Right after `hello`, `HostHandle::start` sends `init { builtins:
   [...] }`, every body `MjmlTag` name, and expects `ok {}`.
3. **PluginComponent** sets `cell_from_parent() = true` and no longer refuses
   children: the `render` request carries `children: cx.child_nodes()` as
   `MjNode`s (`$id`, `tagName`, `attributes`, `globalAttributes`, `rawAttrs`,
   `content`, `children`). Its `on_node` calls `cx.render_node`; on `Err` it keeps
   the first `Diagnostic`, returns `Err(diag.clone())`-equivalent text to the
   host, and once the outer request returns (`ok` or `err`) it returns that
   `Diagnostic` instead of anything else, so the span points at the builtin
   child.
4. **host.mjs.**
   - Require `mjml` when it resolves. On `init`, `context.components` is built
     once: each builtin name maps to a proxy class extending the class in
     `mjml-core`'s `components` export, or `BodyComponent` when absent; plugin
     tags override with their own classes.
   - A proxy's constructor calls `super`, keeps `initialDatas`, and sets
     `this.headStyle` and `this.componentHeadStyle` to `undefined` (mjmx's own
     render registers the builtin's styles). Its `render()` compares
     `initialDatas.attributes`, `content` and `children` with the node mjmx sent
     under that `$id` (one map per document render, JSON deep equality); a
     difference throws `children changed by a plugin arrive in milestone 5`.
     Otherwise it returns `call("renderNode", { node: initialDatas.$id, context:
     { containerWidth: this.context.containerWidth } }).html`.
   - An `mj-raw` node with `$id: -1` renders locally as its `content`.
   - `call(kind, body)` sends a request with the next id and reads lines until
     the reply with that `re`, dispatching any `render` or `shutdown` request
     that arrives first through the same handler as the main loop; an `err`
     reply throws `new Error(err.message)`.

## Fixture and tests

- `npm install --save-exact mjml-marketo@1.0.12` in `fixtures/plugins` updates
  `package.json` and `package-lock.json`. The Makefile gains a file target
  `fixtures/plugins/node_modules/.package-lock.json` depending on
  `fixtures/plugins/package-lock.json` that runs `npm ci`; `plugin-fixtures`
  depends on it, so an existing checkout reinstalls when the lock changes.
- `fixtures/plugins/mjml-marketo/`: `.mjmlconfig` `{ "packages":
  ["mjml-marketo"] }`, `input.mjml`:

  ```xml
  <mjml><mj-body>
    <marketo-container>
      <marketo-module id="m1" mktoName="Hero">
        <mj-section><mj-column><mj-text>Hello</mj-text><mj-button href="https://x.test">Go</mj-button></mj-column></mj-section>
      </marketo-module>
      <marketo-module id="m2" mktoName="Two cols">
        <mj-section><mj-column><mj-text>A</mj-text></mj-column><mj-column><mj-image src="https://x.test/i.png" /></mj-column></mj-section>
      </marketo-module>
    </marketo-container>
  </mj-body></mjml>
  ```

  and `expected.html` from `make plugin-goldens` (beautified, unedited). This
  covers the architecture doc's fidelity point 7.
- `_host/nest`: container `mj-wrapbox` returning `<div class="wb">` +
  `this.renderChildren()` + `</div>`, and leaf `mj-pill` returning
  `<i>pill</i>`. Test document at body level:
  `<mjml><mj-body><mj-wrapbox><mj-section><mj-column><mj-pill /><mj-image src="https://x.test/i.png" /></mj-column></mj-section></mj-wrapbox></mj-body></mjml>`.
  Asserts: `<div class="wb">` precedes a `<td` that precedes `<i>pill</i>`
  (host calls mjmx, which calls the host again), and the output has exactly one
  `mj-full-width-mobile` head block.
- `_host/changes`: container `mj-chg` calling
  `this.renderChildren(this.props.children, { attributes: { x: "1" } })`;
  document `<mjml><mj-body><mj-chg><mj-section><mj-column><mj-text>x</mj-text></mj-column></mj-section></mj-chg></mj-body></mjml>`;
  asserts the milestone 5 error.
- `_host/container`: the existing test becomes
  `a_container_plugin_that_ignores_children_renders`: `<mj-box><mj-text>x
  </mj-text></mj-box>` under a column renders `<div>box</div>` inside a cell and
  no `x`; the fixture comment is updated.
- Layout parent: `<mj-logs />` directly under `mj-section` gives the milestone 5
  error. Column under a plugin: `<mj-wrapbox><mj-column>...</mj-column></mj-wrapbox>`
  gives the columns error.
- Codegen unit tests in `render.rs` (milestone 0's helpers): `child_nodes` ids
  map to the expected tags in pre order; comments become `mj-raw` with `<!--x-->`
  only with `keep_comments`; text content of a non ending element; `render_node`
  of an `mj-text` equals the owned render with its cell stripped; negative,
  unknown, `Unknown` tag and `mj-column` ids error; `parent` restored after an
  error.
- `custom_components.rs`: `cell_from_parent` gives a cell under `mj-column` and
  none under `mj-body`; a native component without it keeps today's cell under
  `mj-body`.
- Protocol unit tests (migrated to the free function with an `on_node` that
  panics when not expected): a `renderNode` while waiting calls `on_node` and
  writes the reply with the right `re`; an `on_node` error is written as `err`;
  the outer reply still resolves; an `on_node` that issues a nested request on
  the same session succeeds (the lock is released); a malformed `renderNode` is a
  protocol error.
- Corpus: `mjml-marketo` matches mjml at V5.
- Byte check (m0) identical for all builtin fixtures; wasm size recorded, stop
  for review above 1,024 bytes growth.

## Steps

0. Byte and wasm baselines.
1. Codegen and semantic changes with their tests. Verify: `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
2. Host changes, `_host/nest`, `_host/changes`, the `_host/container` rewrite,
   protocol tests, Makefile target. Verify: `make plugin-test`.
3. `mjml-marketo` install, fixture, golden, corpus. Verify: `make plugin-test`.
4. Byte check, wasm size, docs: `docs/plugins.md` (containers under `mj-body`,
   plugins and columns; the new milestone 5 errors; container head style order
   differs from mjml until milestone 6, since children register first; with
   `mjml` absent a `BodyComponent` proxy of `mj-raw` reports `isRawElement()`
   false); `CLAUDE.md`'s plugin paragraph; architecture doc: milestone 3 points
   here, records that `HostBridge` and the `plugins` feature are not needed for
   milestones 2 and 3 (milestone 4 decides for fragments), milestone 5 gains the
   moved items and drops `mjml-marketo` from its verify list. Verify: `make
   preflight`.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-semantic/src/lib.rs` | modify: `SplitAttrs` derives `Default` |
| `crates/mjmx-codegen/src/custom.rs` | modify: `cell_from_parent`, `HostNode`, `child_nodes`, `render_node` |
| `crates/mjmx-codegen/src/context.rs` | modify: `ParentKind`, `parent`, `host_nodes`, remove `expect` on `CellMode` |
| `crates/mjmx-codegen/src/render.rs` | modify: Unknown arm, `writes_parent_cell`, parent save and restore, remove `expect`s, tests |
| `crates/mjmx-codegen/src/components/{column,hero,section,group,wrapper}.rs` | modify: set `parent` |
| `crates/mjmx-codegen/src/lib.rs` | modify: export `HostNode` |
| `crates/mjmx/tests/custom_components.rs` | modify: tests |
| `crates/mjmx-plugin-host/src/{protocol,plugin,lib}.rs`, `host/host.mjs`, `tests/host.rs` | modify |
| `fixtures/plugins/{package.json,package-lock.json,mjml-marketo/,_host/nest/,_host/changes/,_host/container/plugin.js}` | modify, create |
| `Makefile` | modify: lock aware `plugin-fixtures` |
| `docs/plugins.md`, `docs/design/mjml-plugin-host.md`, `CLAUDE.md` | modify |

## Out of scope

Everything listed as milestone 5; `renderMJML` (milestone 4); head plugins
(milestone 6); preprocessors (milestone 7).
