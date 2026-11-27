//! Native custom components — mjmx's Tier 1 extension point.
//!
//! mjml lets a document use third-party components loaded from `.mjmlconfig` as JS
//! modules extending `mjml-core`'s base classes. mjmx cannot run those (no JS runtime,
//! and it is a clean-room compiler, not a `mjml-core` reimplementation). This module is
//! the honest alternative: a small, versioned contract mjmx owns, so a host can register
//! its own renderer for a tag and have it participate in the normal render — attribute
//! cascade, head contributions, and the strict "registered → renders, else the clean
//! unknown-component error" rule.
//!
//! Scope is **Tier 1 (leaf / ending tags)**: a component receives its resolved
//! attributes and its inner source text and returns an HTML fragment. It does not recurse
//! into mjmx's dispatch and does not drive the responsive column / ghost-table layout
//! machinery — that is Tier 2, deliberately deferred (see `docs/design/custom-components.md`).
//!
//! The mjml plugin host (`mjmx-plugin-host`) uses three more hooks to run real mjml
//! components: [`ComponentCx::child_nodes`], [`ComponentCx::render_node`] and
//! [`ComponentCx::render_mjml`]. A native component needs none of them.
//!
//! The ABI is [`ComponentCx`]: the entire surface a component author sees. It is versioned
//! by the crate's semver — there is no embedded ABI-version integer.

use std::collections::BTreeMap;

use mjmx_ast::{Element, Node};
use mjmx_diagnostics::{Diagnostic, LabeledSpan};
use mjmx_semantic::{ClassMap, SplitAttrs};
use mjmx_span::{GetSpan, Span};
use mjmx_syntax::MjmlTag;

use crate::context::{ParentKind, RenderContext};

/// The node id of a comment child, which the host renders itself and never asks for.
const COMMENT_NODE: i64 = -1;
/// The node id of a head plugin node, which the host never asks for back.
#[cfg(any(test, feature = "plugins"))]
const HEAD_NODE: i64 = -1;
/// How deep `renderMJML` fragments may nest, so a plugin returning its own tag stops
/// with a diagnostic instead of overflowing the stack.
const MAX_FRAGMENT_DEPTH: u32 = 32;

/// A host-supplied renderer for a single MJML tag.
///
/// Register implementors on a [`ComponentRegistry`] and pass it to
/// [`render_with_components`](../mjmx/fn.render_with_components.html). When codegen reaches
/// a tag the parser did not recognize, it consults the registry: a match renders through
/// [`render`](CustomComponent::render); no match is the usual "not a recognized MJML
/// component" error.
pub trait CustomComponent {
    /// The tag this component renders, without the angle brackets (e.g. `"mj-badge"`).
    fn tag(&self) -> &str;

    /// Render this component into the output, via the [`ComponentCx`] ABI.
    ///
    /// # Errors
    ///
    /// Return a [`Diagnostic`] to abort the render with a span-labelled message, exactly
    /// as a built-in component does.
    fn render(&self, cx: &mut ComponentCx<'_, '_>) -> Result<(), Diagnostic>;

    /// Whether this is a **Tier 2 container** (holds MJML children it lays out itself)
    /// rather than a **Tier 1 leaf** (returns cell content).
    ///
    /// The default is `false` — a leaf, which mjmx wraps in the standard `<td>` cell (see
    /// [`render`](Self::render)'s cell contract). A container returns `true`: mjmx emits
    /// **no** wrapping cell, and the component drives its own markup, calling
    /// [`ComponentCx::render_children`] to render its MJML children (e.g. `mj-column`s)
    /// through mjmx's normal dispatch. It owns the layout — mjmx does not supply the
    /// section ghost-table / column-share machinery.
    fn is_container(&self) -> bool {
        false
    }

    /// The component's own default for attribute `name`, mjml's `defaultAttributes`.
    ///
    /// mjml's column builds a child's cell from `child.getAttribute`, which includes the
    /// child's defaults, so mjmx uses this for the cell's `align`, `css-class`,
    /// `container-background-color` and `padding` family. `None` by default.
    fn default_attribute(&self, name: &str) -> Option<&str> {
        let _ = name;
        None
    }

    /// Whether the parent decides the cell, as for mjml components: a cell under
    /// `mj-column` and `mj-hero`, none under `mj-body` or a plugin. `false` keeps the
    /// [`is_container`](Self::is_container) rule.
    fn cell_from_parent(&self) -> bool {
        false
    }
}

/// The layout parent of a component, and what its cell needs from the parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Under `mj-section`: the cell comes from the component alone.
    Section,
    /// Under `mj-group`: the group's own width and its non raw child count, mjml's
    /// inputs to `getElementWidth`.
    Group {
        /// The group's `containerWidth`, in pixels.
        width: u32,
        /// The group's `nonRawSiblings`.
        siblings: u32,
    },
    /// Under `mj-wrapper`: the wrapper's own width, written into the cell.
    Wrapper {
        /// The wrapper's `containerWidth`, in pixels.
        width: u32,
    },
}

/// mjml's `renderChildren` props for a component under a layout parent, and that
/// parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChildPos {
    /// The component's index among its parent's element children.
    pub index: u32,
    /// The parent's element child count.
    pub sibling: u32,
    /// The parent's layout children: columns, groups (sections in a wrapper) and plugin
    /// tags.
    pub non_raw_siblings: u32,
    /// The parent.
    pub layout: Layout,
}

/// mjml's props for a column or group a plugin container renders through
/// `renderChildren`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeProps {
    /// The container's non raw child count, the column's equal share divisor.
    pub non_raw_siblings: u32,
}

/// One child element as mjml's parser hands it to a component, for a plugin host.
///
/// `id` indexes the element in the render, so the host can ask for it back with
/// [`ComponentCx::render_node`]; a comment has id `-1` and comes as mjml's `mj-raw`
/// with `<!--value-->` content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostNode<'a> {
    /// Index for [`ComponentCx::render_node`], or `-1` for a comment.
    pub id: i64,
    /// The tag name as written.
    pub tag: &'a str,
    /// The attribute layers mjml's constructor takes.
    pub attrs: SplitAttrs<'a>,
    /// mjml's `content`: the trimmed body of an ending tag, else the trimmed text runs.
    pub content: String,
    /// Child nodes, in source order.
    pub children: Vec<HostNode<'a>>,
}

/// A set of [`CustomComponent`]s, keyed by tag.
///
/// Built once by the host and passed by reference into the render. A [`BTreeMap`] keeps
/// the tag order deterministic (it feeds the linter's registered-names set), so a
/// document's diagnostics never depend on registration order.
#[derive(Default)]
pub struct ComponentRegistry {
    components: BTreeMap<String, Box<dyn CustomComponent>>,
}

impl std::fmt::Debug for ComponentRegistry {
    /// The trait objects are opaque, so a registry prints as its registered tags.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ComponentRegistry")
            .field("components", &self.names().collect::<Vec<_>>())
            .finish()
    }
}

impl ComponentRegistry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder form of [`register`](Self::register): register `component` and return `self`.
    #[must_use]
    pub fn with(mut self, component: impl CustomComponent + 'static) -> Self {
        self.register(component);
        self
    }

    /// Register `component` under its [`tag`](CustomComponent::tag). A second component
    /// with the same tag replaces the first.
    pub fn register(&mut self, component: impl CustomComponent + 'static) {
        self.components
            .insert(component.tag().to_string(), Box::new(component));
    }

    /// The component registered for `tag`, if any.
    #[must_use]
    pub fn get(&self, tag: &str) -> Option<&dyn CustomComponent> {
        self.components.get(tag).map(Box::as_ref)
    }

    /// Whether a component is registered for `tag`.
    #[must_use]
    pub fn contains(&self, tag: &str) -> bool {
        self.components.contains_key(tag)
    }

    /// The registered tags, in sorted order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.components.keys().map(String::as_str)
    }

    /// Whether no components are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.components.is_empty()
    }
}

/// The read-only view of a component set that codegen and the linter consult.
///
/// [`ComponentRegistry`] is the native implementation, but a binding (napi, wasm) supplies
/// its own — one whose components call out to a JS/host callback — without re-implementing
/// the registry. Codegen holds a `&dyn ComponentLookup`, so every implementation reaches
/// dispatch through the same door and the "registered → renders, else the clean
/// unknown-component error" rule stays identical across surfaces.
///
/// [`Debug`](std::fmt::Debug) is a supertrait because [`RenderContext`](crate::RenderContext)
/// derives `Debug` and holds a `&dyn ComponentLookup`; an implementation may print however
/// it likes (the registry prints its tag names).
pub trait ComponentLookup: std::fmt::Debug {
    /// The component registered for `tag`, if any.
    fn get(&self, tag: &str) -> Option<&dyn CustomComponent>;

    /// The registered tag names (for the linter's known-tag set). Order is unspecified.
    fn names(&self) -> Vec<&str>;

    /// Registered tags whose body is raw content, mjml's `endingTag`: the parser keeps
    /// their body as one verbatim text node. Empty by default.
    fn ending_tags(&self) -> Vec<&str> {
        Vec::new()
    }

    /// Run the config's preprocessors on `source`, mjml's `flow(preprocessors)`.
    /// `None` when there are none to run.
    fn preprocess(&self, source: &str) -> Option<Result<String, Diagnostic>> {
        let _ = source;
        None
    }

    /// Registered head tags, mjml `HeadComponent`s. Empty by default.
    fn head_tags(&self) -> Vec<&str> {
        Vec::new()
    }

    /// Run the head plugins, in document order, before the body renders.
    ///
    /// # Errors
    ///
    /// A head plugin's failure, with the index of the node that failed when known.
    fn run_head_plugins(
        &self,
        nodes: &[HostNode<'_>],
        globals: &PluginGlobals<'_>,
    ) -> Result<(), HeadPluginError> {
        let _ = (nodes, globals);
        Ok(())
    }
}

/// What mjml's `globalData` holds for plugins: the breakpoint and the `mj-class` map.
#[derive(Debug, Clone, Copy)]
pub struct PluginGlobals<'c> {
    /// The active breakpoint, in pixels, after `<mj-breakpoint>`.
    pub breakpoint: u32,
    /// The `mj-class` map.
    pub classes: &'c ClassMap,
}

/// A head plugin failure.
#[derive(Debug, Clone)]
pub struct HeadPluginError {
    /// Which of the nodes passed to `run_head_plugins` failed, when known.
    pub index: Option<usize>,
    /// What went wrong.
    pub diagnostic: Diagnostic,
}

impl ComponentLookup for ComponentRegistry {
    fn get(&self, tag: &str) -> Option<&dyn CustomComponent> {
        ComponentRegistry::get(self, tag)
    }

    fn names(&self) -> Vec<&str> {
        ComponentRegistry::names(self).collect()
    }
}

/// mjml's `parseInt` of a `containerWidth` string: the leading digits, `"552px"` is 552.
fn parse_width(value: &str) -> Option<u32> {
    let value = value.trim_start();
    let digits = value.len() - value.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    value[..digits].parse().ok()
}

/// mjml-parser-xml's `content` for a non ending element: each text run trimmed, the
/// non empty ones joined, the whole trimmed again.
fn text_content(element: &Element<'_>) -> String {
    let mut out = String::new();
    for child in element.children() {
        if let Node::Text(text) = child {
            out.push_str(text.value.as_str().trim());
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// mjml-parser-xml's `content` for `el`: the trimmed body of a builtin or registered
/// ending tag, else its text runs.
fn mjml_content(el: &Element<'_>, ctx: &RenderContext<'_>) -> String {
    let ending = el.tag.is_ending_tag()
        || ctx
            .registry()
            .is_some_and(|reg| reg.ending_tags().contains(&el.raw_tag.as_str()));
    if ending {
        crate::render::inner_text_trimmed(el)
    } else {
        text_content(el)
    }
}

/// A head plugin node as mjml's head processor builds it: inline attributes only
/// (`mj-class` kept, no cascade), empty global and raw layers, id `-1` (never
/// requested back).
#[cfg(any(test, feature = "plugins"))]
pub(crate) fn head_node<'a>(el: &'a Element<'a>, ctx: &RenderContext<'a>) -> HostNode<'a> {
    let attributes = el
        .attributes
        .iter()
        .map(|attr| {
            (
                attr.name.as_str(),
                std::borrow::Cow::Borrowed(attr.value_str().unwrap_or("")),
            )
        })
        .collect();
    HostNode {
        id: HEAD_NODE,
        tag: el.raw_tag.as_str(),
        attrs: SplitAttrs {
            attributes,
            global: Vec::new(),
            raw: Vec::new(),
        },
        content: mjml_content(el, ctx),
        children: el
            .element_children()
            .map(|child| head_node(child, ctx))
            .collect(),
    }
}

/// The diagnostic for a node the host may not ask mjmx to render.
fn refuse_node(span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(message).with_label(span, "requested by a plugin")
}

/// A diagnostic from inside a `renderMJML` fragment, moved onto the plugin's element:
/// the fragment has no place in the document source.
fn relabel(diag: Diagnostic, tag: &str, span: Span) -> Diagnostic {
    Diagnostic {
        severity: diag.severity,
        message: format!("in MJML returned by <{tag}>: {}", diag.message),
        labels: vec![LabeledSpan {
            span,
            message: "plugin component".to_string(),
        }],
        help: diag.help,
    }
}

/// The render context a [`CustomComponent`] sees — the entire, versioned ABI.
///
/// A thin, deliberately narrow wrapper over the internal [`RenderContext`]: attributes in
/// (resolved through the `mj-attributes` / `mj-class` / defaults cascade, exactly as a
/// built-in reads them), HTML out, and optional `<head>` contributions. No `mjml-core`
/// base class, component registry or global context is exposed; the plugin host's
/// hooks ([`child_nodes`](Self::child_nodes), [`render_node`](Self::render_node),
/// [`render_mjml`](Self::render_mjml)) are the only part shaped after mjml.
pub struct ComponentCx<'a, 'buf> {
    element: &'a Element<'a>,
    ctx: &'buf mut RenderContext<'a>,
    buf: &'buf mut String,
    child_pos: Option<ChildPos>,
}

impl<'a, 'buf> ComponentCx<'a, 'buf> {
    /// Wrap the element, context and output buffer for a custom render. Takes the
    /// child position a layout parent left, so it reaches this component only.
    pub(crate) fn new(
        element: &'a Element<'a>,
        ctx: &'buf mut RenderContext<'a>,
        buf: &'buf mut String,
    ) -> Self {
        let child_pos = ctx.child_pos.take();
        Self {
            element,
            ctx,
            buf,
            child_pos,
        }
    }

    /// Where this component sits when its parent is `mj-section`, `mj-group` or
    /// `mj-wrapper`: mjml's child props and the parent's cell. Such a parent writes no
    /// cell around a [`cell_from_parent`](CustomComponent::cell_from_parent) component,
    /// so the component writes mjml's cell itself. `None` under any other parent.
    #[must_use]
    pub fn child_pos(&self) -> Option<ChildPos> {
        self.child_pos
    }

    /// The cascade-resolved value of attribute `name`, or `None`.
    ///
    /// Resolution is identical to a built-in component's: inline attribute, then
    /// `mj-class`, then per-tag `mj-attributes`, then `mj-all`. Raw (pre-cascade) access
    /// is intentionally not offered — it would bypass `mj-attributes`, a footgun.
    #[must_use]
    pub fn attr(&self, name: &str) -> Option<&'a str> {
        self.ctx.semantic.attribute(self.element, name, None)
    }

    /// [`attr`](Self::attr) with a fallback when the attribute is unset.
    #[must_use]
    pub fn attr_or<'d>(&'d self, name: &str, default: &'d str) -> &'d str {
        self.attr(name).unwrap_or(default)
    }

    /// Every attribute that resolves for this element, as `(name, value)` pairs in sorted
    /// name order — each value cascade-resolved exactly as [`attr`](Self::attr) resolves it.
    ///
    /// This is the faithful snapshot a host binding hands to a JS/other-language callback:
    /// the union of the element's inline attributes and every `mj-attributes` / `mj-class`
    /// / `mj-all` default that applies to its tag, so the callback sees the same values a
    /// built-in component would — without a live call back into the renderer.
    #[must_use]
    pub fn resolved_attrs(&self) -> Vec<(&'a str, &'a str)> {
        self.ctx.semantic.resolved_attributes(self.element)
    }

    /// The content-box width, in pixels, available to this element (set by the parent).
    #[must_use]
    pub fn container_width(&self) -> u32 {
        self.ctx.container_width
    }

    /// Set the content-box width, in pixels, that this component's children see.
    ///
    /// **Tier 2 only.** A container sets the width its `mj-column`s (and other children)
    /// size against before calling [`render_children`](Self::render_children); mjmx
    /// restores the parent's width when the container's render returns, so a sibling is
    /// unaffected. A Tier 1 leaf has no children and need not call this.
    pub fn set_container_width(&mut self, width: u32) {
        self.ctx.container_width = width;
    }

    /// Render this component's MJML children through mjmx's normal dispatch, appending to
    /// the output buffer.
    ///
    /// **Tier 2 only.** This is the container's callback into the renderer: each element
    /// child (`mj-column`, `mj-section`, another custom component, …) renders exactly as
    /// it would anywhere else, at the current [`container_width`](Self::container_width).
    /// mjmx supplies no section ghost-row / column-share layout around them — a bare
    /// `mj-column` renders standalone (full width unless it carries an explicit `width`),
    /// so the container owns whatever grid it wants.
    ///
    /// # Errors
    ///
    /// Propagates the first child's render [`Diagnostic`], aborting the render as a
    /// built-in container would.
    pub fn render_children(&mut self) -> Result<(), Diagnostic> {
        crate::render::render_children(
            self.element,
            ParentKind::Body,
            self.ctx,
            self.buf,
            |child, ctx, buf| crate::render::render_element(child, ctx, buf),
        )
    }

    /// The active responsive breakpoint, in pixels.
    #[must_use]
    pub fn breakpoint(&self) -> u32 {
        self.ctx.breakpoint
    }

    /// mjml's `globalData.classes`, the `mj-class` map. Empty unless a registry is
    /// attached to the render.
    #[must_use]
    pub fn class_map(&self) -> &ClassMap {
        &self.ctx.class_map
    }

    /// Register a column style media query, as mjml's `addMediaQuery(className, {
    /// parsedWidth, unit })` does: `width` and `unit` are used as written.
    pub fn add_media_query(&mut self, class: &str, width: &str, unit: &str) {
        self.ctx.add_media_query(
            class,
            format!("width: {width}{unit} !important;\n        max-width: {width}{unit};"),
        );
    }

    /// The verbatim source text between the tag's open and close (its raw inner markup).
    #[must_use]
    pub fn raw_inner(&self) -> String {
        crate::render::inner_text(self.element)
    }

    /// Append `html` to the output buffer.
    pub fn write(&mut self, html: &str) {
        self.buf.push_str(html);
    }

    /// Contribute a `<style>` block to the document `<head>` (deduped, insertion order
    /// kept), the same channel a built-in component's raw styles use.
    pub fn add_style(&mut self, css: impl Into<String>) {
        self.ctx.add_style(css);
    }

    /// Contribute a per instance `<style>` block, mjml's `addComponentHeadSyle` (sic):
    /// emitted before every [`add_style`](Self::add_style) block, never deduped.
    pub fn add_component_head_style(&mut self, css: impl Into<String>) {
        self.ctx.add_component_head_style(css);
    }

    /// This element's attributes split the way mjml hands them to a component
    /// constructor: the cascaded layer, the `mj-all` layer and the inline layer.
    #[must_use]
    pub fn mjml_attributes(&self) -> SplitAttrs<'a> {
        self.ctx.semantic.split_attributes(self.element)
    }

    /// Whether this element has MJML element children (a container, not a leaf).
    #[must_use]
    pub fn has_element_children(&self) -> bool {
        self.element.element_children().next().is_some()
    }

    /// This element's children as host nodes, in source order, each element numbered
    /// for [`render_node`](Self::render_node). The whole subtree is numbered, an element
    /// before its children; with `keep_comments` on, a comment comes as mjml's `mj-raw`.
    pub fn child_nodes(&mut self) -> Vec<HostNode<'a>> {
        self.nodes_of(self.element)
    }

    fn nodes_of(&mut self, element: &'a Element<'a>) -> Vec<HostNode<'a>> {
        let mut nodes = Vec::new();
        for child in element.children() {
            match child {
                Node::Element(el) => nodes.push(self.node_of(el)),
                Node::Comment(comment) if self.ctx.options.keep_comments => {
                    nodes.push(HostNode {
                        id: COMMENT_NODE,
                        tag: MjmlTag::MjRaw.as_str(),
                        attrs: SplitAttrs::default(),
                        content: format!("<!--{}-->", comment.value.as_str()),
                        children: Vec::new(),
                    });
                }
                _ => {}
            }
        }
        nodes
    }

    fn node_of(&mut self, el: &'a Element<'a>) -> HostNode<'a> {
        let id = i64::try_from(self.ctx.host_nodes.len()).unwrap_or(i64::MAX);
        self.ctx.host_nodes.push(el);
        let content = mjml_content(el, self.ctx);
        HostNode {
            id,
            tag: el.raw_tag.as_str(),
            attrs: self.ctx.semantic.split_attributes(el),
            content,
            children: self.nodes_of(el),
        }
    }

    /// Render the node numbered `id` by [`child_nodes`](Self::child_nodes) as mjml's
    /// `component.render()` would, for a plugin container's children.
    /// `container_width` is mjml's `containerWidth` string, such as `"552px"`.
    ///
    /// # Errors
    ///
    /// An id no element has, a plugin tag (plugin children render in the host), a
    /// column or group without `props` or with a zero count, a width with no leading
    /// digit, or the element's own render error.
    pub fn render_node(
        &mut self,
        id: i64,
        container_width: &str,
        props: Option<NodeProps>,
    ) -> Result<String, Diagnostic> {
        let span = self.element.span();
        let Some(el) = usize::try_from(id)
            .ok()
            .and_then(|index| self.ctx.host_nodes.get(index).copied())
        else {
            return Err(refuse_node(span, format!("no MJML node has id {id}")));
        };
        let layout_siblings = match el.tag {
            MjmlTag::Unknown => {
                return Err(refuse_node(
                    el.span(),
                    format!("<{}> renders inside the plugin host", el.raw_tag.as_str()),
                ));
            }
            MjmlTag::MjColumn | MjmlTag::MjGroup => match props {
                Some(NodeProps { non_raw_siblings }) if non_raw_siblings > 0 => {
                    Some(non_raw_siblings)
                }
                _ => {
                    return Err(refuse_node(
                        el.span(),
                        format!(
                            "<{}> under a plugin needs a sibling count (nonRawSiblings)",
                            el.raw_tag.as_str()
                        ),
                    ));
                }
            },
            _ => None,
        };
        let Some(width) = parse_width(container_width) else {
            return Err(refuse_node(
                span,
                format!("containerWidth {container_width:?} has no leading number"),
            ));
        };

        let saved_width = std::mem::replace(&mut self.ctx.container_width, width);
        let saved_parent = std::mem::replace(&mut self.ctx.parent, ParentKind::Body);
        let mut html = String::new();
        let result = match layout_siblings {
            Some(siblings) => crate::render::render_layout_child(el, siblings, self.ctx, &mut html),
            None => crate::render::render_bare(el, self.ctx, &mut html),
        };
        self.ctx.container_width = saved_width;
        self.ctx.parent = saved_parent;
        result.map(|()| html)
    }

    /// Render `mjml` as mjml's `renderMJML` would, for plugin `tag` running under the
    /// element this `cx` wraps: parsed inside `<fragment>`, each child rendered with no
    /// wrapper at `container_width` (mjml's `containerWidth` string).
    ///
    /// `tag` is the plugin that called `renderMJML`: this element's own tag, or a plugin
    /// child the host renders itself, whose request reaches this element's round trip.
    ///
    /// # Errors
    ///
    /// No arena (the render did not come through the umbrella), fragments nested more
    /// than 32 deep, a width with no leading digit, the first parse error, a group at
    /// the top of the fragment, or a child's render error. Every one is moved
    /// onto this element's span, its message prefixed `in MJML returned by <tag>: `.
    pub fn render_mjml(
        &mut self,
        tag: &str,
        mjml: &str,
        container_width: &str,
    ) -> Result<String, Diagnostic> {
        let span = self.element.span();
        self.fragment(mjml, container_width)
            .map_err(|diag| relabel(diag, tag, span))
    }

    fn fragment(&mut self, mjml: &str, container_width: &str) -> Result<String, Diagnostic> {
        let Some(allocator) = self.ctx.allocator else {
            return Err(Diagnostic::error(
                "renderMJML needs the umbrella render path",
            ));
        };
        if self.ctx.fragment_depth >= MAX_FRAGMENT_DEPTH {
            return Err(Diagnostic::error(format!(
                "renderMJML nested more than {MAX_FRAGMENT_DEPTH} levels"
            )));
        }
        let Some(width) = parse_width(container_width) else {
            return Err(Diagnostic::error(format!(
                "containerWidth {container_width:?} has no leading number"
            )));
        };

        let text = allocator.alloc_str(&format!("<fragment>{mjml}</fragment>"));
        let ending = self
            .ctx
            .registry()
            .map(|reg| reg.ending_tags())
            .unwrap_or_default();
        let parsed = mjmx_parser::parse_with(
            text,
            allocator,
            &mjmx_parser::ParseOptions {
                extra_ending: &ending,
            },
        );
        if let Some(err) = parsed.errors.into_iter().next() {
            return Err(err);
        }
        let Some(root) = parsed.document.root_element() else {
            return Ok(String::new());
        };

        let saved_width = std::mem::replace(&mut self.ctx.container_width, width);
        let saved_keep = std::mem::replace(&mut self.ctx.options.keep_comments, true);
        self.ctx.fragment_depth += 1;
        let mut html = String::new();
        let result = crate::render::render_children(
            root,
            ParentKind::Body,
            self.ctx,
            &mut html,
            |child, ctx, buf| match child.tag {
                MjmlTag::MjColumn => crate::render::render_fragment_column(child, ctx, buf),
                MjmlTag::MjGroup => Err(Diagnostic::error(
                    "a group at the top of a fragment is not supported",
                )),
                _ => crate::render::render_bare(child, ctx, buf),
            },
        );
        self.ctx.fragment_depth -= 1;
        self.ctx.options.keep_comments = saved_keep;
        self.ctx.container_width = saved_width;
        result.map(|()| html)
    }

    /// This element's `content` as mjml's parser gives it to a component: the trimmed
    /// body of an ending tag, else each text run trimmed and joined.
    #[must_use]
    pub fn content(&self) -> String {
        mjml_content(self.element, self.ctx)
    }

    /// This element's source span, for labelling a [`Diagnostic`].
    #[must_use]
    pub fn span(&self) -> Span {
        self.element.span()
    }

    /// Contribute a web font to the `<head>`: a `<link>` + `@import` for `href`, emitted
    /// only if the family `name` is referenced in the rendered body — mjml's own rule.
    pub fn add_font(&mut self, name: impl Into<String>, href: impl Into<String>) {
        self.ctx.add_custom_font(name.into(), href.into());
    }
}

#[cfg(test)]
mod tests {
    use super::parse_width;

    #[test]
    fn parse_width_follows_parse_int() {
        assert_eq!(parse_width("552px"), Some(552));
        assert_eq!(parse_width(" 12"), Some(12));
        assert_eq!(parse_width("px"), None);
        assert_eq!(parse_width("-5px"), None);
    }
}
