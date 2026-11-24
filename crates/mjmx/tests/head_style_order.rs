//! Component head CSS order: mjml emits every `componentHeadStyle` entry (carousel)
//! before the `headStyle` entries (navbar, accordion, image), in both 4.18.0 and
//! 5.4.0 (`buildStyleFromComponents` in `mjml-core`).

const NAVBAR: &str =
    "<mj-navbar><mj-navbar-link href=\"https://x.test\">n</mj-navbar-link></mj-navbar>";
const CAROUSEL: &str = "<mj-carousel><mj-carousel-image src=\"https://x.test/a.png\" /><mj-carousel-image src=\"https://x.test/b.png\" /></mj-carousel>";
const NAVBAR_CSS: &str = ".mj-menu-checkbox";

fn in_column(body: &str) -> String {
    format!(
        "<mjml><mj-body><mj-section><mj-column>{body}</mj-column></mj-section></mj-body></mjml>"
    )
}

/// The rendered `<head>` at each compat mode.
fn heads(src: &str) -> Vec<(mjmx::MjmlCompat, String)> {
    [mjmx::MjmlCompat::V4, mjmx::MjmlCompat::V5]
        .into_iter()
        .map(|compat| {
            let options = mjmx::RenderOptions {
                compat,
                ..Default::default()
            };
            let html = mjmx::render(src, &options).expect("renders");
            let end = html.find("</head>").expect("head");
            (compat, html[..end].to_string())
        })
        .collect()
}

fn position(head: &str, needle: &str) -> usize {
    head.find(needle)
        .unwrap_or_else(|| panic!("{needle} missing from head"))
}

#[test]
fn carousel_css_precedes_navbar_css() {
    for (compat, head) in heads(&in_column(&format!("{NAVBAR}{CAROUSEL}"))) {
        assert!(
            position(&head, ".mj-carousel-") < position(&head, NAVBAR_CSS),
            "{compat:?}: carousel head CSS must come before navbar head CSS"
        );
    }
}

#[test]
fn every_carousel_precedes_navbar_css_in_order() {
    for (compat, head) in heads(&in_column(&format!("{NAVBAR}{CAROUSEL}{CAROUSEL}"))) {
        let first = position(&head, ".mj-carousel-0000000000000000");
        let second = position(&head, ".mj-carousel-0000000000000001");
        assert!(
            first < second && second < position(&head, NAVBAR_CSS),
            "{compat:?}: carousels in document order, both before navbar head CSS"
        );
    }
}
