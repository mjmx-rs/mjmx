//! The tag lists a host reported, kept after the host is gone: what the language
//! server needs to lint and format a document that uses plugins.

use std::collections::BTreeSet;

/// A snapshot of a host's tags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginTags {
    /// Body plugin tags.
    pub body: Vec<String>,
    /// Head plugin tags (mjml `HeadComponent`s).
    pub head: Vec<String>,
    /// Tags whose body is raw content, mjml's `endingTag`, body and head alike.
    pub ending: Vec<String>,
}

impl PluginTags {
    /// The body tags, for `mjmx_linter::lint_with_plugins`.
    #[must_use]
    pub fn body_set(&self) -> BTreeSet<&str> {
        self.body.iter().map(String::as_str).collect()
    }

    /// The head tags, for `mjmx_linter::lint_with_plugins`.
    #[must_use]
    pub fn head_set(&self) -> BTreeSet<&str> {
        self.head.iter().map(String::as_str).collect()
    }

    /// The ending tags, for `parse_with` and `format_with`.
    #[must_use]
    pub fn ending(&self) -> Vec<&str> {
        self.ending.iter().map(String::as_str).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_borrow_the_lists() {
        let tags = PluginTags {
            body: vec!["mj-a".into()],
            head: vec!["mj-h".into()],
            ending: vec!["mj-a".into()],
        };
        assert_eq!(tags.body_set(), BTreeSet::from(["mj-a"]));
        assert_eq!(tags.head_set(), BTreeSet::from(["mj-h"]));
        assert_eq!(tags.ending(), ["mj-a"]);
    }
}
