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
