//! Headless layout bound for image fitting.
//!
//! The preview hands image sources to gpui-base's markdown element, which
//! paints them with `object_fit(Contain)` and `max_w(relative(1.))`. This test
//! renders the very same combination with a source produced by
//! `mdpad_core::images::image_source` for an oversized image and checks, on a
//! real GPUI layout, that the fit box stays inside a narrow column.
//! No pixels are compared: only the geometry of the fitted image matters.

use std::sync::Arc;

use gpui::{
    img, px, AnyWindowHandle, AppContext, Bounds, Context, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, Pixels, Render, Styled, StyledImage, TestAppContext,
    VisualTestContext, Window,
};

use mdpad_core::images;

const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Draw one image the same way the markdown view does: an `img` with
/// `object_fit(Contain)` and a maximum width of 100% of its container.
struct ImageView {
    source: gpui::ImageSource,
    column: f32,
}

impl Render for ImageView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // Outer box is the fixed-width column; the inner box shrink-wraps the
        // image so its bounds reveal whether the image was capped to the
        // column (the same `object_fit(Contain)` + `max_w(100%)` chain the
        // markdown view uses).
        gpui::div().w(px(self.column)).child(
            gpui::div().debug_selector(|| "image-fit".to_owned()).child(
                img(self.source.clone())
                    .object_fit(ObjectFit::Contain)
                    .max_w(gpui::relative(1.)),
            ),
        )
    }
}

/// Open a window for `source`, let the async decoder run, and return the
/// shrink-wrapped box (`debug_bounds("image-fit")`) after a second frame. A
/// source that ignored `max_w(100%)` would make this box wider than the column.
fn fitted_bounds(
    cx: &mut TestAppContext,
    source: gpui::ImageSource,
    column_px: f32,
) -> Option<Bounds<Pixels>> {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(|_, _| ImageView {
        source,
        column: column_px,
    });
    let window: AnyWindowHandle = handle.into();
    let frame = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("draw a frame");
    };
    frame(cx);
    cx.run_until_parked();
    frame(cx);
    let mut view = VisualTestContext::from_window(window, cx);
    let bounds = view.debug_bounds("image-fit");
    drop(view);
    bounds
}

/// An oversized local image is fitted to the column, not laid out at its
/// intrinsic 4000 px width. This is the same `img(...).object_fit(Contain).
/// max_w(relative(1.))` chain gpui-base uses for Markdown images.
#[gpui::test]
fn oversized_local_image_is_fitted_to_the_column(cx: &mut TestAppContext) {
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4000\" height=\"300\">\
<rect width=\"4000\" height=\"300\" fill=\"#336699\"/></svg>";
    let src = format!("data:image/svg+xml;base64,{}", base64(svg.as_bytes()));
    let source = match images::image_source(&src, None) {
        gpui::ImageSource::Image(image) => gpui::ImageSource::Image(Arc::clone(&image)),
        _ => panic!("the oversized data URL must be decoded locally"),
    };
    let bounds = fitted_bounds(cx, source, 160.0).expect("the image should be laid out");
    assert!(
        bounds.size.width.as_f32() <= 160.0 + 0.5,
        "the image overflowed the column: {bounds:?}"
    );
    assert!(bounds.size.width.as_f32() > 0.0);
}

/// A broken source produces a visible placeholder with a real, bounded box —
/// not a zero-size (blank) element and not a panic.
#[gpui::test]
fn broken_image_paints_a_bounded_placeholder(cx: &mut TestAppContext) {
    let source = match images::image_source("https://example.com/missing.png", None) {
        gpui::ImageSource::Image(image) => gpui::ImageSource::Image(Arc::clone(&image)),
        _ => panic!("a remote image must degrade to a local placeholder"),
    };
    let bounds = fitted_bounds(cx, source, 160.0).expect("the placeholder should be laid out");
    assert!(bounds.size.width.as_f32() > 0.0 && bounds.size.height.as_f32() > 0.0);
    assert!(
        bounds.size.width.as_f32() <= 160.0 + 0.5,
        "the placeholder overflowed the column: {bounds:?}"
    );
}

/// Markdown destinations are URL-encoded; the path on disk is not.
#[test]
fn local_image_path_decodes_percent_escapes() {
    let base = std::path::Path::new("/vault");
    assert_eq!(
        images::local_image_path("pics/a%20b.png", base),
        Some(base.join("pics/a b.png"))
    );
    assert_eq!(
        images::local_image_path("file:///vault/%D0%BA%D0%BE%D1%82.png", base),
        Some(std::path::PathBuf::from("/vault/кот.png")),
        "UTF-8 escapes decode too"
    );
    assert_eq!(
        images::local_image_path("pic%2", base),
        Some(base.join("pic%2")),
        "an incomplete escape is kept literally"
    );
}
