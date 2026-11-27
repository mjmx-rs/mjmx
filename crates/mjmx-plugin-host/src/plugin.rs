//! One plugin tag, rendered by a round trip to the host.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use mjmx_codegen::{ChildPos, ComponentCx, CustomComponent, HostNode, Layout};
use mjmx_diagnostics::Diagnostic;
use serde_json::{Value, json};

use crate::error::HostError;
use crate::protocol::{self, NodeRef, Session, TagInfo, object};

const STACK_LINES: usize = 20;

/// mjml's parsed node for a child: what `renderChildren()` hands to each component.
pub(crate) fn node_json(node: &HostNode<'_>) -> Value {
    json!({
        "$id": node.id,
        "tagName": node.tag,
        "attributes": object(node.attrs.attributes.iter().map(|(n, v)| (*n, v.as_ref()))),
        "globalAttributes": object(node.attrs.global.iter().copied()),
        "rawAttrs": object(node.attrs.raw.iter().copied()),
        "content": node.content,
        "children": node.children.iter().map(node_json).collect::<Vec<_>>(),
    })
}

/// mjml's `renderChildren` props for a plugin under a layout parent.
fn props_json(pos: ChildPos) -> Value {
    json!({
        "index": pos.index,
        "sibling": pos.sibling,
        "nonRawSiblings": pos.non_raw_siblings,
        "first": pos.index == 0,
        "last": pos.index + 1 == pos.sibling,
    })
}

/// The layout parent whose mjml cell the host wraps around the plugin's markup.
fn parent_json(layout: Layout) -> Value {
    match layout {
        Layout::Section => json!({ "kind": "section" }),
        Layout::Group { width, siblings } => {
            json!({ "kind": "group", "width": format!("{width}px"), "siblings": siblings })
        }
        Layout::Wrapper { width } => json!({ "kind": "wrapper", "width": format!("{width}px") }),
    }
}

/// A body tag from `hello`, rendered by the plugin class the host loaded for it.
pub(crate) struct PluginComponent {
    name: String,
    ending: bool,
    defaults: BTreeMap<String, String>,
    session: Arc<Mutex<Session>>,
}

impl fmt::Debug for PluginComponent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginComponent")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl PluginComponent {
    pub(crate) fn new(tag: &TagInfo, session: Arc<Mutex<Session>>) -> Self {
        let defaults = tag
            .default_attributes
            .iter()
            .map(|(name, value)| {
                let text = match value {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                (name.clone(), text)
            })
            .collect();
        Self {
            name: tag.name.clone(),
            ending: tag.ending_tag,
            defaults,
            session,
        }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn is_ending(&self) -> bool {
        self.ending
    }

    /// The `render` request body for the element `cx` wraps.
    fn request(&self, cx: &ComponentCx<'_, '_>, children: &[HostNode<'_>]) -> Value {
        let split = cx.mjml_attributes();
        json!({
            "node": {
                "tagName": self.name,
                "attributes": object(split.attributes.iter().map(|(n, v)| (*n, v.as_ref()))),
                "globalAttributes": object(split.global.iter().copied()),
                "rawAttrs": object(split.raw.iter().copied()),
                "content": cx.content(),
                "children": children.iter().map(node_json).collect::<Vec<_>>(),
            },
            "context": { "containerWidth": format!("{}px", cx.container_width()) },
            "breakpoint": format!("{}px", cx.breakpoint()),
            "globalData": { "classes": protocol::classes_json(cx.class_map()) },
            "props": cx.child_pos().map(props_json),
            "parent": cx.child_pos().map(|pos| parent_json(pos.layout)),
        })
    }

    /// Render through the host, rendering the builtin children it asks for with `cx`.
    /// The first child that fails wins over whatever the host then reports, so the
    /// diagnostic points at that child.
    fn round_trip(&self, cx: &mut ComponentCx<'_, '_>) -> Result<Value, Diagnostic> {
        let children = cx.child_nodes();
        let request = self.request(cx, &children);
        let mut nested: Option<Diagnostic> = None;
        let result = protocol::request(&self.session, "render", request, &mut |target, width| {
            match target {
                NodeRef::Id { id, props } => cx.render_node(id, width, props),
                NodeRef::Mjml { tag, mjml } => cx.render_mjml(tag, mjml, width),
            }
            .inspect_err(|diag| {
                nested.get_or_insert_with(|| diag.clone());
            })
        });
        if let Some(diag) = nested {
            return Err(diag);
        }
        result.map_err(|err| diagnostic(cx, &self.name, &err))
    }
}

/// A host failure as `<tag>: error`, with the plugin's stack (first lines) as help.
pub(crate) fn host_diagnostic(tag: &str, err: &HostError) -> Diagnostic {
    let diag = Diagnostic::error(format!("<{tag}>: {err}"));
    match stack_help(err) {
        Some(help) => diag.with_help(help),
        None => diag,
    }
}

/// The first lines of a plugin error's stack, when it has one.
pub(crate) fn stack_help(err: &HostError) -> Option<String> {
    match err {
        HostError::Plugin {
            stack: Some(stack), ..
        } => Some(
            stack
                .lines()
                .take(STACK_LINES)
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    }
}

/// A host failure as a diagnostic on the element.
fn diagnostic(cx: &ComponentCx<'_, '_>, tag: &str, err: &HostError) -> Diagnostic {
    host_diagnostic(tag, err).with_label(cx.span(), "plugin component")
}

impl CustomComponent for PluginComponent {
    fn tag(&self) -> &str {
        &self.name
    }

    fn default_attribute(&self, name: &str) -> Option<&str> {
        self.defaults.get(name).map(String::as_str)
    }

    fn cell_from_parent(&self) -> bool {
        true
    }

    fn render(&self, cx: &mut ComponentCx<'_, '_>) -> Result<(), Diagnostic> {
        let reply = self.round_trip(cx)?;

        let head = &reply["head"];
        cx.write(reply["html"].as_str().unwrap_or_default());
        if let Some(queries) = head["mediaQueries"].as_object() {
            for (class, spec) in queries {
                let field = |name: &str| spec[name].as_str().unwrap_or_default();
                cx.add_media_query(class, field("width"), field("unit"));
            }
        }
        if let Some(styles) = head["headStyle"].as_object() {
            for css in styles.values().filter_map(Value::as_str) {
                cx.add_style(css);
            }
        }
        if let Some(styles) = head["componentsHeadStyle"].as_array() {
            for css in styles.iter().filter_map(Value::as_str) {
                cx.add_component_head_style(css);
            }
        }
        Ok(())
    }
}
