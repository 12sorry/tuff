use gpui_kit::*;

use mdpad_core::config::Config;
use mdpad_core::store::Draft;
use mdpad_core::{theme, MdPad};

fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);

        let draft = Draft::load();
        // `MdPad` owns the user/preset split: hand it the user's own file and
        // it layers the active preset on top. The effective config is still
        // what the window bounds come from.
        let user = Config::load_user();
        let mut config = user.clone();
        config.apply_theme();
        let kind = draft
            .as_ref()
            .map(|draft| draft.theme)
            .unwrap_or(theme::ThemeKind::Light);
        let overrides = theme::load_overrides();
        theme::apply(cx, kind, &config.ui, &overrides);

        let layout = &config.layout;
        let bounds = Bounds::centered(
            None,
            size(px(layout.window_width), px(layout.window_height)),
            cx,
        );
        let window_bounds = match layout.window_mode.as_str() {
            "maximized" => WindowBounds::Maximized(bounds),
            "fullscreen" => WindowBounds::Fullscreen(bounds),
            _ => WindowBounds::Windowed(bounds),
        };
        let options = WindowOptions {
            window_bounds: Some(window_bounds),
            titlebar: None,
            window_min_size: Some(size(px(720.), px(480.))),
            ..Default::default()
        };

        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                MdPad::new(
                    window,
                    cx,
                    user,
                    overrides,
                    mdpad_modules::build,
                    mdpad_modules::available_modules(),
                )
            })
        })
        .expect("failed to open window");
    });
}
