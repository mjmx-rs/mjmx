# mjml plugin host

Run unmodified mjml components and preprocessors, loaded from `.mjmlconfig`, in
a JS runtime the user already has. Status: architecture design. Four rounds of
implementation readiness review (findings and resolutions in
`mjml-plugin-host-review.md`) settled the direction; each milestone now gets its
own implementation plan, reviewed when it starts (`mjml-plugin-host-m0.md` is
the first). Where a milestone plan differs from this doc, the plan wins. Evidence for the requirements is in
`mjml-component-corpus.md`. mjml facts below are read from the 5.4.0 sources
(`mjml-core`, `mjml-parser-xml`, `mjml-body`, `mjml-wrapper`, `mjml-section`,
`mjml-group`, `mjml-column`, `mjml-cli`).

**Terms.** A *plugin tag* is a tag listed in the host's `hello.tags`. A *plugin
node* is an element whose tag is a plugin tag. A *builtin* is a tag mjmx
renders itself. A *wrapper* is the markup a parent writes around one child; the
wrapper of a column or hero child is its *cell*, a `<td>`.

## Goal

A document that renders with `mjml` plus its `.mjmlconfig` packages renders
with `mjmx` and the same packages, and the output is html-compare equal to
mjml's. Measured per package against real mjml output, never claimed in
general.

## Decisions taken

| question | decision |
| --- | --- |
| scope of v1 | full `BodyComponent` path: `renderMJML`, `renderChildren` with real child classes, validator `dependencies`, head styles, `HeadComponent` handlers |
| preprocessors | in v1 (string in, string out) |
| runtime | Node by default; `--js-runtime bun` and `deno` opt in |
| where it runs | CLI render, `watch`, `dev` render; `lint`, `fmt`, `lsp` use the host for `hello` only; `@mjmx-rs/node` later, in process |
| mjml-core version | whatever the project installed; mjmx renders at its own compat; `docs/plugins.md` states that mixing changes output |
| test gate | one golden fixture per corpus package from real mjml 5.4.0; suite skips without Node unless `MJMX_REQUIRE_NODE=1`, which `make preflight` sets |
| failure policy | a plugin exception or host failure is a fatal render error at every `validation_level`, like any other render error |
| wasm | everything here sits behind a `plugins` cargo feature, off by default; `mjmx-wasm` never enables it |

## How mjml runs a component

- A component is a class. `initComponent` looks it up in
  `context.components[tagName]`, constructs it with an `initialDatas` object
  built by spreading the JSON node and adding `attributes`, `context`, `props`,
  and registers `headStyle` / `componentHeadStyle` on the context.
- The constructor keeps `props` (with `children`, `content`, `rawAttrs`) and
  `this.attributes` = `defaultAttributes`, then `globalAttributes` (`mj-all`),
  then `attributes`, formatted by `allowedAttributes`. Other `initialDatas` keys
  are dropped.
- `attributes` arrive cascaded by `applyAttributes`: the `mj-attributes` row for
  the tag, then `mj-class` values, then class defaults from the parent's
  `mj-class` (`classesDefault`), then inline attributes.
- `renderChildren` instantiates each child through `context.components` with
  `getChildContext()` and props `index`, `first`, `last`, `sibling`,
  `nonRawSiblings`, merging its `attributes` option into the child's
  `attributes`, then calls `renderer(component)`. With `rawXML: true` it returns
  the children as MJML text (`jsonToXML`).
- The parent's renderer writes the wrapper around each non raw child (table
  under "Wrappers"). A child's `render()` returns only its own markup.
- `renderMJML(str)` parses `<fragment>str</fragment>` with includes ignored and
  calls `context.processing(child, context)` on each node.
- The body context carries `components`, `globalData`, `addMediaQuery`,
  `addHeadStyle`, `addComponentHeadSyle` (sic, mjml's spelling),
  `getGlobalDatas`, `processing`, plus what parents add (`containerWidth`, and in
  5.x `gutter`, `direction`). Column passes a fractional `containerWidth` such
  as `321.9816px`. Head components get `add(attr, ...params)`.
- At module load in Node, `mjml-core` registers the packages of `.mjmlconfig`
  in `process.cwd()` (`index.js:942`). For a directory, `readMjmlConfig` looks
  only for `.mjmlconfig` (`mjmlconfig.js:20`); `.mjmlconfig.js` loads only when
  named. The `mjmlConfigPath` option points elsewhere. Preprocessors and the
  `options` block are read only when `mjmlConfigPath` or `useMjmlConfigOptions`
  is set (`index.js:524`).
- `mjml-parser-xml` runs preprocessors on the source, and again on every
  included partial (the recursive parse receives the same options).

## Parent writes the cell (milestone 0)

Superseded by `mjml-plugin-host-m0.md`, which keeps the cell in the leaf and
adds a one shot `CellMode` switch plus `render_bare`, after round 4 showed this
section would drop cells under Tier 2 containers and double trace the moved
`<td>`. The section below is kept as the record of the rejected approach.

Today a builtin leaf writes its own cell (`components/text.rs` writes its
`<td>`; `column.rs` and `hero.rs` write only `<tr>`). Without this change, every
crossing between mjmx and the host would need a bare render mode, and the
fragment path would emit a double cell. Milestone 0 moves the cell to the
parent before any host code exists.

1. **Snapshot first.** A first commit adds `crates/mjmx/tests/byte_snapshot.rs`
   and `fixtures/snapshots/<name>.v4.html`, `<name>.v5.html` and
   `<name>.map.json`, captured from current `main` for every fixture, every
   case in `crates/mjmx/tests/custom_components.rs`, and the
   `render_with_sourcemap` output. The golden harnesses compare semantically,
   so they cannot prove byte identity; this test compares exact bytes.
2. **Cells.** The leaves that write their cell (`text`, `image`, `button`,
   `divider`, `spacer`, `table`, `social`, `navbar`, `carousel`, `accordion`)
   each gain `fn cell(&self, ctx: &RenderContext<'a>) -> Cell<'a>` and keep
   `render` for their own markup only.
   `Cell<'a> { align: Option<&'a str>, class: Option<String>, style: String }`,
   computed with the leaf's own defaults.
3. **Lookup.** `render.rs` gains
   `fn cell_for<'a>(element: &'a Element<'a>, ctx: &RenderContext<'a>) -> Option<Cell<'a>>`,
   a match on the tag calling each leaf's `cell`. A registered Tier 1 custom
   component returns the cell `render_custom_in_cell` builds today, its logic
   moved into a `custom_cell` helper; `render_custom_in_cell` becomes
   `render_custom_leaf` without the `<td>`. A Tier 2 container, and any tag
   with no cell, returns `None`.
4. **Parents.** `column.rs` and `hero.rs` write `<tr>`, then `<td>` from
   `cell_for` when it returns `Some`, then the child, then the closing tags.
   They trace the `<td>` under the child's span, so source map ranges do not
   move. `section.rs`, `group.rs` and `wrapper.rs` already write their
   children's ghost cells.
5. **Gate.** `byte_snapshot.rs` exact, `custom_components.rs`, and the 81 V4
   and 9 V5 goldens.

`render_bare` returns what mjml's `render()` returns, and the parent writes the
wrapper.

## Wrappers

The markup each mjml 5.4.0 parent writes around a non raw child:

| parent | wrapper |
| --- | --- |
| `mj-body` | none |
| `mj-wrapper` | `<!--[if mso \| IE]><tr><td align class width><![endif]-->` child `<!--[if mso \| IE]></td></tr><![endif]-->`; `align` from the child, `class` is the child's `css-class` suffixed `-outlook`, `width` is the wrapper's `containerWidth` |
| `mj-section` | `<!--[if mso \| IE]><td align class style><![endif]-->` child `<!--[if mso \| IE]></td><![endif]-->`; `class` as above (`class=""` when unset, as `section.rs:179` writes); `style` from `styles.tdOutlook`, empty when absent |
| `mj-group` | `<!--[if mso \| IE]><td style><![endif]-->` child `<!--[if mso \| IE]></td><![endif]-->`; style `align`, `vertical-align`, `width`, where `width` is the child's `width` attribute through mjml's `getElementWidth`, or `containerWidth / nonRawSiblings` px when unset |
| `mj-column`, `mj-hero` | `<tr><td align class style>` child `</td></tr>`; `class` is `css-class`; style `background` (from `container-background-color`), `font-size:0px`, `padding`, `padding-top`, `padding-right`, `padding-bottom`, `padding-left`, `word-break:break-word` |
| plugin parent | whatever the plugin's own renderer writes |

Attribute order follows mjml's `htmlAttributes`, which drops `null` and
`undefined` values. A style object becomes a string as mjml's `styles()` does:
keys in object order, `null` and `undefined` values skipped, each written
`key:value;`.

**Who writes it for a plugin child.** The wrapper's values exist only once the
host replies, so the mjmx parent writes only what it writes before knowing any
child value: `<tr>` and `</tr>` in column and hero, nothing in section, group
and wrapper. The host arm in `dispatch` writes the rest of the row above, using
the reply's `attributes` (the instance's merged `this.attributes`) and `styles`
(its `getStyles()`), never mjmx's cascade. Builtins rendered for the host go
through `render_bare`.

A plugin class with `rawElement` gets no wrapper. `is_raw_element` becomes
`is_raw_element(element, ctx)` and also returns true when `ctx.host` reports the
tag raw; `column.rs`, `hero.rs` and the sibling counts use it.

Container changes in milestone 1, for plugin nodes only (builtins, `mj-raw`,
`mj-hero` and Tier 2 children keep today's behaviour):

- `wrapper.rs:137` hands a plugin child to `render_element` instead of
  skipping it.
- `section.rs:65` and `group.rs:100` count a non raw plugin child in the
  sibling count that drives column shares (mjml's `nonRawSiblings`).
- `section.rs:176` and `group.rs:119` hand a plugin child to `render_element`
  without writing their own ghost `<td>`.

## Child position and context

- `render_children`'s closure gains a `ChildPos { index, first, last, sibling,
  non_raw_siblings }` argument. Counting follows mjml: with `keep_comments` on,
  a comment is an `mj-raw` child and counts in `index` and `sibling` but not in
  `non_raw_siblings`. Builtins ignore it; the plugin path sends it as `Props`.
- `render_children` also pushes the parent element's `mj-class` onto
  `RenderContext.mj_class_stack` for the duration of the loop.
- `RenderContext` gains `parent: ParentKind` (`Body`, `Wrapper`, `Section`,
  `Group`, `Column`, `Hero`, `Plugin`) and
  `section_gutter: Option<SectionGutter<'a>>` with
  `SectionGutter<'a> { value: &'a str, direction: Direction }`, set by section
  and group. Each container saves both, sets them before its children and
  restores them after, as `container_width` is handled today.
- `RenderContext` gains `container_width_exact: f64`, set beside every
  `container_width` write, before truncation (`column.rs:662` and the other
  writers). `Ctx.containerWidth` is `format!("{}px", container_width_exact)`;
  Rust's shortest round trip float format matches JS for these values.
- `renderNode { id }` applies `Props` and `Ctx` the way the parent would: an
  `mj-column` gets `Column::new` with `ColumnWidth::resolve(raw,
  non_raw_siblings)` and `Gutter { value, direction, index, total: sibling }`
  from `Ctx`; an `mj-group` gets `Group::new(element, non_raw_siblings,
  ctx.gutter)`; other builtins ignore `Props`. `containerWidth` parses with
  mjml's `parseFloat` into `container_width_exact` and truncates into
  `container_width`.

## Codegen host interface

Milestone 2 builds leaf plugins on the existing `ComponentLookup` /
`CustomComponent` / `ComponentCx` path instead (`mjml-plugin-host-m2.md`), with no
`plugins` feature. Milestone 3 (`mjml-plugin-host-m3.md`) builds the reentrant
`renderNode { id }` path on it too: `ComponentCx::child_nodes` and
`render_node`, with the host session locked only around I/O. Milestone 4
(`mjml-plugin-host-m4.md`) adds `render_mjml` for fragments, parsed into the
document's arena. None of them needs `HostBridge` or the `plugins` feature, and
"Fragments mid render" below is superseded: fragment diagnostics are moved
whole onto the plugin's element, so `base_offset` and `host_stack` are dropped.

Codegen cannot depend on the host crate, so it owns the trait. Everything in
this section is behind codegen's `plugins` feature.

```rust
pub trait HostBridge: std::fmt::Debug {
    fn tag(&self, name: &str) -> Option<&HostTag>;
    fn render(
        &self,
        req: &HostRender<'_>,
        node: &mut dyn FnMut(NodeRequest) -> Result<String, Diagnostic>,
    ) -> Result<HostReply, Diagnostic>;
}

pub enum HostTagKind { Body, Head }
pub enum ParentKind { Body, Wrapper, Section, Group, Column, Hero, Plugin }

pub struct HostTag {
    pub kind: HostTagKind,
    pub ending: bool,
    pub raw: bool,
    pub allowed: Vec<(String, String)>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ctx {
    pub container_width: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gutter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildPos {                // serialized as Props
    pub index: u32, pub first: bool, pub last: bool,
    pub sibling: u32, pub non_raw_siblings: u32,
}

pub struct HostRender<'r> {          // serialized into the `render` message
    pub node: &'r serde_json::Value,
    pub ctx: &'r Ctx,
    pub props: &'r ChildPos,
    pub global: &'r serde_json::Value,
}

pub struct NodeRequest { pub source: NodeSource, pub ctx: Ctx, pub props: ChildPos }
pub enum NodeSource { Id(usize), Mjml(String) }

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadOut {
    pub head_style: indexmap::IndexMap<String, String>,
    pub components_head_style: Vec<String>,
    pub media_queries: indexmap::IndexMap<String, String>,
}

pub struct HostReply {
    pub html: String,
    pub attributes: Vec<(String, String)>,
    pub styles: serde_json::Map<String, serde_json::Value>,
    pub head: HeadOut,
}
```

- `RenderContext` gains `host: Option<&'a dyn HostBridge>` beside `registry`.
- The `MjmlTag::Unknown` arm of `dispatch` tries `ctx.host` and its `tag`
  first, then `registry`, then the unknown component error. The host arm
  serializes the node, calls `render` with a `node` closure over the same
  `&mut RenderContext`, writes the wrapper for `ctx.parent` from the reply,
  then the reply's `html`, and merges `HeadOut`.
- The `node` closure renders a `NodeRequest` with `ctx.parent = Plugin`, so a
  `renderNode` arriving mid `render` is a plain nested Rust call.
- `serde_json` and `indexmap` become dependencies of `mjmx-codegen` under the
  `plugins` feature only. `mjmx-wasm` does not enable it, so the wasm artifact
  is unchanged; `make wasm` checks the size.

### Process ownership

`mjmx-plugin-host` owns `HostHandle { inner: Mutex<Process> }`.
`HostHandle::session(&self) -> HostSession<'_>` takes the lock for one render;
`HostSession` keeps the guard in a `RefCell`, borrowed only around one message
write or one message read, never across the `node` callback, and implements
`HostBridge`. Codegen receives `&HostSession` as `&dyn HostBridge`. A nested
`render` from inside a fragment borrows the `RefCell` again only after the outer
borrow ended.

### Public signatures

Behind the `plugins` feature of `mjmx-codegen` and `mjmx`:

- codegen: `render_document_with_host(document, options, allocator, registry,
  host) -> Result<RenderedDocument, Diagnostic>`.
- umbrella: `render_with_plugins(source, &RenderOptions, &HostSession)`,
  `render_file_with_plugins(path, &RenderOptions, &HostSession)`,
  `lint_with_plugins(source, &LintPlugins)`.
- `mjmx_formatter::format_with(source, &FormatOptions { extra_ending })`; the
  printer's own ending check (`formatter/src/lib.rs:127`) consults the same set.
- `mjmx_transformer::IncludeOptions` gains
  `preprocess: Option<&dyn Fn(&str) -> Result<String, Diagnostic>>`.
- `mjmx-plugin-host`: `HostHandle::start(&HostConfig) -> Result<Option<HostHandle>,
  Diagnostic>` (`None` when there is no config or nothing to load);
  `HostHandle::info(&self) -> &HostInfo` with `tags`, `dependencies`,
  `preprocessor_count`, `package_count`, `has_options`;
  `HostSession::preprocess(&self, &str) -> Result<String, Diagnostic>`.

The CLI, dev server and language server depend on `mjmx-plugin-host`; the
umbrella depends only on codegen's feature.

## Node identity

- `RenderContext<'a>` gains `host_nodes: Vec<&'a Element<'a>>`. Serializing a
  node pushes each element of the subtree and writes its index as `$id`. Ids
  increase for the whole document render, are never reused, and are dropped
  with the `RenderContext`.
- With `keep_comments` on, comments serialize as `mj-raw` nodes (as
  `mjml-parser-xml` does) with `$id: -1`; the host renders them locally from
  `content` and never sends their id back. With `keep_comments` off they are
  not serialized. Head nodes also carry `$id: -1`.
- The host's builtin proxy classes override the constructor and keep
  `initialDatas`; `initComponent` builds it by spreading the child node, so
  `$id` is there. The host also keeps a map from `$id` to the node JSON mjmx
  sent.
- At the proxy's `render()`, the host compares `initialDatas.attributes`,
  `initialDatas.content` and `initialDatas.children` with the sent node (JSON
  deep equality). Equal sends `renderNode { id }`. Different sends
  `renderNode { mjml }` with `jsonToXML` of the current node. The `attributes`
  option of `renderChildren` merges into `initialDatas.attributes`, so a merge
  counts as a change.
- An id outside `host_nodes`, or `-1`, is a protocol error.

## Fragments mid render

The host replaces `renderMJML` on each loaded `mjml-core` copy's base class
(`Object.getPrototypeOf(BodyComponent.prototype)`) so it sends
`renderNode { mjml: str }`, and makes `context.processing(node)` send
`renderNode { mjml: jsonToXML(node) }`. mjmx parses and renders the text:

- `RenderContext<'a>` gains `allocator: &'a Allocator`. `render_impl` and
  `render_document_with_host` take `&'a Allocator`; the two umbrella paths that
  render pass the arena they already create: `render_source`
  (`crates/mjmx/src/lib.rs:128`, codegen call at 209) and
  `render_with_sourcemap` (`:427`, call at 432). The other public
  `render_document*` functions create their own arena internally, so their
  signatures and the codegen doctest (`crates/mjmx-codegen/src/lib.rs:20`) keep
  working; the doctest is rerun as part of the gate. `mjmx-allocator` and
  `mjmx-parser` become normal dependencies of `mjmx-codegen`.
- The text is copied with `alloc_str` (through `Deref<Target = Bump>`; `alloc`
  of a `String` would leak its heap buffer), wrapped in `<fragment>`, and parsed
  with `parse_with` using the plugin ending tags and a `base_offset`; includes
  are not resolved.
- Each fragment parses at `base_offset = source.len() + bytes of earlier
  fragments in this render`, so fragment spans never overlap the document's or
  each other's. A span is in a fragment when `span.start >= source.len()`.
- Attributes resolve through the document's `Semantic`: `Semantic::attribute`
  reads only the element and the head registry, so a fragment element gets the
  same cascade as a document element.
- Each fragment child renders through normal `dispatch` with
  `ctx.parent = Plugin`, so no wrapper is written, as with mjml's `processing`.
- `RenderContext.host_stack: Vec<Span>` holds the spans of the plugin nodes
  being rendered. A diagnostic whose primary span is in a fragment has all its
  labels replaced by one label on `host_stack.last()`, its message prefixed
  `in MJML returned by <tag>: `. Fragment parse errors become errors on that
  span. Nodes rendered through `renderNode { id }` keep their own spans. An
  error raised while `host_stack` is empty (`hello`, `preprocess`, `head`) uses
  the document root span.

## Synchronous reentrant stdio

Plugin `render()` is synchronous, and a proxy inside it blocks until mjmx
answers `renderNode`. Node's stream API for stdin, and for stdout on a macOS
pipe, is asynchronous, so the host never uses it for the protocol.

Host side, identical in Node, Bun and Deno (all implement `node:fs`):

1. First statement of the host script, before any plugin loads: route
   `process.stdout.write` and `console.log`, `info`, `debug` to stderr. Output
   written through `process.stdout` or `console` never reaches the protocol; a
   plugin writing to fd 1 directly is unsupported and produces a protocol error
   naming the line.
2. Never touch `process.stdin`; creating that stream switches fd 0 to non
   blocking mode.
3. Read with `fs.readSync(0, buf)` into a line buffer; write each message with
   `fs.writeSync(1, line)` in a loop until every byte is written. `readSync`
   returning 0 means mjmx closed the pipe: the host exits with status 0.
4. If either call throws `EAGAIN` (the fd is in non blocking mode), sleep 1 ms
   with `Atomics.wait` on a scratch `Int32Array` and retry.

Rust side: the child runs with piped stdin and stdout and inherited stderr. A
reader thread reads stdout lines into a channel; the render thread writes with
`write_all` and `flush` and receives with `recv_timeout`.

Why the exchange does not deadlock, given the rules above: calls form one stack
shared by both processes, and at any moment exactly one side is active. The
active side writes one complete message, then reads. While waiting for its
reply, a side handles every request that arrives before that reply, in order,
then resumes waiting. A message larger than the pipe buffer only blocks its
writer until the other side, which is already reading, drains it. The Rust
timeout runs only while mjmx waits; while the host waits on a `renderNode`,
mjmx is the active side.

## Protocol

Newline delimited JSON. `JSON.stringify` and `serde_json` both escape newlines
inside strings, so one message is one line.

```ts
type Request = { id: number; kind: Kind } & Body
type Reply = { re: number; ok: unknown } | { re: number; err: HostError }
type HostError = { message: string; stack?: string }
```

A request has `kind`; a reply has `re` and never `kind`. Each side numbers its
own requests from 1. A reply answers the innermost request the other side has
outstanding; `re` must equal that request's `id`.

```ts
type MjNode = {
  $id: number                         // index into host_nodes; -1 for comments and head nodes
  tagName: string
  attributes: Record<string, string>  // applyAttributes output, mj-class removed
  globalAttributes: Record<string, string>  // the mj-all row
  rawAttrs: Record<string, string>    // inline attributes, mj-class removed
  content: string                     // trimmed ending tag body, else trimmed text runs (milestone 5a)
  children: MjNode[]
}
type Ctx = { containerWidth: string; gutter?: string; direction?: "ltr" | "rtl" }
type Props = { index: number; first: boolean; last: boolean; sibling: number; nonRawSiblings: number }
type GlobalSnapshot = {               // the host never modifies it; keys sorted
  breakpoint: string                  // "480px"
  classes: Record<string, Record<string, string>>
  classesDefault: Record<string, Record<string, Record<string, string>>>
  defaultAttributes: Record<string, Record<string, string>>
  fonts: Record<string, string>
}
type HeadOut = {
  headStyle: Record<string, string>   // tag to css, already called with the breakpoint
  componentsHeadStyle: string[]
  mediaQueries: Record<string, string> // class to rule body with braces, as addMediaQuery builds it
}
```

| kind | sender | body | `ok` reply |
| --- | --- | --- | --- |
| `hello` | host, first line, no reply | `{ mjmlCore: string; tags: { name: string; kind: "body" \| "head"; endingTag: boolean; rawElement: boolean; allowedAttributes: Record<string,string> }[]; dependencies: Record<string,string[]>; preprocessorCount: number; packageCount: number; hasOptions: boolean }` | none |
| `preprocess` | mjmx | `{ source: string }` | `{ source: string }` |
| `head` | mjmx | `{ nodes: MjNode[]; globalData: GlobalSnapshot }` | `{ writes: [attr: string, ...params: unknown[]][] }` |
| `render` | mjmx | `{ node: MjNode; context: Ctx; props: Props; globalData: GlobalSnapshot }` | `{ html: string; attributes: Record<string,string>; styles: Record<string, Record<string,string>>; head: HeadOut }` |
| `renderNode` | host | `{ id?: number; mjml?: string; context: Ctx; props: Props }` | `{ html: string }` |
| `shutdown` | mjmx, no reply | `{}` | none |

`renderNode` carries exactly one of `id` and `mjml`; both or neither is a
protocol error. `preprocessorCount` and `packageCount` count what the host
loaded. A `hello` tag that names a builtin is a startup error (overriding
builtins is out of scope). Media query bodies keep mjml's braces; mjmx strips
them into `MediaQuery.body`, and a later entry for the same class overwrites
the earlier one in place, as `addMediaQuery` does.

| event | outcome |
| --- | --- |
| plugin throws | `err` reply; mjmx raises an error on `host_stack.last()` with `message`, and the first 20 lines of `stack` in the help |
| host exits or closes stdout | error `plugin host exited (status N)`; stderr already reached the user |
| malformed JSON, unknown `kind`, wrong `re` | protocol error quoting the line; host killed |
| no `hello` within `--js-timeout` | startup error |
| `mjmlCore` major not 4 or 5 | startup error naming the version |
| no reply within `--js-timeout` | host killed; render fails with an error on `host_stack.last()`; the next render starts a new host |

## Host side (JS)

1. Set up output redirection and blocking stdio per "Synchronous reentrant
   stdio".
2. The host runs with mjmx's working directory as its own and receives two
   arguments: the config path (`-` for the default lookup) and `1` or `0` for
   `useMjmlConfigOptions`. Build a `require` with `createRequire` rooted at the
   config file's directory. Require `mjml` if it resolves (it registers mjml's
   builtin classes into `mjml-core`'s `components` export), then `mjml-core`. A
   missing `mjml-core` is a startup error naming the fix (`npm i mjml`).
3. Load the config as mjml does: the named file, or `.mjmlconfig` in the
   working directory. Require each package the way
   `handleMjmlConfigComponents` does: default export or the module, array or
   object of classes. Read preprocessors only when a path was given or the
   options flag is `1`.
4. For each package, `require.resolve("mjml-core", { paths: [pkgDir] })`. Every
   distinct `mjml-core` copy found gets the `renderMJML` and `processing`
   patches, and every distinct `mjml-validator` copy's exported `dependencies`
   map is merged into `hello.dependencies` with each class's static
   `dependencies`.
5. Build `context.components`: plugin tags map to their classes; each builtin
   tag maps to a proxy class that subclasses the class `mjml-core`'s
   `components` export holds for it (so `getStyles`, `htmlAttributes`,
   `isRawElement` are mjml's own) or `BodyComponent` when `mjml` is absent. The
   proxy overrides the constructor and `render()` per "Node identity".
6. Per `render`, build the context from `Ctx`, a frozen copy of the snapshot,
   recorders for `addHeadStyle`, `addComponentHeadSyle`, `addMediaQuery`, and
   the patched `processing`.
7. Answer `head` by running plugin `HeadComponent` handlers in document order in
   the same process, so module level state holds across the document
   (`@ividence/mjml` depends on it). A function passed to
   `add('headStyle', name, fn)` is called with the final breakpoint before the
   reply, so only strings cross the pipe.

## Rust side

### Parser and syntax

`mjmx-syntax`'s `const fn is_ending_tag` stays. `mjmx-parser` gains
`ParseOptions<'o> { extra_ending: &'o [&'o str], base_offset: u32 }` and
`parse_with(source, allocator, &ParseOptions)`; `parse` becomes `parse_with`
with the default. An element whose raw tag is in `extra_ending` captures its
body verbatim like a builtin ending tag. Callers that pass the `hello` set: the
umbrella `render_source`, the include transformer
(`mjmx-transformer/src/lib.rs:447`), the formatter (`format_with`), LSP
analysis (`analysis.rs:78`, `350`, `433`), and the fragment path.

### Semantic

- `Semantic::split_attributes(el, parent_class: Option<&str>) -> SplitAttrs {
  attributes, global, raw }` reproduces `applyAttributes`: row, then `mj-class`
  values (with `css-class` concatenation), then parent class defaults, then
  inline; `global` is the `mj-all` row; `raw` is inline without `mj-class`. The
  host arm passes `mj_class_stack.last()` as `parent_class`.
- `AttributesRegistry` gains `classes_default` (class to tag to attributes,
  from `<mj-class>` children) and accessors `all_map`, `per_tag_map`,
  `class_map`, `class_default_map` returning sorted maps for the snapshot.
- Builtins do not read `classes_default` in this plan. mjmx ignoring
  `<mj-class>` children for builtins is a separate gap, recorded in
  `docs/plugins.md` and left for its own change.
- `Semantic::build_with_fonts` takes the plugin head tag names and stops
  warning on them.

### Head and style order

mjml writes `componentsHeadStyle` entries, then `headStyle` values in insertion
order, into one `<style>` after the media queries. Since milestone 1
(`mjml-plugin-host-m1.md`), builtins use `component_head_styles` (`mj-carousel`,
mjml's `componentHeadStyle`) and `styles` (`mj-navbar`, `mj-accordion`,
`mj-image` and `ComponentCx::add_style`, interleaved in first use order, mjml's
`headStyle`); the head writer emits `component_head_styles`, then `styles`.
Milestone 6 adds the keyed `head_styles: IndexMap<String, String>` (tag to css,
first insertion wins) for plugin head styles, where two different tags can
register identical CSS. A reply's `HeadOut` merges into the same collections at
reply time, which keeps instantiation order.

The `head` request is sent from `render_impl` before `ctx.breakpoint` is set
(`document.rs:219`), with every plugin head node in document order. Each entry
in its reply's `writes` applies as follows: `headStyle` and
`componentsHeadStyle` to the two `RenderContext` collections; `breakpoint`,
`fonts`, `style`, `preview`, `title` to a new owned `HeadOverrides` in
`RenderContext` that `head.rs` reads before `HeadData`. `Semantic` stays
immutable. Any other key is an error naming it.

### Linter

`lint_with_components(document, &LintPlugins)` replaces the `registered:
&BTreeSet<&str>` parameter, with `LintPlugins { body: BTreeSet<String>, head:
BTreeSet<String>, dependencies: BTreeMap<String, Vec<String>>, allowed:
BTreeMap<String, BTreeMap<String, String>> }`. The umbrella fills `body` from
registry names and `hello`'s body tags, `head` from `hello`'s head tags, and
`dependencies` and `allowed` from `hello`.

- `check_custom_placement` allows head plugin tags in `<mj-head>` and body
  plugin tags in `<mj-body>`.
- A builtin parent accepting a plugin child already passes (registered unknown
  tags skip structural checks); `dependencies` decide which plugin children a
  plugin parent accepts.
- Attribute values of plugin nodes are checked against `allowed` with a port of
  `mjml-validator`'s type grammar: `string`, `color`, `boolean`, `integer`,
  `enum(...)`, `unit(px,%,...){min,max}`. Severity follows `validation_level`,
  as builtin checks do.

### Sourcemaps

`sourcemap_refusal` gains `uses_plugins: bool`, true when any element is a
plugin node or the host loaded preprocessors, with the error `source maps are
not available for documents that use plugin components`. The sourcemap path
receives the host session so it can tell. `mjmx dev` source lookup is disabled
for such documents, listed in `docs/plugins.md`.

### Runtime start

- The runtime binary is `node`, `bun` or `deno` from `--js-runtime`, looked up
  on `PATH`; `MJMX_JS_RUNTIME=<path>` overrides the lookup (rules in
  `mjml-plugin-host-m9.md`).
- Superseded: the script is never written to a file (milestone 1 dropped the
  temp file for the planted file risk). It goes in as an argument: `node
  --input-type=module --eval <script> <config> <opts>`, `bun --no-install
  --input-type=module --eval …`, or `deno eval --no-config --no-npm --no-remote
  …` (milestone 9).
- Rust starts the host whenever a config file exists. When `hello` reports
  `packageCount` 0 and `preprocessorCount` 0, Rust sends `shutdown` and renders
  without a host. No runtime on `PATH` is a startup error naming the runtime and
  the flag.
- The `options` block of `.mjmlconfig` is not honored in v1; when `hello`
  reports `hasOptions`, the CLI prints a warning saying so.

### Configuration discovery and flags

Same rule as mjml: `.mjmlconfig` in the working directory, or the file
`--config <path>` names (the `mjmlConfigPath` equivalent, flat as the CLI
already flattens mjml's dotted `--config.*` flags). Preprocessors run only with
`--config` or `--use-mjmlconfig-options`, as in mjml.
Changed later: only render and `--watch` discover the working directory's
config; `lint`, `fmt` and `dev` load only `--config`
(`mjml-plugin-host-explicit-config.md`).

A new `PluginArgs { config, js_runtime, js_timeout, use_mjmlconfig_options }`
is flattened into the render, `dev`, `lint` and `fmt` commands (not into
`RenderOptionArgs`, which mirrors `RenderOptions` field for field).
`--js-timeout` is in seconds, default 10, per request. `mjmx lsp` reads
`mjmlConfigPath` from the client's initialization options, else the workspace
root.

### Concurrency and lifetime

A render holds one `HostSession`, so `dev` HTTP handlers and the watcher
serialize on the `HostHandle` mutex; `dev` renders inside `spawn_blocking`.
Module state persists across renders, as in a long lived mjml process. `watch`
and `dev` restart the host when the config file changes; changes inside plugin
packages need a manual restart, listed in `docs/plugins.md`. The LSP and `fmt`
start the host once for `hello`, keep `HostInfo`, and shut it down.

### Preprocessing

The umbrella's `render_with_plugins` calls `HostSession::preprocess` before
parsing, and passes it as `IncludeOptions.preprocess` so the transformer
preprocesses every partial, matching `mjml-parser-xml`. Diagnostics point into
the preprocessed text; sourcemaps are refused; the LSP lints the source without
preprocessing, listed in `docs/plugins.md`.

## Files

| file | change |
| --- | --- |
| `Cargo.toml` (workspace) | modify: add `mjmx-plugin-host` member and dependency |
| `crates/mjmx-plugin-host/` (`Cargo.toml`, `src/lib.rs`, `src/process.rs`, `src/protocol.rs`, `src/session.rs`, `host/host.mjs`, `tests/corpus.rs`, `tests/protocol.rs`) | create |
| `crates/mjmx-parser/src/lib.rs`, `src/parser.rs` | modify: `ParseOptions`, `parse_with` |
| `crates/mjmx-semantic/src/lib.rs`, `src/attributes.rs` | modify: `classes_default`, `split_attributes`, accessors, head tag names |
| `crates/mjmx-codegen/Cargo.toml` | modify: `plugins` feature; allocator, parser normal; `serde_json`, `indexmap` under the feature |
| `crates/mjmx-codegen/src/lib.rs` | modify: re-exports behind the feature |
| `crates/mjmx-codegen/src/context.rs` | modify: `host`, `host_nodes`, `allocator`, `parent`, `section_gutter`, `container_width_exact`, `mj_class_stack`, `host_stack`, `head_styles` (milestone 6), `head_overrides`; `cell_mode` (milestone 0); `component_head_styles` (milestone 1) |
| `crates/mjmx-codegen/src/render.rs` | modify: `ChildPos`, `writes_parent_cell`, `render_bare` (milestone 0), `is_raw_element(element, ctx)`, host arm, fragment path |
| `crates/mjmx-codegen/src/host.rs` | create: `HostBridge` and its types, wrapper writer |
| `crates/mjmx-codegen/src/custom.rs` | modify: `render_children` closure signature |
| `crates/mjmx-codegen/src/document.rs`, `src/head.rs` | modify: `render_document_with_host`, refusal, head style order, `head` request |
| `crates/mjmx-codegen/src/components/{text,image,button,divider,spacer,table,social,navbar,carousel,accordion}.rs` | modify: cell mode guard (milestone 0); carousel head style move (milestone 1) |
| `crates/mjmx-codegen/src/components/{body,column,hero,section,group,wrapper}.rs` | modify: `ChildPos`, plugin child handling, context save and restore |
| `crates/mjmx-transformer/src/lib.rs` | modify: ending tags, `IncludeOptions.preprocess` |
| `crates/mjmx-linter/src/lib.rs`, `src/types.rs` | modify, create: `LintPlugins`, type grammar |
| `crates/mjmx-formatter/src/lib.rs` | modify: `format_with` |
| `crates/mjmx/Cargo.toml`, `src/lib.rs` | modify: `plugins` feature, `render_with_plugins`, `render_file_with_plugins`, `lint_with_plugins`, allocator passing |
| `crates/mjmx/tests/custom_components.rs` | modify only if a byte expectation must move; milestone 0 aims for none |
| `crates/mjmx-language-server/Cargo.toml`, `src/analysis.rs`, `src/server.rs` | modify: config, cached `HostInfo` |
| `crates/mjmx-dev-server/Cargo.toml`, `src/{lib,page,routes,watcher}.rs` | modify: `HostHandle` in state, `spawn_blocking`, restart |
| `apps/mjmx-cli/Cargo.toml`, `src/main.rs`, `src/watch.rs` | modify: `PluginArgs`, host start, restart |
| `fixtures/plugins/` (`package.json`, `package-lock.json`, `generate.mjs`, `<pkg>/input.mjml`, `<pkg>/.mjmlconfig`, `<pkg>/expected.html`, `_fidelity/<n>/`, `_fidelity/plugins/`) | create |
| `.gitignore` | modify: `fixtures/plugins/node_modules` |
| `Makefile` | modify: `plugin-fixtures` (`npm ci`), `plugin-goldens` (`node generate.mjs`), `plugin-test` (`MJMX_REQUIRE_NODE=1 cargo test -p mjmx-plugin-host`), `preflight` adds `plugin-test` |
| `docs/plugins.md` | create (milestone 2): usage and every limit this plan lists |
| `docs/design/custom-components.md`, `CLAUDE.md` | modify (milestone 2): the CLAUDE.md "Won't port" bullet and "Custom / unknown components" section; the design doc's Problem and Non goals sections |

## Tests

- **Fixtures.** `fixtures/plugins/package.json` pins `mjml@5.4.0` and each
  corpus package; `make plugin-fixtures` runs `npm ci` there. `make
  plugin-goldens` runs `generate.mjs`, which renders each `<pkg>/input.mjml`
  with real mjml 5.4.0, `mjmlConfigPath` set and `beautify: true`, into
  `expected.html`. Goldens are never edited by hand.
- **Harness.** `crates/mjmx-plugin-host/tests/corpus.rs` renders each fixture
  at V5 and compares with `mjmx-html-compare`. It skips with a message when
  `node` is not on `PATH` or `fixtures/plugins/node_modules` is missing; with
  `MJMX_REQUIRE_NODE=1` (set by `make plugin-test`) either case fails instead.
- **Validation level.** Goldens run under soft validation until milestone 8,
  then under strict.
- **Fidelity points.** Each has a fixture in `fixtures/plugins/_fidelity/<n>/`,
  using small components in `fixtures/plugins/_fidelity/plugins/` written for
  the tests, with goldens from real mjml:
  1. head style order (a plugin `headStyle` beside `mj-navbar` and `mj-image`);
  2. `mj-class` and `mj-attributes` precedence on a plugin tag, with a parent
     class default;
  3. `containerWidth` seen by a plugin under a `58.33%` column is
     `321.9816px`;
  4. `rawXML` children (`mjml-bullet-list`);
  5. Outlook conditional merging of plugin HTML, as
     `minifyOutlookConditionnals` (sic) merges it;
  6. preprocessor on a partial;
  7. a builtin inside a plugin container renders as the real class's
     `render()`;
  8. a plugin node's wrapper under each parent kind.
- **Milestone 0.** See `mjml-plugin-host-m0.md`.
- **Parser and semantic.** `parse_with` keeps an extra ending tag's body
  verbatim and applies `base_offset`; default `parse` unchanged;
  `split_attributes` against `applyAttributes` for row, class, parent class
  default, inline and `css-class` concatenation.
- **Protocol** (`tests/protocol.rs`, against a scripted fake host): round trip
  of every message; wrong `re`; both `id` and `mjml`; an id out of range and
  `-1`; unknown `kind`; EOF; timeout and the restart on the next render; plugin
  exception with stack in help; `mjmlCore` major 3 rejected; plugin
  `console.log` stays off the channel.
- **Host start.** missing runtime; `MJMX_JS_RUNTIME` override; missing
  `mjml-core`; config with no packages starts no host; `hasOptions` warning; a
  `hello` tag naming a builtin rejected; no config gives output byte identical
  to a build without the `plugins` feature.
- **Render paths.** fragment diagnostic relabel and fragment parse error;
  `renderNode { id }` versus `{ mjml }` after a `renderChildren` `attributes`
  merge; a nested `render` from inside a fragment; an unknown `head` write key;
  sourcemap refusal with a plugin node and with preprocessors.
- **Linter.** placement of head and body plugin tags; `dependencies`; one
  negative case per type in the grammar.
- **Surfaces.** `watch` and `dev` restart when the config changes; `dev`
  source lookup disabled for plugin documents.

## Milestones

Each milestone builds and ships alone; later message fields are stubbed.

0. Cell mode and `render_bare`; see `mjml-plugin-host-m0.md`.
1. Component head style order; see `mjml-plugin-host-m1.md`.
2. Leaf plugins render; see `mjml-plugin-host-m2.md` (built on the Tier 1
   `ComponentLookup` path rather than a codegen `HostBridge`).
3. Plugin containers render builtin children; see `mjml-plugin-host-m3.md`
   (`ParentKind`, `host_nodes`, proxies, `renderNode { id }`). Verify:
   `mjml-marketo` golden, fidelity point 7.
4. `renderMJML` fragments; see `mjml-plugin-host-m4.md`. Verify: `mjml-chart`,
   `mjml-chartjs`, `mjml-qr-code`, `mjml-signoff` goldens; fragment tests.
5. Split in two.
   - 5a: columns at the top of a fragment, rendered with mjml's absent props;
     the `content` and boolean attribute fixes; nested class exports; see
     `mjml-plugin-host-m5a.md`. Verify: `mjml-bullet-list`,
     `mjml-django-extensions`, `mjml-cm` goldens.
   - 5b: plugins under `mj-section`, `mj-group` and `mj-wrapper`, with the
     parent's cell written by the host; columns and groups directly under a
     plugin with `ChildPos` props; see `mjml-plugin-host-m5b.md`. Verify:
     `mjml-mailchimp` golden and the django layout case. Not planned until a
     package needs them: changed children, raw element plugins, a gutter
     through a plugin, `container_width_exact`, `mj_class_stack`,
     `classes_default`. `mjml-svelte` is dropped (not a `.mjmlconfig`
     package).
6. Head plugins, the `mj-class` map and plugin media queries; see
   `mjml-plugin-host-m6.md`. Verify: `mjml-image-hover`, `@ividence/mjml`,
   `mjml-bar-chart` goldens. Not needed by the corpus, so not built: `writes`
   and `HeadOverrides`, the keyed `head_styles` map, snapshot accessors, plugin
   head names in `build_with_fonts`, and `django-block` inside `mj-head`.
7. Preprocessors in the umbrella and the transformer; see
   `mjml-plugin-host-m7.md`. Verify: `@checkthiscloud/mjml-i18n` golden and
   the `_host/preprocess` golden (a preprocessed partial, a raw css include);
   fidelity point 6. Deferred: `--use-mjmlconfig-options` and the config's
   `options` block.
8. Split in two.
   - 8a: plugins in `--watch` (host restart), `--allow-http-includes`, `lint`
     and `fmt`; the corpus goldens run under strict validation; see
     `mjml-plugin-host-m8a.md`.
   - 8b: `mjmx dev` (a shared `HostSlot`) and `mjmx lsp` (a tag snapshot
     at `initialize`); see `mjml-plugin-host-m8b.md`.
   Not planned: the plugin attribute type grammar and `dependencies` checks
   (the builtin linter checks neither attribute types nor unknown attributes).
9. Bun and Deno. Verify: the corpus suite passes under `--js-runtime bun` and
   `--js-runtime deno`; see `mjml-plugin-host-m9.md`.

## Out of scope

- Plugins overriding a builtin tag (none in the corpus).
- `skeleton`, `presets`, and the `.mjmlconfig` `options` block.
- Builtins reading `<mj-class>` children (`classesDefault`).
- wasm: it cannot spawn a subprocess. The wasm `components` option stays as is.
- `@mjmx-rs/node` in process loading: a later step reusing the host script.
