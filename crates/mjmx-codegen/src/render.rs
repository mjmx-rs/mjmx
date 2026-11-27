//! The [`Render`] trait and the tag dispatcher.
//!
//! Every renderable component implements [`Render`]: it writes its HTML fragment
//! into a shared buffer and pushes any head requirements (fonts, media queries,
//! styles) into the [`RenderContext`]. [`render_element`] maps an [`Element`] to its
//! component renderer by [`MjmlTag`]; tags outside the current slice produce a clear
//! [`Diagnostic`] so later milestones know exactly what is missing.

use mjmx_ast::{Element, Node};
use mjmx_diagnostics::Diagnostic;
use mjmx_span::GetSpan;
use mjmx_syntax::MjmlTag;

use crate::components::social_element::SocialInherited;
use crate::components::{
    Accordion, Body, Button, Carousel, Column, Divider, Group, Hero, Image, Navbar, NavbarLink,
    Raw, Section, Social, SocialElement, Spacer, Table, Text, Wrapper,
};
use crate::context::{CellMode, ParentKind, RenderContext};
use crate::custom::ComponentCx;

/// The result of rendering: unit on success, a [`Diagnostic`] on failure.
pub type RenderResult = Result<(), Diagnostic>;

/// Concatenate an element's verbatim text children — the body of an "ending" tag.
///
/// `mj-text`, `mj-button`, `mj-table`, `mj-navbar-link`, `mj-social-element` and the
/// accordion cells all take their content this way, and a custom component reads it as
/// [`ComponentCx::raw_inner`](crate::ComponentCx::raw_inner).
///
/// The text runs are substrings of the element's own source extent, so its span length is
/// a tight upper bound on the result: one allocation, never a resize.
pub(crate) fn inner_text(element: &Element<'_>) -> String {
    let span = element.span();
    let mut out = String::with_capacity(span.end.saturating_sub(span.start) as usize);
    for child in element.children() {
        if let Node::Text(text) = child {
            out.push_str(text.value.as_str());
        }
    }
    out
}

/// [`inner_text`], with leading and trailing whitespace removed.
///
/// Trimmed in place rather than through `trim().to_string()`, which would allocate a
/// second buffer to hold what the first already contains.
pub(crate) fn inner_text_trimmed(element: &Element<'_>) -> String {
    let mut out = inner_text(element);
    out.truncate(out.trim_end().len());
    let leading = out.len() - out.trim_start().len();
    out.drain(..leading);
    out
}

/// Append one CSS declaration — `property:value;` — to a style buffer.
///
/// Building a declaration list is by far the most common thing a component does, and the
/// pieces are already strings: pushing them straight into the buffer skips the whole
/// formatting machinery (`fmt::Arguments` dispatch and a `Formatter::pad` per value) that
/// `write!(style, "property:{value};")` walks through to reach the same four writes.
pub(crate) fn push_decl(style: &mut String, property: &str, value: &str) {
    style.push_str(property);
    style.push(':');
    style.push_str(value);
    style.push(';');
}

/// Starting capacity for the inline `style="…"` values components accumulate.
///
/// Measured over the rendered fixtures, a style attribute is 36 bytes at the median and
/// 108 at the 90th percentile, so this holds nine in ten of them in a single allocation.
/// A `String` growing from zero instead reallocates and copies three or four times before
/// reaching that size — the same declarations, paid for repeatedly.
pub(crate) const STYLE_CAPACITY: usize = 128;

/// A component that can render itself to HTML, side-effecting the [`RenderContext`].
///
/// The lifetime `'a` is the document arena: a component borrows its element and the
/// context's [`Semantic`](mjmx_semantic::Semantic) view for the same `'a`.
pub trait Render<'a> {
    /// Render this component into `buf`, registering head requirements in `ctx`.
    fn render(&self, ctx: &mut RenderContext<'a>, buf: &mut String) -> RenderResult;
}

/// Dispatch an element to its component renderer by tag.
///
/// The four M4 slice components (`mj-body`, `mj-section`, `mj-column`, `mj-text`)
/// render fully. Any other tag yields a "not yet implemented" error carrying the
/// element's span, so M6 can fill them in.
pub fn render_element<'a>(
    element: &'a Element<'a>,
    ctx: &mut RenderContext<'a>,
    buf: &mut String,
) -> RenderResult {
    traced(element, ctx, buf, |ctx, buf| dispatch(element, ctx, buf))
}

/// Record the output range an element writes, pairing it with the element's source span.
///
/// This is the single instrumentation point for source maps. It brackets a component's
/// write with `buf.len()` before and after and hands the pair to the
/// [`SourceMapBuilder`](mjmx_sourcemap::SourceMapBuilder) in the context — it never
/// touches `buf`, so the produced HTML is byte-identical whether collection is on or off.
///
/// When collection is off (the default) this is a plain call behind one `Option` check.
///
/// Most components are reached through [`render_element`], which is wrapped here; the few
/// parents that construct a child renderer directly (a wrapper's sections, a section's
/// columns, a group's columns, a social element's row) call this themselves, so the map
/// still has a mapping for every element that produced output.
pub(crate) fn traced<'a, R>(
    element: &Element<'_>,
    ctx: &mut RenderContext<'a>,
    buf: &mut String,
    f: impl FnOnce(&mut RenderContext<'a>, &mut String) -> R,
) -> R {
    let Some(sm) = ctx.sourcemap.as_mut() else {
        return f(ctx, buf);
    };
    let depth = sm.enter();
    let (span, tag) = (element.span(), element.tag);
    let start = buf.len();
    let result = f(ctx, buf);
    let end = buf.len();
    if let Some(sm) = ctx.sourcemap.as_mut() {
        sm.record(span, tag, start..end, depth);
    }
    result
}

/// The loop of [`render_children`]: elements to `f`, comments verbatim, text dropped.
fn each_child<'a>(
    element: &'a Element<'a>,
    ctx: &mut RenderContext<'a>,
    buf: &mut String,
    mut f: impl FnMut(&'a Element<'a>, &mut RenderContext<'a>, &mut String) -> RenderResult,
) -> RenderResult {
    for child in element.children() {
        match child {
            Node::Element(el) => f(el, ctx, buf)?,
            Node::Comment(comment) => {
                if ctx.options.keep_comments {
                    buf.push_str("<!--");
                    buf.push_str(comment.value.as_str());
                    buf.push_str("-->");
                }
            }
            Node::Text(_) => {}
        }
    }
    Ok(())
}

/// Render a container's children, giving comments mjml's treatment.
///
/// mjml's parser rewrites every comment into an implicit `<mj-raw>` child of the
/// enclosing element (`oncomment` in `mjml-parser-xml`), and `mj-raw` is a *raw*
/// element — so a comment is emitted verbatim at its own position, outside the row/cell
/// scaffolding the container wraps its real children in. `element` children are handed
/// to `f`, which supplies exactly that scaffolding; comments bypass it, and text nodes
/// (whitespace between tags) are dropped as they always have been.
///
/// # Callers must keep Outlook conditionals closed
///
/// A comment lands wherever the buffer currently is, so a caller must not have an
/// `<!--[if …]>` block open around the loop: HTML comments do not nest, and the
/// comment's own `-->` would terminate the conditional early and leak the Outlook-only
/// markup that follows into every other client. Emit each ghost block opened *and*
/// closed — as mjml's `renderWrappedChildren` does — and let
/// [`merge_outlook_conditionals`](crate::render_document) fuse the adjacent ones back
/// together afterwards; the output is byte-identical when no comment intervenes.
///
/// Honors [`RenderOptions::keep_comments`](crate::RenderOptions::keep_comments): when it
/// is off, a comment renders to nothing.
///
/// `parent` is set on the context for the loop and restored after it, on error too.
pub(crate) fn render_children<'a>(
    element: &'a Element<'a>,
    parent: ParentKind,
    ctx: &mut RenderContext<'a>,
    buf: &mut String,
    f: impl FnMut(&'a Element<'a>, &mut RenderContext<'a>, &mut String) -> RenderResult,
) -> RenderResult {
    let saved = std::mem::replace(&mut ctx.parent, parent);
    let result = each_child(element, ctx, buf, f);
    ctx.parent = saved;
    result
}

/// Whether an element is a *raw* element in mjml's sense (`isRawElement()`), i.e. one
/// that renders its content verbatim and is exempt from a parent's row/cell scaffolding.
///
/// Only `<mj-raw>` sets `rawElement = true` in mjml 4.18.0, so a section/column/group/hero
/// emits a raw child directly at its own position instead of wrapping it in a `<tr>` (or a
/// ghost `<td>`) — see each container's `renderChildren`/`renderWrappedChildren`.
pub(crate) fn is_raw_element(element: &Element<'_>) -> bool {
    element.tag == MjmlTag::MjRaw
}

/// The tag → component-renderer table, wrapped by [`render_element`].
fn dispatch<'a>(
    element: &'a Element<'a>,
    ctx: &mut RenderContext<'a>,
    buf: &mut String,
) -> RenderResult {
    match element.tag {
        MjmlTag::MjBody => Body::new(element).render(ctx, buf),
        MjmlTag::MjWrapper => Wrapper::new(element).render(ctx, buf),
        MjmlTag::MjSection => Section::new(element).render(ctx, buf),
        // A bare group/column outside a section has no gutter context.
        MjmlTag::MjGroup => Group::new(element, 1, None).render(ctx, buf),
        // A bare column outside a section defaults to full width.
        MjmlTag::MjColumn => {
            let raw = element.attr("width");
            Column::new(
                element,
                crate::components::ColumnWidth::resolve(raw, 1),
                raw,
                1,
                crate::components::Gutter::none(),
            )
            .render(ctx, buf)
        }
        MjmlTag::MjText => Text::new(element).render(ctx, buf),
        MjmlTag::MjImage => Image::new(element).render(ctx, buf),
        MjmlTag::MjDivider => Divider::new(element).render(ctx, buf),
        MjmlTag::MjSpacer => Spacer::new(element).render(ctx, buf),
        MjmlTag::MjButton => Button::new(element).render(ctx, buf),
        MjmlTag::MjRaw => Raw::new(element).render(ctx, buf),
        MjmlTag::MjTable => Table::new(element).render(ctx, buf),
        MjmlTag::MjSocial => Social::new(element).render(ctx, buf),
        MjmlTag::MjSocialElement => {
            SocialElement::new(element, SocialInherited::default()).render(ctx, buf)
        }
        MjmlTag::MjNavbar => Navbar::new(element).render(ctx, buf),
        MjmlTag::MjNavbarLink => NavbarLink::new(element, None).render(ctx, buf),
        MjmlTag::MjHero => Hero::new(element).render(ctx, buf),
        MjmlTag::MjCarousel => Carousel::new(element).render(ctx, buf),
        MjmlTag::MjAccordion => Accordion::new(element).render(ctx, buf),
        // mjml's renderMJML parses with `ignoreIncludes`, so a fragment drops them.
        MjmlTag::MjInclude if ctx.fragment_depth > 0 => Ok(()),
        // An unrecognized tag may be a host-registered custom component (Tier 1). The
        // registry ref is `Copy` (an `Option<&_>`), so reading it here releases the
        // context borrow before `ComponentCx` takes `ctx` mutably; `comp` borrows the
        // registry (`'a`), independent of that mutable borrow.
        MjmlTag::Unknown => {
            let registered = ctx.registry();
            if let Some(comp) = registered.and_then(|reg| reg.get(element.raw_tag.as_str())) {
                // A plugin tag takes its cell from the parent, as an mjml component does:
                // mjmx writes the column or hero cell, and under a layout parent the
                // component writes the parent's cell itself (see `ComponentCx::child_pos`).
                // Otherwise a Tier 2 container drives its own markup + children (no cell
                // wrap) and a Tier 1 leaf is wrapped in the standard `<td>` cell.
                if comp.cell_from_parent() {
                    return match ctx.parent {
                        ParentKind::Cell => render_custom_in_cell(element, comp, ctx, buf),
                        ParentKind::Body | ParentKind::Layout => {
                            render_custom_container(element, comp, ctx, buf)
                        }
                    };
                }
                return if comp.is_container() {
                    render_custom_container(element, comp, ctx, buf)
                } else {
                    render_custom_in_cell(element, comp, ctx, buf)
                };
            }
            Err(unsupported(element))
        }
        _ => Err(unsupported(element)),
    }
}

/// Whether `element` is a plugin child of a layout parent: a registered tag whose
/// component takes its cell from the parent. mjml counts it in `nonRawSiblings`.
pub(crate) fn is_plugin_child(element: &Element<'_>, ctx: &RenderContext<'_>) -> bool {
    element.tag == MjmlTag::Unknown
        && ctx
            .registry()
            .and_then(|reg| reg.get(element.raw_tag.as_str()))
            .is_some_and(|comp| comp.cell_from_parent())
}

/// The error for a layout parent with a `gutter` holding a plugin child: mjml passes
/// the gutter through the plugin's context to its columns, which mjmx cannot send.
pub(crate) fn gutter_refusal(element: &Element<'_>) -> Diagnostic {
    Diagnostic::error("a section gutter through a plugin is not supported")
        .with_label(element.span(), "plugin under a gutter")
}

/// Render a column or group a plugin container renders through `renderChildren`: no
/// section around it, `siblings` from mjml's `nonRawSiblings`, the cascaded `width`.
pub(crate) fn render_layout_child<'a>(
    element: &'a Element<'a>,
    siblings: u32,
    ctx: &mut RenderContext<'a>,
    buf: &mut String,
) -> RenderResult {
    if element.tag == MjmlTag::MjGroup {
        return traced(element, ctx, buf, |ctx, buf| {
            Group::new(element, siblings, None).render(ctx, buf)
        });
    }
    let raw = ctx.semantic.attribute(element, "width", None);
    let width = crate::components::ColumnWidth::resolve(raw, siblings);
    traced(element, ctx, buf, |ctx, buf| {
        Column::new(
            element,
            width,
            raw,
            siblings,
            crate::components::Gutter::none(),
        )
        .render(ctx, buf)
    })
}

/// Render an `mj-column` at the top of a plugin's `renderMJML` fragment, as mjml's
/// `context.processing` does: no section and no `props`, so a column with no `width`
/// gets mjml's `NaN` share ([`ColumnWidth::Absent`]). The width is the cascaded one.
pub(crate) fn render_fragment_column<'a>(
    element: &'a Element<'a>,
    ctx: &mut RenderContext<'a>,
    buf: &mut String,
) -> RenderResult {
    let raw = ctx.semantic.attribute(element, "width", None);
    let width = crate::components::ColumnWidth::without_props(raw);
    traced(element, ctx, buf, |ctx, buf| {
        Column::new(element, width, raw, 1, crate::components::Gutter::none()).render(ctx, buf)
    })
}

/// Render a registered Tier 1 custom component wrapped in the standard leaf `<td>` cell.
///
/// mjml's column/hero emit the cell around every non-raw child (`mjml-column`'s
/// `renderChildren`), reading the cell's attributes from that *child*: `align`, `css-class`
/// → `class`, and a style block of `background` (from `container-background-color`),
/// `font-size:0px`, the `padding` family, and `word-break:break-word`. mjmx's built-in
/// leaves emit this cell themselves (see `mj-text`), so a custom component gets the same
/// treatment here — the author returns the cell *content* (a `<span>`, `<div>`, …) and mjmx
/// supplies the cell, keeping the table markup valid (`<tr><td>…</td></tr>`).
///
/// Unlike a built-in, a custom component has no mjml-declared attribute defaults, so every
/// cell attribute is emitted **only when the cascade resolves one** — mjml's `htmlAttributes`
/// drops `null`/`undefined` values. A component with no cell attributes therefore yields
/// `<td style="font-size:0px;word-break:break-word;">`.
fn render_custom_in_cell<'a>(
    element: &'a Element<'a>,
    comp: &'a dyn crate::custom::CustomComponent,
    ctx: &mut RenderContext<'a>,
    buf: &mut String,
) -> RenderResult {
    use crate::components::css_class::css_class;

    let cell = ctx.take_cell_mode();
    // Resolve the cell attributes from the component's own attributes, falling back to
    // its own defaults (mjml's `getAttribute`); mjml omits a value that is still
    // undefined. `css_class` also folds any `mj-class` css-class in.
    let attr = |name: &str| {
        ctx.semantic
            .attribute(element, name, comp.default_attribute(name))
    };
    let align = attr("align");
    let container_bg = attr("container-background-color");
    let padding = attr("padding");
    let padding_top = attr("padding-top");
    let padding_right = attr("padding-right");
    let padding_bottom = attr("padding-bottom");
    let padding_left = attr("padding-left");
    let class = css_class(ctx, element).or_else(|| {
        comp.default_attribute("css-class")
            .map(std::borrow::Cow::Borrowed)
    });

    // Style block, in mjml's key order: background, font-size, padding (+ longhands),
    // word-break. `font-size:0px` and `word-break:break-word` are always present.
    let mut style = String::new();
    if let Some(bg) = container_bg {
        push_decl(&mut style, "background", bg);
    }
    style.push_str("font-size:0px;");
    for (prop, value) in [
        ("padding", padding),
        ("padding-top", padding_top),
        ("padding-right", padding_right),
        ("padding-bottom", padding_bottom),
        ("padding-left", padding_left),
    ] {
        if let Some(v) = value {
            style.push_str(prop);
            style.push(':');
            style.push_str(v);
            style.push(';');
        }
    }
    style.push_str("word-break:break-word;");

    // Attributes in mjml's `htmlAttributes` order: align, class, style — undefined omitted.
    if cell == CellMode::Own {
        buf.push_str("<td");
        if let Some(align) = align {
            buf.push_str(" align=\"");
            buf.push_str(align);
            buf.push('"');
        }
        if let Some(class) = class.as_deref() {
            buf.push_str(" class=\"");
            buf.push_str(class);
            buf.push('"');
        }
        buf.push_str(" style=\"");
        buf.push_str(&style);
        buf.push_str("\">");
    }

    let mut cx = ComponentCx::new(element, ctx, buf);
    comp.render(&mut cx)?;

    if cell == CellMode::Own {
        buf.push_str("</td>");
    }
    Ok(())
}

/// Render a registered Tier 2 **container** custom component.
///
/// Unlike a Tier 1 leaf, no wrapping `<td>` cell is emitted: the component drives its own
/// markup and calls [`ComponentCx::render_children`] to render its MJML children through
/// normal dispatch. mjmx only brackets the call to save and restore the parent's
/// container width, so a width the container sets for its children (via
/// [`ComponentCx::set_container_width`]) does not leak to a sibling.
fn render_custom_container<'a>(
    element: &'a Element<'a>,
    comp: &dyn crate::custom::CustomComponent,
    ctx: &mut RenderContext<'a>,
    buf: &mut String,
) -> RenderResult {
    let saved_width = ctx.container_width;
    let result = {
        let mut cx = ComponentCx::new(element, ctx, buf);
        comp.render(&mut cx)
    };
    ctx.container_width = saved_width;
    result
}

/// Whether `element` is a leaf that writes the cell its parent column or hero owns in
/// mjml: the ten builtin leaves, a registered Tier 1 custom component, and a plugin tag
/// under a column or hero.
fn writes_parent_cell(element: &Element<'_>, ctx: &RenderContext<'_>) -> bool {
    match element.tag {
        MjmlTag::MjText
        | MjmlTag::MjImage
        | MjmlTag::MjButton
        | MjmlTag::MjDivider
        | MjmlTag::MjSpacer
        | MjmlTag::MjTable
        | MjmlTag::MjSocial
        | MjmlTag::MjNavbar
        | MjmlTag::MjCarousel
        | MjmlTag::MjAccordion => true,
        MjmlTag::Unknown => ctx
            .registry()
            .and_then(|reg| reg.get(element.raw_tag.as_str()))
            .is_some_and(|comp| {
                if comp.cell_from_parent() {
                    ctx.parent == ParentKind::Cell
                } else {
                    !comp.is_container()
                }
            }),
        _ => false,
    }
}

/// Render an element as mjml's `component.render()` would: without the cell a parent
/// column or hero writes around a leaf.
///
/// The cell mode is set only for leaves, which take it before writing anything, so it
/// never reaches a container's descendants or a leaf's own children.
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

/// Build the diagnostic for a tag the body renderer cannot emit. Two distinct cases,
/// worded so neither reads as "a feature mjmx has not built yet": an unrecognized tag
/// does not exist in MJML at all (matching mjml's "Element X doesn't exist or is not
/// registered"), while a recognized tag reaching this arm is one with no body renderer
/// (a head-only element misplaced in the body).
pub(crate) fn unsupported(element: &Element<'_>) -> Diagnostic {
    if element.tag == MjmlTag::Unknown {
        return Diagnostic::error(format!(
            "<{}> is not a recognized MJML component",
            element.raw_tag.as_str()
        ))
        .with_label(element.span(), "unknown component")
        .with_help("check the spelling; MJML does not define this element");
    }
    Diagnostic::error(format!(
        "<{}> is not valid inside the body",
        element.raw_tag.as_str()
    ))
    .with_label(element.span(), "not a body component")
    .with_help("this element is only valid inside <mj-head>")
}

#[cfg(test)]
mod tests {
    use mjmx_allocator::Allocator;
    use mjmx_ast::Document;
    use mjmx_semantic::Semantic;

    use super::*;
    use crate::components::ColumnWidth;
    use crate::context::RenderOptions;
    use crate::custom::{
        ChildPos, ComponentLookup, ComponentRegistry, CustomComponent, HeadPluginError, HostNode,
        Layout, NodeProps, PluginGlobals,
    };

    const BODY_OPEN: &str = "<mjml><mj-body><mj-section><mj-column>";
    const BODY_CLOSE: &str = "</mj-column></mj-section></mj-body></mjml>";
    const CELL_ATTRS: &str =
        " css-class=\"a b\" align=\"right\" padding=\"4px\" container-background-color=\"#eee\"";

    /// Each leaf as `(tag, rest)`: the source is `<{tag}{attrs}{rest}`, so attributes
    /// can be spliced in after the tag name.
    const LEAVES: &[(&str, &str)] = &[
        ("mj-text", ">x</mj-text>"),
        ("mj-image", " src=\"https://x.test/a.png\" />"),
        ("mj-button", " href=\"https://x.test\">b</mj-button>"),
        ("mj-divider", " />"),
        ("mj-spacer", " />"),
        ("mj-table", "><tr><td>x</td></tr></mj-table>"),
        (
            "mj-social",
            "><mj-social-element name=\"github\" href=\"https://x.test\">g</mj-social-element></mj-social>",
        ),
        (
            "mj-navbar",
            "><mj-navbar-link href=\"https://x.test\">n</mj-navbar-link></mj-navbar>",
        ),
        (
            "mj-carousel",
            "><mj-carousel-image src=\"https://x.test/a.png\" /></mj-carousel>",
        ),
        (
            "mj-accordion",
            "><mj-accordion-element><mj-accordion-title>t</mj-accordion-title><mj-accordion-text>x</mj-accordion-text></mj-accordion-element></mj-accordion>",
        ),
        ("mj-badge", " />"),
    ];

    /// A Tier 1 leaf.
    struct Badge;

    impl CustomComponent for Badge {
        fn tag(&self) -> &str {
            "mj-badge"
        }

        fn render(&self, cx: &mut ComponentCx<'_, '_>) -> Result<(), Diagnostic> {
            cx.write("<span>b</span>");
            Ok(())
        }
    }

    /// A Tier 2 container.
    struct Frame;

    impl CustomComponent for Frame {
        fn tag(&self) -> &str {
            "mj-frame"
        }

        fn is_container(&self) -> bool {
            true
        }

        fn render(&self, cx: &mut ComponentCx<'_, '_>) -> Result<(), Diagnostic> {
            cx.write("<div class=\"frame\">");
            cx.render_children()?;
            cx.write("</div>");
            Ok(())
        }
    }

    fn registry() -> ComponentRegistry {
        ComponentRegistry::new().with(Badge).with(Frame)
    }

    fn in_column(leaves: &str) -> String {
        format!("{BODY_OPEN}{leaves}{BODY_CLOSE}")
    }

    /// A fresh context per render keeps carousel and navbar ids equal across renders.
    fn context<'a>(document: &Document<'a>, registry: &'a ComponentRegistry) -> RenderContext<'a> {
        let (semantic, _) = Semantic::build_with_fonts(document, None);
        let mut ctx = RenderContext::new(RenderOptions::default(), semantic);
        ctx.set_components(registry);
        ctx
    }

    /// The element at `path`, as element child indices from `mj-body`.
    fn find<'a>(document: &Document<'a>, path: &[usize]) -> &'a Element<'a> {
        let root = document.root_element().expect("mjml root");
        let mut el = root
            .element_children()
            .find(|el| el.tag == MjmlTag::MjBody)
            .expect("mj-body");
        for &index in path {
            el = el.element_children().nth(index).expect("element at path");
        }
        el
    }

    /// The first column child rendered owned and bare, each in its own context.
    fn render_both(src: &str) -> (String, String) {
        let allocator = Allocator::new();
        let document = mjmx_parser::parse(src, &allocator).document;
        let reg = registry();
        let element = find(&document, &[0, 0, 0]);

        let mut owned = String::new();
        render_element(element, &mut context(&document, &reg), &mut owned).expect("owned");
        let mut bare = String::new();
        render_bare(element, &mut context(&document, &reg), &mut bare).expect("bare");
        (owned, bare)
    }

    fn assert_owned_is_cell_around_bare(owned: &str, bare: &str) {
        assert!(
            owned.starts_with("<td"),
            "owned output opens the cell: {owned}"
        );
        let open = &owned[..=owned.find('>').expect("cell open tag")];
        assert_eq!(owned, format!("{open}{bare}</td>"));
    }

    #[test]
    fn bare_is_owned_without_the_cell() {
        for (tag, rest) in LEAVES {
            let (owned, bare) = render_both(&in_column(&format!("<{tag}{rest}")));
            assert_owned_is_cell_around_bare(&owned, &bare);
        }
    }

    #[test]
    fn bare_drops_a_cell_built_from_cell_attributes() {
        for (tag, rest) in LEAVES {
            let (owned, bare) = render_both(&in_column(&format!("<{tag}{CELL_ATTRS}{rest}")));
            assert_owned_is_cell_around_bare(&owned, &bare);
        }
    }

    #[test]
    fn bare_keeps_inner_content() {
        let (_, text) = render_both(&in_column("<mj-text height=\"40px\">x</mj-text>"));
        assert!(text.contains("<!--[if mso | IE]><table"), "{text}");

        let (_, image) = render_both(&in_column(
            "<mj-image src=\"https://x.test/a.png\" href=\"https://x.test\" />",
        ));
        assert!(image.contains("<a href=\"https://x.test\""), "{image}");
    }

    #[test]
    fn cell_mode_is_one_shot() {
        let allocator = Allocator::new();
        let src = in_column("<mj-text>a</mj-text><mj-text>b</mj-text>");
        let document = mjmx_parser::parse(&src, &allocator).document;
        let reg = registry();
        let mut ctx = context(&document, &reg);

        let mut first = String::new();
        render_bare(find(&document, &[0, 0, 0]), &mut ctx, &mut first).expect("bare");
        assert_eq!(ctx.cell_mode, CellMode::Own);

        let mut second = String::new();
        render_element(find(&document, &[0, 0, 1]), &mut ctx, &mut second).expect("owned");
        assert!(second.starts_with("<td"), "{second}");
    }

    #[test]
    fn bare_leaf_keeps_its_children() {
        let (owned, bare) = render_both(&in_column(
            "<mj-social><mj-social-element name=\"github\" href=\"https://x.test\">g</mj-social-element></mj-social>",
        ));
        assert!(bare.contains("https://x.test"), "{bare}");
        assert!(owned.contains(&bare));
    }

    #[test]
    fn bare_leaves_non_leaves_alone() {
        for src in [
            "<mj-frame><mj-text>x</mj-text></mj-frame>",
            "<mj-raw><p>x</p></mj-raw>",
        ] {
            let allocator = Allocator::new();
            let src = in_column(src);
            let document = mjmx_parser::parse(&src, &allocator).document;
            let reg = registry();
            let element = find(&document, &[0, 0, 0]);

            let mut owned = String::new();
            render_element(element, &mut context(&document, &reg), &mut owned).expect("owned");
            let mut ctx = context(&document, &reg);
            let mut bare = String::new();
            render_bare(element, &mut ctx, &mut bare).expect("bare");

            assert_eq!(bare, owned);
            assert_eq!(ctx.cell_mode, CellMode::Own);
        }

        let (frame, _) = render_both(&in_column("<mj-frame><mj-text>x</mj-text></mj-frame>"));
        assert!(frame.contains("<td"), "{frame}");
    }

    #[test]
    fn bare_unknown_tag_errors_without_setting_the_mode() {
        let allocator = Allocator::new();
        let src = in_column("<mj-nope />");
        let document = mjmx_parser::parse(&src, &allocator).document;
        let reg = registry();
        let mut ctx = context(&document, &reg);

        let err = render_bare(find(&document, &[0, 0, 0]), &mut ctx, &mut String::new())
            .expect_err("unknown tag");
        assert!(
            err.message.contains("not a recognized MJML component"),
            "{}",
            err.message
        );
        assert_eq!(ctx.cell_mode, CellMode::Own);
    }

    const NEST: &str = "<mjml><mj-body><mj-frame><mj-section><mj-column><mj-text> x </mj-text></mj-column></mj-section><!-- c --><mj-wrapper> a <mj-section></mj-section> b </mj-wrapper><mj-badge /></mj-frame></mj-body></mjml>";

    fn nodes_with(src: &str, keep_comments: bool) -> Vec<(i64, String, String, usize)> {
        let allocator = Allocator::new();
        let document = mjmx_parser::parse(src, &allocator).document;
        let reg = registry();
        let (semantic, _) = Semantic::build_with_fonts(&document, None);
        let options = RenderOptions {
            keep_comments,
            ..RenderOptions::default()
        };
        let mut ctx = RenderContext::new(options, semantic);
        ctx.set_components(&reg);
        let mut buf = String::new();
        let mut cx = ComponentCx::new(find(&document, &[0]), &mut ctx, &mut buf);
        let mut flat = Vec::new();
        let mut stack: Vec<_> = cx.child_nodes().into_iter().rev().collect();
        while let Some(node) = stack.pop() {
            flat.push((
                node.id,
                node.tag.to_string(),
                node.content.clone(),
                node.children.len(),
            ));
            stack.extend(node.children.into_iter().rev());
        }
        flat
    }

    #[test]
    fn child_nodes_number_the_subtree_in_pre_order() {
        let flat = nodes_with(NEST, true);
        let ids: Vec<_> = flat
            .iter()
            .map(|(id, tag, ..)| (*id, tag.as_str()))
            .collect();
        assert_eq!(
            ids,
            [
                (0, "mj-section"),
                (1, "mj-column"),
                (2, "mj-text"),
                (-1, "mj-raw"),
                (3, "mj-wrapper"),
                (4, "mj-section"),
                (5, "mj-badge"),
            ]
        );
        assert_eq!(flat[2].2, "x", "ending tag body is trimmed");
        assert_eq!(flat[3].2, "<!-- c -->");
        assert_eq!(flat[4].2, "ab", "text runs are trimmed and joined");
        assert_eq!(flat[0].3, 1);
    }

    #[test]
    fn child_nodes_drop_comments_without_keep_comments() {
        let flat = nodes_with(NEST, false);
        assert!(flat.iter().all(|(_, tag, ..)| tag != "mj-raw"), "{flat:?}");
        assert_eq!(flat.len(), 6);
    }

    #[test]
    fn child_nodes_carry_the_attribute_layers() {
        let allocator = Allocator::new();
        let src = "<mjml><mj-head><mj-attributes><mj-all padding=\"1px\" /><mj-text color=\"red\" /></mj-attributes></mj-head><mj-body><mj-frame><mj-text align=\"left\">x</mj-text></mj-frame></mj-body></mjml>";
        let document = mjmx_parser::parse(src, &allocator).document;
        let reg = registry();
        let mut ctx = context(&document, &reg);
        let mut buf = String::new();
        let mut cx = ComponentCx::new(find(&document, &[0]), &mut ctx, &mut buf);
        let nodes = cx.child_nodes();
        let attrs = &nodes[0].attrs;
        assert_eq!(attrs.raw, [("align", "left")]);
        assert_eq!(attrs.global, [("padding", "1px")]);
        assert!(
            attrs
                .attributes
                .iter()
                .any(|(n, v)| *n == "color" && v == "red")
        );
    }

    /// Render node `id` through the first body child, from a cell parent at width 321.
    fn render_node_at(src: &str, id: i64, width: &str) -> (Result<String, Diagnostic>, String) {
        render_node_with(src, id, width, None)
    }

    /// [`render_node_at`] with mjml's props for a column or group.
    fn render_node_with(
        src: &str,
        id: i64,
        width: &str,
        props: Option<NodeProps>,
    ) -> (Result<String, Diagnostic>, String) {
        let allocator = Allocator::new();
        let document = mjmx_parser::parse(src, &allocator).document;
        let reg = registry();
        let mut ctx = context(&document, &reg);
        ctx.parent = ParentKind::Cell;
        ctx.container_width = 321;
        let mut buf = String::new();
        let mut cx = ComponentCx::new(find(&document, &[0]), &mut ctx, &mut buf);
        let _ = cx.child_nodes();
        let result = cx.render_node(id, width, props);
        assert_eq!(ctx.parent, ParentKind::Cell, "parent restored");
        assert_eq!(ctx.container_width, 321, "width restored");
        (result, buf)
    }

    #[test]
    fn render_node_is_the_owned_render_without_its_cell() {
        let src = "<mjml><mj-body><mj-frame><mj-text padding=\"4px\">x</mj-text></mj-frame></mj-body></mjml>";
        let (bare, written) = render_node_at(src, 0, "600px");
        let bare = bare.expect("render");
        assert!(written.is_empty(), "nothing reaches the component's buffer");

        let allocator = Allocator::new();
        let document = mjmx_parser::parse(src, &allocator).document;
        let reg = registry();
        let mut owned = String::new();
        render_element(
            find(&document, &[0, 0]),
            &mut context(&document, &reg),
            &mut owned,
        )
        .expect("owned");
        assert_owned_is_cell_around_bare(&owned, &bare);
    }

    #[test]
    fn render_node_uses_the_container_width() {
        let src = "<mjml><mj-body><mj-frame><mj-image src=\"https://x.test/i.png\" /></mj-frame></mj-body></mjml>";
        let (html, _) = render_node_at(src, 0, "300px");
        let html = html.expect("render");
        assert!(html.contains("width=\"250\""), "{html}");
    }

    #[test]
    fn render_node_refuses_bad_requests() {
        let src = "<mjml><mj-body><mj-frame><mj-section><mj-column><mj-text>x</mj-text></mj-column></mj-section><mj-badge /></mj-frame></mj-body></mjml>";
        for (id, width, message) in [
            (-1, "600px", "no MJML node has id -1"),
            (9, "600px", "no MJML node has id 9"),
            (
                1,
                "600px",
                "<mj-column> under a plugin needs a sibling count",
            ),
            (3, "600px", "renders inside the plugin host"),
            (0, "auto", "has no leading number"),
        ] {
            let (result, _) = render_node_at(src, id, width);
            let err = result.expect_err(message);
            assert!(err.message.contains(message), "{id}: {}", err.message);
        }
    }

    const PLUGIN_COLUMNS: &str = "<mjml><mj-head><mj-attributes><mj-column vertical-align=\"middle\" /></mj-attributes></mj-head><mj-body><mj-frame><mj-column><mj-text>a</mj-text></mj-column><mj-column width=\"200px\"><mj-text>b</mj-text></mj-column><mj-group><mj-column><mj-text>c</mj-text></mj-column></mj-group></mj-frame></mj-body></mjml>";

    fn two() -> Option<NodeProps> {
        Some(NodeProps {
            non_raw_siblings: 2,
        })
    }

    #[test]
    fn render_node_lays_out_columns_with_props() {
        let (html, _) = render_node_with(PLUGIN_COLUMNS, 0, "600px", two());
        let html = html.expect("column");
        assert!(
            html.contains("class=\"mj-column-per-50 mj-outlook-group-fix\""),
            "{html}"
        );

        let (html, _) = render_node_with(PLUGIN_COLUMNS, 2, "600px", two());
        assert!(html.expect("wide").contains("mj-column-px-200"));

        let (html, _) = render_node_with(PLUGIN_COLUMNS, 4, "600px", two());
        assert!(html.expect("group").contains("mj-column-per-50"));
    }

    #[test]
    fn render_node_needs_a_positive_count_for_columns_and_groups() {
        for (id, props) in [
            (0, None),
            (
                0,
                Some(NodeProps {
                    non_raw_siblings: 0,
                }),
            ),
            (4, None),
            (
                4,
                Some(NodeProps {
                    non_raw_siblings: 0,
                }),
            ),
        ] {
            let (result, _) = render_node_with(PLUGIN_COLUMNS, id, "600px", props);
            let err = result.expect_err("missing count");
            assert!(
                err.message.contains("needs a sibling count"),
                "{}",
                err.message
            );
        }
    }

    type SpotLog = std::sync::Arc<std::sync::Mutex<Vec<Option<ChildPos>>>>;

    /// Records the child position it was given; renders its children as columns.
    struct Spot(SpotLog);

    impl CustomComponent for Spot {
        fn tag(&self) -> &str {
            "mj-spot"
        }

        fn cell_from_parent(&self) -> bool {
            true
        }

        fn render(&self, cx: &mut ComponentCx<'_, '_>) -> Result<(), Diagnostic> {
            self.0.lock().expect("spot").push(cx.child_pos());
            if cx.has_element_children() {
                let nodes = cx.child_nodes();
                for node in nodes {
                    let html = cx.render_node(
                        node.id,
                        "300px",
                        Some(NodeProps {
                            non_raw_siblings: 1,
                        }),
                    )?;
                    cx.write(&html);
                }
            }
            Ok(())
        }
    }

    /// Render `src` with `mj-spot` registered: the HTML and each position it saw.
    fn spot_render(src: &str) -> (Result<String, Vec<Diagnostic>>, Vec<Option<ChildPos>>) {
        let allocator = Allocator::new();
        let document = mjmx_parser::parse(src, &allocator).document;
        let log = SpotLog::default();
        let reg = ComponentRegistry::new().with(Spot(log.clone()));
        let rendered = crate::render_document_with_inline_css_and_components(
            &document,
            &RenderOptions::default(),
            Some(&reg),
            Some(&allocator),
        )
        .map(|(html, _, _)| html);
        let seen = log.lock().expect("log").clone();
        (rendered, seen)
    }

    #[test]
    fn child_pos_reaches_the_plugin_child_only() {
        let (html, seen) = spot_render(
            "<mjml><mj-body><mj-section><mj-spot><mj-column><mj-spot /></mj-column></mj-spot><mj-column><mj-text>c</mj-text></mj-column></mj-section></mj-body></mjml>",
        );
        let html = html.expect("renders");
        assert_eq!(
            seen,
            [
                Some(ChildPos {
                    index: 0,
                    sibling: 2,
                    non_raw_siblings: 2,
                    layout: Layout::Section,
                }),
                None,
            ],
            "the leaf inside the plugin's column sees no position"
        );
        // The section's own column shares the row with the plugin.
        assert!(html.contains("mj-column-per-50"), "{html}");
    }

    #[test]
    fn raw_and_comments_do_not_change_the_count() {
        let (html, _) = spot_render(
            "<mjml><mj-body><mj-section><mj-spot /><mj-raw><p>r</p></mj-raw><!-- c --><mj-column><mj-text>c</mj-text></mj-column></mj-section></mj-body></mjml>",
        );
        let html = html.expect("renders");
        assert!(html.contains("mj-column-per-50"), "{html}");
    }

    #[test]
    fn group_and_wrapper_positions() {
        let (_, seen) = spot_render(
            "<mjml><mj-body><mj-section><mj-group><mj-spot /><mj-column><mj-text>c</mj-text></mj-column></mj-group></mj-section><mj-wrapper padding=\"10px\"><mj-spot /></mj-wrapper></mj-body></mjml>",
        );
        assert_eq!(
            seen,
            [
                Some(ChildPos {
                    index: 0,
                    sibling: 2,
                    non_raw_siblings: 2,
                    layout: Layout::Group {
                        width: 600,
                        siblings: 1,
                    },
                }),
                Some(ChildPos {
                    index: 0,
                    sibling: 1,
                    non_raw_siblings: 1,
                    layout: Layout::Wrapper { width: 600 },
                }),
            ]
        );
    }

    #[test]
    fn a_gutter_around_a_plugin_is_refused() {
        for src in [
            "<mjml><mj-body><mj-section gutter=\"10px\"><mj-spot /></mj-section></mj-body></mjml>",
            "<mjml><mj-body><mj-wrapper gutter=\"10px\"><mj-spot /></mj-wrapper></mj-body></mjml>",
        ] {
            let (result, _) = spot_render(src);
            let err = result.expect_err(src);
            assert!(
                err[0].message.contains("gutter through a plugin"),
                "{src}: {err:?}"
            );
        }
    }

    #[test]
    fn render_node_restores_state_after_a_render_error() {
        let src = "<mjml><mj-body><mj-frame><mj-section><mj-column><mj-nope /></mj-column></mj-section></mj-frame></mj-body></mjml>";
        let (result, _) = render_node_at(src, 0, "600px");
        let err = result.expect_err("unknown grandchild");
        assert!(err.message.contains("not a recognized"), "{}", err.message);
    }

    #[test]
    fn render_children_sets_and_restores_the_parent() {
        let allocator = Allocator::new();
        let src = in_column("<mj-text>x</mj-text>");
        let document = mjmx_parser::parse(&src, &allocator).document;
        let reg = registry();
        let mut ctx = context(&document, &reg);
        let mut seen = Vec::new();
        render_children(
            find(&document, &[0, 0]),
            ParentKind::Cell,
            &mut ctx,
            &mut String::new(),
            |_, ctx, _| {
                seen.push(ctx.parent);
                Err(Diagnostic::error("stop"))
            },
        )
        .expect_err("stop");
        assert_eq!(seen, [ParentKind::Cell]);
        assert_eq!(ctx.parent, ParentKind::Body);
    }

    /// Renders a fragment through itself, to reach the depth cap.
    struct Loop;

    impl CustomComponent for Loop {
        fn tag(&self) -> &str {
            "mj-loop"
        }

        fn render(&self, cx: &mut ComponentCx<'_, '_>) -> Result<(), Diagnostic> {
            let html = cx.render_mjml("mj-loop", "<mj-loop />", "600px")?;
            cx.write(&html);
            Ok(())
        }
    }

    const FRAME_DOC: &str =
        "<mjml><mj-body><mj-frame><mj-text>x</mj-text></mj-frame></mj-body></mjml>";

    struct Fragment {
        result: Result<String, Diagnostic>,
        span: mjmx_span::Span,
        restored: bool,
        media: Vec<(String, String)>,
    }

    /// `render_mjml` through the doc's first body child, from a cell parent at width
    /// 321 with comments off; `arena` decides whether the context gets the allocator.
    fn fragment(mjml: &str, width: &str, arena: bool, depth: u32) -> Fragment {
        fragment_in(FRAME_DOC, mjml, width, arena, depth)
    }

    /// [`fragment`] through the first body child of `doc`.
    fn fragment_in(doc: &str, mjml: &str, width: &str, arena: bool, depth: u32) -> Fragment {
        let allocator = Allocator::new();
        let document = mjmx_parser::parse(doc, &allocator).document;
        let reg = ComponentRegistry::new().with(Badge).with(Frame).with(Loop);
        let (semantic, _) = Semantic::build_with_fonts(&document, None);
        let options = RenderOptions {
            keep_comments: false,
            ..RenderOptions::default()
        };
        let mut ctx = RenderContext::new(options, semantic);
        ctx.set_components(&reg);
        if arena {
            ctx.set_allocator(&allocator);
        }
        ctx.parent = ParentKind::Cell;
        ctx.container_width = 321;
        ctx.fragment_depth = depth;
        let element = find(&document, &[0]);
        let mut buf = String::new();
        let result = ComponentCx::new(element, &mut ctx, &mut buf).render_mjml("mj-x", mjml, width);
        let restored = ctx.parent == ParentKind::Cell
            && ctx.container_width == 321
            && !ctx.options.keep_comments
            && ctx.fragment_depth == depth
            && buf.is_empty();
        let media = ctx
            .media_queries()
            .iter()
            .map(|m| (m.class.clone(), m.body.clone()))
            .collect();
        Fragment {
            result,
            span: element.span(),
            restored,
            media,
        }
    }

    fn fragment_err(mjml: &str) -> (Diagnostic, mjmx_span::Span) {
        let out = fragment(mjml, "600px", true, 0);
        assert!(out.restored, "state restored after an error");
        (out.result.expect_err(mjml), out.span)
    }

    #[test]
    fn render_mjml_equals_the_bare_render() {
        let out = fragment("<mj-text>x</mj-text>", "600px", true, 0);
        assert!(out.restored);
        let html = out.result.expect("fragment");
        let (bare, _) = render_node_at(FRAME_DOC, 0, "600px");
        assert_eq!(html, bare.expect("bare"));
    }

    #[test]
    fn render_mjml_keeps_comments_and_drops_includes() {
        let out = fragment(
            "<!-- c --><mj-section><mj-include path=\"x.mjml\" /><mj-column><mj-text>t</mj-text></mj-column></mj-section>",
            "600px",
            true,
            0,
        );
        assert!(out.restored);
        let html = out.result.expect("fragment");
        assert!(html.starts_with("<!-- c -->"), "{html}");
        assert!(html.contains(">t</div>"), "{html}");
    }

    #[test]
    fn render_mjml_relabels_onto_the_component() {
        let (err, span) = fragment_err("<mj-nope />");
        assert!(
            err.message
                .starts_with("in MJML returned by <mj-x>: <mj-nope> is not a recognized"),
            "{}",
            err.message
        );
        assert_eq!(err.labels.len(), 1);
        assert_eq!(err.labels[0].span, span);
        assert_eq!(err.labels[0].message, "plugin component");
        assert!(err.help.is_some(), "help kept");
    }

    #[test]
    fn render_mjml_refuses_bad_input() {
        for (mjml, message) in [
            (
                "<mj-group></mj-group>",
                "a group at the top of a fragment is not supported",
            ),
            ("<mj-text>", "in MJML returned by <mj-x>: "),
        ] {
            let (err, _) = fragment_err(mjml);
            assert!(err.message.contains(message), "{mjml}: {}", err.message);
            assert!(err.message.starts_with("in MJML returned by <mj-x>: "));
        }
    }

    #[test]
    fn render_mjml_needs_an_arena_and_a_width() {
        let out = fragment("<mj-text>x</mj-text>", "600px", false, 0);
        assert!(out.restored);
        let err = out.result.expect_err("no arena");
        assert!(
            err.message.contains("umbrella render path"),
            "{}",
            err.message
        );

        let out = fragment("<mj-text>x</mj-text>", "wide", true, 0);
        assert!(out.restored);
        let err = out.result.expect_err("bad width");
        assert!(err.message.contains("no leading number"), "{}", err.message);
    }

    #[test]
    fn render_mjml_stops_at_the_depth_cap() {
        let out = fragment("<mj-text>x</mj-text>", "600px", true, 32);
        assert!(out.restored);
        let err = out.result.expect_err("cap");
        assert!(
            err.message.contains("nested more than 32 levels"),
            "{}",
            err.message
        );

        let (err, span) = fragment_err("<mj-loop />");
        let prefix = "in MJML returned by <mj-loop>: ";
        assert!(
            err.message
                .starts_with(&format!("in MJML returned by <mj-x>: {prefix}{prefix}")),
            "{}",
            err.message
        );
        assert!(
            err.message
                .ends_with("renderMJML nested more than 32 levels"),
            "{}",
            err.message
        );
        assert_eq!(err.labels[0].span, span);
    }

    #[test]
    fn absent_width_is_mjml_nan() {
        let width = ColumnWidth::without_props(None);
        assert_eq!(width, ColumnWidth::Absent);
        assert_eq!(width.class(), "mj-column-px-NaN");
        assert_eq!(width.unit(), "NaN%");
        assert!(width.value().is_nan());
        assert_eq!(
            width.media_query_body(),
            "width: NaNNaN% !important;\n        max-width: NaNNaN%;"
        );
        assert_eq!(
            ColumnWidth::without_props(Some("50%")),
            ColumnWidth::Pct(50.0)
        );
    }

    #[test]
    fn fragment_column_without_props_renders_nan() {
        let out = fragment(
            "<mj-column><mj-text>a</mj-text></mj-column>",
            "600px",
            true,
            0,
        );
        assert!(out.restored);
        let html = out.result.expect("fragment");
        assert!(
            html.contains("class=\"mj-column-px-NaN mj-outlook-group-fix\""),
            "{html}"
        );
        assert!(html.contains("width:100%;"), "{html}");
        assert!(html.contains(">a</div>"), "{html}");
        assert_eq!(
            out.media,
            [(
                "mj-column-px-NaN".to_string(),
                "width: NaNNaN% !important;\n        max-width: NaNNaN%;".to_string()
            )]
        );
    }

    #[test]
    fn fragment_column_takes_its_cascaded_width() {
        let out = fragment("<mj-column width=\"50%\"></mj-column>", "600px", true, 0);
        assert!(out.result.expect("fragment").contains("mj-column-per-50"));

        let doc = "<mjml><mj-head><mj-attributes><mj-column width=\"200px\" /></mj-attributes></mj-head><mj-body><mj-frame><mj-text>x</mj-text></mj-frame></mj-body></mjml>";
        let out = fragment_in(doc, "<mj-column></mj-column>", "600px", true, 0);
        assert!(out.result.expect("fragment").contains("mj-column-px-200"));
    }

    fn content_of(src: &str, path: &[usize]) -> String {
        let allocator = Allocator::new();
        let document = mjmx_parser::parse(src, &allocator).document;
        let reg = registry();
        let mut ctx = context(&document, &reg);
        let mut buf = String::new();
        ComponentCx::new(find(&document, path), &mut ctx, &mut buf).content()
    }

    #[test]
    fn content_follows_mjml_parser() {
        let ending = "<mjml><mj-body><mj-frame><mj-text>  a <b>b</b>  </mj-text></mj-frame></mj-body></mjml>";
        assert_eq!(content_of(ending, &[0, 0]), "a <b>b</b>");
        let runs =
            "<mjml><mj-body><mj-frame>  one <mj-text>x</mj-text> two  </mj-frame></mj-body></mjml>";
        assert_eq!(content_of(runs, &[0]), "onetwo");
        assert_eq!(content_of(FRAME_DOC, &[0]), "");
    }

    /// What a head plugin run saw: each node as (tag, inline attributes, content), and
    /// the globals.
    type HeadSeen = Vec<(String, Vec<(String, String)>, String, u32, Vec<String>)>;

    /// A lookup with head tags that records each head run, optionally failing.
    #[derive(Debug, Default)]
    struct HeadLookup {
        seen: std::sync::Mutex<HeadSeen>,
        fail_at: Option<usize>,
    }

    impl ComponentLookup for HeadLookup {
        fn get(&self, _tag: &str) -> Option<&dyn CustomComponent> {
            None
        }

        fn names(&self) -> Vec<&str> {
            Vec::new()
        }

        fn head_tags(&self) -> Vec<&str> {
            vec!["mj-hd", "mj-hd-two"]
        }

        fn run_head_plugins(
            &self,
            nodes: &[HostNode<'_>],
            globals: &PluginGlobals<'_>,
        ) -> Result<(), HeadPluginError> {
            let mut seen = self.seen.lock().expect("seen");
            for node in nodes {
                let attrs = node
                    .attrs
                    .attributes
                    .iter()
                    .map(|(n, v)| ((*n).to_string(), v.to_string()))
                    .collect();
                assert!(node.attrs.global.is_empty() && node.attrs.raw.is_empty());
                assert_eq!(node.id, -1);
                seen.push((
                    node.tag.to_string(),
                    attrs,
                    node.content.clone(),
                    globals.breakpoint,
                    globals
                        .classes
                        .iter()
                        .map(|(name, _)| name.clone())
                        .collect(),
                ));
            }
            match self.fail_at {
                Some(index) => Err(HeadPluginError {
                    index: Some(index),
                    diagnostic: Diagnostic::error("head failed"),
                }),
                None => Ok(()),
            }
        }
    }

    fn head_run(src: &str, lookup: &HeadLookup) -> Result<String, Vec<Diagnostic>> {
        let allocator = Allocator::new();
        let document = mjmx_parser::parse(src, &allocator).document;
        crate::render_document_with_inline_css_and_components(
            &document,
            &RenderOptions::default(),
            Some(lookup),
            Some(&allocator),
        )
        .map(|(html, _, _)| html)
    }

    const HEAD_DOC: &str = "<mjml><mj-head><mj-breakpoint width=\"500px\" /><mj-attributes><mj-hd color=\"red\" /><mj-class name=\"k\" size=\"1\" /></mj-attributes><mj-hd mj-class=\"k\" label=\"one\" /><mj-title>t</mj-title><mj-hd-two>  body  </mj-hd-two></mj-head><mj-body></mj-body></mjml>";

    #[test]
    fn head_plugins_run_in_order_with_inline_attributes() {
        let lookup = HeadLookup::default();
        head_run(HEAD_DOC, &lookup).expect("renders");
        let seen = lookup.seen.lock().expect("seen").clone();
        let attrs = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
                .collect()
        };
        assert_eq!(
            seen,
            [
                (
                    "mj-hd".to_string(),
                    attrs(&[("mj-class", "k"), ("label", "one")]),
                    String::new(),
                    500,
                    vec!["k".to_string()],
                ),
                (
                    "mj-hd-two".to_string(),
                    attrs(&[]),
                    "body".to_string(),
                    500,
                    vec!["k".to_string()],
                ),
            ]
        );
    }

    #[test]
    fn head_plugins_are_skipped_without_any() {
        let lookup = HeadLookup::default();
        head_run(
            "<mjml><mj-head><mj-title>t</mj-title></mj-head><mj-body></mj-body></mjml>",
            &lookup,
        )
        .expect("renders");
        assert!(lookup.seen.lock().expect("seen").is_empty());
    }

    #[test]
    fn a_head_failure_is_labelled_on_its_element() {
        let lookup = HeadLookup {
            fail_at: Some(1),
            ..HeadLookup::default()
        };
        let err = head_run(HEAD_DOC, &lookup).expect_err("fails");
        let start = err[0].labels[0].span.start as usize;
        assert!(HEAD_DOC[start..].starts_with("<mj-hd-two"), "{err:?}");
    }

    #[test]
    fn add_media_query_uses_the_column_rule_format() {
        let allocator = Allocator::new();
        let document = mjmx_parser::parse(FRAME_DOC, &allocator).document;
        let reg = registry();
        let mut ctx = context(&document, &reg);
        let mut buf = String::new();
        let mut cx = ComponentCx::new(find(&document, &[0]), &mut ctx, &mut buf);
        cx.add_media_query("mj-x-50", "50", "%");
        cx.add_media_query("mj-x-nan", "NaN", "NaN%");
        let media: Vec<(String, String)> = ctx
            .media_queries()
            .iter()
            .map(|m| (m.class.clone(), m.body.clone()))
            .collect();
        assert_eq!(
            media,
            [
                (
                    "mj-x-50".to_string(),
                    ColumnWidth::Pct(50.0).media_query_body()
                ),
                (
                    "mj-x-nan".to_string(),
                    ColumnWidth::Absent.media_query_body()
                ),
            ]
        );
    }
}
