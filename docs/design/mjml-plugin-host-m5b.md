# Plugin host, milestone 5b: plugins in layout containers, mailchimp

Implementation plan for the second half of milestone 5 of
`mjml-plugin-host.md`. Status: implemented, after two review rounds (findings
and resolution in `mjml-plugin-host-review.md`). Byte check: 86 fixtures at V4
and V5 identical. Wasm: 460,972 to 461,911 bytes (+939; the first build was
+1,082, trimmed by counting the wrapper's children in one pass). Deviations:

- `mj-cellcol` (a `mjml-column` subclass under a group, for the
  `getWidthAsPixel` branch) left the `_host/layout` golden: a column
  registers a media query, which plugins cannot do until milestone 6.
- mjml's `mj-body` gives every child props too; mjmx sends props only from
  layout parents and plugin containers, so body level cases in the golden use
  a holder that does not echo them. Recorded in `docs/plugins.md`.
- The changed children and raw plugin messages now say "not supported".

## Goal

Plugins work in the two layout positions 5a left as errors, and the corpus
gains `mjml-mailchimp@0.0.7` and a layout case of `mjml-django-extensions`,
html-compare equal to `mjml@5.4.0`:

1. **A plugin under `mj-section`, `mj-group` or `mj-wrapper`.** Corpus:
   `mc-section` (extends `mjml-section`) under `mj-wrapper`
   (`lib/mc-section.js:54-58` registers `'mj-wrapper': ['mc-section']`), and
   `django-block` holding columns under `mj-section` (`DjangoBlock.js:26`).
2. **A column or group directly under a plugin container**, with the props
   mjml's `renderChildren` gives it. Corpus: `mc-section` holding `mj-column`s
   under `mj-body`, and the `django-block` case above.

Checked by running each case through real mjml 5.4.0 and today's mjmx:

- `mc-text`, `mc-image`, `mc-button` (subclasses of `mjml-text`,
  `mjml-image`, `mjml-button`) already match under a column. Subclassed
  builtins need nothing more: the host runs the real subclass.
  `mjml-mailchimp` depends on `mjml@^4.12`, so these are 4.18 subclasses
  running inside a 5.4.0 render; its `registerDependencies` writes to the
  nested 4.18 validator, which does not affect rendering.
- The cell a layout parent writes around a non raw child is built from the
  **child's** `htmlAttributes` and `getStyles` (`createComponent.js:159-187`);
  the parent supplies only `containerWidth` and, for the group, its width
  closure:
  - `mj-section` (`mjml-section/lib/index.js:249-263`): `<!--[if mso | IE]><td
    {align, class: suffixCssClasses(css-class, 'outlook'), style: 'tdOutlook'}
    ><![endif]-->`, the child's `render()`, `<!--[if mso | IE]></td><![endif]-->`.
    `django-block` has no `getStyles`, so its cell is `<td class="" style="" >`.
  - `mj-wrapper` (`mjml-wrapper/lib/index.js:27-49`): `<tr><td {align, class:
    …-outlook, width: containerWidth} >` … `</td></tr>`, where `containerWidth`
    is the wrapper's **own** context width (600px in a 600px body), not its box.
  - `mj-group` (`mjml-group/lib/index.js:151-165, 189-209`): `<td style="{align,
    vertical-align, width: getElementWidth(...)}" >` … `</td>`, after merging
    `{ mobileWidth: 'mobileWidth' }` under the child's own attributes.
    `getElementWidth` takes `component.getWidthAsPixel()` when the child has it,
    else the child's `width` attribute; with no width it returns
    `parseInt(groupContainerWidth) / parseInt(groupNonRawSiblings)` px; with a
    `%` width it returns `100 * parsed / groupWidth` px, which is `NaNpx`
    because `groupWidth` is a string; otherwise the parsed width and unit.
- A section's `nonRawSiblings` counts the plugin child: in `<mj-section>
  <django-block>…</django-block><mj-column>C</mj-column></mj-section>`, C gets
  `mj-column-per-50` and a 300px ghost cell. mjmx counts only columns and
  groups (`section.rs:65-70`).
- The block's own columns get props from the block's `renderChildren`
  (`nonRawSiblings` = the block's non raw child count) and render bare, with no
  ghost cell each, inside the section's cell for the block.
- No linter change: a registered unknown tag gets only a region check
  (`mjmx-linter/src/lib.rs:144-145`) and `allowed_children(Unknown)` is `None`
  (`rules.rs:81`).

Dropped from milestone 5's targets, with the reason recorded in
`docs/plugins.md`:

- `mjml-svelte` is not a `.mjmlconfig` package: its three table tags are
  registered on import into its own `mjml-core` copy by a Vite plugin
  (`dist/plugin_vite.js:21, 84, 149`) that calls `mjml2html` itself.
- Changed children (`renderChildren(children, { attributes })`), raw element
  plugins, `container_width_exact`, `mj_class_stack` and `classes_default`: no
  corpus package needs them. Each stays a clear error or a recorded gap.

## Codegen changes

1. **Child position.**

   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub enum Layout {
       Section,
       /// The group's own width (the box its columns share) and its non raw
       /// child count, for mjml's `getElementWidth`.
       Group { width: u32, siblings: u32 },
       /// The wrapper's own context width, written into the cell.
       Wrapper { width: u32 },
   }

   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub struct ChildPos { pub index: u32, pub sibling: u32, pub non_raw_siblings: u32, pub layout: Layout }
   ```

   Both exported from `lib.rs`. `RenderContext` gains `pub(crate) child_pos:
   Option<ChildPos>`. A layout parent sets it immediately before dispatching a
   **plugin child**: an `Unknown` tag whose registered component has
   `cell_from_parent()` true. `ComponentCx::new` takes it (`ctx.child_pos.take()`,
   the `take_cell_mode` pattern) into a field, and `pub fn child_pos(&self) ->
   Option<ChildPos>` reads that field. So it reaches exactly one component, never
   a sibling, never a descendant rendered through `render_node` or
   `render_mjml`, and no error path leaves it set.
2. **Layout parents render plugins.** The `ParentKind::Layout` error in
   `dispatch` goes: a `cell_from_parent` component under `Layout` renders
   through `render_custom_container` and writes mjml's cell itself (the plugin
   host from its reply; a native component through `cx.child_pos()`).
   - `section.rs` (181-183) and `group.rs` (124-126) already call
     `render_element` for a child that is not a column or group, before their
     own column cells, so they only set `child_pos` there.
   - `wrapper.rs` (142-144) skips every child that is not a section; it gains a
     branch that sets `child_pos` and calls `render_element` for a plugin child.
     Its `mj-raw` children stay dropped (an existing gap, recorded).
3. **Counts.** The section's `count`, the group's `num` and the wrapper's new
   count add plugin children (the predicate above) to what they count today
   (columns and groups; sections for the wrapper). mjml's `nonRawSiblings` also
   counts other builtins such as an `mj-text` under a section; those keep
   today's count. A document with no plugin child counts exactly as before.
   `index` and `sibling` follow `element_children`, so comments (an `mj-raw`
   each in mjml) do not count: a recorded gap, which `nonRawSiblings` does not
   share.
4. **Gutter.** A section with a `gutter` (V5) or a wrapper with one, holding a
   plugin child, is a codegen error (`a section gutter through a plugin is not
   supported`): mjml passes the gutter through the plugin's context to its
   columns, and mjmx cannot send it.
5. **Columns under a plugin.** `render_node(id, container_width, props:
   Option<NodeProps>)` with `#[derive(Debug, Clone, Copy)] pub struct NodeProps
   { pub non_raw_siblings: u32 }`. For an `mj-column` or `mj-group` it builds
   the component directly inside `traced`, not through `dispatch` (whose
   `MjColumn` arm reads only the inline `width`): `Column::new(el,
   ColumnWidth::resolve(width, n), width, n, Gutter::none())` with the cascaded
   `width` (`ctx.semantic.attribute(el, "width", None)`), or `Group::new(el, n,
   None)`. Missing props, or `n = 0` (which would panic at `group.rs:46`), is an
   error labelled on the column or group. The milestone 3 refusal goes. Other
   tags ignore `props`.

## Host crate changes

1. `render` requests gain, from `cx.child_pos()`: `props` (`{ index, sibling,
   nonRawSiblings, first: index == 0, last: index + 1 == sibling }`) and
   `parent`: `{ kind: "section" }`, `{ kind: "group", width: "300px", siblings:
   2 }` or `{ kind: "wrapper", width: "600px" }`. host.mjs:
   - passes `props` to the constructor;
   - for `group`, builds the node's attributes as `{ mobileWidth:
     'mobileWidth', ...attributes }`;
   - wraps `render()` in the parent's cell, before `minifyConditionals`, with
     the templates above: the component's own `htmlAttributes` and
     `getStyles`, `parent.width` for the wrapper, and a port of
     `getElementWidth` (`mjml-group/lib/index.js:151-165`) with
     `parent.width` and `parent.siblings` for the group.
2. `renderNode` for a node becomes `{ "node": 4, "props": { "nonRawSiblings":
   2 }, "context": { "containerWidth": "300px" } }`; `props` is optional and the
   proxy sends it when `this.props.nonRawSiblings` is a number. A
   `nonRawSiblings` that is not a non negative integer within `u32` is a
   protocol error, which ends the session like every protocol error.
3. `NodeRef::Id { id: i64, props: Option<NodeProps> }`; `PluginComponent`
   passes it to `cx.render_node`.

## Fixtures and tests

- `npm install --save-exact mjml-mailchimp@0.0.7` (it brings a nested mjml
  4.18 tree into the lock file).
- Corpus `fixtures/plugins/mjml-mailchimp/`: `mc-section` (with
  `mc:repeatable="row"` and a background) holding two columns of `mc-text`,
  `mc-image` and `mc-button`, under `mj-body`; a second `mc-section` with a
  `css-class` under an `mj-wrapper` with padding. The golden pins
  `mc:repeatable` on the section div and no `mc:hideable` there.
- `mjml-django-extensions/input.mjml` gains a section holding a `django-block`
  of two columns and a sibling column, with an `mj-raw` and a comment between
  them (the column stays `mj-column-per-50`).
- `_host/layout/` (new config, real mjml goldens via `make plugin-goldens`;
  the goldens render under mjml's soft validation, since the test plugins
  register no `dependencies`):
  - `mj-cell`: a container with `getStyles() { return { tdOutlook: {
    'vertical-align': 'top', width: '200px' } } }`, a default `align`, and a
    `render()` that echoes its props (`index`, `sibling`, `first`, `last`) and
    `getAttribute('mobileWidth')`, then `renderChildren()`;
  - `mj-cellcol`: a subclass of the main `mjml-column` class, for the
    `getWidthAsPixel` branch;
  - `input.mjml`: `mj-cell` under a section beside a column; under a group
    with `width="150px"`, with `width="50%"` (pins `NaNpx`) and with no width;
    `mj-cellcol` under a group; `mj-cell` under a padded wrapper (pins the
    wrapper width); `mj-cell` holding two columns, and holding a group.
- `tests/host.rs`:
  - `a_plugin_under_a_section_waits_for_milestone_5` and
    `a_column_under_a_plugin_keeps_its_own_location` become rendering checks;
  - `_host/layout`'s `mj-nprops` builds its child column itself, without
    `renderChildren` (`renderChildren` always sets `nonRawSiblings` after any
    `props` option): `new this.context.components['mj-column']({
    ...this.props.children[0], context: this.context, props: {} }).render()`.
    The test asserts the missing props diagnostic labelled on that
    `<mj-column>`;
  - a plugin under a group that throws: one diagnostic on the plugin tag;
  - a section with `gutter="10px"` holding a plugin gives the gutter error;
  - `changed_children_wait_for_milestone_5` keeps passing (its message stays).
- `crates/mjmx/tests/custom_components.rs`:
  `cell_from_parent_under_a_section_waits_for_milestone_5` becomes a check that
  a native `cell_from_parent` component under a section renders and sees
  `child_pos() == Some(ChildPos { layout: Layout::Section, .. })`; a native
  component that is not `cell_from_parent`, under a section, keeps today's
  output and is not counted.
- Codegen unit tests: `child_pos` reaches the plugin child only, and a
  `cell_from_parent` leaf in a column rendered through that plugin's
  `render_node` sees `None`; a section counting a plugin child gives its column
  `mj-column-per-50`, and an `mj-raw` and a comment do not change that;
  `render_node` of a column with `non_raw_siblings: 2` gives
  `mj-column-per-50`, honours an `mj-attributes` width, errors without props
  and with 0; `render_node` of a group with 0 errors (no panic); the
  `render_node` tests in `render.rs` (two argument calls) are updated.
- Protocol tests: `props` parsed into `NodeRef::Id`; a string, a negative, a
  fraction or a value above `u32::MAX` is a protocol error.
- Byte check identical; wasm size recorded, stop above 1,024 bytes growth.

## Steps

0. Byte and wasm baselines.
1. Codegen and host together (`ChildPos`, `Layout`, `NodeProps`, layout
   dispatch, counts, gutter refusal, `render_node` props, `NodeRef`, host props,
   cells and `mobileWidth`), so every step compiles, with the unit, protocol and
   `custom_components.rs` tests. Verify: clippy, `cargo test --workspace`.
2. `_host/layout` and its golden; host tests. Verify: `make plugin-test`.
3. Install mailchimp; corpus fixtures; `make plugin-goldens`. Verify: `make
   plugin-test`.
4. Byte check, wasm, docs: `docs/plugins.md` (layout positions; native
   `cell_from_parent` components write their own cell under a layout parent;
   dropped targets with reasons; the comment index, group width and wrapper
   `mj-raw` gaps; mailchimp's nested mjml 4); architecture doc (5b points here;
   the not planned items); the "milestone 5b" messages for work now done
   (`render.rs` layout, `custom.rs` columns) go, while the changed children and
   raw plugin messages become "not supported" (and
   `changed_children_wait_for_milestone_5` follows the new wording);
   `CLAUDE.md`. Verify: `make preflight`.

## Files

| file | change |
| --- | --- |
| `crates/mjmx-codegen/src/context.rs` | modify: `child_pos` |
| `crates/mjmx-codegen/src/custom.rs` | modify: `ChildPos`, `Layout`, `NodeProps`, `child_pos`, `render_node`, `ComponentCx::new` |
| `crates/mjmx-codegen/src/render.rs` | modify: `Layout` arm, tests |
| `crates/mjmx-codegen/src/components/{section,group,wrapper}.rs` | modify: counts, plugin dispatch, `child_pos`, gutter refusal |
| `crates/mjmx-codegen/src/lib.rs` | modify: exports |
| `crates/mjmx/tests/custom_components.rs` | modify: native layout tests |
| `crates/mjmx-plugin-host/src/{protocol,plugin,lib}.rs`, `host/host.mjs`, `tests/host.rs` | modify |
| `fixtures/plugins/{package.json,package-lock.json}`, `mjml-mailchimp/`, `mjml-django-extensions/input.mjml`, `_host/layout/` | create, modify |
| `docs/plugins.md`, `docs/design/mjml-plugin-host.md`, `CLAUDE.md` | modify |

## Out of scope

Changed children; raw element plugins; a gutter through a plugin;
`container_width_exact` (the group's integer division reaches the plugin's
`containerWidth`), `mj_class_stack`, `classes_default`; the group's own `width`
attribute, ignored today; comments in `index`/`sibling`; wrapper `mj-raw`
children; `mjml-svelte`; head plugins (milestone 6); preprocessors (milestone
7).
