# Plugin host, milestone 5a: bullet list, cm, django

Implementation plan for the first half of milestone 5 of
`mjml-plugin-host.md`. Status: implemented, after two review rounds (findings
and resolution in `mjml-plugin-host-review.md`). Byte check: 86 fixtures at V4
and V5 identical. Wasm: 460,671 to 460,972 bytes (+301). Deviations:

- A third input bug surfaced in step 3: `mjml-bullet-list` exports
  `[{ default: MjList }, { default: MjLi }]`, and the host only looked one
  level deep, while mjml's `registerCustomComponent` walks arrays and objects
  recursively. Fixed with a failing test first (`_host/exports`).
- The `_host/content` plugin echoes both the content and the attribute type, so
  one config covers both step 1 bugs.

Milestone 5 is split. 5a, here: a column at the top of a `renderMJML`
fragment, two plugin input bugs, and three corpus packages. 5b, after it, owns
everything else the architecture doc gave milestone 5: plugins under
`mj-section`, `mj-group` and `mj-wrapper`; columns and groups directly under a
plugin container (with full `ChildPos` props in `renderNode`, so the protocol
changes once); changed children; subclassed builtins; raw element plugins;
`section_gutter`, `container_width_exact`, `mj_class_stack`, `classes_default`;
targets `mjml-mailchimp` and `mjml-svelte`.

## Goal

Three corpus packages render html-compare equal to `mjml@5.4.0`:

| package | what it needs | read from |
| --- | --- | --- |
| `mjml-bullet-list@1.2.2` | `renderMJML('<mj-column css-class="list" …>' + renderChildren(children, { rawXML: true }) + '</mj-column>')`: a column at the top of a fragment. MjList passes `padding-left: 25px` (its default), `direction` and `vertical-align`, so the column takes mjmx's padding path (`column.rs:621-715`) | `lib/MjList.js:159-194, 231-235` |
| `mjml-django-extensions@1.3.4` | containers (`django-block`, `django-if`) calling `renderChildren(this.props.children)`; leaves calling `renderMJML('<mj-text …>{% trans "' + getContent() + '" %}</mj-text>')` with text content on a non ending tag | `lib/Django*.js` |
| `mjml-cm@1.0.11` | containers (`cm-repeater`, `cm-layout`) calling `renderChildren(this.props.children)`; the `cm-image` leaf | `lib/cm-*.js` |

Checked by running each package through real mjml 5.4.0 and today's mjmx:

- **django** already matches except one bug: `<django-trans>Hello</django-trans>`
  reaches the plugin with `content: ""`, so it renders `{% trans "" %}`.
  mjml-parser-xml sets trimmed text `content` on any element
  (`lib/index.js:335-347`); mjmx sends text only for ending tags
  (`plugin.rs:77-81`).
- **cm**: `cm-singleline`, `cm-multiline`, `cm-preferences`, `cm-unsubscribe`
  and `cm-webversion` extend `MjText` with no `componentName`, so they inherit
  `componentName = 'mj-text'`. mjml registers them as `mj-text`, overriding the
  builtin, and `<cm-singleline>` renders as nothing in real mjml 5.4.0. mjmx
  refuses a builtin override at startup (milestone 2). The golden loads only
  `lib/cm-repeater.js`, `lib/cm-layout.js` and `lib/cm-image.js`, which render
  today; `docs/plugins.md` records why the rest cannot work.
- **bullet list**: real mjml renders the fragment's column with no `props`.
  `getParsedWidth` computes `${100 / undefined}%` = `"NaN%"`, and
  `widthParser("NaN%")` gives `parsedWidth: NaN, unit: "NaN%"`. So the class is
  `mj-column-px-NaN`, the media query body is `width: NaNNaN% !important;
  max-width: NaNNaN%;`, the mobile width is `100%` (no `mobileWidth`
  attribute), and children see `containerWidth: "NaNpx"`.

A second input bug found in review: mjml-parser-xml converts attribute values
`"true"` and `"false"` to booleans (`convertBooleans`, default on,
`lib/index.js:292-295`), on every parsed element, `mj-attributes` rows
included. The host sends strings, so `cm-image`'s `editable === 'true'` check
(`cm-image.js:148`) and `fluid-on-mobile` differ. Fixed in the host.

## Codegen changes

1. **Width without props.** `ColumnWidth` gains `Absent`: `value()` is `NaN`,
   `unit()` is `"NaN%"`, `class()` is `mj-column-px-NaN` (mjml's class uses
   `px` for any unit other than `%`), `media_query_body()` uses the existing
   format with `NaN` and `"NaN%"` (so `width: NaNNaN% !important;` and the same
   indent), `as_pixel` and `as_pixel_emitted` return `NaN`. The
   `mobile_width` match (`column.rs:293-297`) gains an `Absent` arm returning
   `100%`.
2. **Fragment root column.** `render_mjml`'s child closure calls a new
   `render::render_fragment_column(child, ctx, buf)` for an `mj-column`, with no
   context state: the width comes from the cascaded `width`
   (`ctx.semantic.attribute(child, "width", None)`), `ColumnWidth::Absent` when
   unset, else the parsed value, and the column renders through `Column::new(…,
   1, Gutter::none())` inside `traced`. The bare `MjColumn` dispatch arm, which
   reads the inline `width` only, is not touched (no corpus case reaches it with
   `mj-attributes`; recorded for 5b).
3. **Fragment root group** stays an error, worded `a group at the top of a
   fragment is not supported`: real mjml renders it deterministically
   (`mj-column-px-NaN` on the group, `NaNNaNpx` Outlook widths), but no corpus
   package does it.
4. **Children of a column without props.** mjml gives them `"NaNpx"`; mjmx
   lays them out against width 0 (`NaN as u32`). `mj-li` ignores
   `containerWidth`. A builtin child that reads the width (`mj-image`,
   `mj-divider`, …) differs from mjml's `NaN` markup: a known gap. Also a gap:
   inside a section with `gutter`, mjml passes the section's gutter through
   the plugin's context to the fragment column, which then gets NaN gutter
   classes and padding; mjmx renders it with no gutter.
5. **Content.** A free function `mjml_content(el, ctx) -> String` in
   `custom.rs`: for a builtin or registered ending tag, the trimmed body; else
   each text run trimmed, then concatenated with no separator, then trimmed.
   `node_of` and a new `ComponentCx::content(&self)` both call it.

## Host crate changes

1. `PluginComponent::request` sends `content: cx.content()` for every tag.
2. host.mjs converts `"true"` and `"false"` to booleans in `attributes`,
   `globalAttributes` and `rawAttrs` of the plugin node and of every child node,
   as mjml-parser-xml does. The change check compares against the converted
   nodes.

## Fixtures and tests

- **Bugs first** (step 1). `_host/content/plugin.js`: `mj-echo`, a non ending
  tag returning `<p>[${this.getContent()}]</p>`, and `mj-flag`, returning
  `<p>${typeof this.getAttribute('on')}</p>`. Tests in `tests/host.rs`:
  `<mj-echo>  hi  </mj-echo>` gives `<p>[hi]</p>`; `<mj-flag on="true" />` gives
  `<p>boolean</p>`. Both written and seen failing (`<p>[]</p>`, `<p>string</p>`)
  under `MJMX_REQUIRE_NODE=1` before the fixes.
- **Real mjml goldens for `_host` cases.** `generate.mjs` and
  `corpus_matches_mjml` iterate the top level package dirs as today, plus every
  `_host/<case>/` that has an `input.mjml`, rendering it with that directory's
  `.mjmlconfig` passed as `mjmlConfigPath`. Goldens come from `make
  plugin-goldens`, never hand written. New case `_host/fragment/input.mjml`:
  `mj-frag-column` (`renderMJML('<mj-column><mj-text>a</mj-text></mj-column>')`)
  and `mj-frag-column-wide` (`renderMJML('<mj-column width="50%"><mj-text>b</mj-text></mj-column>')`),
  each in a column.
- `tests/host.rs`: the `mj-frag-col` case of
  `fragment_errors_point_at_the_plugin` becomes a group: `mj-frag-group`
  (`renderMJML('<mj-group></mj-group>')`) gives the group error. The milestone
  3 column under a plugin refusal and its test stay (5b).
- Corpus: `fixtures/plugins/mjml-bullet-list/` (`<mj-list>` with three
  `<mj-li>`, one with `color` and one with `css-class`, in a column);
  `mjml-django-extensions/` (block holding a section with `django-trans`,
  `django-blocktrans`, `django-trans-button` and `django-include`; `django-if`
  holding a section; `django-extends` is skipped: it emits `{% extends %}`
  before blocks and only makes sense as a whole template); `mjml-cm/` (repeater
  holding a layout holding a section with `cm-image`, no explicit
  `editable`, and an `mj-text`). After the install, check that cm's load time
  dependencies (`babel-runtime`, `mjml-validator`) resolve.
- Codegen unit tests: `ColumnWidth::Absent` class, media query, unit and mobile
  width; `render_mjml` of `<mj-column>` gives `mj-column-px-NaN` and the media
  query, and with `width="50%"` gives `mj-column-per-50`; `width` from an
  `mj-attributes` row is honoured; a fragment root group errors;
  `mjml_content` for an ending tag, a non ending tag with text runs, and none.
- Byte check identical; wasm size recorded, stop above 1,024 bytes growth.

## Steps

0. Byte and wasm baselines.
1. Failing host tests for both bugs; then `mjml_content`, `ComponentCx::content`,
   the `plugin.rs` change and the host boolean conversion. Verify: `make
   plugin-test`.
2. Codegen: `ColumnWidth::Absent`, `render_fragment_column`, fragment root group
   wording, unit tests; the `_host/fragment` cases and test change; `_host`
   goldens in `generate.mjs` and the corpus test, `make plugin-goldens`.
   Verify: clippy, `cargo test --workspace`, `make plugin-test`.
3. `npm install --save-exact mjml-bullet-list@1.2.2
   mjml-django-extensions@1.3.4 mjml-cm@1.0.11`; corpus fixtures; `make
   plugin-goldens`. Verify: `make plugin-test`.
4. Byte check, wasm, docs: `docs/plugins.md` (fragment root columns; the
   `mjml-cm` override problem; the `NaNpx` and gutter gaps; its limits list
   updated); architecture doc (milestone 5 split with 5b's list; content rule at
   line 419; 5a points here); `custom.rs` doc comments on the fragment refusals;
   messages saying "milestone 5" for 5b work (`render.rs`, `custom.rs`,
   `host.mjs`, `lib.rs` raw plugins) become "milestone 5b"; `CLAUDE.md`.
   Verify: `make preflight`.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-codegen/src/components/column.rs` | modify: `ColumnWidth::Absent`, mobile width arm |
| `crates/mjmx-codegen/src/render.rs` | modify: `render_fragment_column`, message wording, tests |
| `crates/mjmx-codegen/src/custom.rs` | modify: `mjml_content`, `content`, fragment root column, docs |
| `crates/mjmx-plugin-host/src/{plugin,lib}.rs`, `host/host.mjs`, `tests/host.rs` | modify |
| `fixtures/plugins/generate.mjs`, `package.json`, `package-lock.json` | modify |
| `fixtures/plugins/_host/{content,fragment}/`, three corpus dirs | create, modify |
| `docs/plugins.md`, `docs/design/mjml-plugin-host.md`, `CLAUDE.md` | modify |

## Out of scope

Everything listed for 5b above; `django-block` inside `mj-head` (milestone 6);
a group at the top of a fragment; builtin children and gutters of a column
without props (known gaps); `parseInt` versus mjml's `parseFloat` of
`containerWidth` (known gap, harmless at whole pixel widths).
