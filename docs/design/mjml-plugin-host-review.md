# Implementation readiness report

Target: `docs/design/mjml-plugin-host.md`, lines 53 to 199.
Stage 9, round 1. Reviewers: implementation readiness (completed), codebase
details (completed), style (completed).

Verdict: FAIL. Both technical reviewers fail the plan against the zero
decision rule. The direction holds; the plan leaves the core mechanisms to the
implementer, and three of its claims about current code are wrong.

Findings below are deduplicated across reviewers. Ids: `IR` implementation
readiness, `CD` codebase details, `ST` style.

## Blockers

**1. Who emits the column cell is inverted between mjml and mjmx.** (IR B1,
CD B1; lines 63 to 67, 86 to 90, 114 to 118)
mjml: the parent's `renderChildren` wraps each child in `<td>`; the child
returns content only. mjmx: each builtin leaf writes its own cell
(`components/text.rs:95`), and `render_custom_in_cell` (`render.rs:260`) wraps
custom leaves. Consequences: `renderNode` under a plugin container returns a
cell and the plugin adds a second one; a plugin leaf under an mjmx `mj-column`
gets a cell built without the plugin's `defaultAttributes`
(`render.rs:270`, `component_default = None`), which likely breaks the first
golden. The plan must define the cell contract both ways, whether plugin tags
are containers or leaves, and how `hello`'s `defaultAttributes` feed the cell
(line 112 and line 144 contradict each other).

**2. "mjmx node id" does not exist.** (IR B2, CD B2; lines 115, 131 to 135,
148)
The AST has no ids (`mjmx-ast/src/node.rs:53`; `mjmx-semantic/src/lib.rs:29`
"No `NodeId` side-tables"), and spans repeat after includes. Needed: id scheme,
lookup table, ownership and lifetime across nested calls, and the definition of
"changed attributes".

**3. `render_source` has no arena or semantic design.** (CD B3, IR M3; lines
117, 118, 133 to 135)
`RenderContext<'a>` and `Semantic<'a>` borrow one arena; `ComponentCx` has no
allocator by design. Parsing a fragment mid render needs an allocator choice,
resolution against the document's `mj-attributes` and `mj-class`, and a rule
for remapping fragment spans in diagnostics.

**4. No mechanism for synchronous, reentrant stdio.** (IR B3, CD M6; lines 70
to 72, 139)
Node's stdin and its pipe stdout on macOS are asynchronous. A host blocked
inside a plugin's `render()` never flushes its own request, so the two sides
deadlock. Pick the mechanism (`fs.readSync` and `fs.writeSync` on the fds, or a
worker with `Atomics.wait`) and state its equivalent in Bun and Deno.

**5. The protocol has no wire schemas.** (IR B4, CD M10; lines 139 to 153)
Missing: node JSON (mjml's `tagName`, `attributes`, `children`, `content`, plus
the attribute split, id and raw content), `context` and `props` fields and
types (`containerWidth` string or number), `headStyles` and `mediaQueries`
shapes and their mapping to codegen's `MediaQuery`, the `head` reply, the
`error` payload, id numbering for requests originated by both sides, framing,
and handling of EOF, malformed JSON, a missing `hello`, and an unsupported
mjml-core major.

## Majors

**6. No file list.** (IR M1, CD M1) Unlisted files that must change:
`crates/mjmx/src/lib.rs` (`render_source` threading), `mjmx-transformer`
(partials parse), `mjmx-syntax/src/tag.rs`, `mjmx-formatter`, LSP
`analysis.rs`, dev server `page.rs`, `routes.rs`, `watcher.rs`, CLI `main.rs`
and `watch.rs`, Makefile, host script location.

**7. Ending tags live in `mjmx-syntax` and have more callers.** (IR M6, CD M2,
IR N1, CD N2; lines 106 to 109) `is_ending_tag` is in `mjmx-syntax`
(`tag.rs:255`). The formatter (`lib.rs:127`) would reformat `mj-chart` bodies,
LSP analysis and the include transformer would misparse them. Needs the API
(a parse options field or new entry point) and its callers.

**8. The attribute split is new semantic work, not an export.** (IR M2, CD M3;
lines 110 to 113, 93) `AttributesRegistry::ingest` drops `<mj-class>` children,
so mjml's `classesDefault` does not exist in mjmx. Needs the data structure,
API name, return type, `css-class` concatenation rule, and its place in the
`render` message.

**9. Props and context do not map onto builtin constructors.** (IR M4, CD M4;
lines 115, 116) `dispatch` takes no props; `Column::new` takes width share,
sibling count and `Gutter`. Needs a per builtin mapping and the string to `u32`
rule for `containerWidth`.

**10. Linter design is missing and partly wrong.** (IR M7, CD M5; lines 122 to
124) Registered unknown tags already skip structural checks, so `dependencies`
merging is less work than stated. The real gaps: `check_custom_placement`
rejects plugin head components under strict; there is no attribute type
checker or type grammar; `hello` does not mark head versus body tags.

**11. Head, `globalData` and style ordering have no Rust side.** (IR M5, CD
M9; lines 93 to 98, 119 to 121, 159) No step gathers plugin head nodes, sends
`head`, or merges writes into `HeadData`. `RenderContext` keeps styles and
media queries as flat vectors, so interleaving by instantiation order is a
codegen change the plan does not name.

**12. Runtime start and module resolution are underspecified.** (IR M8, CD M7;
lines 57, 79 to 90, 102, 103) Open: finding the runtime binary, delivering the
embedded script (stdin is taken), Deno permission and npm flags, behaviour with
no runtime or no `packages`, the `.mjmlconfig` `options` block. Wrong:
`handleMjmlConfig` resolves packages, not `mjml-core`; a plugin pinned to ^4
under a ^5 project loads a second `mjml-core` and a second validator registry;
`mjml-<tag>` is the wrong package for sub tags (`mj-navbar-link`,
`mj-social-element`, `mj-accordion-*`, `mj-carousel-image`). Needs a tag to
package table or `mjml-preset-core`.

**13. Config discovery diverges from mjml.** (CD M8; lines 125 to 127) mjml
reads `.mjmlconfig` from the working directory or `mjmlConfigPath`, not by
walking up from the input. stdin, `lint`, `fmt`, `lsp` (takes no arguments and
calls plain `lint`) and flag placement (`RenderOptionArgs` or `RenderArgs`) are
undefined. `--js-timeout` is missing from the CLI list.

**14. Long lived hosts meet concurrent callers.** (IR M10, CD M8; lines 70 to
72, 197, 198) The dev server renders from HTTP handlers and the watcher on
tokio; the LSP is async. Needs a serialization point, a policy for module state
between renders, and restart when `.mjmlconfig` or a plugin file changes.

**15. Timeout and restart semantics.** (IR M9, CD M10; lines 152, 153) Open:
fate of the in flight render, replaying `hello` and `head` (module state is
lost), a timeout while the host waits on a nested `renderNode`, and the Rust
mechanism for a timed blocking read.

**16. Preprocessing placement.** (IR M11, CD related; lines 60, 61, 170) Open:
CLI or umbrella, order against includes, whether partials are preprocessed
(likely yes in mjml, to confirm), and what diagnostics, LSP positions and
sourcemaps do when spans refer to the preprocessed text.

**17. No executable test plan.** (IR M12, CD M11; lines 155 to 170, 185 to 199)
Missing: fixture location and naming, a pinned `package.json` for the corpus,
which mjml version makes each golden, how `cargo test` skips without Node, the
exact `make preflight` change, named unit cases for milestone 1, one named test
per fidelity point, and edge cases (plugin exception, timeout, no
`.mjmlconfig` byte identical, missing `mjml-core`, plugin stdout logging).

**18. Plugin failure policy.** (IR M13; lines 151, 152) Abort or soft
diagnostic, interaction with `validation_level`, where the JS stack goes in a
`Diagnostic`.

**19. Milestone fixtures named loosely.** (ST 1, ST 5; lines 166, 189 to 195)
Use real package names in backticks.

**20. Ambiguous reentrancy sentence.** (ST 2; lines 70 to 72)

**21. Milestone 8 has no verify clause.** (ST 3; line 199)

## Nits

- Reversal timing: docs stay stale through milestones 2 to 7. (IR N2, CD N4)
- Goldens in milestones 3 to 6 need `dependencies` merging from milestone 7, or
  must run under soft validation. (IR N3)
- `render` reply has no `fonts`. (IR N4)
- `renderNode` with both or neither of `id` and `mjml`. (IR N5, CD N3)
- Built in head data present when plugin head handlers run? (IR N6)
- wasm exclusion is automatic; say so. (CD N1)
- Name the doc sections the reversal rewrites. (CD N4)
- Style: unexplained "(ividence)" line 98; mark mjml's misspellings
  `addComponentHeadSyle`, `minifyOutlookConditionnals`; relate
  `componentHeadStyle` spellings; nested list indentation lines 119 to 121;
  "changed attributes" line 133; stray space line 148; backticks line 144;
  rhetorical line 157. (ST 4, 6 to 12)

## Verified accurate

`is_ending_tag` is a `const fn` and unknown tag bodies parse as MJML;
`ComponentLookup`, `ComponentCx` and `render_with_components` exist as
described; the cascade order matches `Semantic::attribute`; no `--config` flag
exists today.

# Round 2

Target: `docs/design/mjml-plugin-host.md`, lines 61 to 373, after the rewrite
for the round 1 blockers. Reviewers: implementation readiness (completed),
codebase details (completed), style (completed).

Verdict: FAIL. Both technical reviewers fail it. The 13 round 1 majors the
doc lists as open still block approval on their own.

## Round 1 blockers, rechecked

| round 1 blocker | status |
| --- | --- |
| 1. cell ownership | partly fixed; reopened by the fragment path (R2 blocker 2) and a wrong wrapper attribute (R2 blocker 3) |
| 2. node ids | Rust side fixed; JS side cannot find `$id` (R2 blocker 4) |
| 3. fragments mid render | arena and cascade fixed; flow contradicts itself (R2 blocker 2) |
| 4. synchronous stdio | fixed; nits only |
| 5. wire schemas | fixed; nits only |

## Blockers

**1. No interface between codegen and the host crate.** (both reviewers;
lines 74 to 84, 137 to 139, 297 to 307) `ComponentLookup` returns a
`CustomComponent` whose `render(&self, &mut ComponentCx)` cannot reach
`ctx.parent`, `host_nodes`, the allocator or `dispatch_bare` (`pub(crate)`),
cannot return `attributes`, `styles`, `HeadOut` or a raw flag, and cannot be
reentered by a `renderNode` arriving mid `render`. Codegen cannot depend on
the host crate, so it needs its own trait with full signatures, its threading
through `RenderContext` and `render_impl`, the branch in the `MjmlTag::Unknown`
arm that picks it, and interior mutability for the process state.

**2. Fragment path contradicts the render boundary, and there are two
`renderMJML` flows.** (both reviewers; lines 146 to 163, 259 to 261, 287 to
290) Fragment children go through `dispatch`, but builtin leaves write their
own `<td>` (image.rs, button.rs, text.rs), so `renderMJML('<mj-image>')`
returns a double cell for `mjml-chart`, `mjml-chartjs`, `mjml-qr-code`. One
section has mjmx parse the whole `renderMJML` string; the host section has
mjml's JS parse it and send each node. Pick one flow; fragment children must go
through `dispatch_bare` with a stated `ctx.parent`.

**3. `vertical-align` on the Column and Hero wrapper is wrong.** (codebase
details; line 93) Real mjml output has no `vertical-align` on the cell
(`fixtures/css_class_content.html:115`, an `mj-button` whose default is
`middle`; `fixtures/generated_subset_doc_v5.html:195`); no fixture contains
`vertical-align=`. The cell is `align`, `class`, `style`, as `render_custom_in_cell`
already records.

**4. The proxy cannot recover `$id` or its snapshot.** (implementation
readiness; lines 133 to 141, 282 to 286) mjml-core's constructor keeps
`props`, `children`, `content`, `rawAttrs` and a `this.attributes` with
defaults merged; a top level `$id` and the pre default attributes are dropped.
`renderChildren`'s `attributes` option merges into constructor input, not the
child JSON, so the stated change rule misses the case it claims. The proxy must
override the constructor to capture `initialDatas`, and the compared objects
must be named.

## Majors

5. Container audit deferred, but the code already answers it: `wrapper.rs:137`
   drops non section children; `section.rs:65` and `group.rs:100` leave plugin
   children out of the sibling count, so column widths diverge;
   `section.rs:176` and `group.rs:119` write no ghost `<td>`. (both)
6. `Body` and `Wrapper` wrapper rows give no markup. (all three)
7. `rawElement` has no path to `is_raw_element` (`render.rs:181`, only
   `MjRaw`), which `column.rs:701,719` and `hero.rs:174` use. (both)
8. No source for `Props` and `Ctx` when an mjmx parent renders a plugin node:
   `render_children` passes no index or counts; `gutter` and `direction` live
   in the `Gutter` constructor argument; `ctx.parent` save and restore
   unstated. (both)
9. `dispatch_bare` split list deferred, but known now: text, image, button,
   divider, table, social, navbar, carousel write the parent cell; section,
   group, column have parent owned ghost cells. (both)
10. Sourcemap refusal unreachable: `sourcemap_refusal` has no registry input
    and the sourcemap path passes `registry: None`, so a plugin tag fails
    earlier as unknown. `mjmx dev` uses `render_with_sourcemap` for source
    lookup (`routes.rs:85`), so plugin documents lose it in `dev`. (both)
11. Synthesized `mj-raw` comment nodes and head nodes have no element for
    `$id`. (implementation readiness)
12. Allocator threading names one entry point; `render_impl`, three
    `render_document*` functions and five umbrella call sites build the
    context. `mjmx-codegen` has `mjmx-allocator` and `mjmx-parser` only as dev
    dependencies. (both)
13. Milestone order breaks the protocol: milestone 2's `render` needs `$id`
    (milestone 3) and `GlobalSnapshot`, `HeadOut` (milestone 6); goldens need a
    harness and either the `dependencies` merge or soft validation. (both)
14. Fragment diagnostics: no field or type for the host tag stack, no origin
    flag separating fragment nodes from `renderNode { id }` nodes, no handling
    of fragment parse errors, unclear which labels are relabeled. (implementation
    readiness)
15. Attribute split and `GlobalSnapshot` undesigned:
    `Semantic::resolved_attributes` folds `mj-all` in; `AttributesRegistry`
    fields are private with no whole map accessor. (codebase details)
16. Style string from `styles`: nil and empty omission, declaration order,
    whether the ghost `<td>` always has `class=""`. (codebase details)
17. LSP and CLI wiring: the LSP never renders and calls plain `lint`; `lsp`
    takes no arguments; flag placement against `RenderOptionArgs`; timeout
    unit and default. (codebase details)
18. "Host tag", "plugin tag", "plugin node" used without a definition. (style)

## Nits

- Fragment copy must use `alloc_str`; `alloc(String)` leaks the heap buffer.
- `breakpoint` duplicated in `render`; `renderNode.parent` is constant.
- EOF from `readSync` unhandled; direct `fs.writeSync(1)` by a plugin bypasses
  the redirect.
- `HostError.tag`: who fills it.
- Fractional `containerWidth` never reaches a `u32`.
- Plugin head tags hit the unknown `<mj-head>` child warning in
  `Semantic::build_with_fonts`.
- Flat `--config` beside mjml's dotted `--config.*`; state it is
  `mjmlConfigPath`.
- Docs stay stale from milestone 2 to 9.
- Wording: "read only on the host side", "which resolves", "its own", "ids are
  a per render table", "grow and die", "So changed means", "after all", "as
  above", "per element attribute split", `preprocessors: number`, "values from
  the reply", "byte identical" against what, "covers", "no subprocess there",
  round 1 item numbers need the review file path.

## Round 2 resolution

Status: resolved. Every proposed fix was accepted (auto accept) and applied in
round 3 of the design; no finding was contested or escalated. Declined nits:
fractional `containerWidth` (mjmx keeps a `u32`, as today), and the stale docs
window, which round 3 closes anyway by moving the reversal into milestone 2.

Main changes in round 3:

- Milestone 0, parent writes the cell: removes the bare render mode and the
  double cell in the fragment path (R2 blockers 2, 3; R1 blocker 1).
- `HostBridge` trait in codegen with a reentrant `node` callback (R2 blocker 1).
- One `renderMJML` flow: the host patches mjml-core's `renderMJML` and
  `processing` to send MJML text (R2 blocker 2).
- `vertical-align` removed from the column cell; full wrapper table read from
  the 5.4.0 renderers (R2 blocker 3, majors 5, 6).
- Proxies keep `initialDatas`; changes are detected on it (R2 blocker 4).
- Answers to every round 1 major: file table, `parse_with`, `classesDefault`,
  props mapping, linter, head style order, runtime start, mjml's working
  directory config rule, `HostHandle` mutex, timeout, preprocessing of
  partials, test plan, failure policy.

# Round 3

Target: `docs/design/mjml-plugin-host.md`, lines 67 to 577. Reviewers:
implementation readiness (completed, FAIL, 0 blockers, 11 majors), codebase
details (completed, FAIL, 2 blockers, 16 majors), style (completed, pass with
changes, 1 major, 13 nits).

Trend: blockers 5, then 4, then 2. Both round 3 blockers are a wrong fact and
an internal contradiction, not design gaps. The majors are now signatures,
file coverage and test detail.

## Blockers

1. **Wrong call sites.** (CD; lines 223 to 227) Of the five umbrella
   `Allocator::new()` sites, only `render_source` (`lib.rs:128`, codegen call at
   209) and `render_with_sourcemap` (`:427`, call at 432) render; `:562`
   `format`, `:602` `migrate_with_notes`, `:621` `lint` do not. The codegen
   doctest at `crates/mjmx-codegen/src/lib.rs:20` also breaks on the signature
   change.
2. **Who writes a plugin child's wrapper.** (CD; lines 92 to 105, 115 to 123,
   182 to 186) The Wrappers section and the container changes have the parent
   write it; the codegen interface has the host arm write it. Wrapper values
   exist only after the reply, so the parent cannot write first without
   buffering. Followed literally, both write: a double cell. Column's behaviour
   for a plugin child, which has no `Cell`, is unstated.

## Majors

3. Milestone 0 cell source: no dispatcher from `&Element` to `Cell`
   (`cell_for`), no fallback, `Cell` lacks a lifetime. (IR, CD)
4. Milestone 0 ignores Tier 1 and Tier 2 custom components:
   `render_custom_in_cell` writes its own `<td>` (double cell after the move;
   `custom_components.rs:66,113` assert it); Tier 2 children lose cells.
   (IR, CD)
5. "Byte identical" gate has no mechanism: `golden.rs` and `golden_v5.rs`
   compare semantically. Needs a byte snapshot before milestone 0. Leaf
   sourcemap ranges also move. (CD)
6. Milestone 1 container changes alter builtin behaviour (`mj-raw`, `mj-hero`
   under `mj-wrapper`; Tier 2 children counted in shares) while claiming
   goldens unmoved; scope them to plugin nodes. (CD)
7. `Gutter` reuse unclear (`Gutter<'a>` carries per child `index`, `total`);
   `Props` to `Column::new` versus `new_grouped`; `Group::new` takes
   `Option<&str>`; whether comments count in `ChildPos`. (IR, CD)
8. `containerWidth` precision: `container_width: u32` truncates; mjml passes
   fractional px (`321.9816px`). Accept the divergence or carry the exact
   value. (CD)
9. Process ownership: per message `RefCell` in the bridge versus a render long
   `Mutex` in `HostHandle`; which type implements `HostBridge`. (IR, CD)
10. `serde_json` as a normal codegen dependency links into wasm (it is only a
    dev dependency of `mjmx-wasm`); needs a feature gate or a measurement.
    (CD, IR nit)
11. Fragment spans overlap document spans; membership in `fragment_spans`
    cannot tell them apart. Offset fragment spans or tag by arena address.
    (IR, CD)
12. `classesDefault` for builtins needs a parent in `Semantic::attribute`,
    which has none; the builtin golden cannot pass as written. Snapshot key
    order from `HashMap`s. (IR, CD)
13. Head: `mj-image` also emits head CSS (`image.rs:70`, its `headStyle`);
    `ComponentCx::add_style` bucket placement; `headStyle` and
    `componentsHeadStyle` are not `HeadData` fields; `Semantic` has no mutable
    head; when `head` is sent (before `document.rs:219`); a function passed to
    `add('headStyle', ...)` cannot cross JSON. (IR, CD)
14. Public signatures: umbrella entry points taking a host, codegen
    `render_document*`, `HostHandle` API (enumerate tags, dependencies,
    ending set), `LintPlugins` field types and relation to `registered`,
    `format_with` (formatter's own `is_ending_tag` check at `lib.rs:127`), a
    preprocess callback in the transformer's `IncludeOptions`, which crates
    depend on the host crate. (IR, CD)
15. Config reach: the spawn passes only `projectDir`, so `--config <file>` and
    `--use-mjmlconfig-options` never reach the host; Rust cannot evaluate
    `.mjmlconfig.js` to decide "no packages, no host" or the `options`
    warning; precedence when both files exist; child working directory
    matters because `mjml-core` auto loads from `process.cwd()`. (IR, CD)
16. Files table missing: root and member `Cargo.toml`s, `body.rs`,
    `custom.rs`, codegen `lib.rs`, dev server `lib.rs`, LSP parse sites
    `analysis.rs:350,433`, transformer API, `custom_components.rs`, a hashing
    crate for the script name. (IR, CD)
17. Milestone 5 maps to no section; snapshot accessors, plugin head names for
    `build_with_fonts`, and the `head` write path have no milestone. (CD)
18. Tests: corpus test runs under `cargo test --workspace` and fails when Node
    exists but fixtures are not installed; no fixture generator; fidelity
    fixtures need named packages and a layout; missing edge cases (head write
    key, sourcemap refusal, linter negatives, fragment relabel, bad ids,
    version rejection, runtime lookup, options warning, no host start,
    restart). (IR, CD)
19. "documented" points to no document (lines 434, 472, 480). (ST)

## Nits

`$id` in milestone 2 before `host_nodes`; media query brace conversion and
first wins versus overwrite; spans for errors with an empty `host_stack`;
`ParseOptions` lifetime; `hello` naming a builtin tag; temp script write race
and child cwd; reversal sections unnamed; `Makefile` recipe and gitignore for
`fixtures/plugins/node_modules`; comments when `keep_comments` is off; style
wording (terms for cell and wrapper, "whole", "nil", "There is one flow",
"shows up as", deadlock heading scope, redundant comment, sentence split, "the
one mjml uses", "head reply writes", bold run in, "green", "honoured", milestone
capitalization).

## Round 3 resolution

Status: resolved. All 20 proposed fixes accepted (auto accept) and applied as
round 4 of the design; nothing contested or escalated.

- Blockers: arena threading names only the two rendering umbrella paths; a
  plugin child's parent writes only child independent markup and the host arm
  writes the rest of the wrapper.
- Milestone 0: `cell_for`, `Cell<'a>`, Tier 1 cells via `custom_cell`, Tier 2
  unchanged, a byte snapshot commit (HTML and source maps) as the gate.
- `plugins` cargo feature keeps `serde_json` and the host arm out of wasm.
- `base_offset` makes fragment spans disjoint; `container_width_exact` carries
  mjml's fractional width; `SectionGutter`; comment counting in `ChildPos`.
- `classesDefault` for builtins split out as a separate gap; plugin nodes get
  it through `mj_class_stack`.
- Head: `mj-image` joins the move; `HeadOverrides`; `head` sent before the
  breakpoint is set; host evaluates `headStyle` functions.
- Full public signatures, `HostHandle` and `HostSession` ownership,
  `LintPlugins` replacing `registered`, transformer preprocess callback, config
  passed to the host, `docs/plugins.md`, complete file table, executable test
  plan, milestone 5 content.

# Round 4

Target: `docs/design/mjml-plugin-host.md`, lines 72 to 731. Reviewers:
implementation readiness (completed, FAIL, 2 blockers, 9 majors, 9 nits),
codebase details (completed, FAIL, 2 blockers, 14 majors, 8 nits), style
(completed, no blockers, 3 majors, 20 nits).

Trend: blockers 5, 4, 2, 2. Both reviewers found the same two blockers this
round, independently. Each round closes the previous findings and opens a new
layer one level more concrete (round 1 mechanisms, round 2 interfaces, round 3
signatures, round 4 crate graph, feature gates and struct derives). The plan is
now 731 lines across ten milestones and about thirty files.

## Blockers

1. **Crate graph contradicts the signatures.** (both; lines 268 to 286, 533 to
   538, 599 to 603, 625) The umbrella "depends only on codegen's feature" yet
   takes `&HostSession` and calls `HostSession::preprocess`, both in
   `mjmx-plugin-host`; `HostBridge` has no `preprocess` and no way to list
   `hello` tags, which the umbrella needs for `extra_ending` and `LintPlugins`.
   Either the umbrella depends on the host crate behind the feature, or
   `HostBridge` gains `preprocess` and `info`.
2. **Milestone 1 uses feature gated types.** (both; lines 176 to 179, 192, 213,
   252, 513, 695 to 698) `ChildPos`, `ParentKind` and `head_styles: IndexMap`
   are used by builtins on the default path in milestone 1, but the plan puts
   them behind `plugins`, and `indexmap` and `serde` are feature only (codegen
   has neither today). Making them unconditional reaches wasm, against the
   "artifact unchanged" claim.

## Majors

3. Milestone 0 drops the cell for leaves outside column and hero: a builtin or
   Tier 1 leaf under a Tier 2 container (`ComponentCx::render_children`) or
   under `mj-body`; napi and wasm callback components share the path. No
   existing test covers it, so the byte snapshot will not catch it. (both)
4. Tracing the moved `<td>`: wrapping `render_element` in another `traced`
   double records the element and changes `.map.json`; needs a named
   `pub(crate)` helper that writes the cell inside the existing `traced`.
   (both)
5. Allocator path: `render_source` and `render_with_sourcemap` call exactly the
   `render_document*` functions the plan says stay unchanged. (CD)
6. `ChildPos` has no route into the host arm: `render_element` and `dispatch`
   take no position. (IR)
7. `HeadOverrides`: `title` (`document.rs:229`), `preview` (`body.rs:47`) and
   `breakpoint` (`ctx.breakpoint`, used by `navbar.rs:57`, `image.rs`) are read
   outside `head.rs`; parsing and shapes for each key, precedence against
   `<mj-breakpoint>`, `<mj-title>`, `<mj-font>`; whether `head` is sent with no
   plugin head nodes; no test for an accepted key. (both)
8. `HeadOut` merged at reply time breaks mjml order for nesting: a builtin
   rendered through `renderNode` inside a plugin registers its head style
   before the plugin's own, which mjml registers at construction. (IR)
9. Sourcemap with a host has no entry point or signature; `HostBridge` cannot
   report loaded preprocessors. (both)
10. Undefined types and broken derives: `RenderedDocument`, `HostConfig`,
    return types of the umbrella functions; `format_with` against a formatter
    that takes `&Document` and a `FormatOptions` used in CLI, LSP, napi, wasm;
    `IncludeOptions` derives `Debug, Clone, Default` and cannot hold
    `&dyn Fn`, and has no ending tag field; `serde` and indexmap's `serde`
    feature missing; `HostReply` has no `Deserialize`. (both)
11. `renderNode { id }` in milestone 3 needs `&'a str` for `Gutter` and
    `Group::new` before the arena reaches `RenderContext` in milestone 4;
    `ctx.gutter` is not a field. (CD)
12. Media query overwrite against first wins `add_media_query`. (both)
13. Linter: the walker passes only `parent: Option<MjmlTag>`, so a plugin
    parent's tag is not available; severity of type errors (no builtin value
    check exists, the linter never sees `validation_level`); attributes outside
    `allowed`; plugin parents without `dependencies`; which set the
    `<mj-attributes>` row check uses. (both)
14. Byte snapshot harness: custom components live in another test crate;
    fixture enumeration; fixtures `render_with_sourcemap` refuses; regeneration.
    (both)
15. `make wasm` does not check size; no baseline. (both)
16. "No config, byte identical to a build without the feature" is untestable in
    one binary, and workspace feature unification turns `plugins` on for every
    test under `cargo test --workspace`, so the feature off path loses
    coverage. (CD)
17. Style: "the rest of the row above" ambiguous; float format equivalence
    unbounded; `custom_components.rs` "aims for none" against "unchanged".
    (ST)

## Nits

Off by one line references (`analysis.rs` 351, 434; `document.rs:220`;
`section.rs` class at 195, 232; `group.rs:101`); unlisted `container_width`
writers; workspace members already cover the crate; `Cell` module; comment
counting differs from today's `Gutter.total`; `type="css"` and `type="html"`
includes are not preprocessed; partial spans against the fragment test;
`preflight` should depend on `plugin-fixtures`; owned strings to arena;
`RenderContext::new` is public; `hello` tags missing from the linter set from
milestone 2 to 7; V5 rounding in the group width; host respawn inside
`session()`; style wording (20 items).

# Milestone 0 plan, round 1

Target: `docs/design/mjml-plugin-host-m0.md`, the first per milestone plan
(chosen after round 4 in place of growing the architecture doc). Reviewers:
implementation readiness (FAIL, 2 blockers, 4 majors, 4 nits), codebase
details (FAIL, 2 blockers, 5 majors, 4 nits), style (no blockers, 5 majors,
9 nits). Both technical reviewers verified the core premise in all ten leaves.

Blockers: `make preflight` fails on dead code (`render_bare`,
`writes_parent_cell`, `CellMode::Skip` have no non test caller; clippy runs with
`-D warnings`); the main test cannot run (column output does not start with
`<td`, a reused context changes carousel and navbar ids, column narrows the
width).

Majors: four leaves share the cell's `</td>` with inner closing markup
(`image.rs:133`, `button.rs:170`, `table.rs:113`, `accordion.rs:136`); second
cases tested attributes that do not touch the cell; the one shot test could not
fail; no test harness; architecture doc sections still describe the rejected
approach; goal wider than the tests; byte identity basis unstated; an unchecked
premise listed as fact; wasm size claim unmeasured.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2 of
the plan: `cfg_attr(not(test), expect(dead_code))` on the three items; a
`render_both` helper rendering the leaf alone in two fresh contexts; split
literals listed; cell attribute cases; real one shot and edge case tests; a
step 5 for the architecture doc; narrowed goal; byte identity grounded in the
guards and the source map offset tests; verified line table; wasm size
recorded in step 4.

# Milestone 0 plan, round 2

Reviewers: implementation readiness (FAIL, 1 blocker, 4 majors, 5 nits),
codebase details (FAIL, 2 blockers, 3 majors, 5 nits). Both verified every line
in the leaf table and that the end state compiles and passes clippy.

Blockers: steps 1 and 2 failed their own clippy gate (dead `take_cell_mode`,
unread `cell_mode`, `Skip` unconstructed in the test build before step 3); no
check proved byte identity (`sourcemap.rs` compares two renders of one build,
goldens are semantic). Majors: step 5 architecture doc edits ambiguous and
partly destructive; wasm size step misplaced with no file or criterion; the
"not a leaf" test had no fixture or observable assertion; milestone 1 lost its
byte gate. Context note from both: CLAUDE.md calls the V4 goldens a byte
identical gate, but `golden.rs` compares semantically.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 3: one
code checkpoint; a byte check rendering every fixture at V4 and V5 before and
after with `diff -r`; exact in place architecture doc edits, with milestone 1
reusing the byte check; wasm size of `pkg/web/mjmx_wasm_bg.wasm` before and
after, 1,024 byte stop threshold; `Frame` test container with observable
assertions; helper API details, per leaf sources, all four literal splits.

# Milestone 1 plan, round 1

Target: `docs/design/mjml-plugin-host-m1.md`. Milestone 1 was rescoped to one
standalone fix after a real divergence was found and confirmed against
`mjml@4.18.0` and `mjml@5.4.0`: mjml emits `componentHeadStyle` (carousel)
before `headStyle` (navbar, accordion, image); mjmx interleaved them. The rest
of the old milestone 1 moved to milestone 2 to avoid dead code.

Reviewers: implementation readiness (1 blocker, 4 majors, 8 nits), codebase
details (1 blocker, 3 majors, 6 nits). Both confirmed the code claims and that
the regression test fails on `main`.

Blocker: a golden from real mjml cannot match mjmx without editing, because
mjml stamps carousels with a random token; existing carousel goldens were hand
pinned. Majors: no render command for the aliased bench packages and async
mjml 5; fixture source unspecified; two carousel test underspecified; byte
baseline step easy to miss; architecture doc edits vague, with a contradiction
over where milestone 2 merges plugin `headStyle`.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2.
`Math.random = () => 0` in the render script yields `0000000000000000`, mjmx's
first carousel id (verified against `mjml@5.4.0`), so goldens are used unedited;
exact node commands; exact fixture; specified two carousel test; byte baseline
as step 0; explicit architecture doc edits; nits applied (no dedup in the new
list, `pub(crate)` accessor, compat noted, single commit for test and fix).

# Milestone 2 plan, round 1

Target: `docs/design/mjml-plugin-host-m2.md`, the first milestone where a
plugin runs (`mjml-msobutton`, a leaf). Its central change from the
architecture doc: build on the existing Tier 1 custom component ABI
(`ComponentLookup`, `CustomComponent`, `ComponentCx`) instead of a codegen
`HostBridge` with a `plugins` feature, which also removes round 4's crate graph
and feature gating blockers.

Reviewers: implementation readiness (0 blockers, 8 majors, 9 nits), codebase
details (1 blocker, 12 majors, 10 nits).

Blocker: the plan said the umbrella threads `&dyn ComponentLookup` to the
linter; it threads `Option<&dyn ComponentLookup>` and the linter sees only a
name set. Majors: `default_attribute` lifetime; `Parser` change unspecified;
host handle shape (`Arc` against `Mutex`, child ownership, manual `Debug`);
protocol tests could not reach a private `Session`; environment variable races
in tests; test plugins undefined; head kind tags undefined; content for non
ending plugins; failure handling (dead session, `hello` timeout, exit status,
missing config); discovery before `--watch` and the Node requirement regression;
byte check before the CLI change; missing tests across parser, umbrella, cell
defaults, host paths and CLI; fractional `containerWidth` unstated.

Escalated and confirmed: mjml's `rawAttrs` omits `mj-class`
(`mjml-core@5.4.0` `lib/index.js:735`), so the plan was right.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2.
`render_custom_in_cell` takes `&'a dyn CustomComponent`; `Parser::with_extra_ending`;
`Arc<Mutex<Session>>` with the session owning the child; protocol unit tests via
`Session::from_parts`; `HostConfig.runtime`; `_host` test plugins; head tags
stay unknown; content trimmed and only for ending tags (`mjml-parser-xml@5.4.0`
`lib/index.js:322`); dead session after timeout; `ConfigNotFound`;
`--no-plugins`; discovery before `--watch`; byte check after the CLI step;
full test list; fractional width documented as a limit.

# Milestone 3 plan, round 1

Target: `docs/design/mjml-plugin-host-m3.md` (plugin containers render builtin
children through `renderNode`; target `mjml-marketo`). Reviewers:
implementation readiness (0 blockers, 8 majors, 9 nits), codebase details (1
blocker, 10 majors, 8 nits). Both confirmed the borrow structure compiles and the
mjml facts about `context.components`.

Blocker: `renderNode` carried the node id in the message `id` key. Majors:
`child_nodes` depth, order and comment/text content; the error path (flattened
diagnostics, unrestored state); `writes_parent_cell` live for plugins; parent
flag leaking through Tier 2 containers and silent behaviour change under layout
parents; which tags get proxies; double head style registration by proxies;
columns directly under a plugin; fixture reinstall on existing checkouts; an
existing test contradicting the milestone; unreachable test oracles; unrecorded
architecture doc decisions.

Escalated and confirmed: the mjml-marketo facts (read from the 1.0.12 package:
`main` exports both classes; `marketoContainer.js:55`, `marketoModule.js:58` call
`renderChildren()` with no arguments).

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2:
`node` field; pre order full subtree with mjml's comment and text content;
first nested `Diagnostic` returned; `ParentKind { Body, Cell, Layout }` with
milestone 5 errors for layout parents and columns under plugins; `init {
builtins }`; proxies clear head styles; lock aware fixture install; container
test rewritten; codegen tests in `render.rs`; architecture doc decisions in step
4.

# Milestone 4 plan, round 1

Target: `docs/design/mjml-plugin-host-m4.md` (`renderMJML` fragments; targets
`mjml-qr-code`, `mjml-chartjs`, `mjml-chart`, `mjml-signoff`). Reviewers: two
implementation readiness instances (0 blockers, 7 majors, 9 nits). Both
confirmed the arena lifetime, the borrow structure across the round trip, the
fragment cascade through the document head, and the no wrapper rule.

Majors: `context.processing` arity and missing width; fragment comments follow
mjml's parser default, not the document's `keepComments`; no recursion bound;
divergences from mjml (unknown and unclosed tags, `options`) not recorded;
errors naming the outer plugin for a host rendered child; diagnostics contract
(which parse error, label, help, width failure); missing tests (nested throw,
container in a fragment, bad width, `Mjml` error reply). Nits: `lib.rs` init
closure, other `render_document*` callers, nested includes, `jsonToXML`
attributes and escaping, patch site, ABI docs, class defaults in the signoff
fixture, head style order in goldens, target packages unverified until install.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2:
`processing(node, ctx)` with the width; comments forced on inside fragments;
`MAX_FRAGMENT_DEPTH = 32`; a deliberate divergences list; the caller's
`tagName` sent and used in the prefix; relabel contract stated; four tests
added plus the recursion test; includes dropped at any depth by a `dispatch`
arm; patch on each copy's `Component.prototype`; ABI docs; signoff class row
attributes only; a golden failing only on head order moves its package to
milestone 6; call sites rechecked in step 3.

# Milestone 5a plan, round 1

Target: `docs/design/mjml-plugin-host-m5a.md` (fragment root columns, columns
under plugin containers, `mjml-bullet-list`, `mjml-django-extensions`,
`mjml-cm`). Reviewers: implementation readiness and codebase details (1
blocker, 8 important, 10 minor). Both confirmed the NaN analysis of a column
without props and the content bug.

Blocker: step 1 changed `render_node`'s signature before its caller and tests.
Important: host tests relying on refusals; the failing content test in a step
that cannot fix it; a section gutter does reach a column under a plugin;
`nonRawSiblings` edge values; an untriggerable test; one shot state ordering;
inline versus cascaded `width`; unowned milestone 5 items and a scope check
(no corpus package puts a column directly under a plugin container). Minor:
`"true"`/`"false"` boolean conversion, the padding path, the fragment root group
reason, compile details, a shared content helper, how `_host` goldens join the
corpus, group share precision, docs, unexercised package parts, `parseInt`
drift.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2:
columns and groups directly under a plugin container move to 5b with full
`ChildPos` props, which removes the `render_node` and protocol changes (and
with them the blocker and findings on `nonRawSiblings`, the untriggerable test
and one shot state); the fragment root column renders through a helper with no
context state, reading the cascaded `width`; the bugs (content and booleans,
both fixed in step 1 with failing host tests first); gutter and `NaNpx` gaps
recorded; 5b's list stated; `_host` goldens iteration spelled out; docs and
messages listed; `django-blocktrans` added, `django-extends` skipped with its
reason.

# Milestone 5b plan, round 1

Target: `docs/design/mjml-plugin-host-m5b.md` (plugins under layout
containers, columns under plugin containers, `mjml-mailchimp`). Reviewers: two
implementation readiness instances (3 blockers, 6 important, 8 minor). Both
confirmed the reading of mjml's section, group and wrapper renderers, the
props shape, and that counting only plugin children keeps builtin output.

Blockers: the wrapper cell needs the wrapper's own width, which the plugin
never received; `child_pos` set around the dispatch would reach plugins
rendered inside the plugin's callbacks; the gutter refusal lived in the host,
which never sees the gutter. Important: the group's `getElementWidth` branches
and inputs; the `mobileWidth` merge owner; the exact counting predicate,
comment indexes and the wrapper count; native `cell_from_parent` components
and their existing test; `_host` goldens that only produce empty cells;
missing error path tests. Minor: wording on counts, building columns directly,
the section and group branch, wire shape and derives, tests and messages step
4 touches, existing gaps, mailchimp's nested mjml 4, `mc:` attributes.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2:
`Layout::Group { width, siblings }` and `Layout::Wrapper { width }`; `child_pos`
taken once in `ComponentCx::new`; the gutter refused in codegen; a port of
`getElementWidth` in the host; the host merges `mobileWidth`; the predicate
stated, the wrapper count added, the comment index gap recorded; native
components write their own cell through `child_pos()`, with tests;
`_host/layout` exercises every cell branch, props and the missing props
diagnostic; the remaining items written into the plan.

# Milestone 6 plan, round 1

Target: `docs/design/mjml-plugin-host-m6.md` (head plugins, the `mj-class`
map, plugin media queries; `@ividence/mjml`, `mjml-bar-chart`,
`mjml-image-hover`). Reviewers: implementation readiness and codebase details
(1 blocker, 8 important, 12 minor). Both confirmed where the head pass fits in
`render_impl`, that the parser needs only `ending_tags`, and the account of
mjml's head processing.

Blocker: the head hook's signature had no breakpoint for the request it
sends. Important: head nodes would get the body cascade mjml never applies in
the head; plugin media query order; the class map's order and source; the
media query wire format; tests and fixtures the plan breaks or misnamed; the
head error path; head node ids; direct versus nested head tags and strict
mode. Minor: the ividence store rule, head `render()` output, class map edge
cases, existing media query gaps, the unreachable gutter padding, architecture
doc departures, unknown head tags, head timing, class map cost and exports,
payload scope, a name clash, module state across documents.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2:
`run_head_plugins(nodes, &PluginGlobals { breakpoint, classes })` returning
`HeadPluginError { index, diagnostic }`; a head serializer with inline
attributes only and id `-1`; sorted class map with its gaps recorded; media
queries sent as strings, empty specs refused, order and dedupe gaps recorded;
the broken tests named and replaced; head errors labelled on the failing
element; direct children only in codegen and the linter, with a strict test;
head `add` and `render()` output refused; the architecture doc departures
listed.

# Milestone 7 plan, round 1

Target: `docs/design/mjml-plugin-host-m7.md` (preprocessors;
`@checkthiscloud/mjml-i18n`). Reviewers: implementation readiness and mjml
fidelity (3 blockers, 7 important, 7 minor). Both confirmed the config rules
(preprocessors only with `mjmlConfigPath`, `.mjmlconfig.js` required), that
partials get them, and that the root fits before `parse_with`.

Blockers: a loader wrapper would also preprocess `css` and `html` includes; a
throw in a partial would be a soft warning under the V5 sandbox; the CLI line
note relied on code that does not exist. Important: host.mjs never learned
whether preprocessors run; the CLI could not tell discovery from `--config`;
error fixtures would break the golden harnesses; the partial test used a CLI
only option; host errors and state; missing error tests; `<i18n>` placement.
Minor: `if`/`for` support, feature gate, partial wrapping, state across
renders, unpreprocessed `<i18n>` in CLI tests, wording, phasing.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2: the
hook lives in `IncludeOptions` for mjml partials only, with a hard error path;
no CLI line printing (offsets documented); an argv options slot carries
`runPreprocessors`, which gates the function check and the note; `plugin_config`
reports discovery; error cases carry no `input.mjml`; harnesses render with
`filePath` and includes on so a partial gets a real mjml golden; a new
`InvalidPreprocessors` error and fixed message texts; the missing tests;
`<i18n>` directly under `<mjml>`; `if`/`for` in the fixture; a `plugins`
feature on the umbrella; the remaining minors written in.

# Milestone 8a plan, round 1

Target: `docs/design/mjml-plugin-host-m8a.md` (plugins in `--watch`,
`--allow-http-includes`, `lint`, `fmt`). Reviewers: implementation readiness
and codebase details (1 blocker, 11 important, 3 minor). Both confirmed the fmt
bug, the building blocks, and that clap flattening works.

Blocker: the watch test's temp copy could not start a host, since the host
resolves packages from the config's directory. Important: an existing test
would hang; a formatter list separate from the parser's could drop content;
`FormatOptions` callers; two hosts in watch mode; the watch path filter;
host lifecycle cases; a racy, leaky watch test; lint and fmt failure policy and
preprocessing; signatures; `--allow-http-includes` gaps and no build gate;
missing fixtures. Minor: field naming, the failing test's step, wording and the
unassigned strict lint check.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2: the
watch copy lives in a gitignored `fixtures/plugins/_watch-*` directory with a
Drop guard, stderr line sync and an atomic config swap; the old refusal test is
deleted; `format_with(document, options, ending)` with one list for parse and
format; watch owns its host, classifies `Change { None, Input, Config }`, and
restarts a dead host; one failure policy; `quiet` for fmt; pinned signatures;
a stdin error and wrapper for HTTP includes plus Makefile feature runs; a
`preprocess-tag` fixture; strict corpus goldens in 8a.

# Milestone 8b plan, round 1

Target: `docs/design/mjml-plugin-host-m8b.md` (plugins in `mjmx dev` and
`mjmx lsp`). Reviewers: two implementation readiness instances (0 blockers, 7
important, 12 minor). Both confirmed `HostHandle` is `Send + Sync`, no crate
cycle, wasm untouched, and a fixed lock order.

Important: the slot copied from watch never started a host on its first
`IfNeeded`; `/preview` retried failed starts on every load with no message to
show; the dead host test killed nothing; the restart test could not see a
replacement; the dev server's Node tests were not forced; `PluginTags` as a
`ComponentLookup` had no consumer; error formats and signatures were open.
Minor: missing config policy in dev, poisoning and panics, LSP host config,
logging during `initialize` and guards across `.await`, an unobservable symbols
test, fixture contents, the `/whence` rule, LSP stdio test details, Files
omissions, restart timing, size notes, small hardening.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2:
`State { NotStarted, Absent, Running, Failed(String) }` and `Restart { IfNeeded,
Now, Never }`; `/preview` uses `Never`; `_host/exit` makes a host die;
replacement observed through `_host/head`'s module state; `plugin-test` covers
the dev server and the LSP; `PluginTags` is plain fields with helpers; error
text, signatures, fingerprints and the remaining minors written into the plan.

# Milestone 9 plan, round 1

Target: `docs/design/mjml-plugin-host-m9.md` (Bun and Deno). Reviewers:
implementation readiness and zoom out (0 blockers, 8 important, 6 minor).

Important: a clap `env` default cannot parse `MJMX_JS_RUNTIME`, a path; no rule
when the flag and the env path disagree; the CLI and the LSP read the env
separately; an exact stem match drops Bun's `--no-install` for `bun-canary` or a
symlink; Deno may fetch through a `deno.json` (a probe confirmed it does);
keeping the runtime tests out of `preflight` conflicts with the project rules;
the shared error text named a CLI flag; the LSP runtime option was
underspecified. Minor: `bunfig.toml` and `.env`, versions, test gating and one
function per runtime, stack format independent assertions, stale Node only
docs, derives and `.cmd` shims, a wasm check that cannot trip.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2: an
`Option<JsRuntime>` flag and one `resolve_runtime` in the host crate with a
written disagreement rule; `detect` canonicalizes and matches stem prefixes;
Deno runs `eval --no-config --no-npm --no-remote`, with a regression test;
`plugin-runtimes` joins `preflight` as a hard requirement with install hints;
neutral error text with per front end hints; the LSP option cut (the env var
covers it); minors written into the plan.

# Explicit config plan, round 1

Target: `docs/design/mjml-plugin-host-explicit-config.md` (lint, fmt and dev
load plugins only with `--config`). Reviewer: one implementation readiness
instance (1 blocker, 4 important, 4 minor).

Blocker: the test directory had only a `.mjmlconfig.js`, which is never
discovered. Important: when the note fires for a `.mjmlconfig.js`; a note on
`fmt` breaks its quiet design; where the note prints and how to unit test it;
the `--no-plugins` help. Minor: no existing test moves, unit test call sites,
a name too close to `Discovered`, incomplete docs list.

## Resolution

Status: resolved, all fixes accepted (auto accept) and applied as round 2:
tests in `_host/fragment`; a directory taking `config_in` returning `Load`,
`Ignored` or `None`; the note on lint and dev only, never for a
`.mjmlconfig.js`; `ConfigLookup` naming; both help texts and the full docs
list.
