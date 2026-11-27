# Plugins

mjmx runs mjml plugin components, the packages a `.mjmlconfig` lists, in your own
Node, the same way `mjml` does:

```sh
npm i mjml mjml-msobutton
echo '{ "packages": ["mjml-msobutton"] }' > .mjmlconfig
mjmx email.mjml
```

When the current directory has a `.mjmlconfig`, rendering starts Node, loads the
packages with your installed `mjml-core`, and renders each plugin tag through the
real plugin class. Output matches `mjml` with the same config.

## Requirements

- Node, Bun or Deno on `PATH` (`--js-runtime`, Node by default), or the
  runtime's path in `MJMX_JS_RUNTIME`. Tested with Node 24, Bun 1.4.5 and Deno
  2.9.8; older versions are not checked.
- `mjml` (or at least `mjml-core`) and the plugin packages installed where the
  config can `require` them.
- A `.mjmlconfig` in the current directory now always needs a runtime when
  rendering. Pass `--no-plugins` to render with builtin components only.

## Flags

| flag | meaning |
| --- | --- |
| `--config <PATH>` | the config to load (mjml's `mjmlConfigPath`); a `.mjmlconfig.js` loads only this way |
| `--no-plugins` | render and `--watch`: ignore a `.mjmlconfig` in the current directory |
| `--js-timeout <SECONDS>` | per plugin request, default 10 |
| `--js-runtime <RUNTIME>` | `node` (default), `bun` or `deno` |

`MJMX_JS_RUNTIME=<path>` names the runtime binary instead of a `PATH` lookup.
Its runtime is read from the file name (after following symlinks; `bun-canary`
counts as Bun) unless `--js-runtime` says; a path naming a different runtime
than the flag is an error, and a wrapper script takes the flag (Node without
one). The language server has no flags and reads only the variable.

Bun and Deno never download a missing package: Bun runs with `--no-install`,
Deno with `--no-config --no-npm --no-remote` (it would otherwise follow a
`deno.json` in the working directory and fetch from npm). Install the plugins
with npm as for Node. Deno runs with all permissions, like Node and Bun. Bun
still reads a `bunfig.toml` and `.env` in the working directory.

These flags work on render (including `--watch` and `--allow-http-includes`),
`mjmx lint`, `mjmx fmt` and `mjmx dev`. Only render and `--watch` pick up a
`.mjmlconfig` in the current directory, as `mjml` does. `lint`, `fmt` and `dev`
load plugins only from `--config`: loading a config runs its plugins' code, and
these commands are often run over checkouts nobody has read. When `lint` or
`dev` skips a `.mjmlconfig` there, it prints a note naming `--config`; `fmt`
stays silent (format on save would print it every time). If the host cannot start, each command
prints `mjmx: plugin host: …` and exits non zero (`mjmx dev` exits only on a
missing config; a later failure shows on the preview's error page).

- **`--watch`** keeps one host across rebuilds. It restarts the host when the
  config file changes, and on the next rebuild after a render found the host
  dead (a plugin timeout or crash: that render fails, the next one restarts).
  A config created after `--watch` started, and changes inside plugin packages
  or files a `.mjmlconfig.js` requires, need a restart of the command.
- **`mjmx dev`** keeps one host the same way, shared by the file watcher and
  the preview (renders run one at a time). A failed start shows on the error
  page; reloading the page does not retry it, the next file change does.
  Click to source (`/whence`) is off whenever a config is loaded.
- **`lint`** knows plugin tags (body tags in the body, head plugins directly in
  `<mj-head>`) and plugin ending tags, and runs preprocessors with `--config`;
  its positions then refer to the preprocessed text.
- **`fmt`** keeps plugin ending tag bodies verbatim and never runs
  preprocessors (formatting is source to source).

## Language server

`mjmx lsp` (and `mjmx-language-server`) reads the plugin tags once at
`initialize`, from the config named by `initializationOptions.mjmlConfigPath`
(relative to the workspace root). It never picks up a `.mjmlconfig` on its own:
loading one runs its plugins' JavaScript, and opening a folder in an editor must
not run that folder's code, so an editor should send the option only for a
workspace the user trusts. It then lints, formats and
outlines as `lint` and `fmt` do, but never runs preprocessors, so positions
always match the editor's text. `MJMX_JS_RUNTIME` picks the runtime, as for
the CLI. If the config cannot load, the server logs a warning and runs without
plugins. A changed config takes effect after restarting the server.
Completion and hover do not know plugin tags.

## What works

- Leaf plugins, for example `mjml-msobutton`: a tag that reads its attributes
  and content and returns markup. Under `mj-column` or `mj-hero` it gets the
  cell mjml's column writes, built from the plugin's own `defaultAttributes`.
- Plugin containers, for example `mjml-marketo`: `this.renderChildren()` renders
  builtin children through mjmx and plugin children through their own class.
  Containers work under `mj-body`, `mj-column`, `mj-hero` and other plugins.
- `renderMJML`, for example `mjml-qr-code`, `mjml-chartjs`, `mjml-chart` and
  `mjml-signoff`: mjmx parses the returned MJML and renders it, with the
  document's `mj-attributes` and `mj-class` rows. An error inside it points at
  the plugin tag, worded `in MJML returned by <tag>: …`.

Inside a `renderMJML` fragment mjmx is stricter than mjml: an unknown tag or an
unclosed tag is an error (mjml renders nothing or repairs it), and an `options`
argument is refused. Comments in a fragment are always kept, as in mjml.

A column at the top of a fragment (`mjml-bullet-list`) renders as mjml renders
it with no sibling count: class `mj-column-px-NaN` unless it has a `width`.

Plugins also work under `mj-section`, `mj-group` and `mj-wrapper`: the host
writes the Outlook cell that parent writes around a child, from the plugin's
own `align`, `css-class` and `getStyles().tdOutlook`, and a plugin container's
`mj-column` and `mj-group` children get mjml's sibling count. A native
`cell_from_parent` component under such a parent writes that cell itself, from
`ComponentCx::child_pos()`.

Head plugins (`HeadComponent`s placed directly inside `<mj-head>`) run their
`handler()` in document order before the body renders, with their inline
attributes only, as in mjml. Body plugins see `globalData.classes` (the
`mj-class` map) and `globalData.breakpoint`, and may call `addMediaQuery`.
Plugin module state (a store a head handler fills, for example) lives as long
as the host process, as it does in one Node process.

Preprocessors run as in mjml: only from a config named with `--config`
(mjml's `mjmlConfigPath`), and only from a `.mjmlconfig.js`, whose
`preprocessors` are functions. They run in order on the source before mjmx
parses it, and on every included mjml partial (never on `css` or `html`
includes). A discovered `.mjmlconfig` that lists preprocessors prints a note
and renders without them; a named JSON config that lists them is refused with
a hint. A preprocessor that throws stops the render with `preprocessor: …` and
its stack. Their state (for example mjml-i18n's translations) lives as long as
the host process; mjml rereads the config on every call.

```js
// .mjmlconfig.js, used with: mjmx email.mjml --config .mjmlconfig.js
const { createI18nPreprocessor } = require('@checkthiscloud/mjml-i18n')
module.exports = {
  packages: [],
  preprocessors: [createI18nPreprocessor({ locale: 'cs', vars: { firstName: 'Ada' } })],
}
```

Tested packages: `@checkthiscloud/mjml-i18n`, `mjml-msobutton`, `mjml-marketo`, `mjml-qr-code`,
`mjml-chartjs`, `mjml-chart`, `mjml-signoff`, `mjml-bullet-list`,
`mjml-django-extensions`, `mjml-cm`, `mjml-mailchimp` (which brings its
own mjml 4.18 copy; its tags subclass mjml 4 builtins), `@ividence/mjml`,
`mjml-bar-chart` and `mjml-image-hover` (its `index.js` is ESM inside a
CommonJS package; name `mjml-image-hover/lib/MjImageHover.js` in the config). `mjml-svelte` is not a
`.mjmlconfig` package: it is a Vite plugin that registers its tags and calls
`mjml2html` itself. For `mjml-cm`, load
`lib/cm-repeater.js`, `lib/cm-layout.js` and `lib/cm-image.js` only: its text
tags (`cm-singleline` and the rest) inherit the name `mj-text`, so mjml itself
registers them as `mj-text` and renders `<cm-singleline>` as nothing, and mjmx
refuses the override.

## Not yet

- A group at the top of a `renderMJML` fragment.
- Builtin children of a fragment's top level column are laid out against width
  0, where mjml gives them `NaNpx`; inside a section with `gutter`, mjml also
  adds NaN gutter classes to that column, which mjmx does not.
- A plugin that changes its children (for example `renderChildren(children,
  { attributes })`) is an error; no tested package does it.
- A `gutter` on a section or wrapper holding a plugin is an error: mjml passes
  the gutter through the plugin to its columns, and mjmx cannot.
- Children of `mj-body`, `mj-column` and `mj-hero` get no `props` (`index`,
  `sibling`, `nonRawSiblings`); only layout parents and plugin containers send
  them. Comments do not count in a child's `index` or `sibling`.
- A group child plugin's `containerWidth` comes from the group's integer
  division, and the group's own `width` attribute is ignored (as for builtin
  columns today).
- `mj-wrapper` drops `mj-raw` children (an existing gap, not plugin specific).
- Head styles and media queries inside a plugin container come in a different
  order than mjml's (children register before the container); this matters
  only when two rules of equal specificity compete.
- When two media queries share a class, mjml keeps the last and mjmx the
  first; mjml also groups identical rules and writes an `[owa]` block, which
  mjmx does not do for builtin columns either.
- `globalData.classes` has sorted keys (mjml keeps document order); a valueless
  `mj-class` attribute, an `mj-class` without `name`, and `mj-class` children
  (`classesDefault`) are not passed.
- A head plugin that calls `add()`, or whose `render()` returns markup, is an
  error; no tested package does either.
- Without `mjml` installed (only `mjml-core`), builtin children still render,
  but a plugin that asks `mj-raw` for `isRawElement()` gets `false`.
- The config's `options` block (`useMjmlConfigOptions`).
- Diagnostic offsets after preprocessing point into the preprocessed text. A
  partial is preprocessed as written, where mjml first wraps one without
  `<mjml>` in `<mjml><mj-body>`.
- `<mj-include>` partials with plugin ending tags.
- `containerWidth` reaches plugins as a whole pixel value; mjml can pass a
  fractional one (`321.9816px`).
- Plugins that override a builtin tag, and raw element plugins, are refused at
  startup; no tested package needs either.

## Versions

The plugin runs on the `mjml-core` you installed, while mjmx renders the rest of
the document as mjml 5.4.0 by default (`--mjml-version 4` for 4.18.0). A plugin
built for mjml 4 under mjmx's default can therefore differ slightly from
`mjml@4` output.

Design and progress: `docs/design/mjml-plugin-host.md`.
