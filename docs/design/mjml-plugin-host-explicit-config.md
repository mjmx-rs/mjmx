# Plugin host: explicit config for lint, fmt and dev

Implementation plan. Status: implemented (round 1 findings and resolution in
`mjml-plugin-host-review.md`). As built, `plugin_config` and `start` also take a
`Note { Print, Silent }`, so `fmt` passes `Silent`.

## Goal

`mjmx lint`, `mjmx fmt` and `mjmx dev` load plugins only from a config named
with `--config`. A `.mjmlconfig` in the current directory no longer runs code
for them. Render (including `--watch` and `--allow-http-includes`) keeps mjml's
discovery, since `mjml` itself loads the working directory's config there.

## Why

Loading a config runs its plugins' JavaScript. `lint` and `fmt` are commands
people run over checkouts they have not read (a review, a CI job, an editor's
format on save calling `mjmx fmt`); `mjmx dev` is in the same position. The
language server already loads only a config the client names. mjml has no
`lint`, `fmt` or `dev`, so nothing forces discovery there; render keeps it for
mjml parity.

## Design

1. `enum ConfigLookup { CurrentDir, NamedOnly }` (named apart from the existing
   `Discovered`). An inner, directory taking function
   `config_in(plugins, dir: Option<&Path>, lookup) -> Found` with
   `enum Found { Load(PathBuf, Discovered), Ignored(PathBuf), None }`:
   - `--config` given: `Load(path, Discovered::No)`, whatever the lookup;
   - `--no-plugins`: `None`;
   - `CurrentDir`: `HostHandle::discover(dir)` as today, `Load(path, Yes)`;
   - `NamedOnly`: `Ignored(path)` when `discover` finds one (only a
     `.mjmlconfig`; a `.mjmlconfig.js` is never discovered, so never noted),
     else `None`.

   `PluginArgs::plugin_config(lookup)` calls it with `current_dir()` and, for
   `Ignored`, prints the note (below) unless the command is quiet, returning
   `None`.
2. `PluginArgs::start(preprocessors, lookup)` and `session_host_config(plugins,
   lookup)` take it. Render and `--watch` pass `CurrentDir`; lint, fmt and dev
   pass `NamedOnly`.
3. The note, on stderr, for `lint` and `dev` only:
   `mjmx: note: ignoring .mjmlconfig in the current directory; pass --config
   .mjmlconfig to load its plugins`. `fmt` stays silent (it is quiet by design:
   `Preprocessors::Off` sets `quiet`, and format on save would print it on every
   save). Stdin input behaves the same as a file (discovery is by working
   directory, not input). No note with `--config` or `--no-plugins`.
4. `--no-plugins` stays valid on all four (a no op for lint, fmt and dev, kept
   so scripts do not break). The shared help for `--config` and `--no-plugins`
   says discovery applies to render and `--watch` only.

## Tests

- CLI (`tests/plugins.rs`), in `_host/fragment` (it has `.mjmlconfig` and the
  `mj-frag-text` ending tag): `lint` with no flag reports `mj-frag-text`
  unknown and prints the note; `fmt` with no flag re-indents the ending body and
  prints nothing on stderr. The existing `--config` tests
  (`lint_knows_plugin_tags`, both fmt tests) stay as they are.
- Render from a fixture directory still discovers (existing
  `renders_a_plugin_fixture_from_its_directory`, unchanged).
- Unit (`main.rs` tests): `config_in` for each lookup with and without
  `--config` and `--no-plugins`, in a temp dir with a `.mjmlconfig`, one with
  only a `.mjmlconfig.js`, and an empty one (`mjmx-config-in-<pid>`, removed
  after). The existing unit tests calling `plugin_config` gain the argument.
- `dev` is covered by the unit test (it serves forever).
- `make preflight`; byte check (milestone 0's procedure) identical; wasm
  unaffected (CLI only).

## Docs

`docs/plugins.md` (intro line 12, Requirements, Flags table and the paragraph
after it, the line on discovered configs), the `--config` and `--no-plugins`
help, `CLAUDE.md`'s plugin paragraph, and a line in the architecture doc's
configuration discovery section marking the change.

## Out of scope

Changing render's discovery (mjml parity); a trust prompt.
