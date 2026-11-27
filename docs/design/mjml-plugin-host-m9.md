# Plugin host, milestone 9: Bun and Deno

Implementation plan for milestone 9 of `mjml-plugin-host.md`. Status: implemented (round 1 findings and resolution in
`mjml-plugin-host-review.md`).

As built: `RuntimeNotFound`'s text was already neutral; the CLI hint is added in
`start_host` (render, lint, fmt), while `--watch` and `mjmx dev` print the
slot's plain error. The LSP hint test is a stdio test in `lsp_smoke.rs` (the
variable is per process). Byte check identical; wasm 462,941 B, unchanged.

## Goal

Plugins run under Bun or Deno as well as Node, picked with `--js-runtime
node|bun|deno` (CLI) or `MJMX_JS_RUNTIME=<path>` (every front end), and the
corpus matches mjml under each. Tested with Node 24, Bun 1.4.5, Deno 2.9.8;
older versions are not checked.

## What probes found

Run before planning, with `MJMX_JS_RUNTIME` pointing at each runtime (Deno
through a throwaway wrapper that rewrote the arguments):

- The host script runs unchanged under both: `process.argv`'s last two entries
  are the config and options in all three, and `node:module`'s
  `createRequire` works.
- The corpus test (`corpus_matches_mjml`, 14 packages plus 3 `_host` cases), the
  37 host tests and the 14 CLI plugin tests all pass under Deno; under Bun,
  everything passes except one host test (next point).
- **Bun installs missing packages by itself.** With no `node_modules`, Bun
  resolves `mjml-core` by downloading it into its global cache
  (`~/.bun/install/cache/mjml-core@5.4.1`), so `missing_mjml_core_exits_with_status_2`
  fails. `bun --no-install` turns this off (`MODULE_NOT_FOUND`, as in Node), also
  against a `bunfig.toml` with `install.auto = "force"`.
- **Deno fetches too, through a `deno.json`.** In a directory whose `deno.json`
  maps `mjml-core` to `npm:` with `nodeModulesDir: "auto"`, `deno eval` downloads
  it and writes `node_modules`, `deno.lock`. `deno eval --no-config --no-npm
  --no-remote` gives `MODULE_NOT_FOUND` there, and still resolves an installed
  `node_modules` (the fixtures).
- **Deno rejects Node's flags.** It needs `deno eval <script> <args>`. `deno eval`
  grants all permissions, which matches Node and Bun (neither sandboxes).
- Not a runtime issue: in a directory holding the `.mjmlconfig`, mjml-core's
  load time registration prints `Error when registering custom component` to
  stderr. Real `mjml` prints the same, under Node too; left as is.

## Design

1. **`JsRuntime { Node, Bun, Deno }`** in the host crate (`runtime.rs`),
   `#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]` (`Node` default):
   - `binary()`: `node`, `bun`, `deno` (`.exe` on Windows);
   - `args(script)`: the arguments before the config and options:
     - Node: `--input-type=module --eval <script>`;
     - Bun: `--no-install --input-type=module --eval <script>`;
     - Deno: `eval --no-config --no-npm --no-remote <script>`.

     The script stays an argument, never a file (the temp file in the
     architecture doc was dropped in milestone 1 for the planted file risk; the
     doc's `deno run --allow-read …` goes with it);
   - `detect(path) -> Option<JsRuntime>`: the path canonicalized (Homebrew's
     `bin/bun` is a symlink into the Cellar; a missing path is used as given),
     then the file stem lower cased; a stem starting with `bun`, `deno` or
     `node` names that runtime (`bun-canary`, `node24`), anything else (a
     wrapper script) is `None`;
   - `FromStr` for the flag: `node`, `bun`, `deno`; anything else is an error
     listing the three.
2. **One resolver**, `pub fn resolve_runtime(flag: Option<JsRuntime>, env:
   Option<PathBuf>) -> Result<(JsRuntime, Option<PathBuf>), String>` in
   `runtime.rs`, plus `runtime_from_env(flag)` reading `JS_RUNTIME_ENV` and
   calling it. Rule:
   - no env path: the flag's runtime (default `Node`), looked up on `PATH`;
   - env path: that binary; its kind is the flag when given, else `detect`, else
     `Node`;
   - env path and flag disagree (`detect` names a *different* runtime than the
     flag): error, `MJMX_JS_RUNTIME names bun but --js-runtime is deno`. A
     wrapper (`detect` is `None`) takes the flag.

   The CLI and the LSP both call `runtime_from_env`; neither reads the env
   itself any more.
3. **`HostConfig`** gains `js_runtime: JsRuntime`; `runtime: Option<PathBuf>`
   stays the path. `process::spawn` looks up `js_runtime.binary()` on `PATH`
   when no path is given and passes `js_runtime.args(HOST_SCRIPT)`.
4. **`RuntimeNotFound`** stays neutral (`JavaScript runtime not found: bun`);
   each front end adds its own hint: the CLI `(choose one with --js-runtime or
   MJMX_JS_RUNTIME=<path>)`, the LSP `(set MJMX_JS_RUNTIME=<path>)`.
5. **CLI**: `PluginArgs` gains `--js-runtime <node|bun|deno>` as
   `Option<JsRuntime>` (no clap `env`: the variable holds a path, not a kind).
   `host_config` and `start_host` take the resolved `(JsRuntime,
   Option<PathBuf>)` alongside the timeout; `PluginArgs::runtime()` calls
   `runtime_from_env(self.js_runtime)` and every front end (render, watch, dev,
   lint, fmt) goes through it. A resolver error prints `mjmx: plugin host:
   <error>` and exits non zero, only when a config is loaded. The `--config`
   help and the host crate's doc comments stop saying "Node".
6. **LSP**: no new option. `plugins::load` resolves with `runtime_from_env(None)`
   (the env var is the only way to pick, as today); a resolver error is the
   existing warning.

## Tests

- Unit (`runtime.rs`, no runtimes needed):
  - `args` per kind (Bun has `--no-install`; Deno is `eval --no-config --no-npm
    --no-remote`);
  - `detect` for `/x/bun`, `/x/bun-canary`, `/x/deno.exe`, `/x/node`,
    `/x/wrapper`, and a symlink named `run` pointing at a file named `bun` (temp
    dir `mjmx-runtime-detect-<pid>`, removed after);
  - `resolve_runtime`: no env (flag or `Node`); env only (detected, or `Node`
    for a wrapper); env plus matching flag; env `bun` plus flag `Deno` is the
    error; wrapper plus flag takes the flag;
  - `FromStr` accepts the three, rejects `nodejs` with the list.
- Host crate (`tests/host.rs`): `runtime_ready(JsRuntime)` skips unless the
  binary is on `PATH`, and fails instead with `MJMX_REQUIRE_RUNTIMES=1`. One test
  function per runtime and case (`bun_corpus_matches_mjml`,
  `deno_corpus_matches_mjml`, …), sharing helpers:
  - the corpus matches mjml;
  - missing `mjml-core` exits with status 2 (Bun's `--no-install`);
  - a `deno.json` that maps `mjml-core` to npm in the config directory does not
    fetch it: still status 2, and no `node_modules` appears (Deno's flags);
  - a plugin error carries the plugin's message and a non empty stack in `help`
    (no assertion on stack format);
  - a dead host restarts through `HostSlot` (`_host/exit`).
- CLI (`tests/plugins.rs`, runtime gated the same way): `--js-runtime bun` and
  `--js-runtime deno` render `mjml-qr-code` matching its golden;
  `--js-runtime nodejs` fails listing the three; `MJMX_JS_RUNTIME=/no/such/bun`
  fails naming it with the CLI hint; a `bun` env path with `--js-runtime deno`
  fails with the disagreement error.
- LSP: `load` with an env naming a missing runtime warns with the LSP hint (unit,
  no runtime needed).
- Makefile: `runtime-tools` checks `bun` and `deno` are on `PATH`, each failure
  carrying its install command (`brew install bun deno`, or the runtimes'
  install pages), as `wasm-tools` does; `plugin-runtimes` depends on it and runs
  the gated tests with `MJMX_REQUIRE_RUNTIMES=1`; **`preflight` gains
  `plugin-runtimes`**, a hard requirement like the wasm leg (CLAUDE.md's rule:
  the pre-push gate covers every code path). CLAUDE.md's preflight list is
  corrected (it already omits `plugin-test`) and gains the runtimes with their
  one time install.
- Byte check (milestone 0's procedure) identical; wasm size recorded (the host
  crate is not in wasm, so this cannot move; kept for the record).

## Steps

0. Byte and wasm baselines.
1. `JsRuntime`, the resolver, `HostConfig.js_runtime`, spawn, error text, unit
   tests. Verify: `cargo test -p mjmx-plugin-host`.
2. Host crate runtime tests. Verify: `make plugin-runtimes`, `make plugin-test`.
3. CLI flag and LSP resolver, with tests. Verify: `make plugin-runtimes`, `make
   plugin-test`.
4. Makefile targets, byte check, wasm, docs (`docs/plugins.md`: `--js-runtime`,
   `MJMX_JS_RUNTIME` rule, the no fetch flags, Deno's permissions, tested
   versions, Bun's `.env` loading; architecture doc: milestone 9 and the runtime
   start section corrected; `CLAUDE.md`). Verify: `make preflight`.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-plugin-host/src/{runtime.rs,lib.rs,process.rs,error.rs}`, `tests/host.rs` | create, modify |
| `apps/mjmx-cli/src/main.rs`, `tests/plugins.rs` | modify |
| `crates/mjmx-language-server/src/plugins.rs` | modify |
| `Makefile` | modify |
| `docs/plugins.md`, `docs/design/mjml-plugin-host.md`, `CLAUDE.md` | modify |

## Out of scope

Deno permission sandboxing (Node and Bun have none; restricting Deno alone
could break plugins that write files or fetch); Bun's `bunfig.toml` preload and
`.env` loading in the working directory (documented, not blocked; plugins
already run arbitrary code); Windows `.cmd` shims for `MJMX_JS_RUNTIME`; an LSP
option for the runtime (the env var covers it); minimum runtime versions.
