//! `<mj-group>` — columns kept side-by-side (no mobile stacking).
//!
//! A group is one cell of its section's ghost row, and manages its own child columns'
//! Outlook ghost table internally. Its child columns render as normal column `<div>`s
//! (their percentage is taken against the *group* width, not the section), while the
//! group's own class/width is a percentage of the section.

use mjmx_ast::Element;
use mjmx_syntax::MjmlTag;
use std::fmt::Write;

use crate::components::css_class::{append_css_class, css_class};
use crate::components::{Column, ColumnWidth, Gutter};
use crate::context::{ParentKind, RenderContext};
use crate::custom::{ChildPos, Layout};
use crate::render::{
    Render, RenderResult, is_plugin_child, push_decl, render_children, render_element,
};

/// Renderer for `<mj-group>`.
pub struct Group<'a> {
    element: &'a Element<'a>,
    /// The number of non-raw layout siblings in the parent section (the group's share
    /// of the section is `100 / siblings` percent).
    siblings: u32,
    /// The parent section's `gutter` (v5 only), forwarded to the group's own columns —
    /// mjml keeps `context.gutter` across the group but overrides `context.direction`
    /// with the group's. `None` under V4 / no gutter (every gutter branch is inert).
    section_gutter: Option<&'a str>,
}

impl<'a> Group<'a> {
    /// Wrap an `<mj-group>` element, given the parent section's layout-child count and
    /// (v5) the section gutter to hand down to its columns.
    #[must_use]
    pub fn new(element: &'a Element<'a>, siblings: u32, section_gutter: Option<&'a str>) -> Self {
        Self {
            element,
            siblings,
            section_gutter,
        }
    }
}

impl<'a> Render<'a> for Group<'a> {
    fn render(&self, ctx: &mut RenderContext<'a>, buf: &mut String) -> RenderResult {
        // The group's width as a percentage of its section, and in pixels (its share of
        // the section content box). Integer math is exact for the divisors mjml emits.
        let gpct = 100 / self.siblings;
        let group_width = ctx.container_width / self.siblings;

        // The group registers its own responsive class first (before its columns), so
        // the head lists `mj-column-per-{gpct}` ahead of the column rules.
        let class = format!("mj-column-per-{gpct}");
        ctx.add_media_query(
            &class,
            format!("width: {gpct}% !important;\n        max-width: {gpct}%;"),
        );

        let direction = ctx
            .semantic
            .attribute(self.element, "direction", Some("ltr"))
            .unwrap_or("ltr");
        // vertical-align and background-color have no default: emitted only when set.
        let vertical_align = ctx.semantic.attribute(self.element, "vertical-align", None);
        let background_color = ctx
            .semantic
            .attribute(self.element, "background-color", None);

        // The group div is always inline-block at 100% (its outer ghost cell sizes it);
        // note `font-size:0`/`line-height:0` (not `0px`), unlike a column.
        let mut div_style = format!(
            "font-size:0;line-height:0;text-align:left;display:inline-block;width:100%;direction:{direction};"
        );
        if let Some(va) = vertical_align {
            push_decl(&mut div_style, "vertical-align", va);
        }
        if let Some(bg) = background_color {
            push_decl(&mut div_style, "background-color", bg);
        }
        // mjml's `render`: `${getColumnClass()} mj-outlook-group-fix` + `css-class`.
        let div_class = append_css_class(
            &format!("{class} mj-outlook-group-fix"),
            css_class(ctx, self.element).as_deref(),
        );
        buf.push_str("<div class=\"");
        buf.push_str(&div_class);
        buf.push_str("\" style=\"");
        buf.push_str(&div_style);
        buf.push_str("\">");

        // The group's own Outlook ghost table holding one cell per column; it carries
        // the group background as a `bgcolor`.
        let mso_bgcolor = background_color
            .map(|bg| format!("bgcolor=\"{bg}\" "))
            .unwrap_or_default();
        buf.push_str("<!--[if mso | IE]><table ");
        buf.push_str(&mso_bgcolor);
        buf.push_str("border=\"0\" cellpadding=\"0\" cellspacing=\"0\" role=\"presentation\" ><tr><![endif]-->");

        // Columns and plugin tags, mjml's `nonRawSiblings` for the group's children.
        let columns: Vec<&Element> = self
            .element
            .element_children()
            .filter(|el| el.tag == MjmlTag::MjColumn || is_plugin_child(el, ctx))
            .collect();
        let num = columns.len().max(1) as u32;
        let group_parent_width = ctx.container_width;
        // Position tracking for the columns' gutter `first`/`last` (mjml counts raw
        // children too). The group's own `direction` governs its columns' gutter, not the
        // section's.
        let total_children = self.element.element_children().count() as u32;
        let mut child_index = 0u32;

        // Columns size against the group width, not the section.
        let saved = ctx.container_width;
        ctx.container_width = group_width;
        render_children(
            self.element,
            ParentKind::Layout,
            ctx,
            buf,
            |col, ctx, buf| {
                let index = child_index;
                child_index += 1;
                // Only columns are laid out in a group. Any other child is a raw element
                // (mjml's `isRawElement`, i.e. mj-raw), which mjml's `renderChildren` emits
                // directly between the group's ghost cells rather than in one of its own.
                if col.tag != MjmlTag::MjColumn {
                    // A plugin child writes mjml's group cell itself, from its position.
                    if is_plugin_child(col, ctx) {
                        ctx.child_pos = Some(ChildPos {
                            index,
                            sibling: total_children,
                            non_raw_siblings: num,
                            layout: Layout::Group {
                                width: group_parent_width,
                                siblings: self.siblings,
                            },
                        });
                    }
                    return render_element(col, ctx, buf);
                }
                // mjml's `getElementWidth(component.getWidthAsPixel())`: the column's own
                // width resolved against the *group* box.
                let raw = ctx.semantic.attribute(col, "width", None);
                let width = ColumnWidth::resolve(raw, num);
                let col_px = width.as_pixel_emitted(f64::from(group_width), ctx.options.compat);
                let va = ctx
                    .semantic
                    .attribute(col, "vertical-align", Some("top"))
                    .unwrap_or("top");
                // A grouped column carries its gutter as inline `<div>` padding (no ghost-cell
                // padding, unlike a section column), keyed to the group's direction.
                let gutter = Gutter {
                    value: self.section_gutter,
                    direction,
                    index,
                    total: total_children,
                };
                let _ = write!(
                    buf,
                    "<!--[if mso | IE]><td style=\"vertical-align:{va};width:{col_px}px;\" ><![endif]-->"
                );
                crate::render::traced(col, ctx, buf, |ctx, buf| {
                    Column::new_grouped(col, width, raw, num, gutter).render(ctx, buf)
                })?;
                buf.push_str("<!--[if mso | IE]></td><![endif]-->");
                Ok(())
            },
        )?;
        ctx.container_width = saved;

        buf.push_str("<!--[if mso | IE]></tr></table><![endif]-->");
        buf.push_str("</div>");
        Ok(())
    }
}
