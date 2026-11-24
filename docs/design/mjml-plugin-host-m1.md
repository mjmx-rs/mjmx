# Plugin host, milestone 1: component head style order

Implementation plan for milestone 1 of `mjml-plugin-host.md`. Status:
implemented (review in `mjml-plugin-host-review.md`). Byte check identical for all
85 existing fixtures at V4 and V5; the new golden fails without the fix.

## Goal

Emit component head CSS in mjml's order: every `componentHeadStyle` entry
first, then the `headStyle` entries. Today mjmx emits them interleaved in render
order, so a document with an `mj-carousel` after an `mj-navbar`, `mj-accordion`
or `mj-image` puts the carousel CSS second, where mjml puts it first. The plugin
host needs the same two lists for plugin head styles (milestone 6); this
milestone fixes the builtin case on its own.

## Evidence

- mjml writes the component `<style>` with
  `buildStyleFromComponents(breakpoint, componentsHeadStyle, headStyle)`, which
  concatenates `[...componentsHeadStyles, ...Object.values(headStyles)]`
  (`mjml-core` 5.4.0 `lib/helpers/styles.js:9`; 4.18.0 has the same helper).
- `mj-carousel` registers `componentHeadStyle` (one entry per instance);
  `mj-navbar`, `mj-accordion` and `mj-image` register `headStyle` (one entry per
  tag, keyed by tag name). Read from the 5.4.0 packages.
- Rendering this document with real mjml puts the carousel CSS before the navbar
  CSS in both 4.18.0 and 5.4.0; mjmx puts it after:

  ```xml
  <mjml><mj-body><mj-section><mj-column>
    <mj-navbar><mj-navbar-link href="https://x.test">n</mj-navbar-link></mj-navbar>
    <mj-carousel><mj-carousel-image src="https://x.test/a.png" /><mj-carousel-image src="https://x.test/b.png" /></mj-carousel>
  </mj-column></mj-section></mj-body></mjml>
  ```

- No fixture combines `mj-carousel` with `mj-navbar`, `mj-accordion` or
  `mj-image`, so no golden has caught it.

## Scope change from the architecture doc

The architecture doc's milestone 1 also lists `ChildPos`, `ParentKind`,
`section_gutter`, `container_width_exact`, `mj_class_stack`, the container
changes for plugin nodes, `parse_with`, `classes_default` and
`split_attributes`. Only the host consumes those, so built now they would be dead
code until milestone 2, the problem milestone 0 had to work around with
`expect(dead_code)`. They move to milestone 2, where the host arm uses them.

The architecture doc also planned an `IndexMap` keyed by tag for `headStyle`.
For builtins, mjmx's existing `styles` list already behaves like it: each
builtin's head CSS depends only on the tag, the breakpoint and compat, all fixed
for one render, so the content deduplication in `add_style` keeps exactly one
entry per tag at its first position, as mjml's object keys do. The keyed map
matters once two different tags can register identical CSS (deduplication by
content merges them, where mjml keeps both keys), which first happens with
plugin head styles in milestone 6.

## Design

- `RenderContext` gains `component_head_styles: Vec<String>` beside `styles`,
  with `pub(crate) fn add_component_head_style(&mut self, css: impl
  Into<String>)`, which appends without deduplication as mjml's array does
  (carousel CSS is unique per id anyway), and `#[must_use] pub(crate) fn
  component_head_styles(&self) -> &[String]`.
- `styles` keeps its role as the `headStyle` list, still fed by `add_style` from
  `mj-navbar`, `mj-accordion`, `mj-image` and `ComponentCx::add_style`. The
  public `styles()` accessor stays and no longer returns carousel CSS; its only
  reader is `head.rs`.
- `carousel.rs:85` calls `add_component_head_style` instead of `add_style`.
- `head.rs:202` writes one `<style type="text/css">` when either list is
  non empty, with `component_head_styles` first, then `styles`. The comment at
  `head.rs:198` is updated to describe that order.

A custom component's `ComponentCx::add_style` stays in `styles`, so its
position relative to navbar, accordion and image CSS is unchanged. Only
carousel CSS moves.

## Steps

0. **Byte baseline**, before any change: m0's byte loop only (its step 0 first
   bullet), with `PHASE=before`. No wasm measurement; this change adds one list
   to the render path.
1. **Failing test.** Add `crates/mjmx/tests/head_style_order.rs` (below) and run
   it. Verify: it fails on current `main`. This run is local; steps 1 and 2 land
   as one commit.
2. **Fix.** The `context.rs`, `carousel.rs` and `head.rs` changes. Verify: the
   test passes; `cargo clippy -p mjmx-codegen --all-targets -- -D warnings`;
   `cargo test --workspace`.
3. **Byte check.** Rerun the byte loop with `PHASE=after`. Verify:
   `diff -r target/byte-check/before target/byte-check/after` prints nothing.
   Then delete `target/byte-check`.
4. **Goldens from real mjml.** Create `fixtures/head_style_order.mjml`:

   ```xml
   <mjml><mj-body><mj-section><mj-column>
     <mj-navbar><mj-navbar-link href="https://x.test">n</mj-navbar-link></mj-navbar>
     <mj-accordion><mj-accordion-element><mj-accordion-title>t</mj-accordion-title><mj-accordion-text>x</mj-accordion-text></mj-accordion-element></mj-accordion>
     <mj-image src="https://x.test/i.png" />
     <mj-carousel><mj-carousel-image src="https://x.test/a.png" /><mj-carousel-image src="https://x.test/b.png" /></mj-carousel>
   </mj-column></mj-section></mj-body></mjml>
   ```

   It pins carousel CSS first, then navbar, accordion, image in first use order.
   Render both references from `benches/perf` after `npm install` there.
   mjml stamps each carousel with a random token from `genRandomHexString`,
   which reads `Math.random`; stubbing it to 0 yields `0000000000000000`, mjmx's
   first carousel id, so the output is used unedited:

   ```sh
   node --input-type=module -e '
     import mjml from "mjml418"; import fs from "node:fs";
     Math.random = () => 0;
     const src = fs.readFileSync("../../fixtures/head_style_order.mjml", "utf8");
     fs.writeFileSync("../../fixtures/head_style_order.html", mjml(src, { beautify: true }).html);'
   node --input-type=module -e '
     import mjml from "mjml540"; import fs from "node:fs";
     Math.random = () => 0;
     const src = fs.readFileSync("../../fixtures/head_style_order.mjml", "utf8");
     fs.writeFileSync("../../fixtures/head_style_order_v5.html", (await mjml(src, { beautify: true })).html);'
   ```

   Register the V4 golden in `crates/mjmx/tests/golden.rs` and the V5 golden
   with the three argument `golden_v5!` arm in `golden_v5.rs`. Add a line to
   `fixtures/README.md` that this fixture's carousel token comes from the
   `Math.random` stub, not a hand pin. Verify: `cargo test --workspace` (the
   goldens, plus every harness that scans `fixtures/`: `lint_fixtures.rs`,
   `sourcemap.rs`, `format.rs`, the formatter property tests). Remove
   `benches/perf/node_modules` if this step created it.
5. **Architecture doc**, edits in `mjml-plugin-host.md`:
   - Milestones item 1 becomes "Component head style order; see
     `mjml-plugin-host-m1.md`." Its old items (`ChildPos`, `ParentKind`,
     `section_gutter`, `container_width_exact`, `mj_class_stack`, container
     changes for plugin nodes, `parse_with`, `classes_default`,
     `split_attributes`) and their verify (parser and semantic tests) are
     prepended to milestone 2.
   - Files, `context.rs` row: `head_styles` becomes "`head_styles` (milestone
     6)"; add `component_head_styles` (milestone 1).
   - Files, components row: "image, navbar, accordion, carousel head style
     move" becomes "carousel head style move (milestone 1)".
   - Head and style order: builtins use `component_head_styles` (carousel) and
     `styles` (navbar, accordion, image and `ComponentCx::add_style`,
     interleaved in first use order); the keyed `head_styles` map arrives in
     milestone 6.
   - Milestone 2's "`HeadOut` is accepted but only `headStyle` is merged"
     becomes "... only `headStyle` is merged, into `styles` through
     `add_style`".
   - Milestone 6 adds "the keyed `head_styles` map".

   Verify: `make preflight`.

## Tests

In `crates/mjmx/tests/head_style_order.rs`, each rendered with `mjmx::render`
and `RenderOptions { compat, ..Default::default() }` for `MjmlCompat::V4` and
`MjmlCompat::V5`, positions measured inside `<head>`:

- **Carousel after navbar**: the evidence document; the first `.mj-carousel-`
  comes before the first `.mj-menu-checkbox`.
- **Two carousels**: a navbar followed by two carousels;
  `.mj-carousel-0000000000000000` comes before `.mj-carousel-0000000000000001`,
  which comes before `.mj-menu-checkbox`.

Also covered, with no new test: documents without a carousel keep their order
(byte check and existing goldens); `head_style_order` at V4 and V5 (step 4).
The golden comparison does compare `<style>` text in order; the standalone test
stays as an exact check with a clear failure message.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-codegen/src/context.rs` | modify: `component_head_styles`, `add_component_head_style`, accessor |
| `crates/mjmx-codegen/src/components/carousel.rs` | modify: one call |
| `crates/mjmx-codegen/src/head.rs` | modify: emit both lists, comment |
| `crates/mjmx/tests/head_style_order.rs` | create |
| `crates/mjmx/tests/golden.rs`, `golden_v5.rs` | modify: register the fixture |
| `fixtures/head_style_order.mjml`, `.html`, `_v5.html` | create |
| `fixtures/README.md` | modify: one line on the stubbed token |
| `docs/design/mjml-plugin-host.md` | modify: step 5 |

No public API changes and no new dependencies. CLAUDE.md's fixture and golden
counts are left for a separate docs pass.

## Out of scope

- The keyed `headStyle` map and `HeadOut` merging (milestone 6).
- Every item moved to milestone 2.
