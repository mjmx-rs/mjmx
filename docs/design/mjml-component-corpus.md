# mjml component corpus

Survey of published third party mjml components, taken 2026-11-20, to decide
whether mjmx can run existing mjml components (`.mjmlconfig` packages) in a
user installed JS runtime. Research only; no design is settled yet.

## Context

`custom-components.md` records `.mjmlconfig` packages as won't port. The idea
under study reverses that: the Rust CLI spawns the user's Node, Bun or Deno as a
sidecar, the sidecar loads the plugin packages, and mjmx calls it over stdio for
each custom tag. Plugins written against mjml's `BodyComponent` should run
unmodified. This file records what real packages need from such a host.

## Method

1. npm registry search (`keywords:mjml`, `mjml-core`, `mj-`, `mjml custom`,
   `mjml plugin`, `BodyComponent`, `registerComponent mjml`), names containing
   `mj` kept: 543 candidates.
2. Kept packages whose latest manifest depends on `mjml-core` or
   `mjml-validator`. Dropped mjml's own packages, forks of mjml, editors and
   build plugins, and mjml 3 era packages (React based component API, dead).
3. `npm pack` each survivor, static grep of the published source for the
   mjml-core surface it touches. Nothing was executed.

Scale: `mjml` gets 11,743,555 downloads a month. The 14 component packages below
total about 31k, roughly 0.3%. mjml-bullet-list is two thirds of that.

## Corpus

| package | monthly downloads | needs from the host |
| --- | --- | --- |
| mjml-bullet-list | 21,204 | `renderMJML` building an `<mj-column>`; `renderChildren` with `rawXML: true`; `dependencies` adding `mj-list` under `mj-column` |
| mjml-chart | 5,950 | `renderMJML(<mj-image>)`, validator `dependencies` |
| mjml-msobutton | 1,569 | leaf; `mjml-core/lib/helpers/widthParser` |
| mjml-chartjs | 779 | `renderMJML(<mj-image>)`, `registerDependencies` |
| mjml-mailchimp | 376 | subclasses `mjml-section` and `mjml-text`; `getChildContext`; child renderer calls `component.constructor.isRawElement()`, `component.getAttribute`, `component.htmlAttributes({ style: 'tdOutlook' })` (needs mj-column's real `getStyles`); `suffixCssClasses`, `conditionalTag` |
| mjml-qr-code | 345 | `renderMJML(<mj-image>)` |
| mjml-signoff | 98 | `renderMJML(<mj-section>)` |
| mjml-marketo | 62 | `renderChildren()` |
| mjml-cm | 48 | subclasses `mjml-text`; `renderChildren`; head styles |
| mjml-bar-chart | 35 | reads `this.context.globalData.classes` (the `mj-class` map); own `jsonToXML` |
| mjml-django-extensions | 24 | `renderChildren`; `renderMJML(<mj-button>)` with template tags in content |
| mjml-svelte | 17 | subclasses `mjml-table`; containers; `dependencies` adding a child to `mj-hero` |
| mjml-image-hover | 14 | `headStyle`; `widthParser`; `msoConditionalTag` |
| @ividence/mjml | 13 | `HeadComponent.handler` writing a module level store that body components read later; `headStyle(breakpoint)`; `renderChildren` |

Not components, recorded because they showed up:

- `@checkthiscloud/mjml-i18n` (484/month): an mjml `preprocessors` entry
  (source string in, source string out) plus an empty `HeadComponent`.
- mjml-dynamic (883), mjml-handlebars (763): wrappers around `mjml2html`. A drop
  in `mjml2html` package would cover them; no component host needed.

`mjml2html` and `registerComponent` hits in mjml-chartjs and mjml-qr-code are in
their gulpfiles only, not runtime code.

## Findings

1. `renderMJML` is the common case: 6 packages, about 95% of component
   downloads. The host must call back into mjmx mid request, so the protocol is
   bidirectional from the first version. A leaf only first cut serves almost
   nobody.
2. Every package already depends on real `mjml-core`, most on `mjml-validator`.
   The host should load that real `mjml-core` and override only the rendering
   seams (`context`, `renderMJML`, `renderChildren`, child construction) rather
   than reimplement it. Helpers, `getStyles`, `htmlAttributes` and subclassed
   builtin components then run as mjml's own code. A clean room copy cannot
   serve mjml-mailchimp, which reads mj-column's style map through
   `htmlAttributes`.
3. Children reach components as mjml component instances, not strings. Each
   child needs to be an instance of its real class whose `render()` calls back
   into mjmx.
4. Validator `dependencies` extend builtin parents (`mj-column` gains `mj-list`,
   `mj-hero` gains `mjsv-table`). The linter must merge them, or strict
   validation rejects valid documents.
5. Head surface: `headStyle`, `addHeadStyle`, a read only `globalData`, and head
   handlers run before the body in the same process (ividence relies on module
   state).
6. No package overrides a builtin tag name. That case can be left out.
7. Preprocessors are trivial in a sidecar and the i18n package is the third most
   downloaded entry. Their won't port status is worth reopening.

## Blind spots

- npm only. Private, in house components are invisible and likely the larger
  population.
- Static reading, no execution.
- Most packages target `mjml-core` ^4 while mjmx defaults to 5.4.0, so mixed
  versions are the normal case.

## Next

Design doc for the sidecar: protocol, the real mjml-core override layer, the
corpus as a golden gate against real mjml output, and the reversal of the won't
port notes in `custom-components.md` and `CLAUDE.md`. Plan review before code.
