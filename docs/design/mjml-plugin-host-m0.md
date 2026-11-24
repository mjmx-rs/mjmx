# Plugin host, milestone 0: cell mode

Implementation plan for milestone 0 of `mjml-plugin-host.md`. Status:
implemented (review rounds and resolutions in `mjml-plugin-host-review.md`).
Byte check: 85 fixtures at V4 and V5 identical before and after. Wasm
(`pkg/web/mjmx_wasm_bg.wasm`): 458,908 B before, 459,316 B after (+408 B).
Tier 1 and Tier 2 custom components are defined in `custom-components.md`.

## Goal

Render each of the ten leaves that write their parent's cell, and a registered
Tier 1 leaf, without that cell, while every existing render stays byte
identical. Later milestones need this for `renderNode` and for fragments
returned by `renderMJML`; nothing in this milestone calls it outside tests.

## Change from the architecture doc

The architecture doc's milestone 0 moves the cell into `column.rs` and
`hero.rs`. Round 4 of its review (`mjml-plugin-host-review.md`) showed three
costs. Leaves rendered outside a column or hero would lose their cell: under a
Tier 2 container through `ComponentCx::render_children`, under `mj-body`, and
in the napi and wasm callback components, which render through the same
`render_custom_in_cell` path. The moved `<td>` would be traced twice in source
maps. Byte identity would need a new snapshot harness.

This plan keeps the cell in the leaf and makes it switchable. The architecture
doc's rule still holds: what crosses to the host is mjml's `render()` output,
and the parent writes the wrapper.

## Facts this plan relies on

Verified by the technical reviewers in rounds 1 and 2, per file: the first write
to `buf` is the cell's opening `<td`, and the last write ends with the cell's
`</td>`. The only side effects before the opening `<td` are `ctx.add_style` and
`next_carousel_id`; `navbar.rs:82` calls `next_hamburger_id` after the cell
opens, which does not matter here.

| leaf | opening `<td` | closing `</td>` |
| --- | --- | --- |
| `text.rs` | 98 | 121 |
| `image.rs` | 92 | 133, inside `"</td></tr></tbody></table></td>"` |
| `button.rs` | 89 | 170, inside `"</td></tr></tbody></table></td>"` |
| `divider.rs` | 75 | 93 |
| `spacer.rs` | 49 | 59 |
| `table.rs` | 91 | 113, inside `"</table></td>"` |
| `social.rs` | 95 | 137 |
| `navbar.rs` | 71, built through 79 with conditional pushes | 140 |
| `carousel.rs` | 97, through 101 | 198 |
| `accordion.rs` | 116, through 120 | 136, inside `"</tbody></table></td>"` |

`render_custom_in_cell` (`render.rs:260`) has the same shape. No leaf calls
`render_element`; children such as `mj-social-element` are rendered by the leaf
itself through `traced` or direct renderers.

## Design

```rust
// crates/mjmx-codegen/src/context.rs
/// Whether the next leaf writes the cell its parent column or hero owns in mjml.
#[cfg_attr(not(test), expect(dead_code, reason = "first caller: plugin host milestone 3"))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum CellMode {
    #[default]
    Own,
    Skip,
}
```

- `RenderContext` gains `pub(crate) cell_mode: CellMode`, set to
  `CellMode::Own` in `RenderContext::new`, and
  `#[must_use] pub(crate) fn take_cell_mode(&mut self) -> CellMode`, which
  returns the current cell mode and resets it to `Own`.
- Each of the ten leaves calls `let cell = ctx.take_cell_mode();` as the first
  statement of `render`. The statements from the cell's `<td` through its
  closing `">` (including the conditional pushes in `navbar.rs`, `carousel.rs`
  and `accordion.rs`) and the final `</td>` go inside
  `if cell == CellMode::Own { }`. Four closing literals are split first, so
  only the trailing `</td>` is guarded:

  | file | unguarded | guarded |
  | --- | --- | --- |
  | `image.rs:133` | `"</td></tr></tbody></table>"` | `"</td>"` |
  | `button.rs:170` | `"</td></tr></tbody></table>"` | `"</td>"` |
  | `table.rs:113` | `"</table>"` | `"</td>"` |
  | `accordion.rs:136` | `"</tbody></table>"` | `"</td>"` |

  Nothing else in the leaf changes; the cell's style and class are still
  computed under `Skip`, unused.
- `render_custom_in_cell` does the same around its `<td>` and `</td>`.
- `render.rs` gains, both under the same
  `cfg_attr(not(test), expect(dead_code, reason = "first caller: plugin host milestone 3"))`:

  ```rust
  /// Whether `element` is a leaf that writes the cell its parent owns in mjml.
  fn writes_parent_cell(element: &Element<'_>, ctx: &RenderContext<'_>) -> bool {
      match element.tag {
          MjmlTag::MjText | MjmlTag::MjImage | MjmlTag::MjButton
          | MjmlTag::MjDivider | MjmlTag::MjSpacer | MjmlTag::MjTable
          | MjmlTag::MjSocial | MjmlTag::MjNavbar | MjmlTag::MjCarousel
          | MjmlTag::MjAccordion => true,
          MjmlTag::Unknown => ctx
              .registry()
              .and_then(|r| r.get(element.raw_tag.as_str()))
              .is_some_and(|c| !c.is_container()),
          _ => false,
      }
  }

  /// Render an element as mjml's `component.render()` would: without the
  /// cell a parent column or hero writes around a leaf.
  pub(crate) fn render_bare<'a>(
      element: &'a Element<'a>,
      ctx: &mut RenderContext<'a>,
      buf: &mut String,
  ) -> RenderResult {
      if writes_parent_cell(element, ctx) {
          ctx.cell_mode = CellMode::Skip;
      }
      render_element(element, ctx, buf)
  }
  ```

  The Unknown arm matches the registry lookup in `dispatch` (`render.rs:229`).
  The cell mode is set only for leaves, so no container passes it on to a
  descendant, and each leaf takes it before writing anything, so it never
  reaches the leaf's own children. `render_bare` goes through `render_element`,
  so it is traced once, like any other element.
- The three `expect` attributes are fulfilled in the normal build (the items
  are dead there) and switched off in the test build (the tests use them).
  When milestone 3 adds the first caller, `unfulfilled_lint_expectations` fires;
  it is a warning, so `make lint` (clippy with `-D warnings`) and `make
  preflight` fail, which forces their removal.

Why a one shot cell mode instead of a parameter: a parameter would change the
`Render` trait and every component's signature for a value only ten leaves
read. The cell mode keeps the `Render` trait unchanged.

Why output stays byte identical: under `Own`, every guarded statement runs as
before and the split literals write the same bytes in the same order. The byte
check in steps 0 and 2 proves it. The goldens compare semantically and the
source map tests compare two renders of the same build, so neither can.

## Steps

0. **Baselines**, before any code change.
   - Byte baseline, with `PHASE=before`:

     ```sh
     cargo build --release -p mjmx-cli
     for v in 4 5; do
       mkdir -p "target/byte-check/$PHASE/v$v"
       for f in fixtures/*.mjml; do
         target/release/mjmx "$f" --mjml-version "$v" \
           -o "target/byte-check/$PHASE/v$v/$(basename "$f" .mjml).html"
       done
     done
     ```

   - Wasm baseline: `make wasm`, then record
     `wc -c < crates/mjmx-wasm/pkg/web/mjmx_wasm_bg.wasm`.
1. **Code and tests**, one checkpoint: `CellMode`, `cell_mode` and
   `take_cell_mode` in `context.rs`; the guard in the ten leaves with the four
   split literals; the guard in `render_custom_in_cell`; `writes_parent_cell`,
   `render_bare` and the test module in `render.rs`. For each leaf, confirm the
   guarded statements are exactly the cell's opening tag and final `</td>`.
   Verify: `cargo clippy -p mjmx-codegen --all-targets -- -D warnings` and
   `cargo test --workspace`.
2. **Byte check**: rerun step 0's byte loop with `PHASE=after`. Verify:
   `diff -r target/byte-check/before target/byte-check/after` prints nothing.
   Custom component cells are covered by the exact cell assertions in
   `crates/mjmx/tests/custom_components.rs`. Then delete `target/byte-check`.
3. **Wasm and preflight**: rerun `make wasm` and the `wc -c`. Both sizes go in
   the commit message body; growth over 1,024 bytes stops the work for review.
   Verify: `make preflight`.
4. **Architecture doc**: edit `mjml-plugin-host.md` in place:
   - Files, `render.rs` row: replace `cell_for`, `custom_cell`,
     `render_custom_leaf` with `writes_parent_cell`, `render_bare`
     (milestone 0); keep the rest of the row.
   - Files, `context.rs` row: add `cell_mode`.
   - Files, leaves row: replace "`cell`;" with "cell mode guard (milestone 0);".
   - Files, containers row: drop "cells from parents,".
   - Files: delete the `byte_snapshot.rs`, `fixtures/snapshots/` row.
   - Milestones item 0 and the Tests "Milestone 0" bullet: point to this plan.
   - Milestones item 1 verify, and "Goldens and the byte snapshot gate the move"
     under Head and style order: replace "byte snapshot" with "the byte check
     defined in `mjml-plugin-host-m0.md`". Milestone 2 has no byte snapshot
     text and stays as is.
   - "After milestone 0, mjmx's `render` for a builtin returns what mjml's
     `render()` returns" becomes "`render_bare` returns what mjml's `render()`
     returns".
   - Wrappers: "`cell_for` returns `None` for a plugin child" becomes
     "builtins rendered for the host go through `render_bare`".
   - The superseded milestone 0 record ("Parent writes the cell") stays
     unedited.

## Tests

Unit tests in a `#[cfg(test)] mod tests` in `crates/mjmx-codegen/src/render.rs`,
so `render_bare` stays `pub(crate)`.

**Helper.**

```rust
fn render_both(
    src: &str,
    path: &[usize],
    registry: Option<&ComponentRegistry>,
) -> (String, String)
```

parses `src` with `mjmx_parser::parse(src, &allocator)` and takes `.document`,
finds `mj-body` from `document.root_element()`, then the element by element
child indices from `mj-body`. It renders the element twice. Each render builds
its own `Semantic` with `Semantic::build_with_fonts(&document, None).0` (it
returns `(Semantic, Vec<Diagnostic>)` and is not `Clone`), a fresh
`RenderContext::new(RenderOptions::default(), semantic)`, and attaches
`registry` with `set_components`. The first render uses `render_element`, the
second `render_bare`. Fresh contexts keep carousel and navbar ids equal across
the two.

Test only components:

- `struct Badge`: `tag() = "mj-badge"`, Tier 1 leaf, writes `<span>b</span>`.
- `struct Frame`: `tag() = "mj-frame"`, `is_container() = true`, writes
  `<div class="frame">`, calls `cx.render_children()`, writes `</div>`.

**Sources**, one per leaf (each inside `<mjml><mj-body><mj-section><mj-column>`):

| leaf | source |
| --- | --- |
| text | `<mj-text>x</mj-text>` |
| image | `<mj-image src="https://x.test/a.png" />` |
| button | `<mj-button href="https://x.test">b</mj-button>` |
| divider | `<mj-divider />` |
| spacer | `<mj-spacer />` |
| table | `<mj-table><tr><td>x</td></tr></mj-table>` |
| social | `<mj-social><mj-social-element name="github" href="https://x.test">g</mj-social-element></mj-social>` |
| navbar | `<mj-navbar><mj-navbar-link href="https://x.test">n</mj-navbar-link></mj-navbar>` |
| carousel | `<mj-carousel><mj-carousel-image src="https://x.test/a.png" /></mj-carousel>` |
| accordion | `<mj-accordion><mj-accordion-element><mj-accordion-title>t</mj-accordion-title><mj-accordion-text>x</mj-accordion-text></mj-accordion-element></mj-accordion>` |
| Badge | `<mj-badge />`, with `Badge` registered |

**Cases.**

- **Bare equals owned minus the cell**, each source above:
  `owned == open + bare + "</td>"`, where `open` is `owned` up to and including
  its first `>`.
- **Cell attributes**: each source again with `css-class="a b"`,
  `align="right"`, `padding="4px"` and `container-background-color="#eee"` on
  the leaf. The assertion holds whichever of these a leaf's cell reads.
- **Inner content survives**: `<mj-text height="40px">x</mj-text>` bare output
  contains `<!--[if mso | IE]><table`; `<mj-image src="https://x.test/a.png"
  href="https://x.test" />` bare output contains `<a href="https://x.test"`.
- **One shot**, in one context: `render_bare` on an `mj-text`, then
  `cell_mode == CellMode::Own`, then `render_element` on a second `mj-text`
  output starts with `<td`.
- **Children unaffected**: the social case's bare output contains the
  `mj-social-element` markup unchanged from the owned output.
- **Not a leaf**: `<mj-frame><mj-text>x</mj-text></mj-frame>` with `Frame`
  registered, and `<mj-raw><p>x</p></mj-raw>`: `render_bare` output equals
  `render_element` output, the `Frame` output contains the text's `<td`, and
  `cell_mode == CellMode::Own` afterwards. `<mj-nope />` unregistered:
  `render_bare` returns the unknown component error and `cell_mode` stays
  `Own`.
- **Default unchanged**: the byte check (step 2), plus the goldens,
  `custom_components.rs` and the source map tests passing without edits.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-codegen/src/context.rs` | modify: `CellMode`, `cell_mode`, `take_cell_mode` |
| `crates/mjmx-codegen/src/render.rs` | modify: `writes_parent_cell`, `render_bare`, guard in `render_custom_in_cell`, test module |
| `crates/mjmx-codegen/src/components/{text,image,button,divider,spacer,table,social,navbar,carousel,accordion}.rs` | modify: take the cell mode, guard the cell, split four literals |
| `docs/design/mjml-plugin-host.md` | modify: step 4 |

No public API changes and no new dependencies.

## Out of scope

- Any caller of `render_bare` outside tests (milestone 3 adds the first).
- Writing wrappers for plugin children (milestone 2).
- Moving cells into parents.
- Correcting CLAUDE.md's description of the V4 goldens as a byte identical
  gate (they compare semantically); raised separately.
