//! Headless structural harness for the Settings dialog at bounded widths.
//!
//! The Settings window is a real GPUI window opened from `MdPad::open_settings`;
//! GPUI's test platform can drive and draw it, so this file asserts that the
//! dialog's rows lay out inside the scroll pane after a resize.
//!
//! NOTE: `NoopTextSystem` gives glyphs zero advance, so a text-width-driven
//! overflow is not directly observable in headless tests.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use gpui::{px, size, AnyWindowHandle, AppContext, Entity, TestAppContext, VisualTestContext};
use mdpad_core::app::MdPad;
use mdpad_core::config::Config;
use mdpad_core::theme::{self, ThemeKind, ThemeOverrides};

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct Sandbox {
    root: PathBuf,
    saved_config: Option<OsString>,
    saved_data: Option<OsString>,
    _lock: MutexGuard<'static, ()>,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        let lock = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let parent = std::env::temp_dir();
        let own = format!("mdpad-settings-resize-{name}-");
        if let Ok(entries) = std::fs::read_dir(&parent) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().starts_with(&own) {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
        let root = parent.join(format!("{own}{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create scratch root");
        let saved_config = std::env::var_os("XDG_CONFIG_HOME");
        let saved_data = std::env::var_os("XDG_DATA_HOME");
        std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
        std::env::set_var("XDG_DATA_HOME", root.join("data"));
        Self {
            root,
            saved_config,
            saved_data,
            _lock: lock,
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        match &self.saved_config {
            Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
        match &self.saved_data {
            Some(value) => std::env::set_var("XDG_DATA_HOME", value),
            None => std::env::remove_var("XDG_DATA_HOME"),
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .expect("draw a frame");
    cx.run_until_parked();
}

/// Opens the main window, asks it for Settings, and returns the dialog's handle.
fn open_settings(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MdPad>) {
    let config = Config::default();
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(cx, ThemeKind::Light, &config.ui, &ThemeOverrides::default());
    });
    let main = cx.add_window(|window, cx| {
        MdPad::new(
            window,
            cx,
            config.clone(),
            ThemeOverrides::default(),
            mdpad_modules::build,
            mdpad_modules::available_modules(),
        )
    });
    let app = main.root(cx).expect("root view");
    app.update(cx, |this, cx| this.open_settings(cx));
    cx.run_until_parked();

    let main_any: AnyWindowHandle = main.into();
    let windows = cx.windows();
    assert_eq!(
        windows.len(),
        2,
        "expected the main window and the Settings dialog, got {}",
        windows.len()
    );
    let dialog = *windows
        .iter()
        .find(|handle| **handle != main_any)
        .expect("the Settings dialog window");
    (dialog, app)
}

fn click_selector(cx: &mut TestAppContext, window: AnyWindowHandle, selector: &'static str) {
    let mut view = VisualTestContext::from_window(window, cx);
    let bounds = view
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing selector {selector}"));
    view.simulate_click(bounds.center(), gpui::Modifiers::default());
    view.run_until_parked();
    drop(view);
    frame(cx, window);
}

/// The Settings dialog must stay drawable and inside its viewport after being
/// resized down to the widths where the real-Wayland matrix found clipping.
#[gpui::test]
fn settings_dialog_rows_stay_inside_when_resized(cx: &mut TestAppContext) {
    let _sandbox = Sandbox::new("dialog");
    // Seed the bundled HUD/Tuff examples so the theme cards exist.
    mdpad_core::themes::ensure_setup();
    let (dialog, _app) = open_settings(cx);

    for (width, height) in [
        (900.0_f32, 860.0),
        (700.0, 860.0),
        (560.0, 860.0),
        (700.0, 600.0),
    ] {
        cx.simulate_window_resize(dialog, size(px(width), px(height)));
        frame(cx, dialog);
        frame(cx, dialog); // the content pane measures on the first frame

        click_selector(cx, dialog, "settings-tab-view");
        let mut view = VisualTestContext::from_window(dialog, cx);
        let content = view
            .debug_bounds("settings-content")
            .expect("the scrollable Settings content was drawn");
        let theme_row = view
            .debug_bounds("settings-theme-row")
            .expect("a theme card was drawn");
        let theme_info = view
            .debug_bounds("settings-theme-info")
            .expect("the theme card's info column was drawn");
        let header_title = view
            .debug_bounds("settings-header-title")
            .expect("the header title was drawn");
        let header_actions = view
            .debug_bounds("settings-header-actions")
            .expect("the header actions were drawn");
        let viewport = view.update(|window, _| {
            let size = window.viewport_size();
            (size.width.as_f32(), size.height.as_f32())
        });
        drop(view);

        click_selector(cx, dialog, "settings-tab-advanced");
        let mut view = VisualTestContext::from_window(dialog, cx);
        let folder_row = view
            .debug_bounds("settings-folder-row")
            .expect("the folder row was drawn");
        let folder_path = view
            .debug_bounds("settings-folder-path")
            .expect("the folder path was drawn");
        drop(view);

        assert_eq!(viewport, (width, height), "unexpected viewport size");
        assert!(
            content.right().as_f32() <= width + 0.5,
            "content pane crosses the window edge at {width}: {content:?}"
        );
        assert!(
            folder_row.right().as_f32() <= content.right().as_f32() + 0.5,
            "folder row escapes the content pane at {width}: {folder_row:?} in {content:?}"
        );
        assert!(
            folder_path.right().as_f32() <= folder_row.right().as_f32() + 0.5,
            "folder path is not clipped by its row at {width}: {folder_path:?} in {folder_row:?}"
        );
        assert!(
            theme_row.right().as_f32() <= content.right().as_f32() + 0.5,
            "theme card escapes the content pane at {width}: {theme_row:?} in {content:?}"
        );
        assert!(
            theme_info.right().as_f32() <= theme_row.right().as_f32() + 0.5,
            "theme card info column pushes its button out at {width}: {theme_info:?} in {theme_row:?}"
        );
        assert!(
            header_actions.right().as_f32() <= width + 0.5,
            "header actions are outside the window at {width}: {header_actions:?}"
        );
        assert!(
            header_actions.left().as_f32() >= header_title.right().as_f32() - 0.5,
            "header title overlaps the actions at {width}: {header_title:?} / {header_actions:?}"
        );
    }
}

/// "Настройки" twice must reuse the open dialog instead of stacking a second
/// one, and Esc closes it so the next request can open a fresh window.
#[gpui::test]
fn settings_is_a_single_window_and_escape_closes_it(cx: &mut TestAppContext) {
    let _sandbox = Sandbox::new("single");
    let (dialog, app) = open_settings(cx);

    app.update(cx, |this, cx| this.open_settings(cx));
    cx.run_until_parked();
    assert_eq!(
        cx.windows().len(),
        2,
        "a second request must focus the open dialog, not open another"
    );

    let os = cx.read(|cx| cx.platform_info().os);
    let escape = gpui::Keystroke::parse_with_os("escape", os).expect("escape parses");
    cx.dispatch_keystroke(dialog, escape);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1, "Esc closes the Settings dialog");
}

/// Clicking the language buttons in the Appearance tab switches the active UI
/// language immediately and persists it to `config.toml`.
#[gpui::test]
fn settings_switches_and_persists_language(cx: &mut TestAppContext) {
    let _sandbox = Sandbox::new("language");
    let (dialog, app) = open_settings(cx);

    frame(cx, dialog);
    click_selector(cx, dialog, "settings-tab-view");

    assert_eq!(
        app.read_with(cx, |this, _| this.lang()),
        mdpad_core::i18n::Lang::Ru
    );

    click_selector(cx, dialog, "settings-lang-en");
    assert_eq!(
        app.read_with(cx, |this, _| this.lang()),
        mdpad_core::i18n::Lang::En
    );
    assert_eq!(Config::load().ui.language, "en");

    click_selector(cx, dialog, "settings-lang-ru");
    assert_eq!(
        app.read_with(cx, |this, _| this.lang()),
        mdpad_core::i18n::Lang::Ru
    );
    assert_eq!(Config::load().ui.language, "ru");
}

/// Clicking the Live Preview toggle and reveal policy buttons in the Editor tab
/// updates `MdPad` immediately and persists to `config.toml`.
#[gpui::test]
fn settings_switches_and_persists_live_preview_controls(cx: &mut TestAppContext) {
    let _sandbox = Sandbox::new("live-preview-settings");
    let (dialog, app) = open_settings(cx);
    frame(cx, dialog);

    click_selector(cx, dialog, "editor-reveal-line");
    assert_eq!(
        app.read_with(cx, |this, _| this.config().editor.live_reveal),
        mdpad_core::config::LiveReveal::Line
    );
    assert_eq!(
        Config::load().editor.live_reveal,
        mdpad_core::config::LiveReveal::Line
    );

    click_selector(cx, dialog, "editor-live-preview");
    assert!(!app.read_with(cx, |this, _| this.config().editor.live_preview));
    assert!(!Config::load().editor.live_preview);
}
