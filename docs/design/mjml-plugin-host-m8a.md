# Plugin host, milestone 8a: plugins in the CLI's watch, lint, fmt and HTTP includes

Implementation plan for the first half of milestone 8 of
`mjml-plugin-host.md`. Status: implemented, after two review rounds (findings
and resolution in `mjml-plugin-host-review.md`). Byte check: 86 fixtures at V4
and V5 identical. Wasm: 462,798 to 462,941 bytes (+143). Deviations: the
`--allow-http-includes` stdin check now runs before rendering for every input,
with or without a host (one place instead of two match arms); the watch test
polls `out.html` for each expected string instead of counting status lines
after the first build. Milestone 8 is split: 8a here (the one shot
CLI commands and `--watch`), 8b after it (`mjmx dev` and `mjmx lsp`, which keep
a host across many renders inside a server).

## Goal

Every CLI command that reads MJML treats a `.mjmlconfig` the way `mjmx`
render does today, and the corpus goldens pass under strict validation:

| command | today with a config | after 8a |
| --- | --- | --- |
| `mjmx <file> --watch` | refused | renders with the host, rebuilds on change, restarts the host when the config changes or the host died |
| `mjmx <file> --allow-http-includes` | refused | renders with the host and the HTTP loader (file input only, as without plugins) |
| `mjmx lint` | plugin tags are unknown components; plugin ending tag bodies parse as elements | plugin tags known (body and head placement); ending tags parsed raw; preprocessors run with `--config` |
| `mjmx fmt` | plugin ending tag bodies re-indented as elements (a bug: it changes the content) | ending tags kept verbatim; preprocessors never run (formatting is source to source) |

## The fmt bug

`mjmx::format` parses with plain `parse` (`crates/mjmx/src/lib.rs:641`), so in
`<mj-x><b>hi</b> there</mj-x>` where `mj-x` is a plugin ending tag, `<b>`
becomes an element child (`parser.rs:297`) and the formatter writes it in
block form and trims the text (`mjmx-formatter/src/lib.rs:100, 120-123`).
mjml passes an ending tag's body to the plugin as `content`, so the change
reaches the output. Fixed test first in step 1, at the umbrella level (the CLI
has no `--config` for fmt until step 2).

## Library changes

1. **Formatter.** `mjmx_formatter::format_with(document, options, ending:
   &[&str])`: an element whose raw tag is in `ending` takes the builtin ending
   tag branch (its whitespace only body is kept, an empty one self closes as
   today). `format` calls it with `&[]`. `FormatOptions` is unchanged, so its
   callers (CLI, LSP, napi, wasm) do not move.
2. **Umbrella** (plain `&dyn ComponentLookup`, like every sibling
   `*_with_components`):
   - `format_with_components(source, options, registry) -> Result<String,
     Vec<Diagnostic>>`: one list, the registry's `ending_tags()`, drives both
     `parse_with` and `format_with`, so the two can never disagree. No
     preprocessing.
   - `lint_with_components(source, registry) -> Vec<Diagnostic>` (the
     umbrella's; `mjmx_linter::lint_with_components` is a different crate's):
     with feature `plugins`, preprocess the root first, and a preprocessor
     error becomes the single diagnostic returned; then `parse_with` the ending
     tags and `mjmx_linter::lint_with_plugins` with `names()` and
     `head_tags()`. Spans refer to the preprocessed text.
   - `render_file_allow_http_with_components_diagnostics(path, options,
     registry)` (feature `http-loader`): `render_file_with` with the combined
     loader and the registry.
3. `HostHandle::is_dead(&self) -> bool`: true once the session failed (a
   timeout or crash marks it dead for good, `protocol.rs:202, 218-228`).
4. The host's options JSON gains `quiet: bool`; with it on, the "preprocessors
   run only with --config" note is not printed (fmt never runs them, so the
   note would be wrong there).

## CLI changes

1. **Shared flags.** `PluginArgs { config, no_plugins, js_timeout }` (with
   `plugin_config()`), flattened as `plugins: PluginArgs` into `RenderArgs`,
   `LintArgs` and `FmtArgs`; the flags and `conflicts_with` keep working.
   `--js-timeout` help becomes "per plugin request". Readers of `args.config`
   and `args.js_timeout` (`run_render`, the clap unit tests) move to
   `args.plugins`. `start_host(&PluginArgs, Preprocessors)` with `enum
   Preprocessors { FromConfig, Off }`: `FromConfig` runs them only for
   `--config`; `Off` (fmt) never runs them and sets `quiet`.
2. **Failure policy.** For render, lint and fmt alike, a host that fails to
   start prints `mjmx: plugin host: …` and exits non zero (render's behaviour
   today); no silent fallback to builtins.
3. **Render.** The two refusals go. `--allow-http-includes` with a host and a
   file input calls the new umbrella function through a CLI wrapper that takes
   the registry in both `cfg(feature = "http-loader")` branches (the no feature
   branch keeps its refusal). With stdin it errors `--allow-http-includes
   needs a file input`, as the no host path already does for stdin.
4. **Watch.** `run_render` does not start a host when `--watch` is set;
   `watch::run(input, output, options, plugins: Option<WatchPlugins>)` owns it,
   with `WatchPlugins { config, discovered, timeout }` and `config`
   canonicalized once.
   - The watcher is created and armed before the first build, then the first
     build runs, then `mjmx: watching …` is printed.
   - The config's directory is armed too. Events are classified into `enum
     Change { None, Input, Config }`: a path equal (canonicalized) to the
     config is `Config`, checked before the dotfile filter; otherwise the
     existing input rules give `Input`. A `.mjml` file in the config's
     directory also counts as `Input`, an accepted extra rebuild.
   - Host lifecycle: started before the first build. `Config` shuts it down,
     starts a new one, and rebuilds. Before each build, a host that `is_dead()`
     is restarted. A start failure prints `mjmx: plugin host: …` and skips that
     build; the next change retries. `Ok(None)` (no packages and no
     preprocessors to run) renders builtins only, as render does. A config
     created after `--watch` started is not noticed (restart the command), and
     changes inside plugin packages or files a `.mjmlconfig.js` requires need a
     manual restart; both documented.
   - `--watch --allow-http-includes` stays refused (unrelated to plugins).
5. **Lint and fmt** start the host (failure policy above) and keep it for the
   one call, then drop it (the handle's `Drop` shuts the process down).

## Fixtures and tests

- `.gitignore`: `fixtures/plugins/_watch-*/`.
- New `_host/preprocess-tag/.mjmlconfig.js`: a preprocessor turning
  `<mj-x-marker />` into `<mj-text>marked</mj-text>`.
- Umbrella tests (`crates/mjmx/tests/custom_components.rs`, reusing the
  `Endings` lookup there): `format_with_components` keeps `<mj-raw-x><b>hi</b>
  there</mj-raw-x>` byte for byte and a whitespace body (written and seen
  failing against plain `format` first); `lint_with_components` reports a
  registered tag clean and does not parse an ending body; with feature
  `plugins`, a failing preprocessor is the one diagnostic. With feature
  `http-loader`, `render_file_allow_http_with_components_diagnostics` renders a
  file using a registered component.
- Formatter unit test: `format_with` keeps a whitespace only body for a listed
  tag; `format` is unchanged for it.
- `apps/mjmx-cli/tests/plugins.rs` (Node tests gated with `node_ready()`):
  - `watch_is_refused_when_a_config_is_found` is deleted (it would hang once
    the refusal goes) and replaced by the watch test below;
  - fmt with `--config` of `_host/fragment/.mjmlconfig` keeps
    `<mj-frag-text><b>hi</b> there</mj-frag-text>`; fmt with `--config` of
    `_host/preprocess/.mjmlconfig.js` leaves `@@x@@` and prints no note;
  - lint: `mj-frag-text` in a column is clean with `--config`; `_host/head`'s
    `mj-head-thing` directly in `mj-head` is clean and in the body an error;
    `<mj-x-marker />` in a column is an error without `--config` and clean
    with `--config _host/preprocess-tag/.mjmlconfig.js`;
  - lint and fmt with a missing `--config` file exit non zero with the plugin
    host error;
  - `--allow-http-includes` with a discovered config: renders the
    `mjml-msobutton` fixture when built with `http-loader`, else asserts the
    refusal text; with stdin, the file input error;
  - watch: a guard struct creates `fixtures/plugins/_watch-<pid>-<nanos>/`
    (inside `fixtures/plugins`, so `node_modules` resolves), copies
    `mjml-msobutton`'s `.mjmlconfig` and `input.mjml` into it, spawns `mjmx
    input.mjml --watch -o out.html` there, and reads stderr lines on a thread.
    It waits (10 s limit each) for the `compiled` line and asserts `out.html`
    matches the golden; rewrites the input with a text change and waits for a
    second `compiled` line; replaces `.mjmlconfig` (write to a temp name, then
    rename) with `{ "packages": ["mjml-msobutton", "<absolute path to
    _host/fragment/plugin.js>"] }` and an input using `<mj-frag-text>restarted
    </mj-frag-text>`, waits for the next `compiled` line, and asserts
    `out.html` contains `>restarted</div>`. The guard's `Drop` kills and waits
    for the process and removes the directory, so a failed assertion leaks
    nothing.
- Corpus: `corpus_matches_mjml` renders with `ValidationLevel::Strict`
  (milestone 8's "goldens switch to strict"), now that lint knows plugin tags.
- Makefile: `lint` and `test` add `-p mjmx --features http-loader,plugins` and
  `-p mjmx-cli --features http-loader` runs, so the HTTP plugin path is built
  and tested by `make preflight`.
- Byte check identical; wasm size recorded (wasm exports `lint` and `format`,
  whose no registry path gains a list check), stop above 1,024 bytes growth.

## Steps

0. Byte and wasm baselines.
1. Failing `format_with_components` test; formatter `format_with`; umbrella
   `format_with_components`, `lint_with_components`, the HTTP function;
   `HostHandle::is_dead`; host `quiet`; unit tests. Verify: clippy, `cargo test
   --workspace`, `cargo test -p mjmx --features http-loader,plugins`.
2. CLI: `PluginArgs`, failure policy, render, lint, fmt, watch; new fixture;
   CLI tests; strict corpus; Makefile. Verify: `make plugin-test`.
3. Byte check, wasm, docs (`docs/plugins.md`: the commands that load plugins,
   watch's restarts and limits, fmt never preprocessing, lint spans after
   preprocessing; architecture doc: milestone 8 split, 8a points here, strict
   goldens done; `CLAUDE.md`). Verify: `make preflight`.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-formatter/src/lib.rs` | modify: `format_with`, test |
| `crates/mjmx/src/lib.rs`, `tests/custom_components.rs` | modify: three functions, tests |
| `crates/mjmx-plugin-host/src/lib.rs`, `host/host.mjs`, `tests/host.rs` | modify: `is_dead`, `quiet`, strict corpus |
| `apps/mjmx-cli/src/{main.rs,watch.rs}`, `tests/plugins.rs` | modify |
| `fixtures/plugins/_host/preprocess-tag/` | create |
| `.gitignore`, `Makefile` | modify |
| `docs/plugins.md`, `docs/design/mjml-plugin-host.md`, `CLAUDE.md` | modify |

## Out of scope

`mjmx dev` and `mjmx lsp` (8b); the plugin attribute type grammar and
`dependencies` checks (mjmx's builtin linter checks neither attribute types
nor unknown attributes, so plugin tags get the same rules); noticing a config
created after `--watch` started; `--use-mjmlconfig-options`.
