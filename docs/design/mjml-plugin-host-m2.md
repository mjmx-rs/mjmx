# Plugin host, milestone 2: leaf plugins render

Implementation plan for milestone 2 of `mjml-plugin-host.md`. Status:
implemented (review in `mjml-plugin-host-review.md`). `mjml-msobutton` renders
through real Node html-compare equal to `mjml@5.4.0`; the byte check after the CLI
step is identical for all 86 fixtures; wasm 459,387 B before, 460,121 B after
(+734 B).

Deviations found while building, each with a test:

- `ComponentCx::has_element_children()` added, so the host can refuse a plugin
  used as a container (`ComponentCx` had no way to see children).
- `fixtures/plugins/_host/container` added: every other test plugin is an ending
  tag and cannot hold element children.
- The host runs `mjml-core`'s own `minifyOutlookConditionnals` (sic) on plugin
  HTML. mjml runs it over the whole body; mjmx's builtins already emit compact
  conditionals, so only plugin markup needs it (the architecture doc's fidelity
  point 5).
- `mjmx-html-compare` drops whitespace at tag boundaries inside Outlook
  conditional comments. The goldens are beautified, and js-beautify re-indents
  some conditional contents and not others (verified: unbeautified mjml output
  minifies both msobutton blocks), which is formatting, not rendering.
- The host script is passed as `node --input-type=module --eval <script>
  <config>` instead of a file in the temp directory: a security review flagged
  the predictable shared path (another user could squat it). The **Process**
  paragraph below describes the superseded file approach; test:
  `the_host_script_is_never_written_to_disk`.
- `Hello` deserializes only the fields this milestone reads; `dependencies`,
  `preprocessorCount` and `hasOptions` are read when milestones 7 and 8 need
  them.

## Goal

`mjmx file.mjml`, run in a directory whose `.mjmlconfig` lists `mjml-msobutton`,
renders `<mj-msobutton>` through the real package in a Node process, and the
output is html-compare equal to `mjml@5.4.0` with the same config. This is the
first milestone where a plugin runs.

Scope is **leaf plugins under `mj-column` or `mj-hero`**: a plugin tag with no
element children, which only reads its attributes and content and returns
markup. `mjml-msobutton` (1,569 downloads a month) is exactly this: it uses
`getAttribute`, `getStyles`, `htmlAttributes`, `getContent` and mjml's
`widthParser`, has `endingTag: true`, and calls neither `renderMJML` nor
`renderChildren` (read from the 1.1.0 package).

## Change from the architecture doc

The architecture doc puts a new `HostBridge` trait, a `plugins` cargo feature
and JSON types into codegen. For a leaf, mjmx already has the whole path: a
registered Tier 1 custom component (`ComponentLookup` → `CustomComponent` →
`ComponentCx`) renders through `render_custom_in_cell`, which writes the column
cell and then calls the component. Milestone 2 builds on that instead:

- `mjmx-plugin-host` implements `ComponentLookup`; each plugin tag is a
  `CustomComponent` whose `render` makes one round trip to Node.
- Codegen stays free of JSON and process code, so no `plugins` feature is
  needed and the wasm build gains only the few lines below. This removes round
  4's two blockers (the umbrella's dependency on the host crate, and feature
  gated types used on the default path).
- `render_source` already takes `registry: Option<&dyn ComponentLookup>`
  (`crates/mjmx/src/lib.rs:126`) and builds the linter's name set from it
  (`lib.rs:194`), so the umbrella needs no dependency on the host crate either.

The reentrant parts (`renderNode`, fragments, containers) need more than the
Tier 1 ABI; milestones 3 to 5 extend `ComponentCx` for them. The items moved
here from milestone 1 that only containers use (`ChildPos`, `ParentKind`,
`section_gutter`, `container_width_exact`, `mj_class_stack`, container changes
for plugin nodes, `classes_default`) move on to milestone 3, where the first
plugin container needs them. Milestone 2 keeps `parse_with` and the attribute
split, which a leaf needs.

## Codegen and syntax changes

1. **Plugin defaults in the cell.** mjml's column writes the cell from
   `child.getAttribute`, which includes the plugin's `defaultAttributes`.
   `render_custom_in_cell` today resolves with no component default, so
   `mj-msobutton`'s default `align="center"` and `padding="10px 25px"` would be
   missing. `CustomComponent` gains

   ```rust
   /// The component's own default for attribute `name`, mjml's `defaultAttributes`.
   /// Used for the cell a parent column writes; `None` by default.
   fn default_attribute(&self, name: &str) -> Option<&str> {
       let _ = name;
       None
   }
   ```

   `render_custom_in_cell` takes `comp: &'a dyn CustomComponent` (its caller
   already holds an `&'a` component from `ctx.registry()`), so the returned
   `&str` lives for `'a` and can be the `component_default` of
   `Semantic::attribute`. It passes `comp.default_attribute(name)` for `align`,
   `container-background-color` and the `padding` family, and uses
   `comp.default_attribute("css-class")` (as `Cow::Borrowed`) only when the
   cascade gives none. Native components that do not override it render
   exactly as before.
2. **Ending tags.** `ComponentLookup` gains

   ```rust
   /// Registered tags whose body is raw content, mjml's `endingTag`.
   fn ending_tags(&self) -> Vec<&str> {
       Vec::new()
   }
   ```

   `mjmx-parser` gains `pub struct ParseOptions<'o> { pub extra_ending: &'o
   [&'o str] }` (`Default` empty) and

   ```rust
   pub fn parse_with<'a>(
       source: &'a str,
       allocator: &'a Allocator,
       options: &ParseOptions<'_>,
   ) -> ParserReturn<'a>
   ```

   `parse` calls it with the default. `Parser` gains a private field
   `extra_ending: std::vec::Vec<String>` and
   `pub fn with_extra_ending(mut self, tags: &[&str]) -> Self`, which copies
   the set, so `Parser<'a>` keeps one lifetime and `Parser::new` is unchanged.
   The branch at `parser.rs:283` becomes
   `tag.is_ending_tag() || self.extra_ending.iter().any(|t| t == raw_tag)`.
   `render_source` parses with
   `registry.map(|r| r.ending_tags()).unwrap_or_default()`. Partials resolved
   by `mjmx-transformer`, the formatter and the language server keep plain
   `parse` until milestone 8; this is a documented limit (mjml 5 ignores
   includes by default).
3. **The mjml attribute split.** The host needs the three maps mjml hands a
   constructor. `mjmx-semantic` gains

   ```rust
   pub struct SplitAttrs<'a> {
       pub attributes: Vec<(&'a str, Cow<'a, str>)>,
       pub global: Vec<(&'a str, &'a str)>,
       pub raw: Vec<(&'a str, &'a str)>,
   }
   impl<'a> Semantic<'a> {
       pub fn split_attributes(&self, el: &Element<'a>) -> SplitAttrs<'a>;
   }
   ```

   `attributes` is mjml's `applyAttributes` result without class defaults: the
   `mj-attributes` row for the raw tag, overlaid by `mj-class` values (later
   class wins; `css-class` concatenated through `class_css_class`), overlaid by
   inline attributes; `mj-class` itself is dropped. `global` is the `mj-all`
   row; `raw` is the inline attributes without `mj-class` (mjml's `rawAttrs`
   omits it, `mjml-core@5.4.0` `lib/index.js:735`). A valueless inline
   attribute becomes `""`, as in mjml. Each list is sorted by name. It is built
   from the registry's existing `per_tag_names`, `per_tag`, `class_names`,
   `class`, `class_css_class`, `all_names` and `all`, so `AttributesRegistry`
   does not change. Class defaults (`<mj-class>` children) stay out until
   milestone 3.
4. **ComponentCx additions**, for the host component:
   - `pub fn mjml_attributes(&self) -> SplitAttrs<'a>` (calls
     `split_attributes`);
   - `pub fn span(&self) -> Span`, so a host error can label the element;
   - `pub fn add_component_head_style(&mut self, css: impl Into<String>)`,
     mjml's `addComponentHeadSyle` (sic), forwarding to milestone 1's list.

All four are additive public API on `mjmx-codegen`, `mjmx-semantic` and
`mjmx-parser`, approved with this plan. The host depends on `mjmx-semantic`
directly, so codegen does not re-export `SplitAttrs`.

## Umbrella changes

`render_with_components` and `render_file_with_components` drop the soft
diagnostics. The CLI prints them, so `mjmx` gains

```rust
pub fn render_with_components_diagnostics(
    source: &str, options: &RenderOptions, registry: &dyn ComponentLookup,
) -> Result<(String, Vec<Diagnostic>), Vec<Diagnostic>>;
pub fn render_file_with_components_diagnostics(
    path: &Path, options: &RenderOptions, registry: &dyn ComponentLookup,
) -> Result<(String, Vec<Diagnostic>), Vec<Diagnostic>>;
```

both thin calls into the existing `render_source_with` and `render_file_with`.

## The host crate: `crates/mjmx-plugin-host`

```
Cargo.toml       workspace package fields, [lints] workspace = true
src/lib.rs       HostConfig, HostHandle, re-exports
src/error.rs     HostError (plain enum with Display and Error impls)
src/process.rs   runtime lookup, script file, spawn, reader thread
src/protocol.rs  message types (serde), Session, unit tests
src/plugin.rs    PluginComponent (CustomComponent) and ComponentLookup impl
host/host.mjs    the Node side, embedded with include_str!
tests/host.rs    real process tests
```

Dependencies: `mjmx-codegen`, `mjmx-semantic`, `mjmx-syntax`,
`mjmx-diagnostics`, `mjmx-span`, `serde`, `serde_json` (all in the workspace; no
`thiserror`, which the workspace does not use); dev: `mjmx`,
`mjmx-html-compare`. The root `Cargo.toml` gains a `[workspace.dependencies]`
entry; `members = ["crates/*", ...]` already covers the crate.

**Public API.**

```rust
pub struct HostConfig {
    pub config: PathBuf,           // the config file
    pub runtime: Option<PathBuf>,  // None: `node` on PATH
    pub timeout: Duration,         // `hello` and each reply
}
pub struct HostHandle { session: Arc<Mutex<Session>>, components: Vec<PluginComponent> }

impl HostHandle {
    /// Start the runtime and read `hello`. `Ok(None)` when the config loads
    /// zero packages; the child is shut down first, and the caller renders
    /// without a host.
    pub fn start(config: &HostConfig) -> Result<Option<HostHandle>, HostError>;
    /// `.mjmlconfig` in `dir`, mjml's directory rule (`.mjmlconfig.js` loads
    /// only when named through `--config`).
    pub fn discover(dir: &Path) -> Option<PathBuf>;
}
impl ComponentLookup for HostHandle { /* get, names, ending_tags */ }
impl Drop for HostHandle { /* shutdown, poll try_wait every 10 ms for 1 s, kill */ }
```

`HostHandle` and `PluginComponent` implement `Debug` by hand, printing tag
names, as `ComponentRegistry` does.

`HostError` variants: `ConfigNotFound(PathBuf)`, `RuntimeNotFound(PathBuf)`,
`Spawn(io::Error)`, `Protocol(String)`, `Timeout`, `Exited(Option<i32>)`,
`Plugin { message, stack }`, `UnsupportedMjmlCore(String)`, `Refused(String)`
(a builtin name or a `rawElement` class).

**Process.** The runtime is `HostConfig.runtime`, else `node` on `PATH`. The
embedded script is rewritten on every start to the OS temp directory as
`mjmx-host-<crate version>.mjs`, through a temporary file renamed into place. It
runs as `node <script> <config path>` with the CLI's working directory, piped
stdin and stdout, inherited stderr. A reader thread sends each stdout line into
an `mpsc::Receiver<io::Result<String>>`.

**Session.**

```rust
pub(crate) struct Session {
    child: Option<Child>,
    writer: Box<dyn Write + Send>,
    lines: Receiver<io::Result<String>>,
    next_id: u64,
    dead: bool,
}
impl Session {
    pub(crate) fn from_parts(writer: Box<dyn Write + Send>, lines: Receiver<io::Result<String>>) -> Self;
}
```

Requests are written with `write_all` and `flush`, replies taken with
`recv_timeout(HostConfig.timeout)`. After `Timeout` or `Protocol`, the session
kills the child and sets `dead`; every later request returns `Exited`. A closed
channel calls `child.wait()` for the status. Accepted `mjmlCore` majors are 4
and 5. Each `PluginComponent` holds a clone of the `Arc` and locks it for one
request, so the lookup is `Sync`, which `dev` will need in milestone 8.

**Protocol for this milestone** (newline delimited JSON; the architecture doc's
envelope: requests carry `id` and `kind`, replies `re` and `ok` or `err`):

| kind | sender | body | reply |
| --- | --- | --- | --- |
| `hello` | host, first line, no reply | `{ mjmlCore, tags: [{ name, kind, endingTag, rawElement, allowedAttributes, defaultAttributes }], dependencies, packageCount, preprocessorCount, hasOptions }` | none |
| `render` | mjmx | `{ node: { tagName, attributes, globalAttributes, rawAttrs, content, children: [] }, context: { containerWidth: "<n>px" }, breakpoint: "<n>px" }` | `{ html, head: { headStyle: { tag: css }, componentsHeadStyle: [css], mediaQueries: { class: rule } } }` |
| `shutdown` | mjmx, no reply | `{}` | none |

`attributes` and `styles` in the reply (the architecture doc's wrapper inputs)
are not needed yet: the cell comes from `default_attribute` plus the cascade,
which equals mjml's `getAttribute` for the cell's attributes.

**PluginComponent.** One per body tag in `hello`, holding its name,
`endingTag`, default attributes and the `Arc`.

- `tag()`: the name. `is_container()`: `false`.
- `default_attribute(name)`: from `defaultAttributes`.
- `render(cx)`: an element with element children is an error, `plugin
  containers arrive in milestone 5`. Otherwise it sends `render` with
  `cx.mjml_attributes()`, `content = if endingTag { cx.raw_inner().trim() }
  else { "" }` (mjml trims ending tag content, `mjml-parser-xml@5.4.0`
  `lib/index.js:322`), `cx.container_width()` and `cx.breakpoint()`; writes
  `html` with `cx.write`; feeds each `headStyle` value to `cx.add_style` and
  each `componentsHeadStyle` entry to `cx.add_component_head_style`. Non empty
  `mediaQueries` is an error, `plugin media queries arrive in milestone 6`. A
  host error becomes a `Diagnostic` on `cx.span()` with the message and the
  first 20 stack lines in the help.

**Startup rules.**

- A tag that `MjmlTag::from_str` recognizes (any builtin, including `mj-all`
  and `mj-class`) is `Refused`.
- A `rawElement` class is `Refused` (raw plugins arrive with containers).
- A `head` kind tag is left out of `get`, `names` and `ending_tags`, so it stays
  an unknown tag and fails as it does today; the config's body tags still load.

**host/host.mjs.**

1. First statement: route `process.stdout.write`, `console.log`, `info` and
   `debug` to stderr. Never touch `process.stdin`. Protocol I/O is
   `fs.readSync(0)` into a line buffer and `fs.writeSync(1)` until every byte is
   written; `EAGAIN` sleeps 1 ms with `Atomics.wait` and retries; `readSync`
   returning 0 exits with status 0.
2. `createRequire` rooted at the config file's directory. Require `mjml` if it
   resolves, then `mjml-core`; a missing `mjml-core` exits with status 2 and a
   stderr message naming `npm i mjml`.
3. Read the config (JSON for `.mjmlconfig`, `require` for `.mjmlconfig.js`) and
   load each package as mjml's `handleMjmlConfigComponents` does: a relative
   path resolved against the config directory or a package name, the module's
   default export or the module, an array or object of classes. Collect each
   class's static `dependencies`.
4. Send `hello`: `mjmlCore` is `mjml-core`'s `package.json` version; each tag's
   `defaultAttributes`, `allowedAttributes`, `endingTag`, `rawElement` are the
   class statics; `kind` is `head` when the class extends `HeadComponent`, else
   `body`.
5. Per `render`: build `context = { containerWidth, globalData: { breakpoint },
   components: {}, addHeadStyle(name, fn), addComponentHeadSyle(fn),
   addMediaQuery(className, spec) }` with recorders; construct the class with `{
   attributes, globalAttributes, rawAttrs, content, children: [], context,
   props: {} }`; record `component.headStyle` under the tag and
   `component.componentHeadStyle` as `initComponent` does; call `render()`;
   call each recorded style function with `breakpoint`; reply. An exception
   replies `err` with `message` and `stack`.

## CLI

`RenderArgs` gains, outside `RenderOptionArgs`:

- `--config <PATH>`: the config file to load (mjml's `mjmlConfigPath`);
  a missing file exits 1 with `ConfigNotFound`.
- `--no-plugins`: skip discovery, for users who need the old behavior in a
  directory with a `.mjmlconfig`.
- `--js-timeout <SECONDS>`: `u64`, at least 1, default 10.

`run_render`, before the existing `--watch` branch: the config is `--config`,
else `HostHandle::discover(current_dir)` unless `--no-plugins`. A found config
with `--watch` or `--allow-http-includes` exits 1 with `mjmx: <flag> does not
work with plugins yet (.mjmlconfig found at <path>)`. Otherwise
`HostHandle::start` with `runtime` from `MJMX_JS_RUNTIME`; on `Ok(Some(host))`
render through `render_file_with_components_diagnostics` (file input) or
`render_with_components_diagnostics` (stdin) with `&host`; on `Ok(None)` the
normal path; on `Err` print `mjmx: plugin host: <error>` and exit 1. No config
means no host and byte identical output. A found config makes Node a
requirement; `docs/plugins.md` says so. `lint`, `fmt`, `dev`, `lsp` are
unchanged until milestone 8.

## Fixtures

- `fixtures/plugins/package.json` pins `mjml@5.4.0` and `mjml-msobutton@1.1.0`;
  `package-lock.json` is committed; `node_modules` is already gitignored by
  `.gitignore:12`.
- `fixtures/plugins/mjml-msobutton/` holds `input.mjml`, `.mjmlconfig`
  (`{ "packages": ["mjml-msobutton"] }`) and `expected.html`:

  ```xml
  <mjml><mj-body><mj-section><mj-column>
    <mj-msobutton href="https://x.test" mso-width="220px">Click <b>now</b></mj-msobutton>
    <mj-msobutton href="https://x.test" css-class="cta" align="left" padding="4px">Two</mj-msobutton>
  </mj-column></mj-section></mj-body></mjml>
  ```

- `fixtures/plugins/generate.mjs`, run from `fixtures/plugins`, renders every
  `<pkg>/input.mjml` with `await mjml2html(src, { beautify: true,
  mjmlConfigPath: "<pkg>/.mjmlconfig" })` from `mjml@5.4.0` and writes
  `expected.html`; outputs are never edited.
- `fixtures/plugins/_host/`, local plugins for host tests, each a `.mjmlconfig`
  listing `"./plugin.js"` and a `plugin.js` requiring `mjml-core` from
  `fixtures/plugins/node_modules`:
  `empty` (`{ "packages": [] }`, no `plugin.js`); `logs` (`mj-logs`, render
  calls `console.log("noise")` and returns `<p>ok</p>`); `throws` (render
  throws `Error("boom")`); `builtin` (`componentName = "mj-text"`); `raw`
  (`rawElement = true`); `head` (extends `HeadComponent`, plus a body tag
  `mj-ok` returning `<p>ok</p>`); `media` (render calls
  `this.context.addMediaQuery("x", { parsedWidth: 1, unit: "px" })`).
- `Makefile` (all added to `.PHONY`): `plugin-fixtures` runs `npm ci` in
  `fixtures/plugins` when `node_modules` is missing; `plugin-goldens` runs
  `cd fixtures/plugins && node generate.mjs`; `plugin-test` depends on
  `plugin-fixtures` and runs `MJMX_REQUIRE_NODE=1 cargo test -p
  mjmx-plugin-host -p mjmx-cli`; `preflight` adds `plugin-test`. The first
  `preflight` on a clone runs `npm ci` and needs the network.

## Tests

- **Parser** (`mjmx-parser` unit tests): `parse_with` with `extra_ending =
  ["mj-x"]` keeps `<mj-x><b>a</b></mj-x>` as one text child; default `parse`
  still parses `<b>` as an element.
- **Semantic** (`mjmx-semantic` unit tests): `split_attributes` for an element
  with a per tag row, two `mj-class` classes each setting `css-class` (the value
  concatenates), an `mj-all` row, and inline attributes overriding both; `raw`
  excludes `mj-class`; `global` holds only the `mj-all` row; a valueless inline
  attribute is `""`.
- **Codegen and umbrella** (`crates/mjmx/tests/custom_components.rs`):
  - cell defaults for `align`, `container-background-color`, `padding` and
    `css-class`; the `css-class` default used only when the cascade gives none;
    a component without overrides unchanged (existing assertions);
  - a test `ComponentLookup` overriding `ending_tags` for `mj-raw-badge`:
    `raw_inner` returns `a <b>b</b>` verbatim through `render_with_components`;
  - `ComponentCx`: `span()` equals the element span, `mjml_attributes()` equals
    `split_attributes`, and `add_component_head_style` CSS precedes
    `add_style` CSS in the head.
- **Protocol** (unit tests in `src/protocol.rs`, `Session::from_parts` with an
  `Arc<Mutex<Vec<u8>>>` backed writer and an in memory channel): `hello`
  parsed; `render` request serialized as specified; `re` mismatch, malformed
  JSON, missing `hello`, `mjmlCore` major 3, `err` reply, timeout on an empty
  channel (session then `dead`, next request `Exited`), closed channel.
- **Host** (`tests/host.rs`, real Node, skipped without `node` or
  `fixtures/plugins/node_modules` unless `MJMX_REQUIRE_NODE=1`):
  `runtime` pointing at a missing file gives `RuntimeNotFound`; `_host/empty`
  gives `Ok(None)` and the child has exited; `_host/logs` renders `<p>ok</p>`
  and the noise stays off the channel; `_host/throws` gives a `Plugin`
  diagnostic with `boom`; `_host/builtin` and `_host/raw` give `Refused`;
  `_host/head` loads `mj-ok` and leaves the head tag unknown; `_host/media`
  gives the media query error; an element with children gives the containers
  error; a config in a temp directory outside `fixtures/plugins` (no
  `mjml-core`) gives `Exited(Some(2))`.
- **Corpus** (`tests/host.rs`): every `fixtures/plugins/<pkg>/` (not `_host`)
  renders with `render_with_components_diagnostics` at V5 html-compare equal to
  `expected.html`; `mjml-msobutton` is the first.
- **CLI** (`apps/mjmx-cli/tests/plugins.rs`, skipped as above; clap unit tests
  in `main.rs`): rendering the fixture from its directory is html-compare equal
  to the golden after stripping the `<!-- FILE: -->` comment; `--watch` with a
  found config exits 1 with the message; a missing `--config` file exits 1;
  `--no-plugins` renders as without a config; `--config`, `--js-timeout` (0
  rejected) and `--no-plugins` parse.
- **No config**: the goldens and `custom_components.rs` existing tests pass
  unchanged, and the byte check after step 7 is identical.

## Docs

- `docs/plugins.md` (create): using plugins (`.mjmlconfig`, Node, the flags,
  `--no-plugins`), what works in this milestone (leaf plugins under columns and
  heroes), and the limits: no containers, `renderMJML`, head plugins, media
  queries, preprocessors, includes, `watch`, `dev`, `lint`, `fmt`, `lsp`;
  `containerWidth` is a whole pixel value until milestone 3; mjml-core version
  mixing; a found config requires Node.
- `CLAUDE.md`: the "Won't port" bullet and the "Custom / unknown components"
  section say `.mjmlconfig` packages run through the plugin host, pointing to
  `docs/plugins.md`. `docs/design/custom-components.md`'s Problem and
  Non-goals sections get the same pointer.
- `mjml-plugin-host.md`: milestone 2 points here; the items moved to milestone
  3 are added there; the Codegen host interface section notes that milestone 2
  builds on `ComponentLookup` and that the feature and `HostBridge` are
  revisited in milestone 3.

## Steps

0. Byte baseline (m0 byte loop, `PHASE=before`) and wasm size baseline.
1. Parser `parse_with` with its tests.
2. Semantic `split_attributes` with its tests.
3. Codegen and umbrella changes with their tests. Verify: `cargo test
   --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`; wasm
   size (record; stop for review above 1,024 bytes growth).
4. `fixtures/plugins/package.json`, `npm ci`, the `_host` plugins.
5. `mjmx-plugin-host` crate, `host.mjs`, protocol unit tests and host tests.
   Verify: `MJMX_REQUIRE_NODE=1 cargo test -p mjmx-plugin-host`.
6. `mjml-msobutton` fixture, generator, golden, corpus test, Makefile targets.
   Verify: `make plugin-test`.
7. CLI flags, wiring and tests. Verify: `make plugin-test`; byte check
   (`PHASE=after`, `diff -r` prints nothing, delete `target/byte-check`).
8. Docs. Verify: `make preflight`. `fixtures/plugins/node_modules` stays: it is
   the gitignored install `plugin-test` uses.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-parser/src/lib.rs`, `src/parser.rs` | modify: `ParseOptions`, `parse_with`, `with_extra_ending` |
| `crates/mjmx-semantic/src/lib.rs` | modify: `SplitAttrs`, `split_attributes` |
| `crates/mjmx-codegen/src/custom.rs` | modify: `default_attribute`, `ending_tags`, `ComponentCx` additions |
| `crates/mjmx-codegen/src/render.rs` | modify: `render_custom_in_cell` signature and cell defaults |
| `crates/mjmx/src/lib.rs` | modify: `parse_with` in `render_source`, two diagnostics functions |
| `crates/mjmx/tests/custom_components.rs` | modify: new tests |
| `crates/mjmx-plugin-host/` | create (layout above) |
| `Cargo.toml` (workspace) | modify: `mjmx-plugin-host` dependency entry |
| `apps/mjmx-cli/Cargo.toml`, `src/main.rs`, `tests/plugins.rs` | modify, create: flags, host start, wiring, tests |
| `fixtures/plugins/` (`package.json`, `package-lock.json`, `generate.mjs`, `mjml-msobutton/`, `_host/`) | create |
| `Makefile` | modify: `plugin-fixtures`, `plugin-goldens`, `plugin-test`, `preflight`, `.PHONY` |
| `docs/plugins.md` | create |
| `CLAUDE.md`, `docs/design/custom-components.md`, `docs/design/mjml-plugin-host.md` | modify: Docs section |

## Out of scope

- Plugin containers, `renderMJML`, `renderNode`, head plugins, media queries,
  preprocessors, class defaults, exact fractional `containerWidth`, Bun and
  Deno.
- `lint`, `fmt`, `dev`, `lsp`, `watch` and includes with plugins.
- Plugins under `mj-section`, `mj-group`, `mj-wrapper` or `mj-body`: they get
  the Tier 1 cell today, which is wrong for those parents (milestone 3).
