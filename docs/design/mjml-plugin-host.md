# mjml plugin host

Run unmodified mjml components and preprocessors, loaded from `.mjmlconfig`, in
a JS runtime the user already has. Status: draft, failed implementation
readiness review (`mjml-plugin-host-review.md`); the implementation half needs
a rewrite before approval. Evidence for
every requirement below is in `mjml-component-corpus.md`.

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
| where it runs | CLI, `watch`, `dev`, `lsp` (one long lived host per session); `@mjmx-rs/node` later, in process |
| mjml-core version | whatever the project installed; mjmx renders at its own compat; docs state that mixing changes output |
| test gate | one golden fixture per corpus package from real mjml; suite runs only when Node is present; `make preflight` requires it |

## How mjml runs a component

Read from `mjml-core@5.4.0` `lib/createComponent.js` and `lib/index.js`; 4.18.0
has the same shape.

- A component is a class. `initComponent` looks it up in
  `context.components[tagName]`, constructs it with
  `{ attributes, globalAttributes, rawAttrs, content, children, props, context }`,
  and registers `headStyle` / `componentHeadStyle` on the context.
- The constructor merges `defaultAttributes`, then `globalAttributes`
  (`mj-all`), then `attributes`, and formats them by `allowedAttributes`.
- `attributes` arrive already cascaded by `applyAttributes`: the
  `mj-attributes` row for the tag, then `mj-class` values, then class defaults
  from the parent's `mj-class`, then inline attributes.
- `renderChildren` instantiates each child JSON node through
  `context.components` with `getChildContext()` and index props, then calls
  `renderer(component)`. With `rawXML: true` it returns the children as MJML
  text (`jsonToXML`).
- `renderMJML(str)` parses `<fragment>str</fragment>` and calls
  `context.processing(child, context)` on each node.
- The body context carries `components`, `globalData`, `addMediaQuery`,
  `addHeadStyle`, `addComponentHeadSyle`, `getGlobalDatas`, `processing`, plus
  whatever parents add (`containerWidth`, and in 5.x `gutter`, `direction`).
- Head components get `add(attr, ...params)` writing into `globalData`.

Everything a plugin can reach goes through `context` and `context.components`.
That is the seam the host controls.

## Process model

```
mjmx (Rust)                               host (node)
  read .mjmlconfig ──── spawn ──────────▶ require real mjml-core, plugins
  ◀────────────── hello: tags, endingTag, allowedAttributes,
                  defaultAttributes, dependencies, preprocessors
  preprocess(src) ──────────────────────▶ run preprocessors
  ◀──────────────────────────── src'
  parse, semantic, codegen
    custom tag ── render(node, ctx) ────▶ new Component(...).render()
                                            renderMJML / builtin child
    ◀──────────────── renderNode(...) ──
    render builtin  ── result ──────────▶
    ◀──────────── result: html, head contributions
```

One host process per mjmx process. Calls nest strictly (a single stack, both
sides synchronous), so there is no concurrency: whichever side is waiting for a
reply services any request that arrives first, then keeps waiting.

## Host side (JS)

1. Before loading anything, move `console.log` and `process.stdout.write` to
   stderr and keep the real stdout for the protocol. Plugin logging must not
   corrupt the channel.
2. Resolve `mjml-core` and `mjml-validator` from the project directory (the
   `.mjmlconfig` location), the same resolution mjml's `handleMjmlConfig` uses.
   A missing `mjml-core` is a startup error naming the fix (`npm i mjml`).
3. Load `.mjmlconfig` (JSON or `.mjmlconfig.js`) and register `packages` the way
   `handleMjmlConfigComponents` does: default export or the module, array or
   object of classes, plus their `dependencies`.
4. Build `context.components`:
   - plugin tags map to their real classes;
   - each builtin tag maps to a **proxy class**: a subclass of the real builtin
     class when `mjml-<name>` resolves (so `getStyles`, `htmlAttributes`,
     `isRawElement` are mjml's own), otherwise of `BodyComponent`. The proxy
     overrides only `render()`, which sends `renderNode` back to mjmx.
5. Build the context per request: `containerWidth`, `gutter`, `direction` from
   mjmx; `globalData` as a read only snapshot (`classes`, `classesDefault`,
   `defaultAttributes`, `breakpoint`, `fonts`) plus a recorder for writes;
   `addHeadStyle`, `addComponentHeadSyle`, `addMediaQuery` recording into the
   reply; `processing` routing a plugin tag to a local render and anything else
   to `renderNode`.
6. Run head handlers for plugin `HeadComponent`s in document order before any
   body request, in the same process, so module level state (ividence) holds.

## Rust side

- **New crate `mjmx-plugin-host`**: spawns the runtime, embeds the host script
  (`include_str!`), speaks the protocol, implements `ComponentLookup` over the
  `hello` tag list. Dropped from the wasm build. The CLI, dev server and
  language server depend on it; the core pipeline does not.
- **`mjmx-parser`**: accept a set of extra ending tags. Today
  `MjmlTag::is_ending_tag` is a `const fn` over the enum, so an unknown tag's
  body is parsed as MJML. `mj-li`, `mj-chart` and others are `endingTag: true`;
  their content must be captured verbatim.
- **`mjmx-semantic`**: export, per element, the split mjml hands a constructor:
  cascaded `attributes` (row, `mj-class`, parent class defaults, inline),
  `globalAttributes` (`mj-all`) and `rawAttrs`. The component applies its own
  `defaultAttributes`, which only the host knows.
- **`mjmx-codegen`**: `ComponentCx` grows two capabilities:
  - `render_node(id, ctx)` renders an existing AST node under the given
    context and props (`index`, `first`, `last`, `sibling`, `nonRawSiblings`);
  - `render_source(mjml, ctx)` parses and renders an MJML fragment, for
    `renderMJML` output and for children the plugin rewrote.
  Head contributions gain keyed `headStyle` (deduplicated by tag),
  `componentHeadStyle` and media queries, evaluated by the host with the
  breakpoint and returned as strings.
- **`mjmx-linter`**: merge plugin `dependencies` into the parent and child
  rules (`mj-column` accepts `mj-list`), and check plugin attributes against
  their `allowedAttributes` types.
- **CLI**: `--config <path>` (default: walk up from the input for
  `.mjmlconfig`), `--js-runtime node|bun|deno`. No `.mjmlconfig` found means no
  host is spawned and output is byte identical to today.

### Node identity

Each JSON node sent to the host carries an mjmx node id. `renderNode` with an id
whose node is unchanged renders the AST node, keeping spans and diagnostics. A
node without an id (built by `renderMJML`) or with changed attributes goes back
as MJML text through `render_source`. Diagnostics from that path point at the
custom tag that produced it.

## Protocol

Newline delimited JSON over the host's stdin and the saved stdout. Every message
has `id`, `kind`, and either a request body or `result` / `error`.

| kind | direction | body |
| --- | --- | --- |
| `hello` | host to mjmx | tags with `endingTag`, `rawElement`, `allowedAttributes`, `defaultAttributes`; merged `dependencies`; preprocessor count; mjml-core version |
| `preprocess` | mjmx to host | `{ source }` returning `{ source }` |
| `head` | mjmx to host | plugin head nodes in document order, returning `globalData` writes |
| `render` | mjmx to host | `{ node, context, props }` returning `{ html, headStyles, componentHeadStyles, mediaQueries }` |
| `renderNode` | host to mjmx | `{ id? , mjml?, context, props }` returning `{ html }` |
| `shutdown` | mjmx to host | none |

A plugin exception becomes an `error` reply; mjmx turns it into a diagnostic on
the custom tag with the JS message and stack. A per request timeout (default
10 s, `--js-timeout`) kills and restarts the host.

## Fidelity points to verify against real mjml

Each is a test, not an assumption.

1. Head style order. mjml emits `componentsHeadStyle` then `headStyle` values in
   object insertion order, which is component instantiation order across
   builtin and plugin tags alike. mjmx's builtin head CSS must interleave the
   same way.
2. `mj-class` and `mj-attributes` precedence for a plugin tag matches
   `applyAttributes` exactly.
3. `containerWidth` is a string with `px` in mjml; plugins `parseInt` it.
4. `renderChildren` `rawXML: true` children serialize the way `jsonToXML` does
   (bullet list depends on it).
5. Outlook conditional merging covers plugin HTML the same way
   `minifyOutlookConditionnals` does.
6. A preprocessor sees the source before includes are resolved, as in mjml.

## Out of scope

- Plugins overriding a builtin tag (none in the corpus).
- `skeleton`, `presets` (still won't port).
- wasm: no subprocess there. The wasm `components` option stays as is.
- `@mjmx-rs/node` in process loading: a later step reusing the host script.

## What this reverses

`custom-components.md` and `CLAUDE.md` record `.mjmlconfig` packages and
`preprocessors` as won't port. Both get rewritten in the change that lands the
host.

## Milestones

1. Parser ending tags, semantic attribute split. Verify: unit tests.
2. `mjmx-plugin-host` with `hello`, `render` for leaf plugins, CLI flags.
   Verify: msobutton golden.
3. `renderNode` and `render_source`; builtin proxies. Verify: chart, chartjs,
   qr-code, signoff, bullet list goldens.
4. Containers and subclassed builtins. Verify: marketo, cm, mailchimp, svelte,
   django goldens.
5. Head: `headStyle`, handlers, `globalData`. Verify: image hover, ividence,
   bar chart goldens.
6. Preprocessors. Verify: i18n golden.
7. Linter `dependencies` and attribute types; `watch`, `dev`, `lsp` keep the
   host alive. Verify: strict lint passes on every corpus fixture.
8. Docs reversal, Bun and Deno runs of the corpus suite.
