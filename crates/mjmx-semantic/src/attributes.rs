//! The `<mj-attributes>` registry: global, per-tag, and per-class default maps.
//!
//! `<mj-attributes>` lets a document set attribute defaults centrally:
//!
//! ```xml
//! <mj-attributes>
//!   <mj-all font-family="Georgia, serif" />   <!-- applies to every component -->
//!   <mj-text color="#ff0000" />               <!-- applies to every <mj-text> -->
//!   <mj-class name="blue" color="#0000ff" />  <!-- applies to mj-class="blue" -->
//! </mj-attributes>
//! ```
//!
//! Each row becomes a name→value map. Resolution precedence (highest first) is applied
//! by [`Semantic::attribute`](crate::Semantic::attribute).

use std::borrow::Cow;
use std::collections::HashMap;

use mjmx_ast::Element;

/// A flat attribute default map (`name` → `value`).
type AttrMap<'a> = HashMap<&'a str, &'a str>;

/// The `<mj-attributes>` defaults collected from a document's head.
#[derive(Debug, Default, Clone)]
pub struct AttributesRegistry<'a> {
    /// `<mj-all ...>` — applies to every component.
    all: AttrMap<'a>,
    /// `<mj-text ...>`, `<mj-button ...>`, … keyed by the row's raw tag string.
    per_tag: HashMap<&'a str, AttrMap<'a>>,
    /// `<mj-class name="x" ...>` keyed by the class name.
    classes: HashMap<&'a str, AttrMap<'a>>,
}

impl<'a> AttributesRegistry<'a> {
    /// Ingest one `<mj-attributes>` element, folding its rows into the registry.
    ///
    /// Later rows merge into earlier ones (a repeated name overwrites), matching how
    /// mjml accumulates global attribute state.
    pub fn ingest(&mut self, mj_attributes: &Element<'a>) {
        for row in mj_attributes.element_children() {
            match row.raw_tag.as_str() {
                "mj-all" => collect_into(&mut self.all, row, None),
                "mj-class" => {
                    if let Some(name) = row.attr("name") {
                        let map = self.classes.entry(name).or_default();
                        // The `name` attribute is the selector, not a defaulted value.
                        collect_into(map, row, Some("name"));
                    }
                }
                other => {
                    let map = self.per_tag.entry(other).or_default();
                    collect_into(map, row, None);
                }
            }
        }
    }

    /// Every `<mj-class>` row, as class name to its attributes (`name` excluded).
    pub fn classes(&self) -> impl Iterator<Item = (&'a str, &AttrMap<'a>)> {
        self.classes.iter().map(|(name, map)| (*name, map))
    }

    /// The global `<mj-all>` value for `name`, if any.
    #[must_use]
    pub fn all(&self, name: &str) -> Option<&'a str> {
        self.all.get(name).copied()
    }

    /// The per-tag default for `name` on elements whose raw tag is `tag`.
    #[must_use]
    pub fn per_tag(&self, tag: &str, name: &str) -> Option<&'a str> {
        self.per_tag.get(tag).and_then(|m| m.get(name)).copied()
    }

    /// Every attribute name defined by `<mj-all>`.
    pub fn all_names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.all.keys().copied()
    }

    /// Every attribute name defined per-tag for elements whose raw tag is `tag`.
    pub fn per_tag_names<'s>(&'s self, tag: &str) -> impl Iterator<Item = &'a str> + 's {
        self.per_tag
            .get(tag)
            .into_iter()
            .flat_map(|map| map.keys().copied())
    }

    /// Every attribute name defined by any class in `classes` (a space-separated list).
    pub fn class_names<'s>(&'s self, classes: &'s str) -> impl Iterator<Item = &'a str> + 's {
        classes
            .split_whitespace()
            .filter_map(move |class| self.classes.get(class))
            .flat_map(|map| map.keys().copied())
    }

    /// The value for `name` from `mj-class="..."`, later classes winning over earlier.
    #[must_use]
    pub fn class(&self, classes: &str, name: &str) -> Option<&'a str> {
        let mut found = None;
        for class in classes.split_whitespace() {
            if let Some(v) = self.classes.get(class).and_then(|m| m.get(name)) {
                found = Some(*v);
            }
        }
        found
    }

    /// The `css-class` value for `mj-class="a b"`, **concatenated** across every class
    /// that defines one, in `mj-class` order.
    ///
    /// This is mjml's one deviation from last-wins, in `applyAttributes`
    /// (`mjml-core/lib/index.js`):
    ///
    /// ```js
    /// if (acc['css-class'] && get(mjClassValues, 'css-class')) {
    ///   multipleClasses = { 'css-class': `${acc['css-class']} ${mjClassValues['css-class']}` }
    /// }
    /// ```
    ///
    /// `css-class` is the *only* attribute treated this way — every other name still
    /// resolves through [`Self::class`]. A single contributing class borrows the arena;
    /// only a genuine multi-class join allocates.
    #[must_use]
    pub fn class_css_class(&self, classes: &str) -> Option<Cow<'a, str>> {
        let mut found: Option<Cow<'a, str>> = None;
        for class in classes.split_whitespace() {
            let Some(value) = self.classes.get(class).and_then(|m| m.get("css-class")) else {
                continue;
            };
            found = Some(match found {
                Some(acc) => Cow::Owned(format!("{acc} {value}")),
                None => Cow::Borrowed(*value),
            });
        }
        found
    }
}

/// Copy every valued attribute of `row` into `map`, skipping `skip` if given.
fn collect_into<'a>(map: &mut AttrMap<'a>, row: &Element<'a>, skip: Option<&str>) {
    for attr in &row.attributes {
        let name = attr.name.as_str();
        if Some(name) == skip {
            continue;
        }
        if let Some(value) = attr.value_str() {
            map.insert(name, value);
        }
    }
}
