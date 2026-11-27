# Plugin host, milestone 8b: plugins in mjmx dev and mjmx lsp

Implementation plan for the second half of milestone 8 of
`mjml-plugin-host.md`. Status: implemented (round 1 findings and resolution
in `mjml-plugin-host-review.md`).

As built: the LSP stdio tests live in `crates/mjmx-language-server/tests/lsp_smoke.rs`
(next to the existing session test) and add a failed config warning case;
`JS_RUNTIME_ENV` moved into the host crate so the CLI and the LSP share it;
`HostSlot::reset` serves the poisoned lock recovery. After implementation, root discovery
of `.mjmlconfig` was dropped from the LSP (a security review: opening an
untrusted folder would run its plugin JavaScript); only `mjmlConfigPath` loads. Byte check identical; wasm
462,941 B, unchanged.

## Goal

The two long running commands load a `.mjmlconfig` too:

| command | today with a config | after 8b |
| --- | --- | --- |
| `mjmx dev <file>` | plugin tags are unknown components; the preview shows the error page | the preview renders through the host; the host restarts when the config changes, and on the next build after a request finds it dead; click to source is refused whenever a config is set |
| `mjmx lsp` | plugin tags are flagged unknown; plugin ending bodies parse as elements; formatting re-indents them | plugin tags and head plugins lint clean in place, ending bodies are raw, formatting keeps them verbatim |

## How each server uses the host

- **dev** renders on every preview request and on every watcher rebuild, so it
  keeps a live host, as `--watch` does. Renders block on Node: `/preview`
  renders inside `tokio::task::spawn_blocking`; the watcher already runs on its
  own thread (`watcher.rs:55`). Both lock one `Arc<Mutex<HostSlot>>`, so renders
  are serialized. A poisoned lock is recovered with `PoisonError::into_inner`
  and the slot reset to `NotStarted`; a `JoinError` from `spawn_blocking`
  renders an error page saying the render panicked.
- **lsp** only parses, lints and formats. At `initialize` it starts the host
  inside `spawn_blocking`, takes a `PluginTags` snapshot, and drops the host
  there (dropping may block up to 1 s while the process exits), so only the
  snapshot crosses back. Preprocessors never run in the LSP: diagnostics must
  point into the text the editor shows.

## Host crate changes

1. **`HostSlot`** (new `slot.rs`), the lifecycle the CLI's watch has today,
   shared by watch and dev:

   ```rust
   pub struct HostSlot { config: Option<HostConfig>, state: State }
   enum State { NotStarted, Absent, Running(HostHandle), Failed(String) }
   pub enum Restart { IfNeeded, Now, Never }
   impl HostSlot {
       pub fn new(config: Option<HostConfig>) -> Self;
       /// `NotStarted` starts; `Now` restarts; `IfNeeded` also restarts a
       /// `Failed` slot or a dead host; `Never` only starts a `NotStarted` slot
       /// and otherwise reports the current state (for `/preview`, so a failed
       /// start is not retried on every page load).
       pub fn prepare(&mut self, restart: Restart) -> Result<Option<&HostHandle>, String>;
       pub fn config_path(&self) -> Option<&Path>;
   }
   ```

   `Err` is the start failure as `plugin host: <error>`, kept in `Failed` so a
   later `Never` can show it. `Ok(None)` means no config or nothing to run. A
   compile time assertion keeps `HostSlot: Send + Sync`. The CLI's watch switches
   to it (first build `Now`, rebuilds `IfNeeded`, config change `Now`); its
   behaviour does not change.
2. **`PluginTags`** (new `tags.rs`): `#[derive(Debug, Clone, Default)] pub struct
   PluginTags { pub body: Vec<String>, pub head: Vec<String>, pub ending:
   Vec<String> }` with helpers `body_set()`, `head_set()` (`BTreeSet<&str>`) and
   `ending()` (`Vec<&str>`) for `lint_with_plugins`, `parse_with` and
   `format_with`. No `ComponentLookup` impl (nothing would use it).
   `HostHandle::tags(&self) -> PluginTags`.

## Dev server changes

1. `DevOptions` gains `plugins: Option<HostConfig>` (`Default` sets `None`).
   `mjmx-dev-server` depends on `mjmx-plugin-host` and on `mjmx` with feature
   `plugins`.
2. `AppState` gains `host: Arc<Mutex<HostSlot>>` and `plugins_on: bool`
   (`config_path().is_some()`); `watcher::spawn(path, options, reload_tx, host:
   Arc<Mutex<HostSlot>>)`. `render_preview(path, options, host:
   Result<Option<&dyn ComponentLookup>, String>)`: `Err` renders the error page
   with the message as one diagnostic.
3. The watcher copies the CLI's classifier (the `watch.rs` header already
   chooses copying over sharing): the config by canonical path, before the
   dotfile filter. `Config` calls `prepare(Restart::Now)`; a build calls
   `prepare(Restart::IfNeeded)`. A start failure is fingerprinted like a failed
   render (the message hashed), so the browser reloads to show the error page.
   `/preview` calls `prepare(Restart::Never)`.
4. `/whence` answers `{ "error": "source lookup is off when a plugin config is
   loaded" }` whenever `plugins_on`, regardless of host state (a deliberate,
   coarser rule than "documents that use plugins": `render_with_sourcemap`
   takes no registry).
5. CLI: `DevArgs` flattens `PluginArgs`; `run_dev` canonicalizes the config and
   exits on a missing one, as `run_watch` does, then builds the `HostConfig`
   (preprocessors only for `--config`) and passes it in. A config deleted mid
   session is a `Config` event whose restart fails into the error page. A
   config created after `mjmx dev` started is not noticed.

## LSP changes

1. `Backend` gains `plugins: RwLock<Option<PluginTags>>` and `plugin_warning:
   RwLock<Option<String>>`. In `initialize` the config is
   `initializationOptions.mjmlConfigPath` (relative paths resolve against the
   root), else `.mjmlconfig` in the root (`rootUri`, read with
   `#[allow(deprecated)]` if lsp types marks it, else the first workspace
   folder); a non file root skips discovery. The host starts with
   `MJMX_JS_RUNTIME` if set, `DEFAULT_TIMEOUT`, `run_preprocessors: false`,
   `quiet: true`. `Ok(None)` means no plugins. A failure is stored and sent as a
   `window/logMessage` warning from `initialized`, and the server runs without
   plugins.
2. `refresh_index` clones the tags out of the lock before awaiting.
   `analysis::diagnostics`, `document_symbols` and `formatting` take
   `Option<&PluginTags>`: `parse_with` its ending tags, `lint_with_plugins` with
   its sets, `format_with` its ending tags.
3. Completion and hover for plugin tags are out of scope. The language server
   binary grows by `mjmx-plugin-host` and the embedded host script (recorded).

## Fixtures and tests

- New `_host/exit/`: a plugin `mj-exit` whose `render` calls `process.exit(1)`,
  so the host dies and `is_dead()` turns true (`protocol.rs:203-206`).
- New `_host/fragment/dev.mjml`: a document using `mj-frag-text`.
- Host crate (Node tests, `make plugin-test`):
  - `HostSlot` with no config is `Ok(None)`; a missing config is `Err` starting
    `plugin host:`, `Never` then returns the same `Err` without retrying, and
    `IfNeeded` retries;
  - replacement: with `_host/head`, render `<mj-head-thing label="x">` then
    `mj-ok` (`ok x`); `prepare(Restart::Now)`; render `mj-ok` alone (`ok
    unset`: module state reset, so the host was replaced);
  - dead host: render `mj-exit` (fails), `is_dead()` is true, `prepare(IfNeeded)`
    starts a new host, a following `_host/logs`-style render works (the
    `_host/exit` config also lists `mj-ok`);
  - `PluginTags` from `_host/head`: body `["mj-ok"]`, head the three head
    tags, ending `["mj-ok"]`.
- CLI watch tests keep passing on `HostSlot`.
- Dev server: a copied `node_ready()`; `/preview` of `_host/fragment/dev.mjml`
  renders `mj-frag-text`; `/whence` with a config returns the refusal; a slot
  whose start failed renders the error page with the message; classification
  unit tests for `Config` and `Input` in their own temp dir
  (`mjmx-dev-classify-<pid>`). Existing tests (`routes.rs`, `page.rs`,
  `watcher.rs`) gain the new arguments.
- LSP analysis unit tests with a hand built `PluginTags` (no Node): a body
  plugin tag is clean; a head plugin directly in `mj-head` is clean and in the
  body flagged; `<mj-frag-text><mj-text>x</mj-text></mj-frag-text>` gives a
  symbol with no children with the tags, an `mj-text` child without them;
  formatting keeps that body verbatim.
- LSP stdio test (Node gated, copied `node_ready()`): `initialize` with
  `rootUri: null`, no workspace folders, and an absolute `mjmlConfigPath` built
  from `CARGO_MANIFEST_DIR/../../fixtures/plugins/_host/fragment/.mjmlconfig`;
  open `dev.mjml`'s text; the published diagnostics are empty; without the
  option, `mj-frag-text` is flagged.
- Makefile: `plugin-test` adds `-p mjmx-dev-server -p mjmx-language-server`.
- Byte check (milestone 0's procedure, as in 8a) identical; wasm size
  recorded (neither crate is in wasm); stop above 1,024 bytes growth.

## Steps

0. Byte and wasm baselines.
1. Host crate (`HostSlot`, `Restart`, `PluginTags`, `tags()`, fixtures,
   tests); CLI watch on `HostSlot`. Verify: clippy, `make plugin-test`.
2. Dev server and `DevArgs`, with tests. Verify: `make plugin-test`.
3. LSP, with tests. Verify: `make plugin-test`.
4. Byte check, wasm, docs (`docs/plugins.md`: dev and lsp, restart only after a
   failed request finds the host dead, the LSP never preprocessing;
   architecture doc: 8b points here; `CLAUDE.md`; the dev server crate doc's
   "only tokio crate" claim fixed). Verify: `make preflight`.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-plugin-host/src/{lib.rs,slot.rs,tags.rs}`, `tests/host.rs` | create, modify |
| `apps/mjmx-cli/src/{main.rs,watch.rs}`, `tests/lsp_stdio.rs` | modify |
| `crates/mjmx-dev-server/{Cargo.toml,src/lib.rs,src/routes.rs,src/page.rs,src/watcher.rs}` | modify |
| `crates/mjmx-language-server/{Cargo.toml,src/lib.rs,src/server.rs,src/analysis.rs}` | modify |
| `fixtures/plugins/_host/exit/`, `fixtures/plugins/_host/fragment/dev.mjml` | create |
| `Makefile`, `Cargo.lock` | modify |
| `docs/plugins.md`, `docs/design/mjml-plugin-host.md`, `CLAUDE.md` | modify |

## Out of scope

Completion and hover for plugin tags; preprocessors in the LSP; refreshing the
LSP's tag snapshot when the config changes (restart the server); click to
source when a config is loaded; noticing a config created after `mjmx dev`
started.
