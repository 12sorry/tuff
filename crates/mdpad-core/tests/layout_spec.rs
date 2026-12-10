//! Layout parsing: the built-in skeleton and user `layout.json` files.
//!
//! These live outside `src/` because a `#[test]` inside the kernel crate makes
//! rustc expand attribute macros for minutes (the same reason the WASM host
//! fixtures are an integration test).

use mdpad_core::config::{Config, UiConfig};
use mdpad_core::layout_spec::{
    default_spec, node_radius, slot_width, toolbar_border_at_bottom, Node, Style,
};

#[test]
fn default_spec_follows_toolbar_and_status_positions() {
    let mut config = Config::default();
    let spec = default_spec(&config);
    let order: Vec<&str> = spec
        .children
        .iter()
        .filter_map(|node| node.slot.as_deref())
        .collect();
    assert_eq!(order, ["toolbar", "workspace", "status"]);

    config.layout.toolbar_position = "bottom".to_owned();
    config.layout.status_position = "top".to_owned();
    let spec = default_spec(&config);
    let order: Vec<&str> = spec
        .children
        .iter()
        .filter_map(|node| node.slot.as_deref())
        .collect();
    assert_eq!(order, ["status", "workspace", "toolbar"]);
}

#[test]
fn parses_layout_json_and_reports_slot_widths() {
    let raw = r#"{
        "type": "column",
        "children": [
            {"type": "row", "children": [
                {"type": "slot", "slot": "sidebar", "style": {"width": 320.0}},
                {"type": "slot", "slot": "workspace", "style": {"flex": 1.0}}
            ]}
        ]
    }"#;
    let root: Node = serde_json::from_str(raw).expect("layout parses");
    assert_eq!(slot_width(&root, "sidebar"), Some(320.0));
    assert_eq!(slot_width(&root, "workspace"), None, "no explicit width");
    assert_eq!(slot_width(&root, "status"), None, "slot is absent");
}

#[test]
fn unknown_node_kinds_are_tolerated() {
    // layout.json is user data; a newer field or an unknown widget must not
    // turn the whole file into the default skeleton.
    let odd = r#"{"type":"future-widget","unknown":42,"children":[]}"#;
    let node: Node = serde_json::from_str(odd).expect("unknown kinds parse");
    assert_eq!(node.kind, "future-widget");
    assert!(node.children.is_empty());
}

/// VIS-01 / N-10: a node's radius is its own, else the theme's — and it is
/// applied whether or not the node also paints a border.
#[test]
fn layout_nodes_follow_the_theme_radius() {
    let mut ui = UiConfig::default();
    assert!(ui.radius > 0.0, "the default theme has a radius at all");

    assert_eq!(node_radius(&Style::default(), &ui), ui.radius);
    let pinned = Style {
        width: Some(192.0),
        ..Style::default()
    };
    assert_eq!(node_radius(&pinned, &ui), ui.radius, "pinned rail");
    let bordered = Style {
        border: Some("#000000".to_owned()),
        ..Style::default()
    };
    assert_eq!(
        node_radius(&bordered, &ui),
        ui.radius,
        "border is not a radius"
    );

    let own = Style {
        radius: Some(4.0),
        ..Style::default()
    };
    assert_eq!(node_radius(&own, &ui), 4.0, "an explicit radius wins");

    ui.radius = 0.0;
    assert_eq!(node_radius(&Style::default(), &ui), 0.0);
    assert_eq!(node_radius(&pinned, &ui), 0.0);
}

/// The toolbar's 1px border closes the side facing the workspace.
/// A bar docked at the window bottom closes from above; a top bar from below.
/// When the bar lives inside the editor header it is always at the top of the
/// workspace, so `toolbar_position` must not flip the border — doing so left
/// the header row's bottom line with a 1px gap under the toolbar segment.
#[test]
fn toolbar_border_side_follows_where_the_bar_actually_sits() {
    assert!(toolbar_border_at_bottom("bottom", false));
    assert!(!toolbar_border_at_bottom("top", false));
    assert!(!toolbar_border_at_bottom("bottom", true));
    assert!(!toolbar_border_at_bottom("top", true));
}

/// The arithmetic behind the three content modes, shared by the editor and the
/// preview: `left` hugs the pane, `center` centres on it, `full` spans it, the
/// cap bounds the first two, and the padding is inset once per side.
#[test]
fn content_column_modes_padding_and_cap() {
    use mdpad_core::layout_spec::ContentColumn;

    let left = ContentColumn::new(1026.0, "left", 28.0, 760.0);
    assert_eq!(left.padding, 28.0);
    assert_eq!(left.width, 760.0);
    assert!(!left.centered);
    assert_eq!(left.offset(1026.0), 28.0);

    let center = ContentColumn::new(1026.0, "center", 28.0, 760.0);
    assert!(center.centered);
    assert_eq!(center.width, 760.0);
    assert_eq!(center.offset(1026.0), 133.0);

    let full = ContentColumn::new(1026.0, "full", 28.0, 760.0);
    assert_eq!(full.width, 970.0, "full spans the padded pane");
    assert_eq!(full.offset(1026.0), 28.0);

    // A pane too narrow for the padding gives the column the rest of the pane
    // instead of laying out at the padding minimum.
    let narrow = ContentColumn::new(100.0, "left", 28.0, 760.0);
    assert_eq!(narrow.padding, 25.0);
    assert_eq!(narrow.width, 50.0);
    assert_eq!(narrow.offset(100.0), 25.0);

    // The cap bounds left/center only; full ignores it.
    let full = ContentColumn::new(1666.0, "full", 28.0, 760.0);
    assert_eq!(full.width, 1610.0);
    let center = ContentColumn::new(1666.0, "center", 28.0, 760.0);
    assert_eq!(center.width, 760.0);
    assert_eq!(center.offset(1666.0), 453.0);

    // A pane narrower than the cap keeps its whole padded width.
    let small = ContentColumn::new(466.0, "center", 28.0, 760.0);
    assert_eq!(small.width, 410.0);
    assert_eq!(small.offset(466.0), 28.0);
}
