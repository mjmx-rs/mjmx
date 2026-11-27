# Plugin host, milestone 7: preprocessors

Implementation plan for milestone 7 of `mjml-plugin-host.md`. Status:
implemented, after two review rounds (findings and resolution in
`mjml-plugin-host-review.md`). Byte check: 86 fixtures at V4 and V5 identical.
Wasm: 462,418 to 462,798 bytes (+380). Deviations:

- The CLI's discovery flag is a two value enum (`Discovered::Yes`/`No`) rather
  than a bool, per the enums over booleans rule.
- `IncludeOptions` gained a lifetime and a manual `Debug` (a closure has none).
- The umbrella test lives in `crates/mjmx/tests/custom_components.rs` under
  `cfg(feature = "plugins")`.

## Goal

A `.mjmlconfig.js` named with `--config` (mjml's `mjmlConfigPath`) runs its
`preprocessors` on the source before mjmx parses it, and on every included
mjml partial, as mjml does. The target is `@checkthiscloud/mjml-i18n@0.1.1`
(runtime deps `jsep`, `@jsep-plugin/object`, `fast-xml-parser`; peer `mjml
^5.2.2`, met by the pinned 5.4.0), html-compare equal to `mjml@5.4.0`.

## How mjml does it (5.4.0, read and run)

- `mjml-core/lib/index.js:524-566`: only with `mjmlConfigPath` (or
  `useMjmlConfigOptions`) does mjml read the config's `preprocessors`, taking
  the value as is, with no `require`. `readMjmlConfig` `require`s the file
  only when it is named `.mjmlconfig.js`, else `JSON.parse`s it, so a JSON
  config can hold no working preprocessor. mjml-cli never passes
  `mjmlConfigPath` itself, so preprocessors run only from an explicit config.
- `mjml-parser-xml/lib/index.js:359-360`: `xml = flow(preprocessors)(xml)` on
  the raw source; mjml partials go back through `MJMLParser` with the same
  options (`:224-228`), after wrapping a partial with no `<mjml>` in
  `<mjml><mj-body>…</mj-body></mjml>`. `css` and `html` includes are read raw
  (`:124-184`). A throw anywhere aborts the render.
- Checked: with `mjmlConfigPath: './.mjmlconfig.js'` exporting
  `{ packages: [], preprocessors: [createI18nPreprocessor({ locale: 'cs',
  vars: { firstName: 'Ada' } })] }`, `{{ i18n('hello', { name:
  get('firstName') }) }}` renders `Ahoj Ada!`; without the option the marker
  stays as text.
- mjml-i18n 0.1.1 also supports `{{ if … }}…{{ else }}…{{ endif }}` and
  `{{ for x in path }}…{{ endfor }}` (`dist/index.cjs:151-207, 304-332`). It
  reads translations only from an `<i18n>` that is a direct child of `<mjml>`
  (`:378-379`) and strips the block itself (`:395`); the `I18nBlock` head
  component it registers exists only for mjml's validator, so mjmx never sees
  the tag.

## Codegen, transformer and umbrella changes

1. `ComponentLookup` gains

   ```rust
   /// Run the config's preprocessors on `source`, mjml's `flow(preprocessors)`.
   /// `None` when there are none to run.
   fn preprocess(&self, source: &str) -> Option<Result<String, Diagnostic>> { None }
   ```

2. `mjmx-transformer`'s `IncludeOptions` gains `pub preprocess: Option<&'p dyn
   Fn(&str) -> Result<String, Diagnostic>>` (the struct gains a lifetime). It is
   applied in the mjml partial branch only, to the loaded text before parsing,
   never to `css` or `html` includes. A preprocessor failure there is an
   **error** diagnostic anchored on the `<mj-include>`, on its own path, not
   through `push_load_failure`, so the V5 sandbox's soft "could not be read"
   handling cannot swallow it and the render stops, as in mjml. Partials are
   preprocessed as bare fragments, not wrapped in `<mjml><mj-body>` first: a
   recorded difference.
3. `render_source` (umbrella) calls `registry.preprocess(source)` before
   `parse_with`; `Some(Ok(text))` replaces the source and turns on the
   partial hook (a closure calling `preprocess`, `None` meaning unchanged),
   `Some(Err(d))` is a render error. The umbrella code sits behind a new `mjmx`
   feature `plugins` (forwarding `mjmx-codegen/plugins`), enabled by the CLI
   and by `mjmx-plugin-host`'s dev dependency, so the wasm binding does not
   carry it; the size figure comes from `make wasm`.
4. Diagnostics after preprocessing carry offsets into the preprocessed text
   (mjml builds its line index from the raw text, so neither is exact). The CLI
   prints diagnostics as `Display` does today, with byte offsets; nothing new
   is printed. Recorded in `docs/plugins.md`. `render_with_sourcemap` takes no
   registry, so preprocessing and source maps cannot meet.

## Host crate changes

1. The host script takes a second argument after the config path: options
   JSON, `{ "runPreprocessors": bool }` (the slot the architecture reserved).
   `HostConfig` gains `pub run_preprocessors: bool`, true from
   `HostConfig::new`.
2. host.mjs at load: `preprocessors` may be an array or a single function
   (lodash `flow` takes either). With `runPreprocessors` on, every entry must
   be a function, else the host prints `mjmx plugin host: preprocessors in
   <config> must be functions; write them in a .mjmlconfig.js` and exits with
   status 3, which `start` maps to a new `HostError::InvalidPreprocessors(path)`
   whose message carries the same hint. With it off and preprocessors listed,
   the host prints once to stderr `mjmx: preprocessors in <config> run only
   with --config, as in mjml` and ignores them.
3. A `preprocess { source }` request runs them in order and replies
   `{ source }`; a non string result throws `a preprocessor returned <type>,
   not a string`. `HostHandle` gains `preprocessors: usize` and
   `run_preprocessors: bool`; its `preprocess` returns `None` unless both are
   set (no request sent), else the reply. Any failure (a throw, a crash, a
   timeout, a reply without `source`) becomes `preprocessor: <message>`, the
   message from the plugin error itself (not `HostError`'s `plugin error:`
   prefix), with the stack's first `STACK_LINES` lines as help, as
   `host_diagnostic` does.
4. `start` returns `None` only when there are no packages and no preprocessors
   to run.
5. Preprocessor state lives as long as the host (mjml re-requires the config
   on every call); harmless for the CLI's one render per host, recorded for
   library users beside the module state note.

## CLI changes

`plugin_config()` returns the path and whether it was discovered;
`start_host` sets `run_preprocessors` to `!discovered`. A discovered
`.mjmlconfig.js` is still not picked up (already true; a regression test).

## Fixtures and tests

- `npm install --save-exact @checkthiscloud/mjml-i18n@0.1.1`.
- Harnesses (`generate.mjs`, `corpus_matches_mjml`): a case uses
  `.mjmlconfig.js` when it has one (it wins over `.mjmlconfig`), and renders
  with its `input.mjml` as `filePath` and includes on (`ignoreIncludes:
  false`; mjmx `file_path` and `ignore_includes: Some(false)`), so a partial
  next to the input loads in both. Cases without includes are unaffected.
- Corpus `fixtures/plugins/mjml-i18n/`: `.mjmlconfig.js` creating the
  preprocessor with `locale: 'cs'` and `vars` (a name, a URL, a list, a flag),
  `input.mjml` with `<mjml><i18n type="json">…</i18n>…`, an `i18n()` marker
  with a `get()` param, a `get()` in an `mj-button` `href`, an `if` block and
  a `for` loop.
- `_host/preprocess/` (golden): a `.mjmlconfig.js` with two preprocessors
  (the first turns `@@x@@` into `X1`, the second appends `2` to `X1`), an
  `input.mjml` using the marker and including `part.mjml`, which uses it too,
  plus a `type="css"` include whose `@@x@@` must survive. Real mjml goldens it.
- Error cases have no `input.mjml`, so the harnesses skip them:
  `_host/preprocess-json/` (`.mjmlconfig` listing a string) and
  `_host/preprocess-throw/` (`.mjmlconfig.js` whose preprocessor throws, and
  a second file `throw-part.mjml` used by a test that includes it).
- `tests/host.rs`: the JSON config fails to start with
  `InvalidPreprocessors` (hint in its message) when run, and starts fine with
  `run_preprocessors: false`; a throw at the root and a throw in an included
  partial (V5, `file_path`, includes on) are each one render error starting
  `preprocessor:` with the stack as help; a non string result errors.
- In memory tests (`lib.rs`): `run_preprocessors` false or a zero count sends
  no request; crash, timeout and a reply without `source` map to the
  `preprocessor:` error.
- Transformer test: the hook runs on an mjml partial and not on `css` or
  `html` includes; a hook error is an error severity diagnostic under the
  sandbox.
- Umbrella test (feature `plugins`) with a native `ComponentLookup` whose
  `preprocess` rewrites text: the parse sees the rewrite; `Err` is a render
  error.
- CLI tests: `--config .mjmlconfig.js` preprocesses; a discovered
  `.mjmlconfig` listing preprocessors prints the note and renders the source
  as written (input without `<i18n>`, which mjmx would reject unpreprocessed);
  a discovered `.mjmlconfig.js` is ignored.
- Byte check identical; wasm size recorded, stop above 1,024 bytes growth.

## Steps

0. Byte and wasm baselines.
1. Codegen, transformer and umbrella (`preprocess` hook, `IncludeOptions`
   hook, feature, error paths) with their tests. Verify: clippy, `cargo test
   --workspace`.
2. Host (argv options, `preprocess` request, checks, start rule, errors), CLI
   (`plugin_config`, `run_preprocessors`), harness changes, `_host` cases.
   Verify: `cargo test -p mjmx --features plugins`, `make plugin-test`.
3. Install mjml-i18n; corpus fixture; `make plugin-goldens`. Verify: `make
   plugin-test`.
4. Byte check, wasm, docs (`docs/plugins.md`: preprocessors, the
   `.mjmlconfig.js` and `--config` rules, offsets after preprocessing, the
   partial wrapping difference, state across renders; architecture doc:
   milestone 7 points here, `--use-mjmlconfig-options` and the config
   `options` block deferred; `CLAUDE.md`). Verify: `make preflight`.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-codegen/src/custom.rs` | modify: `preprocess` |
| `crates/mjmx-transformer/src/lib.rs` | modify: `IncludeOptions.preprocess`, partial branch, tests |
| `crates/mjmx/{Cargo.toml,src/lib.rs}` | modify: `plugins` feature, preprocess before parse, partial hook, test |
| `crates/mjmx-plugin-host/{Cargo.toml,src/lib.rs,src/process.rs,src/protocol.rs,src/error.rs}`, `host/host.mjs`, `tests/host.rs` | modify |
| `apps/mjmx-cli/{Cargo.toml,src/main.rs,tests/plugins.rs}` | modify |
| `fixtures/plugins/{generate.mjs,package.json,package-lock.json}` | modify |
| `fixtures/plugins/mjml-i18n/`, `_host/preprocess/`, `_host/preprocess-json/`, `_host/preprocess-throw/` | create |
| `docs/plugins.md`, `docs/design/mjml-plugin-host.md`, `CLAUDE.md` | modify |

## Out of scope

The config's `options` block and `--use-mjmlconfig-options`; preprocessors
passed programmatically through the napi or wasm bindings; mapping
diagnostics back through a preprocessor to the original source.
